//! Generic Sail primitives; no guest opcode behavior is implemented here.
const std = @import("std");
const v = @import("value.zig");
const Value = v.Value;
const Error = v.Error;
const Node = v.Node;

pub fn bitsString(allocator: std.mem.Allocator, bits: v.Bits) Error![]const u8 {
    const hexadecimal = bits.width % 4 == 0;
    const digits = if (hexadecimal) bits.width / 4 else bits.width;
    const number = try bits.data.toStringAlloc(allocator, if (hexadecimal) 16 else 2, .upper);
    const length = @max(digits, number.len);
    const result = try allocator.alloc(u8, length + 2);
    result[0] = '0';
    result[1] = if (hexadecimal) 'x' else 'b';
    @memset(result[2..], '0');
    @memcpy(result[result.len - number.len ..], number);
    return result;
}
const Kind = enum {
    Coerce,
    LessEqual,
    GreaterEqual,
    Less,
    Greater,
    UndefinedBool,
    UndefinedNatural,
    UndefinedVector,
    UndefinedBits,
    Not,
    And,
    Or,
    EqualInteger,
    EqualBool,
    AddInteger,
    SubtractInteger,
    NegateInteger,
    MultiplyInteger,
    PowerOfTwo,
    ShiftLeftInteger,
    ShiftRightInteger,
    DivideTruncated,
    RemainderTruncated,
    EqualBits,
    Length,
    SignExtend,
    ZeroExtend,
    Truncate,
    Append,
    Access,
    Update,
    AddBitsInteger,
    NotBits,
    AndBits,
    OrBits,
    XorBits,
    Subrange,
    UpdateSubrange,
    ShiftLeftBits,
    ShiftRightBits,
    Zeros,
    Replicate,
    GetIntegerSlice,
    SetIntegerSlice,
    Unsigned,
    Signed,
    EqualString,
    ConcatString,
    DecimalString,
    BitsString,
    PrintInteger,
    PrintBits,
    PrintLine,
    ReadMemory,
    AnnounceWrite,
    WriteMemory,
    Cons,
    Assert,
    Assume,
    VectorInitialize,
    VectorInitializeUpdate,
    UpdateBits,
    RegisterDereference,
};

