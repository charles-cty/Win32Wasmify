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
