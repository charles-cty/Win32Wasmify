const std = @import("std");
const model = @import("semantics.zig");
const rt = model.rt;
comptime {
    _ = @import("unit_0.zig");
}

test "stop, budget, code replacement, direct interior entry and single step" {
    var ctx = model.Context.init(std.testing.allocator);
    defer ctx.deinit();
    try model.initialize(&ctx);
    const index = @embedFile("dispatch.bin");
    const first = std.mem.readInt(u64, index[0..8], .little);
    const code = [_]u8{ 0xb8, 6, 0, 0, 0, 0x83, 0xc0, 7, 0x83, 0xf8, 13, 0x72, 1 };
    try ctx.memory.map(first, &code, .read_execute);
    const pc = &@field(ctx.state, model.registers.rip);
    const result = &@field(ctx.state, model.registers.rax);
    const offsets = [_]u64{ 0, 5, 8, 11, 13 };
    var site = rt.Site.init(first, @embedFile("sites.bin"), 0);
    var progress: rt.RegionProgress = undefined;
    site.progress = &progress;
    for (1..5) |n| {
        for ([_]bool{ false, true }) |stop| {
            pc.* = first;
            result.* = 100;
            progress = .{ .pc = first, .stop = if (stop) first + offsets[n] else 0, .available = if (stop) 8 else n };
            try std.testing.expect(try rt.entryResult(model.units[0](&ctx, &site)));
            try std.testing.expectEqual(n, progress.completed);
            try std.testing.expectEqual(n, progress.attempted);
            try std.testing.expectEqual(first + offsets[n], pc.*);
            try std.testing.expectEqual(@as(u64, if (n == 1) 6 else 13), result.*);
            try rt.commit(&ctx, false);
        }
    }
    try ctx.memory.protect(first, code.len, .read_write);
    try ctx.memory.write(first + 8, &.{0x90});
    try ctx.memory.protect(first, code.len, .read_execute);
    pc.* = first;
    progress = .{ .pc = first, .stop = 0, .available = 8 };
    try std.testing.expect(try rt.entryResult(model.units[0](&ctx, &site)));
    try std.testing.expectEqual(2, progress.attempted);
    try std.testing.expectEqual(first + 8, pc.*);
    try std.testing.expectEqual(13, result.*);
    const inner = rt.Site.init(first + 5, @embedFile("sites.bin"), std.mem.readInt(u32, index[36..40], .little));
    pc.* = first + 5;
    result.* = 42;
    try std.testing.expect(try rt.entryResult(model.units[0](&ctx, &inner)));
    try std.testing.expectEqual(49, result.*);
    site.progress = null;
    pc.* = first;
    try std.testing.expect(try rt.entryResult(model.units[0](&ctx, &site)));
    try std.testing.expectEqual(first + 5, pc.*);
}
