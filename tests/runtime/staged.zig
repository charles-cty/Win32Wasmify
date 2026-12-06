const std = @import("std");
const model = @import("model");
const vm = model.runtime;
const v = vm.values;
const X86 = model.cpu.X86;
const fixture = @import("fixture");

pub fn setup(allocator: std.mem.Allocator, source: v.Node, guest64: bool) !X86 {
    var cpu = try X86.init(allocator, model.data, guest64);
    errdefer cpu.deinit();
    cpu.stages = try v.object(try vm.model_data.root(model.stages), "entries");
    const code = try v.items(try v.object(source, "code"));
    const bytes = try allocator.alloc(u8, code.len);
    defer allocator.free(bytes);
    for (bytes, 0..) |*byte, index| byte.* = @intCast(try v.natural(try code.at(index)));
    const address = try v.address(try v.object(source, "address"));
    try cpu.machine.memory.map(address, bytes, .{ .execute = true });
    try cpu.machine.memory.map(0x20000, &@as([256]u8, @splat(0)), .read_write);
    try cpu.configure("rip", address);
    try cpu.configure("rax", try std.fmt.parseInt(u64, try v.text(try v.object(source, "rax")), 10));
    try cpu.configure("rsp", if (source.object.get("rsp")) |rsp| try v.address(rsp) else 0x20100);
    if (source.object.get("return")) |target| {
        var bytes_: [8]u8 = undefined;
        std.mem.writeInt(u64, &bytes_, try std.fmt.parseInt(u64, try v.text(target), 10), .little);
        try cpu.machine.memory.write(0x200f8, &bytes_);
    }
    try cpu.configure("rflags", try v.address(try v.object(source, "rflags")));
    return cpu;
}

pub fn checkChains(allocator: std.mem.Allocator) !void {
    const cases = try v.items(try vm.model_data.root(fixture.chains));
    for (0..cases.len) |index| {
        const case = try cases.at(index);
        const guest64 = (try v.object(case, "guest64")).bool;
        var cpu = try setup(allocator, case, guest64);
        defer cpu.deinit();
        for (0..8) |step| {
            try cpu.step();
            if (step < 5) {
                if (!cpu.machine.promotion.hasWrites()) return error.MissingPromotion;
                if (cpu.machine.promoted_instructions != step + 1) return error.MissingPromotion;
            }
        }
        // The final three instructions include memory continuations. They
        // must consume the promoted stack pointer and register values.
        if (cpu.machine.promoted_instructions < 5) return error.MissingPromotion;
        if (try cpu.pc() != try v.address(try v.object(case, "address")) + 21) return error.IncorrectPC;
        if (try cpu.machine.scalarRegister("rax") != 0xffffffff) return error.IncorrectArithmetic;
        if (try cpu.machine.scalarRegister("rsp") != 0x20100) return error.IncorrectStack;
        var arena = std.heap.ArenaAllocator.init(allocator);
        defer arena.deinit();
        var registers = (try v.object(case, "globals")).object.iterator();
        while (registers.next()) |register| {
            const symbol = try std.fmt.parseInt(u32, register.key_ptr.*, 10);
            const expected = try v.literal(arena.allocator(), register.value_ptr.*);
            if (!v.equal(try cpu.machine.global(symbol), expected)) return error.IncorrectState;
        }
        const bytes = try cpu.machine.memory.read(arena.allocator(), 0x200f8, 8, false);
        const independent = if (guest64) [_]u8{ 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0 } else [_]u8{ 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff };
        if (!std.mem.eql(u8, bytes, &independent)) return error.IncorrectStack;
        const stack = try v.items(try v.object(case, "stack"));
        for (bytes, 0..) |byte, offset| if (byte != try v.natural(try stack.at(offset))) return error.IncorrectState;
        const events = try v.items(try v.object(case, "events"));
        const writes = try v.items(try v.object(case, "announcements"));
        var logs: usize = 0;
        var announcements: usize = 0;
        for (cpu.machine.events.items) |event| switch (event) {
            .log => |message| {
                if (logs >= events.len or !std.mem.eql(u8, message, try v.text(try events.at(logs)))) return error.IncorrectTrace;
                logs += 1;
            },
            .announce_write => |write| {
                if (announcements >= writes.len) return error.IncorrectWriteAnnouncement;
                const expected = try writes.at(announcements);
                if (write.address != try v.address(try v.object(expected, "address")) or write.length != try v.natural(try v.object(expected, "length"))) return error.IncorrectWriteAnnouncement;
                announcements += 1;
            },
        };
        if (logs != events.len or announcements != writes.len) return error.IncorrectTrace;
    }
}

