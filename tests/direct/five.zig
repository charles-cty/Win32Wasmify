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

test "seeded inputs agree with individual sites at every region boundary" {
    const index = @embedFile("dispatch.bin");
    const first = std.mem.readInt(u64, index[0..8], .little);
    var single = model.Context.init(std.testing.allocator);
    defer single.deinit();
    var fused = model.Context.init(std.testing.allocator);
    defer fused.deinit();
    for ([_]*model.Context{ &single, &fused }) |ctx| {
        try model.initialize(ctx);
        try ctx.memory.map(first, &code, .read_execute);
        try ctx.memory.map(0x3000, &.{ 0, 0, 0, 0 }, .read_write);
        @field(ctx.state, model.registers.rsi) = 0x3000;
    }
    single.memory.version_guards = false;
    var seed: u32 = 0xf17e0123;
    for (0..64) |i| {
        seed = seed *% 1664525 +% 1013904223;
        const input = if (i == 0) std.math.maxInt(u32) else seed;
        seed = seed *% 1664525 +% 1013904223;
        for (1..5) |budget| {
            for ([_]*model.Context{ &single, &fused }) |ctx| {
                try ctx.memory.write(0x3000, std.mem.asBytes(&input));
                @field(ctx.state, model.registers.rip) = first;
                @field(ctx.state, model.registers.rcx) = seed;
            }
            var progress: rt.RegionProgress = .{ .pc = first, .stop = 0, .available = budget };
            var root = rt.Site.init(first, @embedFile("sites.bin"), 0);
            root.progress = &progress;
            try std.testing.expect(try rt.entryResult(model.units[0](&fused, &root)));
            try std.testing.expectEqual(budget, progress.completed);
            try rt.commit(&fused, false);
            for (0..budget) |n| {
                const offset = std.mem.readInt(u32, index[n * 20 + 16 ..][0..4], .little);
                const site = rt.Site.init(@field(single.state, model.registers.rip), @embedFile("sites.bin"), offset);
                try std.testing.expect(try rt.entryResult(model.units[0](&single, &site)));
                try rt.commit(&single, false);
            }
            inline for (.{ model.registers.rip, model.registers.rax, model.registers.rflags, model.registers.rcx, model.registers.rsi }) |field| {
                try std.testing.expectEqualDeep(@field(single.state, field), @field(fused.state, field));
            }
        }
    }
}
