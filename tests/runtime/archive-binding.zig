const std = @import("std");
const model = @import("model");
const fixture = @import("fixture");

test "another archive with the same symbols selects generic execution" {
    var machine = try model.runtime.Machine.init(std.testing.allocator, fixture.data);
    defer machine.deinit();
    try std.testing.expect(!machine.compiled_enabled);
    const result = try machine.call("answer", &.{.unit});
    try std.testing.expectEqual(@as(i64, 29), try result.integer.toInt(i64));
    try std.testing.expectEqual(@as(u64, 0), machine.compiled_calls);
}

test "an equivalent archive copy retains generated execution" {
    const data = try std.testing.allocator.dupe(u8, model.data);
    defer std.testing.allocator.free(data);
    var machine = try model.runtime.Machine.init(std.testing.allocator, data);
    defer machine.deinit();
    try std.testing.expect(machine.compiled_enabled);
    const result = try machine.call("answer", &.{.unit});
    try std.testing.expectEqual(@as(i64, 17), try result.integer.toInt(i64));
    try std.testing.expectEqual(@as(u64, 1), machine.compiled_calls);
}