pub fn execute(machine: anytype, name: []const u8, args: []const Value, result_type: Node) Error!Value {
    const kind = std.meta.stringToEnum(Kind, name) orelse return error.Capability;
    const allocator = machine.work.allocator();
    return switch (kind) {
        .Coerce => try machine.program.coerce(allocator, args[0], result_type),
        .Less, .LessEqual, .Greater, .GreaterEqual, .EqualInteger => blk: {
            const order = (try args[0].int()).order(try args[1].int());
            break :blk .{ .boolean = switch (kind) {
                .Less => order == .lt,
                .LessEqual => order != .gt,
                .Greater => order == .gt,
                .GreaterEqual => order != .lt,
                else => order == .eq,
            } };
        },
        .Not => .{ .boolean = !try args[0].boolValue() },
        .And => .{ .boolean = try args[0].boolValue() and try args[1].boolValue() },
        .Or => .{ .boolean = try args[0].boolValue() or try args[1].boolValue() },
        .EqualBool => .{ .boolean = try args[0].boolValue() == try args[1].boolValue() },
        .EqualString => .{ .boolean = std.mem.eql(u8, try args[0].text(), try args[1].text()) },
        .EqualBits => blk: {
            const a = try args[0].bv();
            const b = try args[1].bv();
            if (a.width != b.width) return error.InvalidModel;
            break :blk .{ .boolean = a.data.order(b.data) == .eq };
        },
        .AddInteger, .SubtractInteger, .MultiplyInteger, .DivideTruncated, .RemainderTruncated => .{ .integer = try v.arithmetic(allocator, switch (kind) {
            .AddInteger => .add,
            .SubtractInteger => .subtract,
            .MultiplyInteger => .multiply,
            .DivideTruncated => .divide,
            else => .remainder,
        }, try args[0].int(), try args[1].int()) },
        .NegateInteger => .{ .integer = (try args[0].int()).negate() },
        .PowerOfTwo => .{ .integer = try v.shift(allocator, true, try v.scalar(allocator, 1), try machine.width(args[0])) },
        .ShiftLeftInteger, .ShiftRightInteger => .{ .integer = try v.shift(allocator, kind == .ShiftLeftInteger, try args[0].int(), try machine.width(args[1])) },
        .UndefinedBool => .{ .boolean = false },
        .UndefinedNatural => .{ .integer = try v.scalar(allocator, 0) },
        .UndefinedBits, .Zeros => try v.bitvector(allocator, try machine.width(args[0]), try v.scalar(allocator, 0)),
        .UndefinedVector, .VectorInitialize => blk: {
            const length = try machine.length(args[0]);
            const initial: Value = if (kind == .UndefinedVector) args[1] else blk2: {
                const ty = try v.tagged(result_type);
                if (std.mem.eql(u8, ty.name, "Vector")) break :blk2 .{ .uninitialized = ty.payload };
                if (std.mem.eql(u8, ty.name, "FixedVector")) break :blk2 .{ .uninitialized = (try (try v.items(ty.payload)).at(1)) };
                return error.InvalidModel;
            };
            const vector = try allocator.alloc(Value, length);
            @memset(vector, initial);
            break :blk .{ .vector = vector };
        },
        .Length => .{ .integer = try v.scalar(allocator, (try args[0].bv()).width) },
        .Unsigned => .{ .integer = (try args[0].bv()).data },
        .Signed => .{ .integer = try v.signed(allocator, try args[0].bv()) },
        .SignExtend, .ZeroExtend, .Truncate => blk: {
            const bits = try args[0].bv();
            const width = try machine.width(args[1]);
            if (kind == .Truncate) {
                if (width > bits.width) return error.InvalidModel;
            } else if (width < bits.width) return error.InvalidModel;
            break :blk try v.bitvector(allocator, width, if (kind == .SignExtend) try v.signed(allocator, bits) else bits.data);
        },
        .Append => blk: {
            const left = try args[0].bv();
            const right = try args[1].bv();
            const width = std.math.add(u32, left.width, right.width) catch return error.Limit;
            if (width > machine.limits.bit_width) return error.Limit;
            const shifted = try v.shift(allocator, true, left.data, right.width);
            break :blk try v.bitvector(allocator, width, try v.arithmetic(allocator, .bit_or, shifted, right.data));
        },
        .Access => blk: {
            const index = try machine.length(args[1]);
            switch (args[0]) {
                .bits => |bits| break :blk try v.slice(allocator, bits, @intCast(index), 1),
                .vector => |vector| {
                    if (index >= vector.len) return error.InvalidModel;
                    break :blk vector[index];
                },
                else => return error.InvalidModel,
            }
        },
        .Update, .VectorInitializeUpdate => blk: {
            if (args[0] != .vector) return error.InvalidModel;
            const index = try machine.length(args[1]);
            if (index >= args[0].vector.len) return error.InvalidModel;
            const vector = try allocator.dupe(Value, args[0].vector);
            vector[index] = args[2];
            break :blk .{ .vector = vector };
        },
        .UpdateBits => try v.update(allocator, try args[0].bv(), try machine.width(args[1]), try args[2].bv()),
        .AddBitsInteger => try v.bitvector(allocator, (try args[0].bv()).width, try v.arithmetic(allocator, .add, (try args[0].bv()).data, try args[1].int())),
        .NotBits => blk: {
            const bits = try args[0].bv();
            break :blk try v.bitvector(allocator, bits.width, try v.arithmetic(allocator, .bit_xor, try v.mask(allocator, bits.width), bits.data));
        },
        .AndBits, .OrBits, .XorBits => blk: {
            const left = try args[0].bv();
            const right = try args[1].bv();
            if (left.width != right.width) return error.InvalidModel;
            break :blk try v.bitvector(allocator, left.width, try v.arithmetic(allocator, switch (kind) {
                .AndBits => .bit_and,
                .OrBits => .bit_or,
                else => .bit_xor,
            }, left.data, right.data));
        },
        .Subrange, .UpdateSubrange => blk: {
            const bits = try args[0].bv();
            const high = try machine.width(args[1]);
            const low = try machine.width(args[2]);
            if (high < low) return error.InvalidModel;
            const width = std.math.add(u32, high - low, 1) catch return error.InvalidModel;
            if (kind == .Subrange) break :blk try v.slice(allocator, bits, low, width);
            const update = try args[3].bv();
            if (update.width != width) return error.InvalidModel;
            break :blk try v.update(allocator, bits, low, update);
        },
        .ShiftLeftBits, .ShiftRightBits => blk: {
            const bits = try args[0].bv();
            const amount = try args[1].int();
            if (amount.orderAgainstScalar(0) == .lt) return error.InvalidModel;
            if (amount.orderAgainstScalar(bits.width) != .lt) break :blk try v.bitvector(allocator, bits.width, try v.scalar(allocator, 0));
            break :blk try v.bitvector(allocator, bits.width, try v.shift(allocator, kind == .ShiftLeftBits, bits.data, amount.toInt(u32) catch return error.InvalidModel));
        },
        .Replicate => blk: {
            const bits = try args[0].bv();
            const count = try machine.width(args[1]);
            const width = std.math.mul(u32, bits.width, count) catch return error.Limit;
            if (width > machine.limits.bit_width) return error.Limit;
            var result = try v.scalar(allocator, 0);
            for (0..count) |_| result = try v.arithmetic(allocator, .bit_or, try v.shift(allocator, true, result, bits.width), bits.data);
            break :blk try v.bitvector(allocator, width, result);
        },
        .GetIntegerSlice => try v.bitvector(allocator, try machine.width(args[0]), try v.shift(allocator, false, try args[1].int(), try machine.width(args[2]))),
        .SetIntegerSlice => blk: {
            const width = try machine.width(args[0]);
            const low = try machine.width(args[2]);
            const replacement = try args[3].bv();
            if (replacement.width != width) return error.InvalidModel;
            const shifted_mask = try v.shift(allocator, true, try v.mask(allocator, width), low);
            const minus_one = try v.scalar(allocator, -1);
            const inverted = try v.arithmetic(allocator, .bit_xor, shifted_mask, minus_one);
            const cleared = try v.arithmetic(allocator, .bit_and, try args[1].int(), inverted);
            break :blk .{ .integer = try v.arithmetic(allocator, .bit_or, cleared, try v.shift(allocator, true, replacement.data, low)) };
        },
        .ConcatString => .{ .string = try std.mem.concat(allocator, u8, &.{ try args[0].text(), try args[1].text() }) },
        .DecimalString => .{ .string = try (try args[0].int()).toStringAlloc(allocator, 10, .lower) },
        .BitsString => .{ .string = try bitsString(allocator, try args[0].bv()) },
        .PrintInteger, .PrintBits, .PrintLine => blk: {
            const message = switch (kind) {
                .PrintInteger => try (try args[1].int()).toStringAlloc(allocator, 10, .lower),
                .PrintBits => try bitsString(allocator, try args[1].bv()),
                else => try args[0].text(),
            };
            try machine.log(if (kind == .PrintLine) message else try std.mem.concat(allocator, u8, &.{ try args[0].text(), message }));
            break :blk .unit;
        },
        .ReadMemory, .AnnounceWrite, .WriteMemory => blk: {
            const address = (try args[2].bv()).data.toInt(u64) catch return error.InvalidModel;
            const length = try machine.length(args[3]);
            const width = std.math.mul(u32, @intCast(length), 8) catch return error.Limit;
            if (width > machine.limits.bit_width) return error.Limit;
            if (kind == .AnnounceWrite) {
                try machine.events.append(machine.allocator, .{ .announce_write = .{ .address = address, .length = length } });
                break :blk .unit;
            }
            if (kind == .ReadMemory) {
                if (args[0] != .enumeration) return error.InvalidModel;
                const read_kind = try machine.program.name(args[0].enumeration.member);
                const execute_ = std.mem.eql(u8, read_kind, "Read_ifetch");
                if (!execute_ and !std.mem.eql(u8, read_kind, "Read_plain")) return error.Capability;
                const bytes = try machine.memory.read(allocator, address, length, execute_);
                var result = try v.scalar(allocator, 0);
                for (bytes, 0..) |byte, index| result = try v.arithmetic(allocator, .bit_or, result, try v.shift(allocator, true, try v.scalar(allocator, byte), @intCast(index * 8)));
                break :blk try v.bitvector(allocator, width, result);
            }
            const bits = try args[4].bv();
            if (bits.width != width) return error.InvalidModel;
            const bytes = try allocator.alloc(u8, length);
            for (bytes, 0..) |*byte, index| {
                const part = try v.bitvector(allocator, 8, try v.shift(allocator, false, bits.data, @intCast(index * 8)));
                byte.* = part.bits.data.toInt(u8) catch return error.InvalidModel;
            }
            try machine.memory.write(address, bytes);
            break :blk .{ .boolean = true };
        },
        .Cons => blk: {
            if (args[1] != .list) return error.InvalidModel;
            if (args[1].list.len >= machine.limits.vector_length) return error.Limit;
            const result = try allocator.alloc(Value, args[1].list.len + 1);
            result[0] = args[0];
            @memcpy(result[1..], args[1].list);
            break :blk .{ .list = result };
        },
        .Assert, .Assume => blk: {
            if (!try args[0].boolValue()) {
                if (args.len > 1) machine.last_message = try args[1].text();
                return error.Assertion;
            }
            break :blk .unit;
        },
        .RegisterDereference => blk: {
            if (args[0] != .reference) return error.InvalidModel;
            break :blk try machine.global(args[0].reference);
        },
    };
}

