const std = @import("std");
const model = @import("semantics.zig");

test "compiled groups preserve branches, cross-group exits and committed failures" {
    var ctx = model.Context.init(std.testing.allocator);
    defer ctx.deinit();
    try model.initialize(&ctx);
    const positive = try model.functions.large_control(&ctx, true);
    try std.testing.expectEqual(@as(i32, 100), try positive.toInt(i32));
    const negative = try model.functions.large_control(&ctx, false);
    try std.testing.expectEqual(@as(i32, -98), try negative.toInt(i32));
    try model.rt.commit(&ctx, false);
    try std.testing.expectError(error.ModelExit, model.functions.large_error(&ctx, false));
    try model.rt.commit(&ctx, false);
    try std.testing.expectEqual(@as(i32, -49), try @field(ctx.state, model.registers.wide).toInt(i32));
}
