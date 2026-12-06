//! Model-independent arbitrary precision arithmetic for compiled Sail functions.
const std = @import("std");
const Error = @import("support.zig").Error;
const Allocator = std.mem.Allocator;
pub const Integer = std.math.big.int.Const;
const Managed = std.math.big.int.Managed;
pub const Bits = struct { width: u32, data: Integer };
pub fn literal(comptime positive: bool, comptime words: anytype) Integer {
    const words_per_limb = @bitSizeOf(usize) / 32;
    const count = @max(1, (words.len + words_per_limb - 1) / words_per_limb);
    const data = comptime result: {
        var limbs: [count]usize = @splat(0);
        for (0..words.len) |offset| limbs[offset / words_per_limb] |= @as(usize, words[offset]) << @intCast((offset % words_per_limb) * 32);
        break :result limbs;
    };
    return .{ .positive = positive, .limbs = &data };
}
pub fn scalar(allocator: Allocator, number: anytype) Error!Integer {
    const managed = try Managed.initSet(allocator, number);
    return managed.toConst();
}

pub fn decimal(allocator: Allocator, string: []const u8) Error!Integer {
    var result = try Managed.init(allocator);
    result.setString(10, string) catch |err| return switch (err) {
        error.OutOfMemory => error.OutOfMemory,
        else => error.InvalidModel,
    };
    return result.toConst();
}

pub const Arithmetic = enum { add, subtract, multiply, bit_and, bit_or, bit_xor, divide, remainder };
pub fn arithmetic(allocator: Allocator, operation: Arithmetic, left: Integer, right: Integer) Error!Integer {
    var a = try left.toManaged(allocator);
    var b = try right.toManaged(allocator);
    var result = try Managed.init(allocator);
    switch (operation) {
        .add => try result.add(&a, &b),
        .subtract => try result.sub(&a, &b),
        .multiply => try result.mul(&a, &b),
        .bit_and => try result.bitAnd(&a, &b),
        .bit_or => try result.bitOr(&a, &b),
        .bit_xor => try result.bitXor(&a, &b),
        .divide, .remainder => {
            if (right.orderAgainstScalar(0) == .eq) return error.InvalidModel;
            var remainder = try Managed.init(allocator);
            try result.divTrunc(&remainder, &a, &b);
            if (operation == .remainder) return remainder.toConst();
        },
    }
    return result.toConst();
}

pub fn shift(allocator: Allocator, left: bool, value: Integer, amount: u32) Error!Integer {
    var operand = try value.toManaged(allocator);
    var result = try Managed.init(allocator);
    if (left) try result.shiftLeft(&operand, amount) else try result.shiftRight(&operand, amount);
    return result.toConst();
}

pub fn bitvector(allocator: Allocator, width: u32, value: Integer) Error!Bits {
    if (width > 1_048_576) return error.Limit;
    if (width == 0) return .{ .width = 0, .data = try scalar(allocator, 0) };
    var operand = try value.toManaged(allocator);
    var result = try Managed.init(allocator);
    try result.truncate(&operand, .unsigned, width);
    return .{ .width = width, .data = result.toConst() };
}

pub fn signed(allocator: Allocator, value: Bits) Error!Integer {
    if (value.width == 0) return scalar(allocator, 0);
    var operand = try value.data.toManaged(allocator);
    var result = try Managed.init(allocator);
    try result.truncate(&operand, .signed, value.width);
    return result.toConst();
}

pub fn slice(allocator: Allocator, value: Bits, low: u32, width: u32) Error!Bits {
    const end = std.math.add(u32, low, width) catch return error.InvalidModel;
    if (end > value.width) return error.InvalidModel;
    return bitvector(allocator, width, try shift(allocator, false, value.data, low));
}

pub fn mask(allocator: Allocator, width: u32) Error!Integer {
    if (width > 1_048_576) return error.Limit;
    const one = try scalar(allocator, 1);
    return arithmetic(allocator, .subtract, try shift(allocator, true, one, width), one);
}

pub fn update(allocator: Allocator, value: Bits, low: u32, replacement: Bits) Error!Bits {
    const end = std.math.add(u32, low, replacement.width) catch return error.InvalidModel;
    if (end > value.width) return error.InvalidModel;
    const part = try shift(allocator, true, try mask(allocator, replacement.width), low);
    const keep = try arithmetic(allocator, .bit_xor, try mask(allocator, value.width), part);
    const cleared = try arithmetic(allocator, .bit_and, value.data, keep);
    const changed = try shift(allocator, true, replacement.data, low);
    return bitvector(allocator, value.width, try arithmetic(allocator, .bit_or, cleared, changed));
}