pub fn operation(machine: anytype, tag: v.Tagged, args: []const Value) Error!Value {
    const Kind_ = enum { Not, Or, And, Equal, NotEqual, LessEqual, Less, GreaterEqual, Greater, Add, Subtract, Slice, SetSlice, Signed, Unsigned, ZeroExtend, BitsNot, BitsOr, BitsXor, BitsAnd, BitsAdd, BitsSubtract, BitAccess, Concat, Head, Tail, IsEmpty };
    const kind = std.meta.stringToEnum(Kind_, tag.name) orelse return error.Capability;
    const allocator = machine.work.allocator();
    return switch (kind) {
        .Not => try execute(machine, "Not", args, .{ .string = "Bool" }),
        .Or => try execute(machine, "Or", args, .{ .string = "Bool" }),
        .And => try execute(machine, "And", args, .{ .string = "Bool" }),
        .Equal => .{ .boolean = v.equal(args[0], args[1]) },
        .NotEqual => .{ .boolean = !v.equal(args[0], args[1]) },
        .LessEqual => try execute(machine, "LessEqual", args, .{ .string = "Bool" }),
        .Less => try execute(machine, "Less", args, .{ .string = "Bool" }),
        .GreaterEqual => try execute(machine, "GreaterEqual", args, .{ .string = "Bool" }),
        .Greater => try execute(machine, "Greater", args, .{ .string = "Bool" }),
        .Add => try execute(machine, "AddInteger", args, .{ .string = "Integer" }),
        .Subtract => try execute(machine, "SubtractInteger", args, .{ .string = "Integer" }),
        .Slice => try v.slice(allocator, try args[0].bv(), try machine.width(args[1]), try v.natural(tag.payload)),
        .SetSlice => try v.update(allocator, try args[0].bv(), try machine.width(args[1]), try args[2].bv()),
        .Signed => .{ .integer = try v.signed(allocator, try args[0].bv()) },
        .Unsigned => .{ .integer = (try args[0].bv()).data },
        .ZeroExtend => blk: {
            const width = try v.natural(tag.payload);
            const bits = try args[0].bv();
            if (width < bits.width) return error.InvalidModel;
            break :blk try v.bitvector(allocator, width, bits.data);
        },
        .BitsNot => try execute(machine, "NotBits", args, .{ .string = "DynamicBits" }),
        .BitsOr => try execute(machine, "OrBits", args, .{ .string = "DynamicBits" }),
        .BitsXor => try execute(machine, "XorBits", args, .{ .string = "DynamicBits" }),
        .BitsAnd => try execute(machine, "AndBits", args, .{ .string = "DynamicBits" }),
        .BitsAdd, .BitsSubtract => blk: {
            const left = try args[0].bv();
            const right = try args[1].bv();
            if (left.width != right.width) return error.InvalidModel;
            break :blk try v.bitvector(allocator, left.width, try v.arithmetic(allocator, if (kind == .BitsAdd) .add else .subtract, left.data, right.data));
        },
        .BitAccess => try v.slice(allocator, try args[0].bv(), try machine.width(args[1]), 1),
        .Concat => try execute(machine, "Append", args, .{ .string = "DynamicBits" }),
        .Head, .Tail, .IsEmpty => blk: {
            if (args[0] != .list) return error.InvalidModel;
            const list = args[0].list;
            if (kind == .IsEmpty) break :blk .{ .boolean = list.len == 0 };
            if (list.len == 0) return error.InvalidModel;
            break :blk if (kind == .Head) list[0] else .{ .list = list[1..] };
        },
    };
}
