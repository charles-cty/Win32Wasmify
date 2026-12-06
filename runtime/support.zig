//! Typed support operations. Operation selectors are compile-time parameters.
const std = @import("std");
const number = @import("number.zig");
pub const Integer = number.Integer;
pub const Allocator = std.mem.Allocator;
pub const Bits = number.Bits;
pub const literal = number.literal;
pub const Error = error{ InvalidModel, Capability, Limit, Assertion, ModelExit, ArchitecturalFault, MemoryFault, OutOfMemory, ProcessExit, DllInitFailed };
pub const Unsupported = struct {};
pub const unit: void = {};

const model_errors = [_]Error{ error.InvalidModel, error.Capability, error.Limit, error.Assertion, error.ModelExit, error.ArchitecturalFault, error.MemoryFault, error.OutOfMemory, error.ProcessExit, error.DllInitFailed };

pub fn modelStatus(failure: Error) u32 {
    inline for (model_errors, 0..) |candidate, offset| if (failure == candidate) return offset + 1;
    unreachable;
}

pub fn statusError(status: u32) Error {
    if (status == 0 or status > model_errors.len) return error.InvalidModel;
    return model_errors[status - 1];
}

fn ModelResult(comptime function: anytype) type {
    const signature = @typeInfo(@TypeOf(function)).@"fn";
    return @typeInfo(signature.params[2].type.?).pointer.child;
}

pub fn callModel(comptime function: anytype, ctx: anytype, input: anytype) Error!ModelResult(function) {
    const signature = @typeInfo(@TypeOf(function)).@"fn";
    const Arguments = @typeInfo(signature.params[1].type.?).pointer.child;
    var arguments: Arguments = undefined;
    inline for (std.meta.fields(Arguments), 0..) |field, offset| @field(arguments, field.name) = input[offset];
    var result: ModelResult(function) = undefined;
    const status = function(ctx, &arguments, &result);
    if (status != 0) return if (status <= model_errors.len) model_errors[status - 1] else error.InvalidModel;
    return result;
}

pub fn enterModel(comptime function: anytype, ctx: anytype, input: anytype, result: anytype) u32 {
    var arguments: std.meta.ArgsTuple(@TypeOf(function)) = undefined;
    arguments[0] = ctx;
    inline for (std.meta.fields(@typeInfo(@TypeOf(input)).pointer.child), 0..) |field, offset| arguments[offset + 1] = @field(input.*, field.name);
    result.* = @call(.never_inline, function, arguments) catch |failure| return modelStatus(failure);
    return 0;
}

