const std = @import("std");
const Context = @import("context.zig").Context;
const FloatState = @import("support.zig").FloatState;

test "CONTEXT floating groups preserve omitted state and use Windows offsets" {
    const previous: FloatState = .{ .x87_control = 0xa7f, .x87_status = 0x12, .mxcsr = 0x9fc5 };
    for ([_]bool{ false, true }) |guest64| {
        var record: Context = .{ .guest64 = guest64 };
        record.setFlags(if (guest64) 0x100003 else 0x10003);
        const unchanged = try record.floatingState(previous);
        try std.testing.expectEqual(previous.x87_control, unchanged.x87_control);
        try std.testing.expectEqual(previous.mxcsr, unchanged.mxcsr);
        try std.testing.expectEqual(previous.x87_status, unchanged.x87_status);
        if (guest64) {
            record.setFlags(0x100008);
            record.put(u16, 256, 0x67f);
            record.put(u16, 258, 0x21);
            record.put(u32, 52, 0x5f91);
            record.put(u32, 280, 0x1f80); // The outer MxCsr field is authoritative.
        } else {
            record.setFlags(0x10008);
            record.put(u32, 28, 0x67f);
            record.put(u32, 32, 0x21);
            record.put(u32, 36, 0xffff);
        }
        var decoded = try record.floatingState(previous);
        try std.testing.expectEqual(@as(u32, 0x67f), decoded.x87_control);
        try std.testing.expectEqual(@as(u32, 0x21), decoded.x87_status);
        try std.testing.expectEqual(if (guest64) @as(u32, 0x5f91) else previous.mxcsr, decoded.mxcsr);
        if (!guest64) {
            record.setFlags(0x10028);
            record.put(u16, 204, 0xe7f);
            record.put(u16, 206, 0x14);
            record.put(u32, 228, 0xdfa3);
            decoded = try record.floatingState(previous);
            try std.testing.expectEqual(@as(u32, 0xe7f), decoded.x87_control);
            try std.testing.expectEqual(@as(u32, 0x14), decoded.x87_status);
            try std.testing.expectEqual(@as(u32, 0xdfa3), decoded.mxcsr);
        }
    }
}

test "floating CONTEXT validates MXCSR reserved bits and x87 stack capabilities" {
    var random = std.Random.DefaultPrng.init(0x3b94a170);
    for ([_]bool{ false, true }) |guest64| {
        var record: Context = .{ .guest64 = guest64 };
        record.setFlags(if (guest64) 0x100008 else 0x10020);
        const control: usize = if (guest64) 256 else 204;
        const status: usize = control + 2;
        const tag: usize = control + 4;
        const mxcsr: usize = if (guest64) 52 else 228;
        record.put(u16, control, 0x27f);
        for (0..256) |_| {
            const raw = random.random().int(u16);
            record.put(u32, mxcsr, raw);
            try std.testing.expectEqual(@as(u32, raw), (try record.floatingState(.{})).mxcsr);
        }
        for (16..32) |bit| {
            record.put(u32, mxcsr, @as(u32, 1) << @intCast(bit));
            try std.testing.expectError(error.Capability, record.floatingState(.{}));
        }
        record.put(u32, mxcsr, 0x1f80);
        record.bytes[tag] = 1;
        try std.testing.expectError(error.Capability, record.floatingState(.{}));
        record.bytes[tag] = 0;
        record.put(u16, control, 0x17f); // Reserved precision encoding.
        try std.testing.expectError(error.Capability, record.floatingState(.{}));
        record.put(u16, control, 0x27f);
        for (0..6) |bit| {
            record.put(u16, status, @as(u16, 1) << @intCast(bit));
            try std.testing.expectEqual(@as(u32, 1) << @intCast(bit), (try record.floatingState(.{})).x87_status);
        }
        record.put(u16, status, 0x800); // Nonzero TOP needs the x87 register stack.
        try std.testing.expectError(error.Capability, record.floatingState(.{}));
    }
}

test "x87 pending exception masks and priority select Windows exception codes" {
    const codes = [_]u32{ 0xc0000090, 0xc000008d, 0xc000008e, 0xc0000091, 0xc0000093, 0xc000008f };
    for (codes, 0..) |code, index| {
        const bit = @as(u32, 1) << @intCast(index);
        var state: FloatState = .{ .x87_status = bit, .x87_control = 0x27f };
        try std.testing.expectEqual(null, state.x87ExceptionCode());
        state.x87_control &= ~bit;
        try std.testing.expectEqual(code, state.x87ExceptionCode().?);
        state.x87_status = 0x3f;
        try std.testing.expectEqual(code, state.x87ExceptionCode().?);
    }
    const stack: FloatState = .{ .x87_status = 0x41, .x87_control = 0x27e };
    try std.testing.expectEqual(@as(u32, 0xc0000092), stack.x87ExceptionCode().?);
    const priority: FloatState = .{ .x87_status = 0x3f, .x87_control = 0 };
    try std.testing.expectEqual(codes[0], priority.x87ExceptionCode().?);
}
