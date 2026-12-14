const std = @import("std");
const model = @import("semantics.zig");
const rt = model.rt;
comptime {
    _ = @import("unit_0.zig");
}
const code = [_]u8{ 0x8b, 0x06, 0x83, 0xc0, 7, 0x39, 0xc8, 0x72, 7, 0xff, 0xe2 };

test "fault, resume, both JB exits, interior CMP and indirect JMP" {
    var ctx = model.Context.init(std.testing.allocator);
    defer ctx.deinit();
    try model.initialize(&ctx);
    const index = @embedFile("dispatch.bin");
    const first = std.mem.readInt(u64, index[0..8], .little);
    try ctx.memory.map(first, &code, .read_execute);
    const pc = &@field(ctx.state, model.registers.rip);
    const eax = &@field(ctx.state, model.registers.rax);
    const ecx = &@field(ctx.state, model.registers.rcx);
    @field(ctx.state, model.registers.rsi) = 0x3000;
    @field(ctx.state, model.registers.rdx) = 0x6000;
    eax.* = 0x55;
    pc.* = first;
    var site = rt.Site.init(first, @embedFile("sites.bin"), 0);
    var progress: rt.RegionProgress = .{ .pc = first, .stop = 0, .available = 8 };
    site.progress = &progress;
    try std.testing.expectError(error.MemoryFault, rt.entryResult(model.units[0](&ctx, &site)));
    try std.testing.expectEqual(first, pc.*);
    try std.testing.expectEqual(0x55, eax.*);
    try std.testing.expectEqual(0, progress.completed);
    try std.testing.expectEqual(1, progress.attempted);
    try std.testing.expectEqual(0x3000, ctx.memory.fault.?.address);
    try rt.commit(&ctx, false);
    try ctx.memory.map(0x3000, &.{ 6, 0, 0, 0 }, .read_write);
    for ([_]u64{ 14, 13 }) |limit| {
        ecx.* = limit;
        pc.* = first;
        progress = .{ .pc = first, .stop = 0, .available = 8 };
        try std.testing.expect(try rt.entryResult(model.units[0](&ctx, &site)));
        try std.testing.expectEqual(4, progress.completed);
        try std.testing.expectEqual(first + @as(u64, if (limit == 14) 16 else 9), pc.*);
        try std.testing.expectEqual(13, eax.*);
        try rt.commit(&ctx, false);
    }
    const jmp = rt.Site.init(first + 9, @embedFile("sites.bin"), std.mem.readInt(u32, index[96..100], .little));
    try std.testing.expect(try rt.entryResult(model.units[0](&ctx, &jmp)));
    try std.testing.expectEqual(0x6000, pc.*);
    pc.* = first + 5;
    eax.* = 99;
    const cmp = rt.Site.init(first + 5, @embedFile("sites.bin"), std.mem.readInt(u32, index[56..60], .little));
    try std.testing.expect(try rt.entryResult(model.units[0](&ctx, &cmp)));
    try std.testing.expectEqual(99, eax.*);
    try std.testing.expectEqual(first + 7, pc.*);
}
