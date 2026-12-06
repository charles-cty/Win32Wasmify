//! Immutable Sail values. The owner supplies an arena for each execution epoch.
const std = @import("std");
pub const Allocator = std.mem.Allocator;
pub const Integer = std.math.big.int.Const;
const Managed = std.math.big.int.Managed;
pub const Node = @import("data.zig").Value;
pub const Array = @import("data.zig").Array;
pub const Error = error{ InvalidModel, Capability, Limit, Assertion, ModelExit, ArchitecturalFault, MemoryFault, OutOfMemory, ProcessExit, DllInitFailed };

pub const Field = struct { symbol: u32, value: Value };
pub const Record = struct { ty: u32, fields: []const Field };
pub const Variant = struct { ty: u32, constructor: u32, payload: *const Value };
pub const Enumeration = struct { ty: u32, member: u32 };
pub const Bits = struct { width: u32, data: Integer };
pub const Value = union(enum) {
    uninitialized: Node,
    unit,
    boolean: bool,
    integer: Integer,
    bits: Bits,
    string: []const u8,
    enumeration: Enumeration,
    record: Record,
    variant: Variant,
    vector: []const Value,
    list: []const Value,
    reference: u32,

    pub fn int(self: Value) Error!Integer {
        return switch (self) {
            .integer => |value| value,
            else => error.InvalidModel,
        };
    }
    pub fn bv(self: Value) Error!Bits {
        return switch (self) {
            .bits => |value| value,
            else => error.InvalidModel,
        };
    }
    pub fn boolValue(self: Value) Error!bool {
        return switch (self) {
            .boolean => |value| value,
            else => error.InvalidModel,
        };
    }
    pub fn text(self: Value) Error![]const u8 {
        return switch (self) {
            .string => |value| value,
            else => error.InvalidModel,
        };
    }
    pub fn field(self: Value, symbol: u32) Error!Value {
        if (self != .record) return error.InvalidModel;
        for (self.record.fields) |entry| if (entry.symbol == symbol) return entry.value;
        return error.InvalidModel;
    }
};

pub fn object(value: Node, key: []const u8) Error!Node {
    if (value != .object) return error.InvalidModel;
    return value.object.get(key) orelse error.InvalidModel;
}

pub fn indexed(value: Node, symbol: u32) Error!Node {
    var buffer: [16]u8 = undefined;
    const name = std.fmt.bufPrint(&buffer, "{d}", .{symbol}) catch unreachable;
    return object(value, name);
}

pub fn items(value: Node) Error!Array {
    return switch (value) {
        .array => |array| array,
        else => error.InvalidModel,
    };
}

pub fn text(value: Node) Error![]const u8 {
    return switch (value) {
        .string => |string| string,
        else => error.InvalidModel,
    };
}

pub fn natural(value: Node) Error!u32 {
    const result = switch (value) {
        .integer => |integer| integer,
        else => return error.InvalidModel,
    };
    return std.math.cast(u32, result) orelse error.InvalidModel;
}

pub fn address(value: Node) Error!u64 {
    return switch (value) {
        .integer => |integer| std.math.cast(u64, integer) orelse error.InvalidModel,
        .number_string => |string| std.fmt.parseInt(u64, string, 10) catch error.InvalidModel,
        else => error.InvalidModel,
    };
}

pub const Tagged = struct { name: []const u8, payload: Node };
pub fn tagged(value: Node) Error!Tagged {
    if (value == .string) return .{ .name = value.string, .payload = .null };
    if (value != .object or value.object.count() != 1) return error.InvalidModel;
    var iterator = value.object.iterator();
    const entry = iterator.next().?;
    return .{ .name = entry.key_ptr.*, .payload = entry.value_ptr.* };
}

