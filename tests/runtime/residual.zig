const std = @import("std");
const model = @import("model");
const vm = model.runtime;
const v = vm.values;

test "residual model matches branch, state and loop reference results" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    for ([_]bool{ false, true }, [_]i64{ 46, 22 }) |condition, expected| {
        const result = try machine.call("choose", &.{.{ .boolean = condition }});
        try std.testing.expectEqual(expected, try result.integer.toInt(i64));
    }
    const result = try machine.call("write", &.{.unit});
    try std.testing.expectEqual(@as(i64, 22), try result.integer.toInt(i64));
    try std.testing.expectEqual(@as(i64, 22), try (try machine.register("state")).integer.toInt(i64));
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const loop = try machine.call("loop", &.{.{ .integer = try v.scalar(arena.allocator(), 3) }});
    try std.testing.expectEqual(@as(i64, 0), try loop.integer.toInt(i64));
}

test "failed constant evaluation retains an unused failing call" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    try std.testing.expectError(error.InvalidModel, machine.call("bad", &.{.unit}));
}

test "frozen mathematical integers retain more than 128 bits" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    const result = try machine.call("wide", &.{.unit});
    const number: u257 = std.math.maxInt(i64);
    try std.testing.expectEqual(number * number * number * number, try result.integer.toInt(u257));
    try std.testing.expect(machine.compiled_calls > 0);
}

test "compiled adapters fall back for uninitialized unused parameters and small limits" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    const initial = machine.compiled_calls;
    const signature = try machine.program.get("signatures", try machine.program.find("wide"));
    const parameters = try v.items(try v.object(signature, "parameters"));
    const unused: v.Value = .{ .uninitialized = try parameters.at(0) };
    const result = try machine.call("wide", &.{unused});
    const number: u257 = std.math.maxInt(i64);
    try std.testing.expectEqual(number * number * number * number, try result.integer.toInt(u257));
    try std.testing.expectEqual(initial, machine.compiled_calls);
    machine.limits.frames = 1;
    try std.testing.expectEqual(@as(i64, 22), try (try machine.call("choose", &.{.{ .boolean = true }})).integer.toInt(i64));
    try std.testing.expectEqual(initial, machine.compiled_calls);
    machine.limits.frames = 4096;
    machine.limits.instructions = 1;
    try std.testing.expectError(error.Limit, machine.call("choose", &.{.{ .boolean = false }}));
    try std.testing.expectEqual(initial, machine.compiled_calls);
}

test "translation budget exhaustion retains residual execution" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    machine.limits.instructions = 100;
    try std.testing.expectError(error.Limit, machine.call("budget", &.{.unit}));
}

test "global ownership survives swaps, shared aggregates, references and failed calls" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    machine.compiled_enabled = false;
    var temporary = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer temporary.deinit();
    const allocator = temporary.allocator();
    try machine.setRegister("left", .{ .integer = try v.scalar(allocator, 17) });
    try machine.setRegister("right", .{ .integer = try v.scalar(allocator, -29) });
    for (0..32) |iteration| {
        const result = try machine.call("swap", &.{.unit});
        const expected: i64 = if (iteration % 2 == 0) 17 else -29;
        try std.testing.expectEqual(expected, try result.integer.toInt(i64));
        try std.testing.expectEqual(expected, try (try machine.register("right")).integer.toInt(i64));
        try std.testing.expectEqual(if (iteration % 2 == 0) @as(i64, -29) else 17, try (try machine.register("left")).integer.toInt(i64));
    }
    const pair = (try machine.register("pair_a")).record;
    const first = try machine.program.find("first");
    const second = try machine.program.find("second");
    const fields = [_]v.Field{
        .{ .symbol = first, .value = .{ .integer = try v.scalar(allocator, 101) } },
        .{ .symbol = second, .value = .{ .integer = try v.scalar(allocator, -303) } },
    };
    try machine.setRegister("pair_a", .{ .record = .{ .ty = pair.ty, .fields = &fields } });
    _ = try machine.call("copy_pair", &.{.unit});
    try std.testing.expectEqual(@as(i64, -29), try (try (try machine.register("pair_a")).field(first)).integer.toInt(i64));
    try std.testing.expectEqual(@as(i64, 101), try (try (try machine.register("pair_b")).field(first)).integer.toInt(i64));
    try std.testing.expectEqual(@as(i64, -303), try (try (try machine.register("pair_b")).field(second)).integer.toInt(i64));
    const vector = [_]v.Value{
        .{ .integer = try v.scalar(allocator, -1) },
        .{ .integer = try v.scalar(allocator, 257) },
        .{ .integer = try v.scalar(allocator, 65537) },
        .{ .integer = try v.scalar(allocator, -4294967297) },
    };
    try machine.setRegister("vector_a", .{ .vector = &vector });
    _ = try machine.call("copy_vector", &.{.unit});
    try machine.setRegister("vector_a", .{ .vector = &.{ vector[3], vector[2], vector[1], vector[0] } });
    for (vector, (try machine.register("vector_b")).vector) |expected, actual| try std.testing.expect(v.equal(expected, actual));
    const number: v.Value = .{ .integer = try v.decimal(allocator, "1606938044258990275541962092341162602522202993782792835301395") };
    _ = try machine.call("write_reference", &.{number});
    try std.testing.expect(v.equal(number, try machine.register("left")));
    try std.testing.expectError(error.InvalidModel, machine.call("write_then_fail", &.{number}));
    try std.testing.expect(v.equal(number, try machine.register("left")));
    try std.testing.expect(v.equal(number, try machine.register("right")));
    // The result aliases a register before the epoch ends. Save it before
    // a later host write replaces that register's storage.
    const returned = try machine.call("swap", &.{.unit});
    try machine.setRegister("right", .{ .integer = try v.scalar(allocator, 0) });
    try std.testing.expect(v.equal(number, returned));
    try std.testing.expect(v.equal(number, try machine.register("left")));
}

fn ownershipAllocationFailure(allocator: std.mem.Allocator) !void {
    var machine = try vm.Machine.init(allocator, model.data);
    defer machine.deinit();
    machine.compiled_enabled = false;
    var temporary = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer temporary.deinit();
    try machine.setRegister("left", .{ .integer = try v.scalar(temporary.allocator(), 17) });
    try machine.setRegister("right", .{ .integer = try v.scalar(temporary.allocator(), -29) });
    const result = try machine.call("swap", &.{.unit});
    try std.testing.expectEqual(@as(i64, 17), try result.integer.toInt(i64));
}

test "global ownership releases staged and committed storage on allocation failure" {
    var baseline = std.testing.FailingAllocator.init(std.testing.allocator, .{});
    try ownershipAllocationFailure(baseline.allocator());
    for (0..baseline.alloc_index) |index| {
        var failing = std.testing.FailingAllocator.init(std.testing.allocator, .{ .fail_index = index });
        ownershipAllocationFailure(failing.allocator()) catch |failure| {
            if (failure != error.OutOfMemory) return failure;
        };
        // Arena reset can recover from a failed capacity-retention allocation.
        // Both successful recovery and OutOfMemory must release all storage.
        try std.testing.expectEqual(failing.allocated_bytes, failing.freed_bytes);
    }
}