pub fn Context(comptime State: type) type {
    const fields = std.meta.fields(State);
    return struct {
        const Self = @This();
        allocator: std.mem.Allocator,
        state: State = undefined,
        work: std.heap.ArenaAllocator,
        storage: [fields.len]std.heap.ArenaAllocator,
        dirty: [fields.len]bool = @splat(false),
        memory: @import("memory.zig").Memory,
        last_message: []const u8 = "",
        events: std.ArrayList([]const u8) = .empty,
        pub fn init(allocator: std.mem.Allocator) Self {
            var result: Self = .{ .allocator = allocator, .work = .init(allocator), .storage = undefined, .memory = .{ .allocator = allocator } };
            for (&result.storage) |*arena| arena.* = .init(allocator);
            return result;
        }
        pub fn deinit(self: *Self) void {
            self.memory.deinit();
            for (&self.storage) |*arena| arena.deinit();
            for (self.events.items) |event| self.allocator.free(event);
            self.events.deinit(self.allocator);
            self.work.deinit();
        }
        pub fn log(self: *Self, message: []const u8) Error!void {
            const owned = try self.allocator.dupe(u8, message);
            errdefer self.allocator.free(owned);
            try self.events.append(self.allocator, owned);
        }
        pub fn scalarRegister(self: *const Self, wanted: []const u8) Error!u64 {
            const model = @import("isa.zig");
            inline for (std.meta.fields(@TypeOf(model.registers))) |field| {
                const state_field = @field(model.registers, field.name);
                const T = @TypeOf(@field(self.state, state_field));
                if (@typeInfo(T) == .int and @bitSizeOf(T) <= 64) {
                    if (std.mem.eql(u8, wanted, field.name)) return @intCast(@field(self.state, state_field));
                }
            }
            return error.InvalidModel;
        }
        pub fn setScalarRegister(self: *Self, wanted: []const u8, value: u64) Error!void {
            const model = @import("isa.zig");
            inline for (std.meta.fields(@TypeOf(model.registers))) |field| {
                const state_field = @field(model.registers, field.name);
                const T = @TypeOf(@field(self.state, state_field));
                if (@typeInfo(T) == .int and @bitSizeOf(T) <= 64) {
                    if (std.mem.eql(u8, wanted, field.name)) {
                        @field(self.state, state_field) = std.math.cast(T, value) orelse return error.InvalidModel;
                        return;
                    }
                }
            }
            return error.InvalidModel;
        }
        pub fn checkException(self: *Self) Error!void {
            if (!@field(self.state, "g4")) return;
            const exception = @field(self.state, "g3");
            inline for (std.meta.fields(@TypeOf(exception))) |field| {
                if (std.meta.activeTag(exception) == @field(std.meta.Tag(@TypeOf(exception)), field.name)) {
                    if (field.type == []const u8) {
                        const message = @field(exception, field.name);
                        try self.log(message);
                        self.last_message = self.events.items[self.events.items.len - 1];
                        if (std.mem.startsWith(u8, message, "Model error: ")) return error.Capability;
                        if (std.mem.startsWith(u8, message, "Fault: ")) return error.ArchitecturalFault;
                        return error.ModelExit;
                    }
                    return error.InvalidModel;
                }
            }
            return error.InvalidModel;
        }
        pub const Checkpoint = struct {
            arena: std.heap.ArenaAllocator,
            state: State,
            pub fn deinit(self: *@This()) void {
                self.arena.deinit();
            }
        };
        pub fn checkpoint(self: *Self) Error!Checkpoint {
            var result: Checkpoint = .{ .arena = .init(self.allocator), .state = self.state };
            errdefer result.deinit();
            const model = @import("isa.zig");
            inline for (std.meta.fields(@TypeOf(model.registers))) |field| {
                const state_field = @field(model.registers, field.name);
                @field(result.state, state_field) = try clone(result.arena.allocator(), @field(self.state, state_field));
            }
            @field(result.state, "g3") = try clone(result.arena.allocator(), @field(self.state, "g3"));
            @field(result.state, "g5") = try clone(result.arena.allocator(), @field(self.state, "g5"));
            return result;
        }
        pub fn restoreCheckpoint(self: *Self, saved: *const Checkpoint) Error!void {
            const model = @import("isa.zig");
            inline for (std.meta.fields(@TypeOf(model.registers))) |field| {
                const state_field = @field(model.registers, field.name);
                @field(self.state, state_field) = @field(saved.state, state_field);
                changed(self, state_field);
            }
            @field(self.state, "g3") = @field(saved.state, "g3");
            @field(self.state, "g4") = @field(saved.state, "g4");
            @field(self.state, "g5") = @field(saved.state, "g5");
            changed(self, "g3");
            changed(self, "g4");
            changed(self, "g5");
            try commit(self, false);
        }
    };
}

pub fn changed(ctx: anytype, comptime field: []const u8) void {
    ctx.dirty[std.meta.fieldIndex(@TypeOf(ctx.state), field).?] = true;
}
pub fn changedAll(ctx: anytype) void {
    @memset(&ctx.dirty, true);
}

pub fn clone(allocator: std.mem.Allocator, value: anytype) Error!@TypeOf(value) {
    const T = @TypeOf(value);
    if (T == Integer) return (try value.toManaged(allocator)).toConst();
    return switch (@typeInfo(T)) {
        .@"struct" => |info| result: {
            var result: T = undefined;
            inline for (info.fields) |field| @field(result, field.name) = try clone(allocator, @field(value, field.name));
            break :result result;
        },
        .@"union" => |info| result: {
            inline for (info.fields) |field| if (std.meta.activeTag(value) == @field(std.meta.Tag(T), field.name)) {
                break :result @unionInit(T, field.name, try clone(allocator, @field(value, field.name)));
            };
            unreachable;
        },
        .array => result: {
            var result: T = undefined;
            for (value, &result) |from, *to| to.* = try clone(allocator, from);
            break :result result;
        },
        .pointer => |info| if (info.size == .slice) result: {
            const result = try allocator.alloc(info.child, value.len);
            for (value, result) |from, *to| to.* = try clone(allocator, from);
            break :result result;
        } else value,
        else => value,
    };
}

