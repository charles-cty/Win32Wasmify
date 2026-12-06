const std = @import("std");
const model = @import("model");
const vm = model.runtime;
const v = vm.values;

fn set(machine: *vm.Machine, condition: bool) !void {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    try machine.setRegister("left", try v.bitvector(arena.allocator(), 64, try v.scalar(arena.allocator(), 17)));
    try machine.setRegister("right", try v.bitvector(arena.allocator(), 64, try v.scalar(arena.allocator(), 29)));
    try machine.setRegister("condition", .{ .boolean = condition });
}

fn entry(key: []const u8) !v.Node {
    return v.object(try v.object(try vm.model_data.root(model.stages), "entries"), key);
}

fn compare(expected: *vm.Machine, actual: *vm.Machine) !void {
    var globals = (try v.object(actual.program.archive, "global_types")).object.iterator();
    while (globals.next()) |global| {
        const symbol = try std.fmt.parseInt(u32, global.key_ptr.*, 10);
        try std.testing.expect(v.equal(try expected.global(symbol), try actual.global(symbol)));
    }
    try std.testing.expectEqual(expected.events.items.len, actual.events.items.len);
    for (expected.events.items, actual.events.items) |a, b| try std.testing.expectEqualStrings(a.log, b.log);
}

test "typed registers persist across a structured sequence of model instructions" {
    for ([_]bool{ false, true }) |promote| {
        var machine = try vm.Machine.init(std.testing.allocator, model.data);
        defer machine.deinit();
        machine.promotion_enabled = promote;
        var generic = try vm.Machine.init(std.testing.allocator, model.data);
        defer generic.deinit();
        generic.compiled_enabled = false;
        try set(&machine, false);
        try set(&generic, false);
        var random: u64 = 0x843fd1e7c29b065a;
        for (0..257) |_| {
            random = std.math.rotl(u64, random, 23) +% 0xa3b1e289f56741cd;
            const rotate = random & 1 == 0;
            try std.testing.expect(try machine.resumeStage(try entry(if (rotate) "4" else "5")));
            _ = try generic.call(if (rotate) "rotate" else "increment", &.{.unit});
        }
        try std.testing.expectEqual(@as(u64, 257), machine.lowered_instructions);
        try std.testing.expectEqual(@as(u64, if (promote) 257 else 0), machine.promoted_instructions);
        try std.testing.expectEqual(promote, machine.promotion.hasWrites());
        try std.testing.expectEqual(try generic.scalarRegister("left"), try machine.scalarRegister("left"));
        try std.testing.expectEqual(promote, machine.promotion.hasWrites());
        try compare(&generic, &machine);
        try std.testing.expect(!machine.promotion.hasWrites());
    }
}

test "guards read promoted configuration before canonical materialization" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    try set(&machine, false);
    try std.testing.expect(try machine.resumeStage(try entry("6")));
    try std.testing.expect(!try machine.resumeStage(try entry("2")));
    try std.testing.expectEqual(@as(u64, 1), machine.promoted_instructions);
    try std.testing.expect(machine.promotion.hasWrites());
    _ = try machine.call("guarded", &.{.unit});
    try std.testing.expectEqual(@as(u64, 17), try machine.scalarRegister("right"));
    try std.testing.expect(try machine.resumeStage(try entry("7")));
    try std.testing.expect(try machine.resumeStage(try entry("2")));
    try std.testing.expectEqual(@as(u64, 3), machine.promoted_instructions);
    try std.testing.expectEqual(@as(u64, 17), try machine.scalarRegister("left"));
    try std.testing.expect(!try (try machine.register("configuration")).boolValue());
}

test "unbounded integer results select boxing before writes or diagnostics" {
    for ([_]i64{ std.math.maxInt(i64) - 1, std.math.maxInt(i64), -1, std.math.minInt(i64) }) |initial| {
        var machine = try vm.Machine.init(std.testing.allocator, model.data);
        defer machine.deinit();
        var generic = try vm.Machine.init(std.testing.allocator, model.data);
        defer generic.deinit();
        generic.compiled_enabled = false;
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        const value: v.Value = .{ .integer = try v.scalar(arena.allocator(), initial) };
        try machine.setRegister("seed", value);
        try generic.setRegister("seed", value);
        for (0..2) |_| {
            try std.testing.expect(try machine.resumeStage(try entry("5")));
            _ = try generic.call("increment", &.{.unit});
        }
        const promotions: u64 = if (initial == std.math.maxInt(i64)) 0 else 2;
        try std.testing.expectEqual(promotions, machine.promoted_instructions);
        try std.testing.expectEqual(@as(i128, initial) + 1, try (try machine.register("number")).integer.toInt(i128));
        try std.testing.expectEqual(@as(usize, 2), machine.events.items.len);
        try std.testing.expect(!try (try machine.register("condition")).boolValue());
        try compare(&generic, &machine);
    }
}

test "unsupported output shapes and generic calls consume promoted state once" {
    for ([_]bool{ false, true }) |boxed| {
        var machine = try vm.Machine.init(std.testing.allocator, model.data);
        defer machine.deinit();
        var generic = try vm.Machine.init(std.testing.allocator, model.data);
        defer generic.deinit();
        generic.compiled_enabled = false;
        try set(&machine, false);
        try set(&generic, false);
        try std.testing.expect(try machine.resumeStage(try entry("4")));
        _ = try generic.call("rotate", &.{.unit});
        if (boxed) {
            try std.testing.expect(try machine.resumeStage(try entry("8")));
            _ = try generic.call("textual", &.{.unit});
        } else {
            _ = try machine.call("rotate", &.{.unit});
            _ = try generic.call("rotate", &.{.unit});
        }
        try std.testing.expectEqual(@as(u64, 1), machine.promoted_instructions);
        try compare(&generic, &machine);
        // Host writes invalidate any retained typed reads.
        try machine.setRegister("condition", .{ .boolean = true });
        try generic.setRegister("condition", .{ .boolean = true });
        try std.testing.expect(try machine.resumeStage(try entry("4")));
        _ = try generic.call("rotate", &.{.unit});
        try compare(&generic, &machine);
    }
}

