const std = @import("std");
const model = @import("model");
const vm = model.runtime;
const v = vm.values;

fn bits(machine: *vm.Machine, name: []const u8, width: u32, number: u64) !void {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    try machine.setRegister(name, try v.bitvector(arena.allocator(), width, try v.scalar(arena.allocator(), number)));
}

fn setup(allocator: std.mem.Allocator, alias: bool) !vm.Machine {
    var machine = try vm.Machine.init(allocator, model.data);
    errdefer machine.deinit();
    try bits(&machine, "address", 64, 0x2000);
    try bits(&machine, "other", 64, 0x3000);
    try bits(&machine, "value", 32, 0xc35aa57e);
    try machine.memory.map(0x2000, &.{ 3, 0x81, 0xff, 0x17, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16 }, .read_write);
    try machine.memory.alias(0x4000, 0x2000, 16, .read_write);
    if (alias) {
        try machine.memory.alias(0x3000, 0x2000, 16, .read_write);
    } else try machine.memory.map(0x3000, &@as([16]u8, @splat(0x55)), .read_write);
    return machine;
}

fn executeStage(machine: *vm.Machine, key: []const u8) !bool {
    const entries = try v.object(try vm.model_data.root(model.stages), "entries");
    return machine.resumeStage(try v.object(entries, key));
}

fn compare(expected: *vm.Machine, actual: *vm.Machine) !void {
    try std.testing.expectEqual(expected.memory.fault, actual.memory.fault);
    var globals = (try v.object(actual.program.archive, "global_types")).object.iterator();
    while (globals.next()) |global| {
        const symbol = try std.fmt.parseInt(u32, global.key_ptr.*, 10);
        try std.testing.expect(v.equal(try expected.global(symbol), try actual.global(symbol)));
    }
    try std.testing.expectEqual(expected.events.items.len, actual.events.items.len);
    for (expected.events.items, actual.events.items) |left, right| {
        try std.testing.expectEqual(std.meta.activeTag(left), std.meta.activeTag(right));
        switch (left) {
            .log => |text| try std.testing.expectEqualStrings(text, right.log),
            .announce_write => |write| try std.testing.expectEqual(write, right.announce_write),
        }
    }
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    for ([_]u64{ 0x3000, 0x4000 }) |address| {
        try std.testing.expectEqualSlices(u8, try expected.memory.read(arena.allocator(), address, 16, false), try actual.memory.read(arena.allocator(), address, 16, false));
    }
}

test "ordered loads stores aliases and diagnostic formats match generic execution" {
    for ([_]bool{ false, true }) |alias| {
        for ([_][]const u8{ "0", "2" }, [_][]const u8{ "roundtrip", "alias" }) |key, name| {
            var machine = try setup(std.testing.allocator, alias);
            defer machine.deinit();
            var generic = try setup(std.testing.allocator, alias);
            defer generic.deinit();
            generic.compiled_enabled = false;
            try std.testing.expect(try executeStage(&machine, key));
            _ = try generic.call(name, &.{.unit});
            try std.testing.expectEqual(@as(u64, 1), machine.effect_instructions);
            try compare(&generic, &machine);
            const loaded = try machine.scalarRegister("loaded");
            try std.testing.expectEqual(@as(u64, if (alias and std.mem.eql(u8, key, "2")) 0xc35aa57e else 0x17ff8103), loaded);
            if (std.mem.eql(u8, key, "0")) try std.testing.expectEqualStrings("value=0x17FF8103", machine.events.items[2].log);
        }
    }
}

test "an inactive memory branch cannot fault at its invalid address" {
    for ([_]bool{ false, true }) |condition| {
        var machine = try setup(std.testing.allocator, false);
        defer machine.deinit();
        var generic = try setup(std.testing.allocator, false);
        defer generic.deinit();
        generic.compiled_enabled = false;
        for ([_]*vm.Machine{ &machine, &generic }) |cpu| {
            try cpu.setRegister("condition", .{ .boolean = condition });
            try bits(cpu, if (condition) "address" else "other", 64, std.math.maxInt(u64));
        }
        try std.testing.expect(try executeStage(&machine, "1"));
        _ = try generic.call("branch", &.{.unit});
        try compare(&generic, &machine);
        try std.testing.expectEqual(@as(u64, if (condition) 0x33 else 0x22), try machine.scalarRegister("status"));
    }
}