pub fn commit(ctx: anytype, all: bool) Error!void {
    const State = @TypeOf(ctx.state);
    const fields = std.meta.fields(State);
    var next = ctx.state;
    var storage: [fields.len]std.heap.ArenaAllocator = undefined;
    var created: [fields.len]bool = @splat(false);
    errdefer for (&storage, created) |*arena, active| if (active) arena.deinit();
    inline for (fields, 0..) |field, index| {
        if (all or ctx.dirty[index]) {
            storage[index] = .init(ctx.allocator);
            created[index] = true;
            @field(next, field.name) = try clone(storage[index].allocator(), @field(ctx.state, field.name));
        }
    }
    // Retain all changed values before releasing any borrowed old state.
    for (&ctx.storage, &storage, created) |*old, *replacement, active| if (active) {
        old.deinit();
        old.* = replacement.*;
    };
    ctx.state = next;
    @memset(&ctx.dirty, false);
    _ = ctx.work.reset(.retain_capacity);
}

pub fn integer(ctx: anytype, text: []const u8) Error!Integer {
    return number.decimal(ctx.work.allocator(), text);
}
pub fn makeBits(ctx: anytype, width: u32, value: Integer) Error!Bits {
    return number.bitvector(ctx.work.allocator(), width, value);
}

pub fn coerce(comptime T: type, ctx: anytype, value: anytype) Error!T {
    const From = @TypeOf(value);
    if (T == From) return value;
    if (T == void and From == void) return;
    if (T == Integer) {
        if (From == Bits) return value.data;
        if (@typeInfo(From) == .pointer) return number.decimal(ctx.work.allocator(), value);
        return number.scalar(ctx.work.allocator(), value);
    }
    if (@typeInfo(T) == .@"enum" and From == @TypeOf(.enum_literal)) return @field(T, @tagName(value));
    if (T == Bits) {
        if (@typeInfo(From) != .int or @typeInfo(From).int.signedness != .unsigned) @compileError("A fixed bitvector must be unsigned");
        return .{ .width = @bitSizeOf(From), .data = try number.scalar(ctx.work.allocator(), value) };
    }
    if (@typeInfo(T) == .int) {
        if (From == Integer) return value.toInt(T) catch error.InvalidModel;
        if (From == Bits) {
            if (value.width != @bitSizeOf(T)) return error.InvalidModel;
            return value.data.toInt(T) catch error.InvalidModel;
        }
        return std.math.cast(T, value) orelse error.InvalidModel;
    }
    if (@typeInfo(T) == .pointer and @typeInfo(T).pointer.size == .slice) {
        const Child = @typeInfo(T).pointer.child;
        const result = try ctx.work.allocator().alloc(Child, value.len);
        for (value, result) |from, *to| to.* = try coerce(Child, ctx, from);
        return result;
    }
    if (@typeInfo(T) == .array) {
        if (value.len != @typeInfo(T).array.len) return error.InvalidModel;
        var result: T = undefined;
        for (value, &result) |from, *to| to.* = try coerce(@typeInfo(T).array.child, ctx, from);
        return result;
    }
    if (@typeInfo(T) == .@"struct" and @typeInfo(From) == .@"struct") {
        const to_fields = std.meta.fields(T);
        const from_fields = std.meta.fields(From);
        if (to_fields.len != from_fields.len) @compileError("Incompatible model records");
        var result: T = undefined;
        inline for (to_fields, from_fields) |to, from| @field(result, to.name) = try coerce(to.type, ctx, @field(value, from.name));
        return result;
    }
    @compileError("Unsupported model type conversion from " ++ @typeName(From) ++ " to " ++ @typeName(T));
}