/// Decode a value that the translator evaluated through the original model.
pub fn literal(allocator: Allocator, node: Node) Error!Value {
    const tag = try tagged(node);
    const Kind = enum { Uninitialized, Unit, Bool, Integer, Bits, String, Enum, Struct, Union, Vector, List, Reference };
    return switch (std.meta.stringToEnum(Kind, tag.name) orelse return error.InvalidModel) {
        .Uninitialized => .{ .uninitialized = tag.payload },
        .Unit => .unit,
        .Bool => if (tag.payload == .bool) .{ .boolean = tag.payload.bool } else error.InvalidModel,
        .Integer => .{ .integer = try decimal(allocator, try text(tag.payload)) },
        .Bits => try bitvector(allocator, try natural(try object(tag.payload, "width")), try decimal(allocator, try text(try object(tag.payload, "value")))),
        .String => .{ .string = try text(tag.payload) },
        .Enum => .{ .enumeration = .{ .ty = try natural(try object(tag.payload, "ty")), .member = try natural(try object(tag.payload, "member")) } },
        .Struct => blk: {
            const sources = try items(try object(tag.payload, "fields"));
            const fields = try allocator.alloc(Field, sources.len);
            for (fields, 0..) |*field, index| {
                const pair = try items(try sources.at(index));
                field.* = .{ .symbol = try natural(try pair.at(0)), .value = try literal(allocator, try pair.at(1)) };
            }
            break :blk .{ .record = .{ .ty = try natural(try object(tag.payload, "ty")), .fields = fields } };
        },
        .Union => blk: {
            const payload = try allocator.create(Value);
            payload.* = try literal(allocator, try object(tag.payload, "payload"));
            break :blk .{ .variant = .{ .ty = try natural(try object(tag.payload, "ty")), .constructor = try natural(try object(tag.payload, "constructor")), .payload = payload } };
        },
        .Vector, .List => |kind| blk: {
            const sources = try items(tag.payload);
            const entries = try allocator.alloc(Value, sources.len);
            for (entries, 0..) |*entry, index| entry.* = try literal(allocator, try sources.at(index));
            break :blk if (kind == .Vector) .{ .vector = entries } else .{ .list = entries };
        },
        .Reference => .{ .reference = try natural(tag.payload) },
    };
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

pub fn bitvector(allocator: Allocator, width: u32, value: Integer) Error!Value {
    if (width > 1_048_576) return error.Limit;
    if (width == 0) return .{ .bits = .{ .width = 0, .data = try scalar(allocator, 0) } };
    var operand = try value.toManaged(allocator);
    var result = try Managed.init(allocator);
    try result.truncate(&operand, .unsigned, width);
    return .{ .bits = .{ .width = width, .data = result.toConst() } };
}

pub fn signed(allocator: Allocator, value: Bits) Error!Integer {
    if (value.width == 0) return scalar(allocator, 0);
    var operand = try value.data.toManaged(allocator);
    var result = try Managed.init(allocator);
    try result.truncate(&operand, .signed, value.width);
    return result.toConst();
}

pub fn slice(allocator: Allocator, value: Bits, low: u32, width: u32) Error!Value {
    const end = std.math.add(u32, low, width) catch return error.InvalidModel;
    if (end > value.width) return error.InvalidModel;
    return bitvector(allocator, width, try shift(allocator, false, value.data, low));
}

pub fn mask(allocator: Allocator, width: u32) Error!Integer {
    if (width > 1_048_576) return error.Limit;
    const one = try scalar(allocator, 1);
    return arithmetic(allocator, .subtract, try shift(allocator, true, one, width), one);
}

pub fn update(allocator: Allocator, value: Bits, low: u32, replacement: Bits) Error!Value {
    const end = std.math.add(u32, low, replacement.width) catch return error.InvalidModel;
    if (end > value.width) return error.InvalidModel;
    const part = try shift(allocator, true, try mask(allocator, replacement.width), low);
    const keep = try arithmetic(allocator, .bit_xor, try mask(allocator, value.width), part);
    const cleared = try arithmetic(allocator, .bit_and, value.data, keep);
    const changed = try shift(allocator, true, replacement.data, low);
    return bitvector(allocator, value.width, try arithmetic(allocator, .bit_or, cleared, changed));
}

pub fn clone(allocator: Allocator, value: Value) Error!Value {
    return switch (value) {
        .integer => |integer| .{ .integer = (try integer.toManaged(allocator)).toConst() },
        .bits => |bits| .{ .bits = .{ .width = bits.width, .data = (try bits.data.toManaged(allocator)).toConst() } },
        .string => |string| .{ .string = try allocator.dupe(u8, string) },
        .record => |record| blk: {
            const fields = try allocator.alloc(Field, record.fields.len);
            for (record.fields, fields) |from, *to| to.* = .{ .symbol = from.symbol, .value = try clone(allocator, from.value) };
            break :blk .{ .record = .{ .ty = record.ty, .fields = fields } };
        },
        .variant => |variant| blk: {
            const payload = try allocator.create(Value);
            payload.* = try clone(allocator, variant.payload.*);
            break :blk .{ .variant = .{ .ty = variant.ty, .constructor = variant.constructor, .payload = payload } };
        },
        .vector, .list => |values| blk: {
            const copy = try allocator.alloc(Value, values.len);
            for (values, copy) |from, *to| to.* = try clone(allocator, from);
            break :blk if (value == .vector) .{ .vector = copy } else .{ .list = copy };
        },
        else => value,
    };
}

pub fn equal(left: Value, right: Value) bool {
    if (std.meta.activeTag(left) != std.meta.activeTag(right)) return false;
    return switch (left) {
        .integer => |value| value.order(right.integer) == .eq,
        .bits => |value| value.width == right.bits.width and value.data.order(right.bits.data) == .eq,
        .boolean => |value| value == right.boolean,
        .unit => true,
        .string => |value| std.mem.eql(u8, value, right.string),
        .enumeration => |value| value.ty == right.enumeration.ty and value.member == right.enumeration.member,
        .reference => |value| value == right.reference,
        .record => |value| blk: {
            if (value.ty != right.record.ty or value.fields.len != right.record.fields.len) break :blk false;
            for (value.fields) |entry| {
                const other = right.field(entry.symbol) catch break :blk false;
                if (!equal(entry.value, other)) break :blk false;
            }
            break :blk true;
        },
        .variant => |value| value.ty == right.variant.ty and value.constructor == right.variant.constructor and equal(value.payload.*, right.variant.payload.*),
        .vector, .list => |values| blk: {
            const others = if (right == .vector) right.vector else right.list;
            if (values.len != others.len) break :blk false;
            for (values, others) |a, b| if (!equal(a, b)) break :blk false;
            break :blk true;
        },
        .uninitialized => false,
    };
}
