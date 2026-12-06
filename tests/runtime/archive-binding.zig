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
    const names = try model.runtime.values.items(try model.runtime.values.object(machine.program.archive, "decoded_names"));
    for (0..names.len) |index| {
        const name = try model.runtime.values.text(try names.at(index));
        try std.testing.expectEqual(try machine.program.find(name), machine.symbols.get(name).?);
    }
    try std.testing.expectError(error.Capability, machine.call("missing symbol", &.{}));
    try std.testing.expectError(error.Capability, machine.register("missing symbol"));
    try std.testing.expectError(error.Capability, machine.setRegister("missing symbol", .unit));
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
