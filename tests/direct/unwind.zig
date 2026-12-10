const std = @import("std");
const vm = @import("semantics.zig");
const Context = @import("context.zig").Context;
const unwind = @import("unwind.zig");

test "saved registers before frame establishment use the current stack" {
    const allocator = std.testing.allocator;
    var machine: vm.Context = .{ .memory = .{ .allocator = allocator } };
    defer machine.memory.deinit();
    var image: [1024]u8 = @splat(0);
    // SET_FPREG at 16, SAVE_NONVOL at 11, allocation at 6, pushes at 2/1.
    // This deliberately saves R12 before RBP becomes the frame register.
    const metadata = [_]u8{ 1, 16, 6, 0x45, 16, 3, 11, 0xc4, 4, 0, 6, 0x82, 2, 0x30, 1, 0x50 };
    @memcpy(image[0x200..][0..metadata.len], &metadata);
    try machine.memory.map(0x1000, &image, .read_write);
    try machine.memory.map(0x8000, &@as([256]u8, @splat(0)), .read_write);
    const incoming = 0x8080;
    try unwind.write(u64, &machine, incoming, 0x1117);
    try unwind.write(u64, &machine, incoming - 8, 0x1234);
    try unwind.write(u64, &machine, incoming - 16, 0x5678);
    try unwind.write(u64, &machine, incoming - 56, 0x9abc);
    const function: unwind.Function = .{
        .image = .{ .name = "test.dll", .base = 0x1000, .bytes = image.len, .sdk = false },
        .address = 0x1300,
        .begin = 0x100,
        .end = 0x120,
        .unwind = 0x200,
    };
    for ([_]u64{ 0, 1, 2, 6, 11, 16, 17 }) |offset| {
        var context: Context = .{ .guest64 = true };
        var stack: u64 = incoming;
        if (offset >= 1) stack -= 8;
        if (offset >= 2) stack -= 8;
        if (offset >= 6) stack -= 72;
        context.setStack(stack);
        context.setReg(5, if (offset >= 16) incoming - 24 else 0x1234);
        context.setReg(3, if (offset >= 2) 0xdead else 0x5678);
        context.setReg(12, if (offset >= 11) 0xbeef else 0x9abc);
        const result = try unwind.virtual(&machine, function, 0x1100 + offset, &context, 0);
        try std.testing.expectEqual(@as(u64, incoming + 8), context.stack());
        try std.testing.expectEqual(@as(u64, 0x1117), context.pc());
        try std.testing.expectEqual(@as(u64, 0x1234), context.reg(5));
        try std.testing.expectEqual(@as(u64, 0x5678), context.reg(3));
        try std.testing.expectEqual(@as(u64, 0x9abc), context.reg(12));
        try std.testing.expectEqual(@as(u64, if (offset >= 11) incoming - 56 else 0), result.integer_slots[12]);
    }
    var malformed = function;
    malformed.unwind = image.len - 1;
    var context: Context = .{ .guest64 = true };
    context.setStack(incoming);
    try std.testing.expectError(error.Capability, unwind.virtual(&machine, malformed, 0x1117, &context, 0));
}

test "chained records and error-code machine frames restore independent stacks" {
    const allocator = std.testing.allocator;
    var machine: vm.Context = .{ .memory = .{ .allocator = allocator } };
    defer machine.memory.deinit();
    var image: [1024]u8 = @splat(0);
    const chained = [_]u8{ 0x21, 0, 1, 0, 0, 0x12, 0, 0 };
    @memcpy(image[0x200..][0..chained.len], &chained);
    std.mem.writeInt(u32, image[0x208..0x20c], 0x100, .little);
    std.mem.writeInt(u32, image[0x20c..0x210], 0x140, .little);
    std.mem.writeInt(u32, image[0x210..0x214], 0x220, .little);
    @memcpy(image[0x220..][0..6], &[_]u8{ 1, 0, 1, 0, 0, 0x30 });
    @memcpy(image[0x240..][0..6], &[_]u8{ 1, 0, 1, 0, 0, 0x1a });
    try machine.memory.map(0x1000, &image, .read_write);
    try machine.memory.map(0x8000, &@as([256]u8, @splat(0)), .read_write);
    var function: unwind.Function = .{
        .image = .{ .name = "test.dll", .base = 0x1000, .bytes = image.len, .sdk = false },
        .address = 0x1300,
        .begin = 0x100,
        .end = 0x140,
        .unwind = 0x200,
    };
    try unwind.write(u64, &machine, 0x8078, 0x81234567);
    try unwind.write(u64, &machine, 0x8080, 0x1117);
    var context: Context = .{ .guest64 = true };
    context.setStack(0x8068);
    _ = try unwind.virtual(&machine, function, 0x1117, &context, 0);
    try std.testing.expectEqual(@as(u64, 0x8088), context.stack());
    try std.testing.expectEqual(@as(u64, 0x1117), context.pc());
    try std.testing.expectEqual(@as(u64, 0x81234567), context.reg(3));

    function.unwind = 0x240;
    try unwind.write(u64, &machine, 0x8088, 0x1139);
    try unwind.write(u64, &machine, 0x80a0, 0x9040);
    context.setStack(0x8080);
    _ = try unwind.virtual(&machine, function, 0x1117, &context, 0);
    try std.testing.expectEqual(@as(u64, 0x9040), context.stack());
    try std.testing.expectEqual(@as(u64, 0x1139), context.pc());
}
