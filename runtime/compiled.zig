//! Comptime value adapters for automatically generated typed model functions.
const std = @import("std");
const v = @import("value.zig");
const Program = @import("program.zig").Program;
const Tag = enum { unit, boolean, integer, bits, record, string, enumeration, variant, vector, list };

pub const Entry = struct {
    call: *const fn (v.Allocator, *const Program, []const v.Value) v.Error!?v.Value,
    steps: u64,
    frames: usize,
    bit_width: u32,
};

pub const StateEntry = struct {
    address: u64,
    key: []const u8,
    inputs: []const u32,
    call: *const fn (v.Allocator, *const Program, []const v.Value) v.Error!?StateResult,
    steps: u64,
    frames: usize,
    bit_width: u32,
};

pub const Diagnostic = struct { enabled: bool, message: []const u8 };
pub const StateResult = struct { writes: []const v.Field, events: []const Diagnostic };

pub fn stateTable(comptime functions: anytype) [functions.len]StateEntry {
    var result: [functions.len]StateEntry = undefined;
    for (functions, 0..) |function, index| result[index] = .{
        .address = function.address,
        .key = function.key,
        .inputs = StateAdapter(function).symbols[0..],
        .call = StateAdapter(function).call,
        .steps = function.steps,
        .frames = function.frames,
        .bit_width = function.bit_width,
    };
    return result;
}

fn StateAdapter(comptime function: anytype) type {
    return struct {
        const symbols: [function.parameters.len]u32 = symbols: {
            var result: [function.parameters.len]u32 = undefined;
            for (function.parameters, 0..) |parameter, index| result[index] = parameter[0];
            break :symbols result;
        };
        fn call(allocator: v.Allocator, program: *const Program, arguments: []const v.Value) v.Error!?StateResult {
            if (arguments.len != function.parameters.len) return error.InvalidModel;
            var inputs: std.meta.ArgsTuple(@TypeOf(function.function)) = undefined;
            comptime var offset: usize = 0;
            inline for (function.parameters, 0..) |parameter, index| {
                const value = try program.coerce(allocator, arguments[index], try program.auxiliary("global_types", parameter[0]));
                if (!decode(parameter[1], value, &inputs, offset)) return null;
                offset += parameter[1].leaves;
            }
            const outputs = @call(.auto, function.function, inputs);
            const writes = try allocator.alloc(v.Field, function.results.len);
            comptime var next: usize = 0;
            inline for (function.results, 0..) |result, index| {
                writes[index] = .{ .symbol = result[0], .value = try encode(result[1], allocator, outputs, next) };
                next += result[1].leaves;
            }
            const events = try allocator.alloc(Diagnostic, function.events.len);
            inline for (function.events, 0..) |message, index| {
                events[index] = .{ .enabled = outputs[next], .message = message };
                next += 1;
            }
            return .{ .writes = writes, .events = events };
        }
    };
}

pub fn string(comptime text_: []const u8) type {
    return struct {
        const tag: Tag = .string;
        const leaves: usize = 0;
        const text = text_;
    };
}
pub fn enumeration(comptime ty_: u32, comptime member_: u32) type {
    return struct {
        const tag: Tag = .enumeration;
        const leaves: usize = 0;
        const ty = ty_;
        const member = member_;
    };
}
pub fn variant(comptime ty_: u32, comptime constructor_: u32, comptime Payload: type) type {
    return struct {
        const tag: Tag = .variant;
        const leaves = Payload.leaves;
        const ty = ty_;
        const constructor = constructor_;
        const payload = Payload;
    };
}
pub fn vector(comptime children_: anytype) type {
    return sequence(.vector, children_);
}
pub fn list(comptime children_: anytype) type {
    return sequence(.list, children_);
}
fn sequence(comptime kind: Tag, comptime children_: anytype) type {
    return struct {
        const tag = kind;
        const children = children_;
        const leaves: usize = count: {
            var count: usize = 0;
            for (children_) |child| count += child.leaves;
            break :count count;
        };
    };
}

fn scalar(comptime kind: Tag) type {
    return struct {
        const tag = kind;
        const leaves: usize = if (kind == .unit) 0 else 1;
    };
}
pub fn unit() type {
    return scalar(.unit);
}
pub fn boolean() type {
    return scalar(.boolean);
}
pub fn integer() type {
    return scalar(.integer);
}
pub fn bits(comptime width_: u32) type {
    return struct {
        const tag: Tag = .bits;
        const leaves: usize = 1;
        const width = width_;
    };
}
pub fn record(comptime symbol_: u32, comptime fields_: anytype) type {
    return struct {
        const tag: Tag = .record;
        const symbol = symbol_;
        const fields = fields_;
        const leaves: usize = count: {
            var total: usize = 0;
            for (fields_) |field| total += field[1].leaves;
            break :count total;
        };
    };
}