test "memory results control subsequent branches without replaying a read" {
    for ([_]u8{ 0, 1, 0x80, 0xff }) |byte| {
        var machine = try setup(std.testing.allocator, false);
        defer machine.deinit();
        var generic = try setup(std.testing.allocator, false);
        defer generic.deinit();
        generic.compiled_enabled = false;
        for ([_]*vm.Machine{ &machine, &generic }) |cpu| try cpu.memory.write(0x2000, &.{ byte, 0, 0, 0 });
        try std.testing.expect(try executeStage(&machine, "3"));
        _ = try generic.call("dependent", &.{.unit});
        try compare(&generic, &machine);
        try std.testing.expectEqual(@as(u64, if (byte == 0) 0x22 else 0x11), try machine.scalarRegister("status"));
    }
}

test "faults retain preceding writes diagnostics announcements and byte progress" {
    for ([_]bool{ false, true }) |reading| {
        for (0..5) |completed| {
            var machine = try setup(std.testing.allocator, false);
            defer machine.deinit();
            var generic = try setup(std.testing.allocator, false);
            defer generic.deinit();
            generic.compiled_enabled = false;
            for ([_]*vm.Machine{ &machine, &generic }) |cpu| {
                if (completed < 4) try cpu.memory.protect((if (reading) @as(u64, 0x2000) else 0x3000) + completed, 4 - completed, if (reading) .{ .write = true } else .{ .read = true });
            }
            if (completed < 4) {
                try std.testing.expectError(error.MemoryFault, executeStage(&machine, "4"));
                try std.testing.expectError(error.MemoryFault, generic.call("fault", &.{.unit}));
                const fault = machine.memory.fault.?;
                try std.testing.expectEqual(completed, fault.completed);
                try std.testing.expectEqual((if (reading) @as(u64, 0x2000) else 0x3000) + completed, fault.address);
                try std.testing.expectEqual(@as(u64, if (reading) 0x22 else 0x11), try machine.scalarRegister("status"));
            } else {
                try std.testing.expect(try executeStage(&machine, "4"));
                _ = try generic.call("fault", &.{.unit});
                try std.testing.expectEqual(@as(u64, 0x33), try machine.scalarRegister("status"));
            }
            try compare(&generic, &machine);
            var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
            defer arena.deinit();
            const bytes = try machine.memory.read(arena.allocator(), 0x3000, 4, false);
            const word = [_]u8{ 0x7e, 0xa5, 0x5a, 0xc3 };
            for (bytes, 0..) |byte, index| try std.testing.expectEqual(if (reading or index < completed) word[index] else @as(u8, 0x55), byte);
        }
    }
}

test "an overwritten load still performs its original access before alias stores" {
    var machine = try setup(std.testing.allocator, true);
    defer machine.deinit();
    try machine.memory.protect(0x2000, 1, .{ .write = true });
    try std.testing.expectError(error.MemoryFault, executeStage(&machine, "2"));
    try std.testing.expectEqual(@as(usize, 0), machine.events.items.len);
    try std.testing.expectEqual(@as(u64, 0), try machine.scalarRegister("loaded"));
}

test "input preconditions select residual execution before any prefix effect" {
    for ([_]bool{ false, true }) |condition| {
        var machine = try setup(std.testing.allocator, false);
        defer machine.deinit();
        var generic = try setup(std.testing.allocator, false);
        defer generic.deinit();
        generic.compiled_enabled = false;
        try machine.setRegister("condition", .{ .boolean = condition });
        try generic.setRegister("condition", .{ .boolean = condition });
        try std.testing.expect(try executeStage(&machine, "6"));
        _ = try generic.call("guarded", &.{.unit});
        try std.testing.expectEqual(@as(u64, if (condition) 0 else 1), machine.effect_instructions);
        try std.testing.expectEqual(@as(usize, 1), machine.events.items.len);
        try compare(&generic, &machine);
        try std.testing.expectEqual(@as(u64, if (condition) 0x33 else 0x22), try machine.scalarRegister("status"));
    }
}

test "zero-length memory effects preserve announcements without accessing an invalid address" {
    var machine = try setup(std.testing.allocator, false);
    defer machine.deinit();
    var generic = try setup(std.testing.allocator, false);
    defer generic.deinit();
    generic.compiled_enabled = false;
    for ([_]*vm.Machine{ &machine, &generic }) |cpu| {
        try bits(cpu, "address", 64, std.math.maxInt(u64));
        try bits(cpu, "other", 64, std.math.maxInt(u64));
    }
    try std.testing.expect(try executeStage(&machine, "8"));
    _ = try generic.call("empty", &.{.unit});
    try std.testing.expectEqual(@as(u64, 1), machine.effect_instructions);
    try std.testing.expectEqual(@as(usize, 1), machine.events.items.len);
    try std.testing.expectEqual(@as(usize, 0), machine.events.items[0].announce_write.length);
    try compare(&generic, &machine);
}