test "materialization preserves return values and copies borrowed host inputs" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    try set(&machine, false);
    const borrowed = try machine.register("left");
    const returned = try machine.call("identity", &.{borrowed});
    try std.testing.expect(try machine.resumeStage(try entry("4")));
    try machine.setRegister("left", borrowed);
    try std.testing.expectEqual(@as(u64, 17), try returned.bits.data.toInt(u64));
    try std.testing.expectEqual(@as(u64, 17), try machine.scalarRegister("left"));
    try set(&machine, false);
    const source = try machine.register("left");
    try std.testing.expect(try machine.resumeStage(try entry("4")));
    const copied = try machine.call("identity", &.{source});
    try std.testing.expectEqual(@as(u64, 17), try copied.bits.data.toInt(u64));
    try std.testing.expect(try machine.resumeStage(try entry("4")));
    _ = try machine.register("left");
    try std.testing.expectEqual(@as(u64, 17), try copied.bits.data.toInt(u64));
}

test "a wide promoted scalar cannot read a stale narrow value" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    try std.testing.expectEqual(@as(u64, 0), try machine.scalarRegister("wide"));
    try std.testing.expect(try machine.resumeStage(try entry("9")));
    try std.testing.expectError(error.InvalidModel, machine.scalarRegister("wide"));
    try std.testing.expectEqual((@as(u128, 1) << 64) + 5, try (try machine.register("wide")).bits.data.toInt(u128));
}

fn promotionAllocationFailure(allocator: std.mem.Allocator) !void {
    var machine = try vm.Machine.init(allocator, model.data);
    defer machine.deinit();
    try set(&machine, false);
    try std.testing.expect(try machine.resumeStage(try entry("4")));
    try machine.materialize();
    try std.testing.expectEqual(@as(u64, 29), try machine.scalarRegister("left"));
    try std.testing.expect(try machine.resumeStage(try entry("4")));
    _ = try machine.call("rotate", &.{.unit});
}

test "promotion and materialization release allocations on failures" {
    var baseline = std.testing.FailingAllocator.init(std.testing.allocator, .{});
    try promotionAllocationFailure(baseline.allocator());
    for (0..baseline.alloc_index) |index| {
        var failing = std.testing.FailingAllocator.init(std.testing.allocator, .{ .fail_index = index });
        promotionAllocationFailure(failing.allocator()) catch |failure| {
            if (failure != error.OutOfMemory) return failure;
        };
        try std.testing.expectEqual(failing.allocated_bytes, failing.freed_bytes);
    }
}

test "symbolic branches preserve state and ordered diagnostics across repeated calls" {
    const entries = try v.object(try vm.model_data.root(model.stages), "entries");
    for ([_]bool{ false, true }) |condition| {
        for ([_][]const u8{ "0", "1" }, [_][]const u8{ "execute", "twice" }) |key, name| {
            var lowered = try vm.Machine.init(std.testing.allocator, model.data);
            defer lowered.deinit();
            var generic = try vm.Machine.init(std.testing.allocator, model.data);
            defer generic.deinit();
            generic.compiled_enabled = false;
            try set(&lowered, condition);
            try set(&generic, condition);
            try std.testing.expect(try lowered.resumeStage(try v.object(entries, key)));
            _ = try generic.call(name, &.{.unit});
            try std.testing.expectEqual(@as(u64, 1), lowered.lowered_instructions);
            const expected: u64 = if (condition) 17 else 29;
            for ([_][]const u8{ "left", "right" }) |register| {
                try std.testing.expect(v.equal(try generic.register(register), try lowered.register(register)));
                try std.testing.expectEqual(expected, try (try lowered.register(register)).bits.data.toInt(u64));
            }
            try std.testing.expect(v.equal(try generic.register("condition"), try lowered.register("condition")));
            try std.testing.expectEqual(generic.events.items.len, lowered.events.items.len);
            for (generic.events.items, lowered.events.items) |a, b| try std.testing.expectEqualStrings(a.log, b.log);
        }
    }
}

test "configuration read after the suspended PC is guarded" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    try set(&machine, false);
    try machine.setRegister("configuration", .{ .boolean = true });
    const entries = try v.object(try vm.model_data.root(model.stages), "entries");
    try std.testing.expect(!try machine.resumeStage(try v.object(entries, "2")));
    try std.testing.expectEqual(@as(u64, 0), machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 17), try (try machine.register("left")).bits.data.toInt(u64));
    try std.testing.expectEqual(@as(u64, 29), try (try machine.register("right")).bits.data.toInt(u64));
    _ = try machine.call("guarded", &.{.unit});
    try std.testing.expectEqual(@as(u64, 17), try (try machine.register("right")).bits.data.toInt(u64));
}

test "another suspended frame at the same address retains its own locals" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    try set(&machine, false);
    const original = try v.object(try vm.model_data.root(model.stages), "entries");
    try std.testing.expect(try machine.resumeStage(try v.object(original, "3")));
    try std.testing.expectEqual(@as(u64, 1), machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 17), try machine.scalarRegister("left"));
    try std.testing.expect(machine.promotion.hasWrites());
    const alternative = try v.object(try vm.model_data.root(@import("fixture").data), "entries");
    try std.testing.expect(try machine.resumeStage(try v.object(alternative, "3")));
    try std.testing.expectEqual(@as(u64, 1), machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 29), try (try machine.register("left")).bits.data.toInt(u64));
}