pub fn zero(comptime T: type, ctx: anytype) Error!T {
    if (T == Integer) return number.scalar(ctx.work.allocator(), 0);
    if (T == Bits) return .{ .width = 0, .data = try number.scalar(ctx.work.allocator(), 0) };
    return switch (@typeInfo(T)) {
        .void => {},
        .bool => false,
        .int => 0,
        .@"enum" => @enumFromInt(0),
        .pointer => |info| if (info.size == .slice) &.{} else error.Capability,
        .@"struct" => |info| result: {
            var result: T = undefined;
            inline for (info.fields) |field| @field(result, field.name) = try zero(field.type, ctx);
            break :result result;
        },
        .@"union" => |info| @unionInit(T, info.fields[0].name, try zero(info.fields[0].type, ctx)),
        .array => |info| result: {
            var result: T = undefined;
            for (&result) |*entry| entry.* = try zero(info.child, ctx);
            break :result result;
        },
        else => error.Capability,
    };
}

pub fn isVariant(value: anytype, tag: std.meta.Tag(@TypeOf(value))) Error!bool {
    return std.meta.activeTag(value) == tag;
}
pub fn unsupported(comptime T: type, ctx: anytype, name: []const u8) Error!T {
    ctx.last_message = name;
    return error.Capability;
}
fn asInteger(ctx: anytype, value: anytype) Error!Integer {
    return coerce(Integer, ctx, value);
}
fn asBits(ctx: anytype, value: anytype) Error!Bits {
    return coerce(Bits, ctx, value);
}
fn offsetIndex(value: anytype) Error!u32 {
    if (@TypeOf(value) == Integer) {
        const result = value.toInt(u32) catch return error.InvalidModel;
        if (result > 1_048_576) return error.Limit;
        return result;
    }
    return std.math.cast(u32, value) orelse error.InvalidModel;
}
pub fn equal(a: anytype, b: anytype) bool {
    const T = @TypeOf(a);
    if (T == @TypeOf(.enum_literal)) return b == a;
    if (@TypeOf(b) == @TypeOf(.enum_literal)) return a == b;
    if (T == Integer) return a.order(b) == .eq;
    if (T == Bits) return a.width == b.width and a.data.order(b.data) == .eq;
    switch (@typeInfo(T)) {
        .@"struct" => |info| {
            inline for (info.fields) |field| if (!equal(@field(a, field.name), @field(b, field.name))) return false;
            return true;
        },
        .@"union" => |info| {
            if (std.meta.activeTag(a) != std.meta.activeTag(b)) return false;
            inline for (info.fields) |field| if (std.meta.activeTag(a) == @field(std.meta.Tag(T), field.name)) {
                return equal(@field(a, field.name), @field(b, field.name));
            };
            unreachable;
        },
        .array => {
            for (a, b) |left, right| if (!equal(left, right)) return false;
            return true;
        },
        .pointer => |info| if (info.size == .slice) {
            if (a.len != b.len) return false;
            for (a, b) |left, right| if (!equal(left, right)) return false;
            return true;
        },
        else => {},
    }
    return std.meta.eql(a, b);
}