/// Use a direct symbol lookup. Each entry has its own statically typed adapter.
pub fn table(comptime length: usize, comptime functions: anytype) [length]?Entry {
    @setEvalBranchQuota(1_000_000);
    var result: [length]?Entry = @splat(null);
    for (functions) |function| {
        result[function.symbol] = .{
            .call = Adapter(function).call,
            .steps = function.steps,
            .frames = function.frames,
            .bit_width = function.bit_width,
        };
    }
    return result;
}

fn Adapter(comptime function: anytype) type {
    return struct {
        fn call(allocator: v.Allocator, program: *const Program, arguments: []const v.Value) v.Error!?v.Value {
            if (arguments.len != function.parameters.len) return error.InvalidModel;
            const signature = try program.get("signatures", function.symbol);
            const types = try v.items(try v.object(signature, "parameters"));
            var inputs: std.meta.ArgsTuple(@TypeOf(function.function)) = undefined;
            comptime var offset: usize = 0;
            inline for (function.parameters, 0..) |Shape, index| {
                const value = try program.coerce(allocator, arguments[index], try types.at(index));
                if (!decode(Shape, value, &inputs, offset)) return null;
                offset += Shape.leaves;
            }
            const outputs = @call(.auto, function.function, inputs);
            return try encode(function.result, allocator, outputs, 0);
        }
    };
}

// Uninitialized or differently shaped inputs retain the generic call. A
// generated function can have an unused input which the model never reads.
fn decode(comptime Shape: type, value: v.Value, output: anytype, comptime offset: usize) bool {
    switch (Shape.tag) {
        .unit => return value == .unit,
        .boolean => {
            if (value != .boolean) return false;
            output.*[offset] = value.boolean;
        },
        .integer => {
            if (value != .integer) return false;
            output.*[offset] = value.integer.toInt(@TypeOf(output.*[offset])) catch return false;
        },
        .bits => {
            if (value != .bits or value.bits.width != Shape.width) return false;
            output.*[offset] = value.bits.data.toInt(@TypeOf(output.*[offset])) catch return false;
        },
        .record => {
            if (value != .record or value.record.ty != Shape.symbol) return false;
            comptime var next = offset;
            inline for (Shape.fields) |field| {
                if (!decode(field[1], value.field(field[0]) catch return false, output, next)) return false;
                next += field[1].leaves;
            }
        },
        else => return false,
    }
    return true;
}

fn encode(comptime Shape: type, allocator: v.Allocator, input: anytype, comptime offset: usize) v.Error!v.Value {
    return switch (Shape.tag) {
        .unit => .unit,
        .boolean => .{ .boolean = input[offset] },
        .integer => .{ .integer = try v.scalar(allocator, input[offset]) },
        .bits => .{ .bits = .{ .width = Shape.width, .data = try v.scalar(allocator, input[offset]) } },
        .record => blk: {
            const fields = try allocator.alloc(v.Field, Shape.fields.len);
            comptime var next = offset;
            inline for (Shape.fields, 0..) |field, index| {
                fields[index] = .{ .symbol = field[0], .value = try encode(field[1], allocator, input, next) };
                next += field[1].leaves;
            }
            break :blk .{ .record = .{ .ty = Shape.symbol, .fields = fields } };
        },
        .string => .{ .string = Shape.text },
        .enumeration => .{ .enumeration = .{ .ty = Shape.ty, .member = Shape.member } },
        .variant => blk: {
            const payload = try allocator.create(v.Value);
            payload.* = try encode(Shape.payload, allocator, input, offset);
            break :blk .{ .variant = .{ .ty = Shape.ty, .constructor = Shape.constructor, .payload = payload } };
        },
        .vector, .list => blk: {
            const entries = try allocator.alloc(v.Value, Shape.children.len);
            comptime var next = offset;
            inline for (Shape.children, 0..) |Child, index| {
                entries[index] = try encode(Child, allocator, input, next);
                next += Child.leaves;
            }
            break :blk if (Shape.tag == .vector) .{ .vector = entries } else .{ .list = entries };
        },
    };
}