fn allocationFailure(allocator: std.mem.Allocator) !void {
    var machine = try setup(allocator, true);
    defer machine.deinit();
    try std.testing.expect(try executeStage(&machine, "2"));
    try std.testing.expectEqual(@as(u64, 0xc35aa57e), try machine.scalarRegister("loaded"));
}

test "ordered effects release temporary and committed storage on allocation failure" {
    var baseline = std.testing.FailingAllocator.init(std.testing.allocator, .{});
    try allocationFailure(baseline.allocator());
    for (0..baseline.alloc_index) |index| {
        var failing = std.testing.FailingAllocator.init(std.testing.allocator, .{ .fail_index = index });
        allocationFailure(failing.allocator()) catch |failure| {
            if (failure != error.OutOfMemory) return failure;
        };
        try std.testing.expectEqual(failing.allocated_bytes, failing.freed_bytes);
    }
}

test "modeled exceptions retain all writes until the public call boundary" {
    for ([_][]const u8{ "9", "10" }, [_][]const u8{ "exceptional", "wrapper" }) |key, name| {
        for ([_]u8{ 0, 1, 0x80, 0xff }) |byte| {
            var machine = try setup(std.testing.allocator, false);
            defer machine.deinit();
            var generic = try setup(std.testing.allocator, false);
            defer generic.deinit();
            generic.compiled_enabled = false;
            for ([_]*vm.Machine{ &machine, &generic }) |cpu| try cpu.memory.write(0x2000, &.{ byte, 0, 0, 0 });
            if (byte == 0) {
                try std.testing.expect(try executeStage(&machine, key));
                _ = try generic.call(name, &.{.unit});
            } else {
                try std.testing.expectError(error.ArchitecturalFault, executeStage(&machine, key));
                try std.testing.expectError(error.ArchitecturalFault, generic.call(name, &.{.unit}));
                try std.testing.expectEqualStrings("Fault: loaded nonzero", machine.last_message);
            }
            try std.testing.expectEqual(@as(u64, 1), machine.effect_instructions);
            try std.testing.expectEqual(@as(u64, if (byte == 0 and std.mem.eql(u8, key, "10")) 0x44 else 0x33), try machine.scalarRegister("status"));
            try compare(&generic, &machine);
            try std.testing.expectEqualStrings(generic.last_message, machine.last_message);
        }
    }
}

test "exception variants preserve capability and model-exit classification" {
    for ([_]u8{ 0, 1 }) |byte| {
        var machine = try setup(std.testing.allocator, false);
        defer machine.deinit();
        var generic = try setup(std.testing.allocator, false);
        defer generic.deinit();
        generic.compiled_enabled = false;
        for ([_]*vm.Machine{ &machine, &generic }) |cpu| try cpu.memory.write(0x2000, &.{ byte, 0, 0, 0 });
        const expected = if (byte == 0) error.ModelExit else error.Capability;
        try std.testing.expectError(expected, executeStage(&machine, "11"));
        try std.testing.expectError(expected, generic.call("classify", &.{.unit}));
        try std.testing.expectEqual(@as(u64, 1), machine.effect_instructions);
        try std.testing.expectEqual(@as(u64, if (byte == 0) 0x22 else 0x11), try machine.scalarRegister("status"));
        try compare(&generic, &machine);
        try std.testing.expectEqualStrings(generic.last_message, machine.last_message);
    }
}

test "bitvector extensions retain the selected width across an exceptional result" {
    for ([_][]const u8{ "12", "13" }, [_][]const u8{ "extended", "sign_extended" }) |key, name| {
        for ([_]u32{ 0, 1, 0x80000000, 0xffffffff }) |word| {
            var machine = try setup(std.testing.allocator, false);
            defer machine.deinit();
            var generic = try setup(std.testing.allocator, false);
            defer generic.deinit();
            generic.compiled_enabled = false;
            var bytes_: [4]u8 = undefined;
            std.mem.writeInt(u32, &bytes_, word, .little);
            for ([_]*vm.Machine{ &machine, &generic }) |cpu| try cpu.memory.write(0x2000, &bytes_);
            if (word == 0) {
                try std.testing.expectError(error.ArchitecturalFault, executeStage(&machine, key));
                try std.testing.expectError(error.ArchitecturalFault, generic.call(name, &.{.unit}));
            } else {
                try std.testing.expect(try executeStage(&machine, key));
                _ = try generic.call(name, &.{.unit});
            }
            const expected: u64 = if (std.mem.eql(u8, key, "12")) word else @bitCast(@as(i64, @as(i32, @bitCast(word))));
            try std.testing.expectEqual(expected, try machine.scalarRegister("status"));
            try std.testing.expectEqual(@as(u64, 1), machine.effect_instructions);
            try compare(&generic, &machine);
            try std.testing.expectEqualStrings(generic.last_message, machine.last_message);
        }
    }
}

