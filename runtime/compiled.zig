//! Comptime value adapters for automatically generated typed model functions.
const std = @import("std");
const v = @import("value.zig");
const Program = @import("program.zig").Program;
const Tag = enum { unit, boolean, integer, bits, record };

pub const Entry = struct {
    call: *const fn (v.Allocator, *const Program, []const v.Value) v.Error!?v.Value,
    steps: u64,
    frames: usize,
    bit_width: u32,
};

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
    };
}
