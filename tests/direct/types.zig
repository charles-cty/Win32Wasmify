const std = @import("std");
const model = @import("semantics.zig");

test "compiled model retains tagged branches and mathematical integers" {
    var ctx = model.Context.init(std.testing.allocator);
    defer ctx.deinit();
    try model.initialize(&ctx);
    const left = try model.functions.choose(&ctx, true);
    const right = try model.functions.choose(&ctx, false);
    try std.testing.expectEqual(@as(u32, 17), try left.toInt(u32));
    try std.testing.expectEqual(@as(u32, 41), try right.toInt(u32));
    const huge = try model.rt.integer(&ctx, "1606938044258990275541962092341162602522202993782792835301376");
    try model.functions.store(&ctx, huge);
    try model.rt.commit(&ctx, false);
    const saved = @field(ctx.state, model.registers.wide);
    const result = try model.functions.sum(&ctx, saved, try model.rt.integer(&ctx, "7"));
    const expected = try model.rt.integer(&ctx, "1606938044258990275541962092341162602522202993782792835301383");
    try std.testing.expect(result.order(expected) == .eq);
    // A later epoch must retain the register value.
    try model.rt.commit(&ctx, false);
    try std.testing.expect(@field(ctx.state, model.registers.wide).order(saved) == .eq);
}

test "partial evaluation becomes direct calls with guarded effects" {
    var ctx = model.Context.init(std.testing.allocator);
    defer ctx.deinit();
    try model.initialize(&ctx);
    try ctx.memory.map(0x10000, &.{0x90}, .read_execute);
    try model.functions.store(&ctx, try model.rt.integer(&ctx, "8"));
    try std.testing.expect(!try model.execute(&ctx, 0x10000));
    try std.testing.expectEqual(@as(usize, 0), ctx.events.items.len);
    try model.functions.store(&ctx, try model.rt.integer(&ctx, "9"));
    try std.testing.expect(try model.execute(&ctx, 0x10000));
    try std.testing.expectEqual(@as(u32, 17), try @field(ctx.state, model.registers.wide).toInt(u32));
    try std.testing.expectEqual(@as(usize, @intFromBool(model.trace_enabled)), ctx.events.items.len);
    try model.functions.store(&ctx, try model.rt.integer(&ctx, "9"));
    try ctx.memory.protect(0x10000, 1, .read_write);
    try ctx.memory.write(0x10000, &.{0x91});
    try ctx.memory.protect(0x10000, 1, .read_execute);
    try std.testing.expect(!try model.execute(&ctx, 0x10000));
    try std.testing.expectEqual(@as(u32, 9), try @field(ctx.state, model.registers.wide).toInt(u32));
    try std.testing.expectEqual(@as(usize, @intFromBool(model.trace_enabled)), ctx.events.items.len);
}