test "constructor mismatch and guarded unwrap preserve memory-dependent union choices" {
    for ([_]u8{ 0, 1, 0x80 }) |byte| {
        var machine = try setup(std.testing.allocator, false);
        defer machine.deinit();
        var generic = try setup(std.testing.allocator, false);
        defer generic.deinit();
        generic.compiled_enabled = false;
        for ([_]*vm.Machine{ &machine, &generic }) |cpu| try cpu.memory.write(0x2000, &.{ byte, 0, 0, 0 });
        try std.testing.expect(try executeStage(&machine, "14"));
        _ = try generic.call("option_case", &.{.unit});
        try std.testing.expectEqual(@as(u64, if (byte == 0) 0x22 else 0x11), try machine.scalarRegister("status"));
        try std.testing.expectEqual(@as(u64, 1), machine.effect_instructions);
        try compare(&generic, &machine);
    }
}

test "instruction fetch after a code write observes current bytes and execute permissions" {
    for ([_]usize{ 0, 1, 3, 4 }) |completed| {
        var machine = try setup(std.testing.allocator, false);
        defer machine.deinit();
        var generic = try setup(std.testing.allocator, false);
        defer generic.deinit();
        generic.compiled_enabled = false;
        for ([_]*vm.Machine{ &machine, &generic }) |cpu| {
            try cpu.memory.map(0x1000, &.{ 0, 0, 0, 0 }, .{ .read = true, .write = true, .execute = true });
            try bits(cpu, "other", 64, 0x1000);
            if (completed < 4) try cpu.memory.protect(0x1000 + completed, 4 - completed, .read_write);
        }
        if (completed == 4) {
            try std.testing.expect(try executeStage(&machine, "5"));
            _ = try generic.call("late_fetch", &.{.unit});
            try std.testing.expectEqual(@as(u64, 0xc35aa57e), try machine.scalarRegister("loaded"));
        } else {
            try std.testing.expectError(error.MemoryFault, executeStage(&machine, "5"));
            try std.testing.expectError(error.MemoryFault, generic.call("late_fetch", &.{.unit}));
            try std.testing.expectEqual(vm.memory.Access.execute, machine.memory.fault.?.access);
            try std.testing.expectEqual(0x1000 + completed, machine.memory.fault.?.address);
        }
        try compare(&generic, &machine);
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        try std.testing.expectEqualSlices(u8, &.{ 0x7e, 0xa5, 0x5a, 0xc3 }, try machine.memory.read(arena.allocator(), 0x1000, 4, false));
    }
}

test "dynamic instruction fetch outside the source window uses execute permission" {
    for ([_]usize{ 0, 1, 3, 4 }) |completed| {
        var machine = try setup(std.testing.allocator, false);
        defer machine.deinit();
        var generic = try setup(std.testing.allocator, false);
        defer generic.deinit();
        generic.compiled_enabled = false;
        for ([_]*vm.Machine{ &machine, &generic }) |cpu| {
            try cpu.memory.map(0x5000, &.{ 0x91, 0x7e, 0xa5, 0x5a, 0xc3 }, .{ .execute = true });
            try bits(cpu, "address", 64, 0x5001);
            if (completed < 4) try cpu.memory.protect(0x5001 + completed, 4 - completed, .{ .read = true });
        }
        if (completed == 4) {
            try std.testing.expect(try executeStage(&machine, "15"));
            _ = try generic.call("dynamic_fetch", &.{.unit});
            try std.testing.expectEqual(@as(u64, 0xc35aa57e), try machine.scalarRegister("loaded"));
            try std.testing.expectEqual(@as(u64, 1), machine.effect_instructions);
        } else {
            try std.testing.expectError(error.MemoryFault, executeStage(&machine, "15"));
            try std.testing.expectError(error.MemoryFault, generic.call("dynamic_fetch", &.{.unit}));
            try std.testing.expectEqual(vm.memory.Access.execute, machine.memory.fault.?.access);
            try std.testing.expectEqual(0x5001 + completed, machine.memory.fault.?.address);
            try std.testing.expectEqual(@as(u64, 0), machine.effect_instructions);
        }
        try compare(&generic, &machine);
    }
}