test "promoted x86 state crosses flag-dependent branches and memory continuations" {
    try checkChains(std.testing.allocator);
}

test "an unknown next PC consumes the preceding promoted instruction state" {
    const case = try v.object(try vm.model_data.root(fixture.data), "add64_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.map(address + 4, &.{ 0x48, 0x83, 0xc0, 2 }, .read_execute);
    try cpu.step();
    try std.testing.expect(cpu.machine.promotion.hasWrites());
    try std.testing.expectEqual(@as(u64, 0), try cpu.machine.scalarRegister("rax"));
    try cpu.step();
    try std.testing.expectEqual(@as(u64, 1), cpu.machine.promoted_instructions);
    try std.testing.expectEqual(@as(u64, 1), cpu.fallback_instructions);
    try std.testing.expectEqual(@as(u64, 2), try cpu.machine.scalarRegister("rax"));
    try std.testing.expectEqual(address + 8, try cpu.pc());
}

test "a fetch fault after promotion retains all preceding instruction effects" {
    const case = try v.object(try vm.model_data.root(fixture.data), "add64_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.step();
    try std.testing.expect(cpu.machine.promotion.hasWrites());
    try std.testing.expectError(error.MemoryFault, cpu.step());
    try std.testing.expectEqual(address + 4, cpu.machine.memory.fault.?.address);
    try std.testing.expectEqual(vm.memory.Access.execute, cpu.machine.memory.fault.?.access);
    try std.testing.expectEqual(address + 4, try cpu.pc());
    try std.testing.expectEqual(@as(u64, 0), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
    try std.testing.expectEqual(@as(u64, 1), cpu.machine.promoted_instructions);
}

test "staged execution agrees with original host model on complete register state and stack" {
    const expected = try vm.model_data.root(fixture.data);
    var iterator = expected.object.iterator();
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    while (iterator.next()) |case| {
        const guest64 = (try v.object(case.value_ptr.*, "guest64")).bool;
        var cpu = try setup(std.testing.allocator, case.value_ptr.*, guest64);
        defer cpu.deinit();
        var generic = try setup(std.testing.allocator, case.value_ptr.*, guest64);
        defer generic.deinit();
        generic.machine.compiled_enabled = false;
        try generic.step();
        try cpu.step();
        try std.testing.expectEqual(@as(u64, 1), cpu.staged_instructions);
        const lowered = try v.object(case.value_ptr.*, "lowered");
        try std.testing.expectEqual(@as(u64, if (lowered.bool) 1 else 0), cpu.machine.lowered_instructions);
        const globals = try v.object(case.value_ptr.*, "globals");
        var registers = globals.object.iterator();
        while (registers.next()) |register| {
            const symbol = try std.fmt.parseInt(u32, register.key_ptr.*, 10);
            const wanted = try v.literal(arena.allocator(), register.value_ptr.*);
            try std.testing.expect(v.equal(try generic.machine.global(symbol), wanted));
            if (!v.equal(try cpu.machine.global(symbol), wanted)) {
                std.debug.print("{s}: register {s} differs\n", .{ case.key_ptr.*, try cpu.machine.program.name(symbol) });
                return error.TestUnexpectedResult;
            }
        }
        const bytes = try cpu.machine.memory.read(arena.allocator(), 0x200f8, 8, false);
        const stack = try v.items(try v.object(case.value_ptr.*, "stack"));
        for (bytes, 0..) |byte, index| try std.testing.expectEqual(try v.natural(try stack.at(index)), byte);
        const messages = try v.items(try v.object(case.value_ptr.*, "events"));
        var index: usize = 0;
        for (cpu.machine.events.items) |event| if (event == .log) {
            try std.testing.expect(index < messages.len);
            try std.testing.expectEqualStrings(try v.text(try messages.at(index)), event.log);
            index += 1;
        };
        try std.testing.expectEqual(messages.len, index);
    }
}

test "code alias writes invalidate a staged entry and preserve generic execution" {
    const case = try v.object(try vm.model_data.root(fixture.data), "mov8_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.alias(0x30000, address, 2, .read_write);
    try cpu.machine.memory.write(0x30001, &.{0x33});
    try cpu.step();
    try std.testing.expectEqual(@as(u64, 0), cpu.staged_instructions);
    try std.testing.expectEqual(@as(u64, 1), cpu.fallback_instructions);
    try std.testing.expectEqual(@as(u64, 0x1122334455667733), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
}

test "execute protection failure resumes through the original fault boundary" {
    const case = try v.object(try vm.model_data.root(fixture.data), "mov8_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.protect(address + 1, 1, .read_write);
    try std.testing.expectError(error.MemoryFault, cpu.step());
    try std.testing.expectEqual(address + 1, cpu.machine.memory.fault.?.address);
    try std.testing.expectEqual(vm.memory.Access.execute, cpu.machine.memory.fault.?.access);
    try std.testing.expectEqual(@as(u64, 0), cpu.staged_instructions);
}

test "decode context mismatch selects the current 32-bit model state" {
    const case = try v.object(try vm.model_data.root(fixture.data), "mov64_clear");
    var cpu = try setup(std.testing.allocator, case, false);
    defer cpu.deinit();
    try cpu.step();
    try std.testing.expectEqual(@as(u64, 0), cpu.staged_instructions);
    try std.testing.expectEqual(@as(u64, 1), cpu.fallback_instructions);
    try std.testing.expectEqual(@as(u64, 0xc33ca55a), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
}

test "a changed shorter instruction does not fetch the old immediate" {
    const case = try v.object(try vm.model_data.root(fixture.data), "mov8_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.alias(0x30000, address, 1, .read_write);
    try cpu.machine.memory.write(0x30000, &.{0x90});
    try cpu.machine.memory.protect(address + 1, 1, .{});
    try cpu.step();
    try std.testing.expectEqual(address + 1, try cpu.pc());
    try std.testing.expect(cpu.machine.memory.fault == null);
    try std.testing.expectEqual(@as(u64, 0), cpu.staged_instructions);
    try std.testing.expectEqual(@as(u64, 0x1122334455667788), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
}

test "bytes fetched after the first dynamic register read are guarded" {
    const case = try v.object(try vm.model_data.root(fixture.data), "add64_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.alias(0x30000, address + 3, 1, .read_write);
    try cpu.machine.memory.write(0x30000, &.{2});
    try cpu.step();
    try std.testing.expectEqual(@as(u64, 0), cpu.machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 1), cpu.fallback_instructions);
    try std.testing.expectEqual(@as(u64, 1), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
    try std.testing.expectEqual(address + 4, try cpu.pc());
}

test "an unused guarded immediate does not create an early execute fault" {
    const case = try v.object(try vm.model_data.root(fixture.data), "branch_set");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.protect(address + 1, 1, .{});
    try cpu.step();
    try std.testing.expectEqual(address + 2, try cpu.pc());
    try std.testing.expectEqual(@as(u64, 0), cpu.machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 1), cpu.fallback_instructions);
    try std.testing.expect(cpu.machine.memory.fault == null);
}

test "a required guarded immediate faults through normal execution" {
    const case = try v.object(try vm.model_data.root(fixture.data), "add64_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.protect(address + 3, 1, .{});
    try std.testing.expectError(error.MemoryFault, cpu.step());
    try std.testing.expectEqual(address + 3, cpu.machine.memory.fault.?.address);
    try std.testing.expectEqual(vm.memory.Access.execute, cpu.machine.memory.fault.?.access);
    try std.testing.expectEqual(@as(u64, 0), cpu.machine.lowered_instructions);
    try std.testing.expectEqual(std.math.maxInt(u64), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
}

fn compareCpu(expected: *X86, actual: *X86) !void {
    try std.testing.expectEqual(expected.machine.memory.fault, actual.machine.memory.fault);
    var globals = (try v.object(actual.machine.program.archive, "global_types")).object.iterator();
    while (globals.next()) |global| {
        const symbol = try std.fmt.parseInt(u32, global.key_ptr.*, 10);
        try std.testing.expect(v.equal(try expected.machine.global(symbol), try actual.machine.global(symbol)));
    }
    try std.testing.expectEqualStrings(expected.machine.last_message, actual.machine.last_message);
    try std.testing.expectEqual(expected.machine.events.items.len, actual.machine.events.items.len);
    for (expected.machine.events.items, actual.machine.events.items) |a, b| {
        try std.testing.expectEqual(std.meta.activeTag(a), std.meta.activeTag(b));
        switch (a) {
            .log => |message| try std.testing.expectEqualStrings(message, b.log),
            .announce_write => |write| try std.testing.expectEqual(write, b.announce_write),
        }
    }
}

test "return-address checks execute after the stack read with complete modeled fault state" {
    const case = try v.object(try vm.model_data.root(fixture.data), "ret64_clear");
    for ([_]u64{ 0x00007fffffffffff, 0x0000800000000000, 0xffff800000000000, 0xffff7fffffffffff }, [_]bool{ true, false, true, false }) |target, valid| {
        var cpu = try setup(std.testing.allocator, case, true);
        defer cpu.deinit();
        var generic = try setup(std.testing.allocator, case, true);
        defer generic.deinit();
        generic.machine.compiled_enabled = false;
        var bytes_: [8]u8 = undefined;
        std.mem.writeInt(u64, &bytes_, target, .little);
        for ([_]*X86{ &cpu, &generic }) |current| {
            try current.machine.memory.alias(0x30000, 0x200f8, 8, .read_write);
            try current.machine.memory.write(0x30000, &bytes_);
        }
        if (valid) {
            try generic.step();
            try cpu.step();
            try std.testing.expectEqual(target, try cpu.pc());
            try std.testing.expectEqual(@as(u64, 0x20100), try cpu.machine.scalarRegister("rsp"));
        } else {
            try std.testing.expectError(error.ArchitecturalFault, generic.step());
            try std.testing.expectError(error.ArchitecturalFault, cpu.step());
            try std.testing.expect(std.mem.startsWith(u8, cpu.machine.last_message, "Fault: "));
        }
        try std.testing.expectEqual(@as(u64, 1), cpu.machine.effect_instructions);
        try compareCpu(&generic, &cpu);
    }
}

test "return stack-read faults retain the exact model state and completed-byte diagnostics" {
    const case = try v.object(try vm.model_data.root(fixture.data), "ret64_clear");
    for ([_]usize{ 0, 1, 7 }) |offset| {
        var cpu = try setup(std.testing.allocator, case, true);
        defer cpu.deinit();
        var generic = try setup(std.testing.allocator, case, true);
        defer generic.deinit();
        generic.machine.compiled_enabled = false;
        for ([_]*X86{ &cpu, &generic }) |current| try current.machine.memory.protect(0x200f8 + offset, 8 - offset, .{ .write = true });
        try std.testing.expectError(error.MemoryFault, generic.step());
        try std.testing.expectError(error.MemoryFault, cpu.step());
        try std.testing.expectEqual(0x200f8 + offset, cpu.machine.memory.fault.?.address);
        try std.testing.expectEqual(@as(u64, 0), cpu.machine.effect_instructions);
        try compareCpu(&generic, &cpu);
    }
}

test "noncanonical memory inputs retain complete model error state through typed effects" {
    for ([_][]const u8{ "load64_clear", "store64_clear", "call_clear" }) |name| {
        const case = try v.object(try vm.model_data.root(fixture.data), name);
        var cpu = try setup(std.testing.allocator, case, true);
        defer cpu.deinit();
        var generic = try setup(std.testing.allocator, case, true);
        defer generic.deinit();
        generic.machine.compiled_enabled = false;
        const register = if (std.mem.eql(u8, name, "call_clear")) "rsp" else "rax";
        for ([_]*X86{ &cpu, &generic }) |current| try current.configure(register, 0x0000800000000010);
        try std.testing.expectError(error.Capability, generic.step());
        try std.testing.expectError(error.Capability, cpu.step());
        try std.testing.expectEqual(@as(u64, 1), cpu.machine.lowered_instructions);
        try std.testing.expectEqual(@as(u64, 1), cpu.machine.effect_instructions);
        var globals = (try v.object(cpu.machine.program.archive, "global_types")).object.iterator();
        while (globals.next()) |global| {
            const symbol = try std.fmt.parseInt(u32, global.key_ptr.*, 10);
            try std.testing.expect(v.equal(try generic.machine.global(symbol), try cpu.machine.global(symbol)));
        }
        try std.testing.expectEqualStrings(generic.machine.last_message, cpu.machine.last_message);
        try std.testing.expect(std.mem.startsWith(u8, cpu.machine.last_message, "Model error: "));
        try std.testing.expectEqual(generic.machine.events.items.len, cpu.machine.events.items.len);
        for (generic.machine.events.items, cpu.machine.events.items) |a, b| {
            try std.testing.expectEqual(std.meta.activeTag(a), std.meta.activeTag(b));
            switch (a) {
                .log => |message| try std.testing.expectEqualStrings(message, b.log),
                .announce_write => |write| try std.testing.expectEqual(write, b.announce_write),
            }
        }
    }
}
