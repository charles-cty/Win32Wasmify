const std = @import("std");
pub const values = @import("value.zig");
const Value = values.Value;
const Node = values.Node;
const Error = values.Error;
const Allocator = values.Allocator;
const object = values.object;
const items = values.items;
const natural = values.natural;
const tagged = values.tagged;

pub const Program = struct {
    archive: Node,
    model: Node,

    pub fn init(allocator: Allocator, data: []const u8) !Program {
        _ = allocator;
        const archive = try @import("data.zig").root(data);
        if (try natural(try object(archive, "schema")) != 2) return error.InvalidModel;
        return .{ .archive = archive, .model = try object(archive, "program") };
    }

    pub fn get(self: *const Program, table: []const u8, symbol: u32) Error!Node {
        return values.indexed(try object(self.model, table), symbol);
    }

    pub fn auxiliary(self: *const Program, table: []const u8, symbol: u32) Error!Node {
        return values.indexed(try object(self.archive, table), symbol);
    }

    pub fn name(self: *const Program, symbol: u32) Error![]const u8 {
        const names = try items(try object(self.archive, "decoded_names"));
        if (symbol >= names.len) return error.InvalidModel;
        return values.text(try names.at(symbol));
    }

    pub fn find(self: *const Program, wanted: []const u8) Error!u32 {
        const names = try items(try object(self.archive, "decoded_names"));
        for (0..names.len) |index| if (std.mem.eql(u8, try values.text(try names.at(index)), wanted)) return @intCast(index);
        return error.Capability;
    }

    pub fn zero(self: *const Program, allocator: Allocator, ty: Node) Error!Value {
        const tag = try tagged(ty);
        const Kind = enum { Integer, MachineInteger, Bits, DynamicBits, Unit, Bool, String, Struct, Union, Enum, Vector, FixedVector, List };
        const kind = std.meta.stringToEnum(Kind, tag.name) orelse return error.Capability;
        return switch (kind) {
            .Integer, .MachineInteger => .{ .integer = try values.scalar(allocator, 0) },
            .Bits => try values.bitvector(allocator, try natural(tag.payload), try values.scalar(allocator, 0)),
            .DynamicBits => try values.bitvector(allocator, 0, try values.scalar(allocator, 0)),
            .Unit => .unit,
            .Bool => .{ .boolean = false },
            .String => .{ .string = "" },
            .Struct => blk: {
                const id = try natural(tag.payload);
                const types = try items(try self.get("structs", id));
                const fields = try allocator.alloc(values.Field, types.len);
                for (fields, 0..) |*field, index| {
                    const pair = try items(try types.at(index));
                    field.* = .{ .symbol = try natural((try pair.at(0))), .value = try self.zero(allocator, (try pair.at(1))) };
                }
                break :blk .{ .record = .{ .ty = id, .fields = fields } };
            },
            .Union => blk: {
                const id = try natural(tag.payload);
                const constructors = try items(try self.get("unions", id));
                if (constructors.len == 0) return error.InvalidModel;
                const first = try items(try constructors.at(0));
                const payload = try allocator.create(Value);
                payload.* = try self.zero(allocator, (try first.at(1)));
                break :blk .{ .variant = .{ .ty = id, .constructor = try natural((try first.at(0))), .payload = payload } };
            },
            .Enum => blk: {
                const id = try natural(tag.payload);
                const members = try items(try self.get("enums", id));
                if (members.len == 0) return error.InvalidModel;
                break :blk .{ .enumeration = .{ .ty = id, .member = try natural(try members.at(0)) } };
            },
            .Vector => .{ .vector = &.{} },
            .FixedVector => blk: {
                const pair = try items(tag.payload);
                const length = try natural((try pair.at(0)));
                if (length > 1_048_576) return error.Limit;
                const vector = try allocator.alloc(Value, length);
                for (vector) |*entry| entry.* = try self.zero(allocator, (try pair.at(1)));
                break :blk .{ .vector = vector };
            },
            .List => .{ .list = &.{} },
        };
    }

    pub fn coerce(self: *const Program, allocator: Allocator, value: Value, ty: Node) Error!Value {
        if (try self.accepts(&value, ty)) return value;
        const tag = try tagged(ty);
        const Kind = enum { Struct, Vector, FixedVector, List };
        const kind = std.meta.stringToEnum(Kind, tag.name) orelse return error.InvalidModel;
        switch (kind) {
            .Struct => {
                const destination = try natural(tag.payload);
                const from = try items(try self.get("tuple_fields", value.record.ty));
                const to = try items(try self.get("tuple_fields", destination));
                if (from.len != to.len) return error.InvalidModel;
                const fields = try allocator.alloc(values.Field, to.len);
                for (fields, 0..) |*field, index| {
                    const source = try from.at(index);
                    const target = try to.at(index);
                    const symbol = try natural(target);
                    field.* = .{ .symbol = symbol, .value = try self.coerce(allocator, try value.field(try natural(source)), try self.fieldType(destination, symbol)) };
                }
                return .{ .record = .{ .ty = destination, .fields = fields } };
            },
            .Vector, .FixedVector, .List => {
                const list = if (kind == .List) blk: {
                    if (value != .list) return error.InvalidModel;
                    break :blk value.list;
                } else blk: {
                    if (value != .vector) return error.InvalidModel;
                    break :blk value.vector;
                };
                const element = if (kind == .FixedVector) blk: {
                    const pair = try items(tag.payload);
                    if (list.len != try natural((try pair.at(0)))) return error.InvalidModel;
                    break :blk (try pair.at(1));
                } else tag.payload;
                const result = try allocator.alloc(Value, list.len);
                for (list, result) |from, *to| to.* = try self.coerce(allocator, from, element);
                return if (kind == .List) .{ .list = result } else .{ .vector = result };
            },
        }
    }

    // Most coercions only check a type. Keep immutable aggregates in their
    // existing storage; allocate only when tuple field identities must change.
    fn accepts(self: *const Program, value: *const Value, ty: Node) Error!bool {
        if (value.* == .uninitialized) {
            if (!sameType(value.uninitialized, ty)) return error.InvalidModel;
            return true;
        }
        const tag = try tagged(ty);
        const Kind = enum { Integer, MachineInteger, Bits, DynamicBits, Unit, Bool, String, Struct, Union, Enum, Vector, FixedVector, List, Reference };
        const kind = std.meta.stringToEnum(Kind, tag.name) orelse return error.Capability;
        switch (kind) {
            .Integer, .MachineInteger => {
                if (value.* != .integer) return error.InvalidModel;
                if (kind == .MachineInteger) _ = value.integer.toInt(i64) catch return error.InvalidModel;
            },
            .Bits, .DynamicBits => {
                if (value.* != .bits) return error.InvalidModel;
                if (kind == .Bits and value.bits.width != try natural(tag.payload)) return error.InvalidModel;
            },
            .Unit => if (value.* != .unit) return error.InvalidModel,
            .Bool => if (value.* != .boolean) return error.InvalidModel,
            .String => if (value.* != .string) return error.InvalidModel,
            .Reference => if (value.* != .reference) return error.InvalidModel,
            .Enum => if (value.* != .enumeration or value.enumeration.ty != try natural(tag.payload)) return error.InvalidModel,
            .Union => if (value.* != .variant or value.variant.ty != try natural(tag.payload)) return error.InvalidModel,
            .Struct => {
                if (value.* != .record) return error.InvalidModel;
                return value.record.ty == try natural(tag.payload);
            },
            .Vector, .FixedVector, .List => {
                const list = if (kind == .List) blk: {
                    if (value.* != .list) return error.InvalidModel;
                    break :blk value.list;
                } else blk: {
                    if (value.* != .vector) return error.InvalidModel;
                    break :blk value.vector;
                };
                const element = if (kind == .FixedVector) blk: {
                    const pair = try items(tag.payload);
                    if (list.len != try natural(try pair.at(0))) return error.InvalidModel;
                    break :blk try pair.at(1);
                } else tag.payload;
                for (list) |*entry| if (!try self.accepts(entry, element)) return false;
            },
        }
        return true;
    }

    pub fn fieldType(self: *const Program, record: u32, field: u32) Error!Node {
        const fields = try items(try self.get("structs", record));
        for (0..fields.len) |index| {
            const pair = try items(try fields.at(index));
            if (try natural((try pair.at(0))) == field) return (try pair.at(1));
        }
        return error.InvalidModel;
    }
};

fn sameType(left: Node, right: Node) bool {
    if (std.meta.activeTag(left) != std.meta.activeTag(right)) return false;
    return switch (left) {
        .string => |value| std.mem.eql(u8, value, right.string),
        .integer => |value| value == right.integer,
        .array => |array| blk: {
            if (array.len != right.array.len) break :blk false;
            for (0..array.len) |index| {
                const a = array.at(index) catch break :blk false;
                const b = right.array.at(index) catch break :blk false;
                if (!sameType(a, b)) break :blk false;
            }
            break :blk true;
        },
        .object => |map| blk: {
            if (map.count() != right.object.count()) break :blk false;
            var iterator = map.iterator();
            while (iterator.next()) |entry| {
                const other = right.object.get(entry.key_ptr.*) orelse break :blk false;
                if (!sameType(entry.value_ptr.*, other)) break :blk false;
            }
            break :blk true;
        },
        else => false,
    };
}
