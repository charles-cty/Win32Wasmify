//! Comptime value adapters for automatically generated typed model functions.
const std = @import("std");
const v = @import("value.zig");
const Program = @import("program.zig").Program;
const Memory = @import("memory.zig").Memory;
pub const Error = v.Error;
const Tag = enum { unit, boolean, integer, bits, record, string, enumeration, variant, vector, list };

pub const Entry = struct {
    call: *const fn (v.Allocator, *const Program, []const v.Value) v.Error!?v.Value,
    steps: u64,
    frames: usize,
    bit_width: u32,
};

pub const PromotionContext = struct {
    context: *anyopaque,
    read: *const fn (*anyopaque, u32) v.Error!v.Value,
    begin: *const fn (*anyopaque) v.Error!void,
    log: *const fn (*anyopaque, []const u8) v.Error!void,
};

pub const EffectContext = struct {
    allocator: v.Allocator,
    context: *anyopaque,
    memory: *Memory,
    begin: *const fn (*anyopaque) Error!void,
    write: *const fn (*anyopaque, u32, v.Value) Error!void,
    message: *const fn (*anyopaque, []const u8) Error!void,
    announcement: *const fn (*anyopaque, u64, usize) Error!void,

    pub fn commit(self: *EffectContext, comptime symbol: u32, comptime Shape: type, inputs: anytype) Error!void {
        try self.write(self.context, symbol, try encode(Shape, self.allocator, inputs, 0));
    }

    pub fn log(self: *EffectContext, text: []const u8) Error!void {
        try self.message(self.context, text);
    }

    pub fn format(self: *EffectContext, comptime parts: anytype, inputs: anytype) Error!void {
        var result: std.ArrayList(u8) = .empty;
        comptime var offset: usize = 0;
        inline for (parts) |Shape| {
            const value = try encode(Shape, self.allocator, inputs, offset);
            const part = switch (Shape.tag) {
                .string => value.string,
                .integer => try value.integer.toStringAlloc(self.allocator, 10, .lower),
                .bits => try @import("primitive.zig").bitsString(self.allocator, value.bits),
                else => @compileError("Unsupported diagnostic format"),
            };
            try result.appendSlice(self.allocator, part);
            offset += Shape.leaves;
        }
        try self.log(result.items);
    }

    pub fn announce(self: *EffectContext, address: u64, length: usize) Error!void {
        try self.announcement(self.context, address, length);
    }

    pub fn readBits(self: *EffectContext, comptime width: u32, address: u64, execute: bool) Error!std.meta.Int(.unsigned, @max(width, 1)) {
        if (width % 8 != 0) @compileError("Memory reads require a byte width");
        const Result = std.meta.Int(.unsigned, @max(width, 1));
        var bytes: [width / 8]u8 = undefined;
        try self.memory.readInto(address, &bytes, execute);
        var result: Result = 0;
        for (bytes, 0..) |byte, index| result |= @as(Result, byte) << @intCast(index * 8);
        return result;
    }

    pub fn writeBits(self: *EffectContext, comptime width: u32, address: u64, bit_value: anytype) Error!void {
        if (width % 8 != 0) @compileError("Memory writes require a byte width");
        if (comptime width == 0) return self.memory.write(address, &.{});
        var bytes: [width / 8]u8 = undefined;
        for (&bytes, 0..) |*byte, index| byte.* = @truncate(bit_value >> @intCast(index * 8));
        try self.memory.write(address, &bytes);
    }
};

pub fn StateEntry(comptime Bank: type) type {
    return struct {
        address: u64,
        key: []const u8,
        inputs: []const u32,
        call: ?*const fn (v.Allocator, *const Program, []const v.Value) v.Error!?StateResult,
        effect: ?*const fn (v.Allocator, *const Program, []const v.Value, EffectContext) Error!bool,
        promote: *const fn (*Bank, PromotionContext) v.Error!bool,
        steps: u64,
        frames: usize,
        bit_width: u32,
    };
}

pub const Diagnostic = struct { enabled: bool, message: []const u8 };
pub const StateResult = struct { writes: []const v.Field, events: []const Diagnostic };

pub fn instructionSet(comptime functions: anytype) type {
    return struct {
        pub const Promotion = RegisterBank(registers(functions));
        pub const instructions = stateTable(functions, Promotion);
    };
}

fn stateTable(comptime functions: anytype, comptime Bank: type) [functions.len]StateEntry(Bank) {
    @setEvalBranchQuota(1_000_000);
    var result: [functions.len]StateEntry(Bank) = undefined;
    for (functions, 0..) |function, index| result[index] = .{
        .address = function.address,
        .key = function.key,
        .inputs = StateAdapter(function).symbols[0..],
        .call = if (function.effectful) null else StateAdapter(function).call,
        .effect = if (function.effectful) EffectAdapter(function).call else null,
        .promote = PromotedAdapter(function, Bank).call,
        .steps = function.steps,
        .frames = function.frames,
        .bit_width = function.bit_width,
    };
    return result;
}

