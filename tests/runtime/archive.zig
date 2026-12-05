const std = @import("std");
const fixture = @import("fixture");
const data = @import("model").runtime.values;
const reader = @import("model").runtime.model_data;

test "archive retains signed extremes, strings, arrays and sorted object lookup" {
    const root = try reader.root(fixture.data);
    const numbers = try data.items(try data.object(root, "numbers"));
    try std.testing.expectEqual(std.math.minInt(i64), (try numbers.at(0)).integer);
    try std.testing.expectEqual(std.math.maxInt(i64), (try numbers.at(1)).integer);
    try std.testing.expectEqualStrings("18446744073709551615", (try numbers.at(2)).number_string);
    try std.testing.expectEqual(@as(i64, -1), (try numbers.at(3)).integer);
    try std.testing.expectEqual(@as(i64, 0), (try numbers.at(4)).integer);
    try std.testing.expectEqualStrings("Å⚙\n\"\\", (try data.object(root, "unicode")).string);
    const object = try data.object(root, "object");
    try std.testing.expectEqual(@as(i64, 10), (try data.object(object, "10")).integer);
    try std.testing.expectEqual(@as(i64, 2), (try data.object(object, "2")).integer);
    try std.testing.expectEqual(@as(i64, 1), (try data.object(object, "a")).integer);
    try std.testing.expectEqual(@as(i64, 26), (try data.object(object, "z")).integer);
    try std.testing.expect(object.object.get("missing") == null);
    try std.testing.expectError(error.InvalidModel, numbers.at(numbers.len));
    for ([_][]const u8{ "repeat_a", "repeat_b" }) |name| {
        const repeated = try data.items(try data.object(root, name));
        try std.testing.expectEqual(@as(usize, 3), repeated.len);
        try std.testing.expect((try repeated.at(0)).bool);
        try std.testing.expect((try repeated.at(1)) == .null);
        try std.testing.expectEqualStrings("same", (try repeated.at(2)).string);
    }
}

test "archive rejects truncated headers and unsupported format versions" {
    try std.testing.expectError(error.InvalidModel, reader.root(fixture.data[0..23]));
    var copy = try std.testing.allocator.dupe(u8, fixture.data);
    defer std.testing.allocator.free(copy);
    std.mem.writeInt(u32, copy[8..12], 2, .little);
    try std.testing.expectError(error.InvalidModel, reader.root(copy));
    std.mem.writeInt(u32, copy[8..12], 1, .little);
    std.mem.writeInt(u32, copy[12..16], std.math.maxInt(u32), .little);
    try std.testing.expectError(error.InvalidModel, reader.root(copy));
}

test "aggregate coercion preserves tuple conversion and integer bounds" {
    const vm = @import("model").runtime;
    var machine = try vm.Machine.init(std.testing.allocator, fixture.data);
    defer machine.deinit();
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const allocator = arena.allocator();
    const integers = [_]data.Value{
        .{ .integer = try data.scalar(allocator, -1) },
        .{ .integer = try data.scalar(allocator, 7) },
    };
    const fields = [_]data.Field{
        .{ .symbol = 11, .value = .{ .string = "tuple" } },
        .{ .symbol = 12, .value = .{ .vector = &integers } },
    };
    const records = [_]data.Value{
        .{ .record = .{ .ty = 1, .fields = &fields } },
        .{ .record = .{ .ty = 1, .fields = &fields } },
    };
    const ty = try data.object(try reader.root(fixture.data), "destination_vector");
    const result = try machine.program.coerce(allocator, .{ .vector = &records }, ty);
    for (result.vector) |record| {
        try std.testing.expectEqual(@as(u32, 2), record.record.ty);
        try std.testing.expectEqualStrings("tuple", (try record.field(21)).string);
        const converted = (try record.field(22)).vector;
        try std.testing.expectEqual(@as(i64, -1), try converted[0].integer.toInt(i64));
        try std.testing.expectEqual(@as(i64, 7), try converted[1].integer.toInt(i64));
    }
    try std.testing.expectEqualStrings("tuple", (try records[0].field(11)).string);
    try std.testing.expectError(error.InvalidModel, machine.program.coerce(allocator, .{ .vector = records[0..1] }, ty));
    const too_wide: data.Value = .{ .integer = try data.scalar(allocator, @as(u64, 1) << 63) };
    try std.testing.expectError(error.InvalidModel, machine.program.coerce(allocator, too_wide, .{ .string = "MachineInteger" }));
}