pub const Primitive = enum {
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

pub fn primitive(comptime kind: Primitive, comptime T: type, ctx: anytype, args: anytype) Error!T {
    const allocator = ctx.work.allocator();
    switch (kind) {
        .Coerce => return coerce(T, ctx, args[0]),
        .Not => return !args[0],
        .And => return args[0] and args[1],
        .Or => return args[0] or args[1],
        .EqualBool, .EqualBits, .EqualInteger => return equal(args[0], args[1]),
        .EqualString => return std.mem.eql(u8, args[0], args[1]),
        .Less, .LessEqual, .Greater, .GreaterEqual => {
            const order = (try asInteger(ctx, args[0])).order(try asInteger(ctx, args[1]));
            return switch (kind) {
                .Less => order == .lt,
                .LessEqual => order != .gt,
                .Greater => order == .gt,
                else => order != .lt,
            };
        },
        .AddInteger, .SubtractInteger, .MultiplyInteger, .DivideTruncated, .RemainderTruncated => {
            const result = try number.arithmetic(allocator, switch (kind) {
                .AddInteger => .add,
                .SubtractInteger => .subtract,
                .MultiplyInteger => .multiply,
                .DivideTruncated => .divide,
                else => .remainder,
            }, try asInteger(ctx, args[0]), try asInteger(ctx, args[1]));
            return coerce(T, ctx, result);
        },
        .NegateInteger => return coerce(T, ctx, (try asInteger(ctx, args[0])).negate()),
        .PowerOfTwo => return coerce(T, ctx, try number.shift(allocator, true, try number.scalar(allocator, 1), try offsetIndex(args[0]))),
        .ShiftLeftInteger, .ShiftRightInteger => return coerce(T, ctx, try number.shift(allocator, kind == .ShiftLeftInteger, try asInteger(ctx, args[0]), try offsetIndex(args[1]))),
        .UndefinedBool, .UndefinedNatural => return zero(T, ctx),
        .UndefinedBits, .Zeros => return coerce(T, ctx, try makeBits(ctx, try offsetIndex(args[0]), try number.scalar(allocator, 0))),
        .UndefinedVector, .VectorInitialize => {
            const count = try offsetIndex(args[0]);
            const Child = if (@typeInfo(T) == .array) @typeInfo(T).array.child else @typeInfo(T).pointer.child;
            const result = try allocator.alloc(Child, count);
            for (result) |*entry| entry.* = if (kind == .UndefinedVector) try coerce(Child, ctx, args[1]) else try zero(Child, ctx);
            return coerce(T, ctx, result);
        },
        .Length => return coerce(T, ctx, (try asBits(ctx, args[0])).width),
        .Unsigned => return coerce(T, ctx, (try asBits(ctx, args[0])).data),
        .Signed => return coerce(T, ctx, try number.signed(allocator, try asBits(ctx, args[0]))),
        .SignExtend, .ZeroExtend, .Truncate => {
            const bits = try asBits(ctx, args[0]);
            const width = try offsetIndex(args[1]);
            if (if (kind == .Truncate) width > bits.width else width < bits.width) return error.InvalidModel;
            return coerce(T, ctx, try makeBits(ctx, width, if (kind == .SignExtend) try number.signed(allocator, bits) else bits.data));
        },
        .Append => {
            const left = try asBits(ctx, args[0]);
            const right = try asBits(ctx, args[1]);
            return coerce(T, ctx, try makeBits(ctx, left.width + right.width, try number.arithmetic(allocator, .bit_or, try number.shift(allocator, true, left.data, right.width), right.data)));
        },
        .Access => {
            const offset = try offsetIndex(args[1]);
            if (@TypeOf(args[0]) == Bits or @typeInfo(@TypeOf(args[0])) == .int) return coerce(T, ctx, try number.slice(allocator, try asBits(ctx, args[0]), offset, 1));
            if (offset >= args[0].len) return error.InvalidModel;
            return coerce(T, ctx, args[0][offset]);
        },
        .Update, .VectorInitializeUpdate => {
            const offset = try offsetIndex(args[1]);
            if (offset >= args[0].len) return error.InvalidModel;
            if (@typeInfo(@TypeOf(args[0])) == .pointer) {
                const result = try allocator.dupe(@typeInfo(@TypeOf(args[0])).pointer.child, args[0]);
                result[offset] = try coerce(@TypeOf(result[offset]), ctx, args[2]);
                return coerce(T, ctx, result);
            } else {
                var result = args[0];
                result[offset] = try coerce(@TypeOf(result[offset]), ctx, args[2]);
                return coerce(T, ctx, result);
            }
        },
        .UpdateBits => return coerce(T, ctx, try number.update(allocator, try asBits(ctx, args[0]), try offsetIndex(args[1]), try asBits(ctx, args[2]))),
        .AddBitsInteger => {
            const bits = try asBits(ctx, args[0]);
            return coerce(T, ctx, try makeBits(ctx, bits.width, try number.arithmetic(allocator, .add, bits.data, try asInteger(ctx, args[1]))));
        },
        .NotBits => {
            const bits = try asBits(ctx, args[0]);
            return coerce(T, ctx, try makeBits(ctx, bits.width, try number.arithmetic(allocator, .bit_xor, try number.mask(allocator, bits.width), bits.data)));
        },
        .AndBits, .OrBits, .XorBits => {
            const a = try asBits(ctx, args[0]);
            const b = try asBits(ctx, args[1]);
            if (a.width != b.width) return error.InvalidModel;
            return coerce(T, ctx, try makeBits(ctx, a.width, try number.arithmetic(allocator, switch (kind) {
                .AndBits => .bit_and,
                .OrBits => .bit_or,
                else => .bit_xor,
            }, a.data, b.data)));
        },
        .Subrange, .UpdateSubrange => {
            const bits = try asBits(ctx, args[0]);
            const high = try offsetIndex(args[1]);
            const low = try offsetIndex(args[2]);
            if (high < low) return error.InvalidModel;
            if (kind == .Subrange) return coerce(T, ctx, try number.slice(allocator, bits, low, high - low + 1));
            const replacement = try asBits(ctx, args[3]);
            if (replacement.width != high - low + 1) return error.InvalidModel;
            return coerce(T, ctx, try number.update(allocator, bits, low, replacement));
        },
        .ShiftLeftBits, .ShiftRightBits => {
            const bits = try asBits(ctx, args[0]);
            const amount = try asInteger(ctx, args[1]);
            if (amount.orderAgainstScalar(0) == .lt) return error.InvalidModel;
            const value = if (amount.orderAgainstScalar(bits.width) != .lt) try number.scalar(allocator, 0) else try number.shift(allocator, kind == .ShiftLeftBits, bits.data, try offsetIndex(amount));
            return coerce(T, ctx, try makeBits(ctx, bits.width, value));
        },
        .Replicate => {
            const bits = try asBits(ctx, args[0]);
            const count = try offsetIndex(args[1]);
            const width = std.math.mul(u32, bits.width, count) catch return error.Limit;
            if (width > 1_048_576) return error.Limit;
            var result = try number.scalar(allocator, 0);
            for (0..count) |_| result = try number.arithmetic(allocator, .bit_or, try number.shift(allocator, true, result, bits.width), bits.data);
            return coerce(T, ctx, try makeBits(ctx, width, result));
        },
        .GetIntegerSlice => return coerce(T, ctx, try makeBits(ctx, try offsetIndex(args[0]), try number.shift(allocator, false, try asInteger(ctx, args[1]), try offsetIndex(args[2])))),
        .SetIntegerSlice => {
            const width = try offsetIndex(args[0]);
            const low = try offsetIndex(args[2]);
            const replacement = try asBits(ctx, args[3]);
            if (replacement.width != width) return error.InvalidModel;
            const mask = try number.shift(allocator, true, try number.mask(allocator, width), low);
            const keep = try number.arithmetic(allocator, .bit_xor, mask, try number.scalar(allocator, -1));
            return coerce(T, ctx, try number.arithmetic(allocator, .bit_or, try number.arithmetic(allocator, .bit_and, try asInteger(ctx, args[1]), keep), try number.shift(allocator, true, replacement.data, low)));
        },
        .ConcatString => return std.mem.concat(allocator, u8, &.{ args[0], args[1] }),
        .DecimalString => return (try asInteger(ctx, args[0])).toStringAlloc(allocator, 10, .lower),
        .BitsString => return bitsString(ctx, try asBits(ctx, args[0])),
        .PrintInteger, .PrintBits, .PrintLine => {
            const message = if (kind == .PrintLine) args[0] else try std.mem.concat(allocator, u8, &.{ args[0], if (kind == .PrintInteger) try (try asInteger(ctx, args[1])).toStringAlloc(allocator, 10, .lower) else try bitsString(ctx, try asBits(ctx, args[1])) });
            try ctx.log(message);
            return;
        },
        .ReadMemory, .AnnounceWrite, .WriteMemory => {
            const address = (try asBits(ctx, args[2])).data.toInt(u64) catch return error.InvalidModel;
            const length = try offsetIndex(args[3]);
            const width = std.math.mul(u32, length, 8) catch return error.Limit;
            if (width > 1_048_576) return error.Limit;
            if (kind == .AnnounceWrite) return;
            if (kind == .ReadMemory) {
                const read_kind = @tagName(args[0]);
                const execute = std.mem.eql(u8, read_kind, "Read_ifetch");
                if (!execute and !std.mem.eql(u8, read_kind, "Read_plain")) return error.Capability;
                const bytes = try ctx.memory.read(allocator, address, length, execute);
                var result = try number.scalar(allocator, 0);
                for (bytes, 0..) |byte, offset| result = try number.arithmetic(allocator, .bit_or, result, try number.shift(allocator, true, try number.scalar(allocator, byte), @intCast(offset * 8)));
                return coerce(T, ctx, try makeBits(ctx, width, result));
            }
            const bits = try asBits(ctx, args[4]);
            if (bits.width != width) return error.InvalidModel;
            const bytes = try allocator.alloc(u8, length);
            for (bytes, 0..) |*byte, offset| byte.* = (try number.slice(allocator, bits, @intCast(offset * 8), 8)).data.toInt(u8) catch return error.InvalidModel;
            try ctx.memory.write(address, bytes);
            return true;
        },
        .Cons => {
            const Child = @typeInfo(T).pointer.child;
            const result = try allocator.alloc(Child, args[1].len + 1);
            result[0] = try coerce(Child, ctx, args[0]);
            @memcpy(result[1..], args[1]);
            return result;
        },
        .Assert, .Assume => {
            if (!args[0]) {
                if (args.len > 1) ctx.last_message = args[1];
                return error.Assertion;
            }
            return;
        },
        .RegisterDereference => return coerce(T, ctx, args[0].*),
    }
}

fn bitsString(ctx: anytype, bits: Bits) Error![]const u8 {
    const hex = bits.width % 4 == 0;
    const digits = if (hex) bits.width / 4 else bits.width;
    const text = try bits.data.toStringAlloc(ctx.work.allocator(), if (hex) 16 else 2, .upper);
    const result = try ctx.work.allocator().alloc(u8, @max(digits, text.len) + 2);
    result[0] = '0';
    result[1] = if (hex) 'x' else 'b';
    @memset(result[2..], '0');
    @memcpy(result[result.len - text.len ..], text);
    return result;
}

pub const Operation = enum { Not, Or, And, Equal, NotEqual, LessEqual, Less, GreaterEqual, Greater, Add, Subtract, Slice, SetSlice, Signed, Unsigned, ZeroExtend, BitsNot, BitsOr, BitsXor, BitsAnd, BitsAdd, BitsSubtract, BitAccess, Concat, Head, Tail, IsEmpty };
pub fn operation(comptime kind: Operation, comptime T: type, ctx: anytype, args: anytype, comptime extra: u32) Error!T {
    const allocator = ctx.work.allocator();
    switch (kind) {
        .Not => return !args[0],
        .Or => return args[0] or args[1],
        .And => return args[0] and args[1],
        .Equal => return equal(args[0], args[1]),
        .NotEqual => return !equal(args[0], args[1]),
        .Less, .LessEqual, .Greater, .GreaterEqual => return primitive(@field(Primitive, @tagName(kind)), T, ctx, args),
        .Add, .Subtract => return primitive(if (kind == .Add) .AddInteger else .SubtractInteger, T, ctx, args),
        .Slice => return coerce(T, ctx, try number.slice(allocator, try asBits(ctx, args[0]), try offsetIndex(args[1]), extra)),
        .SetSlice => return primitive(.UpdateBits, T, ctx, args),
        .Signed => return primitive(.Signed, T, ctx, args),
        .Unsigned => return primitive(.Unsigned, T, ctx, args),
        .ZeroExtend => return primitive(.ZeroExtend, T, ctx, .{ args[0], extra }),
        .BitsNot => return primitive(.NotBits, T, ctx, args),
        .BitsOr => return primitive(.OrBits, T, ctx, args),
        .BitsXor => return primitive(.XorBits, T, ctx, args),
        .BitsAnd => return primitive(.AndBits, T, ctx, args),
        .BitsAdd, .BitsSubtract => {
            const a = try asBits(ctx, args[0]);
            const b = try asBits(ctx, args[1]);
            if (a.width != b.width) return error.InvalidModel;
            return coerce(T, ctx, try makeBits(ctx, a.width, try number.arithmetic(allocator, if (kind == .BitsAdd) .add else .subtract, a.data, b.data)));
        },
        .BitAccess => return primitive(.Access, T, ctx, args),
        .Concat => return primitive(.Append, T, ctx, args),
        .IsEmpty => return args[0].len == 0,
        .Head, .Tail => {
            if (args[0].len == 0) return error.InvalidModel;
            return coerce(T, ctx, if (kind == .Head) args[0][0] else args[0][1..]);
        },
    }
}