fn EffectAdapter(comptime function: anytype) type {
    return struct {
        fn call(allocator: v.Allocator, program: *const Program, arguments: []const v.Value, source: EffectContext) Error!bool {
            if (arguments.len != function.parameters.len) return error.InvalidModel;
            var context = source;
            var inputs: std.meta.ArgsTuple(@TypeOf(function.function)) = undefined;
            inputs[0] = &context;
            comptime var offset: usize = 1;
            inline for (function.parameters, 0..) |parameter, index| {
                const value = try program.coerce(allocator, arguments[index], try program.auxiliary("global_types", parameter[0]));
                if (!decode(parameter[1], value, &inputs, offset)) return false;
                offset += parameter[1].leaves;
            }
            if (comptime function.guarded) {
                var guard_inputs: std.meta.ArgsTuple(@TypeOf(function.guard)) = undefined;
                inline for (0..guard_inputs.len) |index| guard_inputs[index] = inputs[index + 1];
                if (!@call(.auto, function.guard, guard_inputs)[0]) return false;
            }
            try context.begin(context.context);
            try @call(.auto, function.function, inputs);
            return true;
        }
    };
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
            if (comptime function.guarded) {
                if (!@call(.auto, function.guard, inputs)[0]) return null;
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

fn promotable(comptime Shape: type) bool {
    return switch (Shape.tag) {
        .unit, .boolean, .integer, .bits => true,
        .record => blk: {
            for (Shape.fields) |field| if (!promotable(field[1])) break :blk false;
            break :blk true;
        },
        else => false,
    };
}

const Register = struct { symbol: u32, Shape: type };

fn registerCount(comptime functions: anytype) usize {
    @setEvalBranchQuota(1_000_000);
    comptime var capacity = 0;
    for (functions) |function| capacity += function.parameters.len + function.results.len;
    var symbols: [capacity]u32 = undefined;
    var count: usize = 0;
    for (functions) |function| {
        for (.{ function.parameters, function.results }) |fields| for (fields) |field| {
            if (!promotable(field[1])) continue;
            if (std.mem.indexOfScalar(u32, symbols[0..count], field[0]) != null) continue;
            symbols[count] = field[0];
            count += 1;
        };
    }
    return count;
}

fn registers(comptime functions: anytype) [registerCount(functions)]Register {
    @setEvalBranchQuota(1_000_000);
    var result: [registerCount(functions)]Register = undefined;
    var count: usize = 0;
    for (functions) |function| {
        for (.{ function.parameters, function.results }) |fields| for (fields) |field| {
            if (!promotable(field[1])) continue;
            var exists = false;
            for (result[0..count]) |entry| if (entry.symbol == field[0]) {
                exists = true;
                break;
            };
            if (!exists) {
                result[count] = .{ .symbol = field[0], .Shape = field[1] };
                count += 1;
            }
        };
    }
    return result;
}

fn leafTypes(comptime Shape: type) [Shape.leaves]type {
    var result: [Shape.leaves]type = undefined;
    switch (Shape.tag) {
        .unit => {},
        .boolean => result[0] = bool,
        .integer => result[0] = i64,
        .bits => result[0] = std.meta.Int(.unsigned, Shape.width),
        .record => {
            var offset: usize = 0;
            for (Shape.fields) |field| {
                for (leafTypes(field[1])) |Leaf| {
                    result[offset] = Leaf;
                    offset += 1;
                }
            }
        },
        else => @compileError("Register promotion requires a finite shape"),
    }
    return result;
}

fn Slot(comptime Shape: type) type {
    return struct {
        value: std.meta.Tuple(&leafTypes(Shape)) = undefined,
        valid: bool = false,
        dirty: bool = false,
    };
}

fn RegisterBank(comptime entries: anytype) type {
    const Types = blk: {
        var result: [entries.len]type = undefined;
        for (entries, 0..) |entry, index| result[index] = Slot(entry.Shape);
        break :blk result;
    };
    return struct {
        const Self = @This();
        slots: std.meta.Tuple(&Types) = initial: {
            var initial: std.meta.Tuple(&Types) = undefined;
            for (Types, 0..) |_, index| initial[index] = .{};
            break :initial initial;
        },

        pub fn accepts(comptime symbol: u32, comptime Shape: type) bool {
            for (entries) |entry| if (entry.symbol == symbol) return entry.Shape == Shape;
            return false;
        }

        fn indexOf(comptime symbol: u32) usize {
            for (entries, 0..) |entry, index| if (entry.symbol == symbol) return index;
            @compileError("Promoted symbol is missing from its register bank");
        }

        pub fn invalidate(self: *Self) void {
            inline for (0..entries.len) |index| self.slots[index] = .{};
        }

        pub fn hasWrites(self: *const Self) bool {
            inline for (0..entries.len) |index| if (self.slots[index].dirty) return true;
            return false;
        }

        pub fn saved(self: *Self) void {
            inline for (0..entries.len) |index| self.slots[index].dirty = false;
        }

        pub fn materialize(self: *const Self, allocator: v.Allocator) v.Error![]const v.Field {
            var result: std.ArrayList(v.Field) = .empty;
            inline for (entries, 0..) |entry, index| {
                const slot = &self.slots[index];
                if (slot.dirty) try result.append(allocator, .{
                    .symbol = entry.symbol,
                    .value = try encode(entry.Shape, allocator, slot.value, 0),
                });
            }
            return result.items;
        }

        pub fn matches(self: *const Self, symbol: u32, value: v.Value) ?bool {
            inline for (entries, 0..) |entry, index| {
                const slot = &self.slots[index];
                if (symbol == entry.symbol and slot.valid) {
                    var expected: @TypeOf(slot.value) = undefined;
                    if (!decode(entry.Shape, value, &expected, 0)) return false;
                    return std.meta.eql(expected, slot.value);
                }
            }
            return null;
        }

        pub fn scalar(self: *const Self, symbol: u32) v.Error!?u64 {
            inline for (entries, 0..) |entry, index| {
                const slot = &self.slots[index];
                if (symbol == entry.symbol and slot.valid) {
                    if (comptime entry.Shape.tag == .bits) {
                        return std.math.cast(u64, slot.value[0]) orelse error.InvalidModel;
                    } else return error.InvalidModel;
                }
            }
            return null;
        }

        fn load(self: *Self, comptime symbol: u32, comptime Shape: type, context: PromotionContext, output: anytype, comptime offset: usize) v.Error!bool {
            const slot = &self.slots[comptime indexOf(symbol)];
            if (!slot.valid) {
                const source = try context.read(context.context, symbol);
                if (!decode(Shape, source, &slot.value, 0)) return false;
                slot.valid = true;
            }
            inline for (0..Shape.leaves) |leaf| {
                const Destination = @TypeOf(output.*[offset + leaf]);
                if (comptime Destination == bool) {
                    output.*[offset + leaf] = slot.value[leaf];
                } else output.*[offset + leaf] = std.math.cast(Destination, slot.value[leaf]) orelse return false;
            }
            return true;
        }

        fn ValueType(comptime symbol: u32) type {
            return @FieldType(Types[indexOf(symbol)], "value");
        }

        fn convert(comptime symbol: u32, input: anytype, comptime offset: usize) ?ValueType(symbol) {
            var output: ValueType(symbol) = undefined;
            inline for (0..output.len) |leaf| {
                const Destination = @TypeOf(output[leaf]);
                if (comptime Destination == bool) {
                    output[leaf] = input[offset + leaf];
                } else output[leaf] = std.math.cast(Destination, input[offset + leaf]) orelse return null;
            }
            return output;
        }

        fn store(self: *Self, comptime symbol: u32, value: anytype) void {
            self.slots[comptime indexOf(symbol)] = .{ .value = value, .valid = true, .dirty = true };
        }
    };
}

fn PromotedAdapter(comptime function: anytype, comptime Bank: type) type {
    return struct {
        const supported = supported: {
            if (function.effectful) break :supported false;
            for (.{ function.parameters, function.results }) |fields| for (fields) |field| {
                if (!Bank.accepts(field[0], field[1])) break :supported false;
            };
            break :supported true;
        };
        fn call(bank: *Bank, context: PromotionContext) v.Error!bool {
            if (comptime !supported) return false;
            var inputs: std.meta.ArgsTuple(@TypeOf(function.function)) = undefined;
            comptime var offset: usize = 0;
            inline for (function.parameters) |parameter| {
                if (!try bank.load(parameter[0], parameter[1], context, &inputs, offset)) return false;
                offset += parameter[1].leaves;
            }
            if (comptime function.guarded) {
                if (!@call(.auto, function.guard, inputs)[0]) return false;
            }
            const outputs = @call(.auto, function.function, inputs);
            const ResultTypes = comptime result: {
                var result: [function.results.len]type = undefined;
                for (function.results, 0..) |field, index| result[index] = Bank.ValueType(field[0]);
                break :result result;
            };
            var writes: std.meta.Tuple(&ResultTypes) = undefined;
            comptime var next: usize = 0;
            inline for (function.results, 0..) |field, index| {
                writes[index] = Bank.convert(field[0], outputs, next) orelse return false;
                next += field[1].leaves;
            }
            // No architectural writes occur until every result fits the bank.
            try context.begin(context.context);
            inline for (function.events) |message| {
                if (outputs[next]) try context.log(context.context, message);
                next += 1;
            }
            inline for (function.results, 0..) |field, index| bank.store(field[0], writes[index]);
            return true;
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
