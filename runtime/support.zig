//! Typed support operations. Operation selectors are compile-time parameters.
const std = @import("std");
const number = @import("number.zig");
pub const Integer = number.Integer;
pub const Allocator = std.mem.Allocator;
pub const Bits = number.Bits;
pub const literal = number.literal;
pub const Error = error{ InvalidModel, Capability, Limit, Assertion, ModelExit, ArchitecturalFault, MemoryFault, OutOfMemory, ProcessExit, DllInitFailed, ContextTransfer, ThreadExit };
pub const Unsupported = struct {};
pub const unit: void = {};

// Keep this layout equal to wani_crt_float_state in the WANI SDK.
pub const FloatState = extern struct {
    x87_control: u32 = 0x27f,
    x87_status: u32 = 0,
    mxcsr: u32 = 0x1f80,
    address_bits: u32 = 64,
};

const model_errors = [_]Error{ error.InvalidModel, error.Capability, error.Limit, error.Assertion, error.ModelExit, error.ArchitecturalFault, error.MemoryFault, error.OutOfMemory, error.ProcessExit, error.DllInitFailed, error.ContextTransfer, error.ThreadExit };

pub fn modelStatus(failure: Error) u32 {
    inline for (model_errors, 0..) |candidate, offset| if (failure == candidate) return offset + 1;
    unreachable;
}

pub fn statusError(status: u32) Error {
    if (status == 0 or status > model_errors.len) return error.InvalidModel;
    return model_errors[status - 1];
}

pub const EntryCache = struct {
    const Way = struct { pc: u64 = 0, slot: u32 = 0 };
    sets: [64][4]Way = @splat(@splat(.{})),

    pub fn bucket(self: *EntryCache, pc: u64) *[4]Way {
        return &self.sets[@as(usize, @intCast((pc ^ (pc >> 12)) & 63))];
    }
    pub fn promote(self: *EntryCache, pc: u64, slot: u32) void {
        const ways = self.bucket(pc);
        var i: usize = 0;
        while (i < ways.len - 1 and (ways[i].slot != slot or ways[i].pc != pc)) i += 1;
        while (i > 0) : (i -= 1) ways[i] = ways[i - 1];
        ways[0] = .{ .pc = pc, .slot = slot };
    }
};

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
        // Callbacks retain hardware side effects; register checkpoints do not
        // roll this thread state back. Each new machine starts with defaults.
        floating: FloatState = .{},
        entry_cache: EntryCache = .{},
        last_message: []const u8 = "",
        fault_reason: ?FaultReason = null,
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
            if (comptime !@import("semantics.zig").trace_enabled) return;
            _ = try self.record(message);
        }
        fn record(self: *Self, message: []const u8) Error![]const u8 {
            const owned = try self.allocator.dupe(u8, message);
            errdefer self.allocator.free(owned);
            try self.events.append(self.allocator, owned);
            return owned;
        }
        pub fn scalarRegister(self: *const Self, wanted: []const u8) Error!u64 {
            const model = @import("semantics.zig");
            inline for (std.meta.fields(@TypeOf(model.registers))) |field| {
                const state_field = @field(model.registers, field.name);
                const T = @TypeOf(@field(self.state, state_field));
                if (@typeInfo(T) == .int and @bitSizeOf(T) <= 64) {
                    if (std.mem.eql(u8, wanted, field.name)) return @intCast(@field(self.state, state_field));
                } else if (@typeInfo(T) == .@"struct") {
                    const members = std.meta.fields(T);
                    if (comptime members.len == 1 and @typeInfo(members[0].type) == .int and @bitSizeOf(members[0].type) <= 64) {
                        if (std.mem.eql(u8, wanted, field.name)) return @intCast(@field(@field(self.state, state_field), members[0].name));
                    }
                }
            }
            return error.InvalidModel;
        }
        pub fn setScalarRegister(self: *Self, wanted: []const u8, value: u64) Error!void {
            const model = @import("semantics.zig");
            inline for (std.meta.fields(@TypeOf(model.registers))) |field| {
                const state_field = @field(model.registers, field.name);
                const T = @TypeOf(@field(self.state, state_field));
                if (@typeInfo(T) == .int and @bitSizeOf(T) <= 64) {
                    if (std.mem.eql(u8, wanted, field.name)) {
                        @field(self.state, state_field) = std.math.cast(T, value) orelse return error.InvalidModel;
                        return;
                    }
                } else if (@typeInfo(T) == .@"struct") {
                    const members = std.meta.fields(T);
                    if (comptime members.len == 1 and @typeInfo(members[0].type) == .int and @bitSizeOf(members[0].type) <= 64) {
                        if (std.mem.eql(u8, wanted, field.name)) {
                            @field(@field(self.state, state_field), members[0].name) = std.math.cast(members[0].type, value) orelse return error.InvalidModel;
                            return;
                        }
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
                    if (field.type == u8) {
                        const reason = std.enums.fromInt(FaultReason, @field(exception, field.name)) orelse return error.InvalidModel;
                        self.fault_reason = reason;
                        self.last_message = @tagName(reason);
                        return error.ArchitecturalFault;
                    }
                    if (field.type == []const u8) {
                        const message = @field(exception, field.name);
                        self.last_message = try self.record(message);
                        if (std.mem.startsWith(u8, message, "Model error: ")) return error.Capability;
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
            const model = @import("semantics.zig");
            inline for (std.meta.fields(@TypeOf(model.registers))) |field| {
                const state_field = @field(model.registers, field.name);
                @field(result.state, state_field) = try clone(result.arena.allocator(), @field(self.state, state_field));
            }
            @field(result.state, "g3") = try clone(result.arena.allocator(), @field(self.state, "g3"));
            @field(result.state, "g5") = try clone(result.arena.allocator(), @field(self.state, "g5"));
            return result;
        }
        pub fn restoreCheckpoint(self: *Self, saved: *const Checkpoint) Error!void {
            const model = @import("semantics.zig");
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

fn fixedBits(comptime T: type) bool {
    return @typeInfo(T) == .int and @typeInfo(T).int.signedness == .unsigned;
}

// Keep proved bit widths in scalar types across stateful model operations.
// A dynamic bitvector result still uses the model ABI at this boundary.
fn fixedBitsResult(comptime T: type, ctx: anytype, value: anytype) Error!T {
    if (@typeInfo(T) == .int and @bitSizeOf(T) != @bitSizeOf(@TypeOf(value))) return error.InvalidModel;
    return coerce(T, ctx, value);
}

fn integerPairType(comptime A: type, comptime B: type) type {
    const a = @bitSizeOf(A) + @as(u32, @intFromBool(@typeInfo(A).int.signedness == .unsigned));
    const b = @bitSizeOf(B) + @as(u32, @intFromBool(@typeInfo(B).int.signedness == .unsigned));
    return std.meta.Int(.signed, @max(a, b) + 1);
}

fn integerOrder(ctx: anytype, left: anytype, right: anytype) Error!std.math.Order {
    const A = @TypeOf(left);
    const B = @TypeOf(right);
    if (@typeInfo(A) == .int and @typeInfo(B) == .int) {
        const Wide = integerPairType(A, B);
        return std.math.order(@as(Wide, left), @as(Wide, right));
    }
    if (A == Integer and @typeInfo(B) == .int) return left.orderAgainstScalar(right);
    if (@typeInfo(A) == .int and B == Integer) return right.orderAgainstScalar(left).invert();
    return (try asInteger(ctx, left)).order(try asInteger(ctx, right));
}

fn equalBits(left: anytype, right: anytype) Error!bool {
    const A = @TypeOf(left);
    const B = @TypeOf(right);
    const left_width = if (comptime fixedBits(A)) @bitSizeOf(A) else left.width;
    const right_width = if (comptime fixedBits(B)) @bitSizeOf(B) else right.width;
    if (left_width != right_width) return error.InvalidModel;
    if (comptime fixedBits(A) and fixedBits(B)) return @as(std.meta.Int(.unsigned, @max(@bitSizeOf(A), @bitSizeOf(B))), left) == right;
    if (comptime fixedBits(A)) return right.data.orderAgainstScalar(left) == .eq;
    if (comptime fixedBits(B)) return left.data.orderAgainstScalar(right) == .eq;
    return left.data.order(right.data) == .eq;
}
fn offsetIndex(value: anytype) Error!u32 {
    const result = if (@TypeOf(value) == Integer)
        value.toInt(u32) catch return error.InvalidModel
    else
        std.math.cast(u32, value) orelse return error.InvalidModel;
    if (result > 1_048_576) return error.Limit;
    return result;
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
        .EqualBool => return equal(args[0], args[1]),
        .EqualBits => return equalBits(args[0], args[1]),
        .EqualInteger => return (try integerOrder(ctx, args[0], args[1])) == .eq,
        .EqualString => return std.mem.eql(u8, args[0], args[1]),
        .Less, .LessEqual, .Greater, .GreaterEqual => {
            const order = try integerOrder(ctx, args[0], args[1]);
            return switch (kind) {
                .Less => order == .lt,
                .LessEqual => order != .gt,
                .Greater => order == .gt,
                else => order != .lt,
            };
        },
        .AddInteger, .SubtractInteger, .MultiplyInteger, .DivideTruncated, .RemainderTruncated => {
            if ((kind == .AddInteger or kind == .SubtractInteger) and @typeInfo(@TypeOf(args[0])) == .int and @typeInfo(@TypeOf(args[1])) == .int) {
                const Wide = integerPairType(@TypeOf(args[0]), @TypeOf(args[1]));
                const left: Wide = args[0];
                const right: Wide = args[1];
                return coerce(T, ctx, if (kind == .AddInteger) left + right else left - right);
            }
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
        .Length => {
            if (comptime fixedBits(@TypeOf(args[0]))) return coerce(T, ctx, @as(u32, @bitSizeOf(@TypeOf(args[0]))));
            return coerce(T, ctx, (try asBits(ctx, args[0])).width);
        },
        .Unsigned => {
            if (comptime fixedBits(@TypeOf(args[0]))) return coerce(T, ctx, args[0]);
            return coerce(T, ctx, (try asBits(ctx, args[0])).data);
        },
        .Signed => {
            if (comptime fixedBits(@TypeOf(args[0]))) {
                const width = @bitSizeOf(@TypeOf(args[0]));
                if (width == 0) return coerce(T, ctx, @as(i1, 0));
                return coerce(T, ctx, @as(std.meta.Int(.signed, width), @bitCast(args[0])));
            }
            return coerce(T, ctx, try number.signed(allocator, try asBits(ctx, args[0])));
        },
        .SignExtend, .ZeroExtend, .Truncate => {
            if (comptime fixedBits(@TypeOf(args[0])) and @typeInfo(T) == .int) {
                const width = try offsetIndex(args[1]);
                const source_width = @bitSizeOf(@TypeOf(args[0]));
                const result_width = @bitSizeOf(T);
                if (width != result_width or (if (kind == .Truncate) width > source_width else width < source_width)) return error.InvalidModel;
                const Result = std.meta.Int(.unsigned, result_width);
                if (kind == .Truncate) {
                    if (result_width <= source_width) return fixedBitsResult(T, ctx, @as(Result, @truncate(args[0])));
                } else if (result_width >= source_width) {
                    if (kind == .SignExtend and source_width != 0) {
                        const signed: std.meta.Int(.signed, source_width) = @bitCast(args[0]);
                        const extended: std.meta.Int(.signed, result_width) = signed;
                        return fixedBitsResult(T, ctx, @as(Result, @bitCast(extended)));
                    }
                    return fixedBitsResult(T, ctx, @as(Result, args[0]));
                }
                return error.InvalidModel;
            }
            const bits = try asBits(ctx, args[0]);
            const width = try offsetIndex(args[1]);
            if (if (kind == .Truncate) width > bits.width else width < bits.width) return error.InvalidModel;
            return coerce(T, ctx, try makeBits(ctx, width, if (kind == .SignExtend) try number.signed(allocator, bits) else bits.data));
        },
        .Append => {
            if (comptime fixedBits(@TypeOf(args[0])) and fixedBits(@TypeOf(args[1]))) {
                const left_width = @bitSizeOf(@TypeOf(args[0]));
                const right_width = @bitSizeOf(@TypeOf(args[1]));
                if (left_width + right_width <= 65535) {
                    const Result = std.meta.Int(.unsigned, left_width + right_width);
                    if (left_width == 0) return fixedBitsResult(T, ctx, args[1]);
                    return fixedBitsResult(T, ctx, (@as(Result, args[0]) << right_width) | args[1]);
                }
            }
            const left = try asBits(ctx, args[0]);
            const right = try asBits(ctx, args[1]);
            return coerce(T, ctx, try makeBits(ctx, left.width + right.width, try number.arithmetic(allocator, .bit_or, try number.shift(allocator, true, left.data, right.width), right.data)));
        },
        .Access => {
            const offset = try offsetIndex(args[1]);
            if (comptime fixedBits(@TypeOf(args[0]))) {
                const width = @bitSizeOf(@TypeOf(args[0]));
                if (offset >= width) return error.InvalidModel;
                if (width != 0) return fixedBitsResult(T, ctx, @as(u1, @truncate(args[0] >> @intCast(offset))));
                return error.InvalidModel;
            }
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
            if (comptime fixedBits(@TypeOf(args[0]))) return fixedBitsResult(T, ctx, ~args[0]);
            const bits = try asBits(ctx, args[0]);
            return coerce(T, ctx, try makeBits(ctx, bits.width, try number.arithmetic(allocator, .bit_xor, try number.mask(allocator, bits.width), bits.data)));
        },
        .AndBits, .OrBits, .XorBits => {
            if (comptime fixedBits(@TypeOf(args[0])) and fixedBits(@TypeOf(args[1]))) {
                if (@TypeOf(args[0]) != @TypeOf(args[1])) return error.InvalidModel;
                return fixedBitsResult(T, ctx, switch (kind) {
                    .AndBits => args[0] & args[1],
                    .OrBits => args[0] | args[1],
                    else => args[0] ^ args[1],
                });
            }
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
            const address = if (comptime fixedBits(@TypeOf(args[2])))
                std.math.cast(u64, args[2]) orelse return error.InvalidModel
            else
                (try asBits(ctx, args[2])).data.toInt(u64) catch return error.InvalidModel;
            const length = try offsetIndex(args[3]);
            const width = std.math.mul(u32, length, 8) catch return error.Limit;
            if (width > 1_048_576) return error.Limit;
            if (kind == .AnnounceWrite) return;
            if (kind == .ReadMemory) {
                const read_kind = @tagName(args[0]);
                const execute = std.mem.eql(u8, read_kind, "Read_ifetch");
                if (!execute and !std.mem.eql(u8, read_kind, "Read_plain")) return error.Capability;
                if (comptime fixedBits(T) and @bitSizeOf(T) % 8 == 0 and @bitSizeOf(T) <= 512) {
                    if (width == @bitSizeOf(T)) {
                        var bytes: [@bitSizeOf(T) / 8]u8 = undefined;
                        try ctx.memory.readInto(address, &bytes, execute);
                        var result: T = 0;
                        inline for (0..bytes.len) |offset| result |= @as(T, bytes[offset]) << (offset * 8);
                        return result;
                    }
                }
                const bytes = try ctx.memory.read(allocator, address, length, execute);
                var result = try number.scalar(allocator, 0);
                for (bytes, 0..) |byte, offset| result = try number.arithmetic(allocator, .bit_or, result, try number.shift(allocator, true, try number.scalar(allocator, byte), @intCast(offset * 8)));
                return coerce(T, ctx, try makeBits(ctx, width, result));
            }
            // Validate the complete logical store before changing any byte.
            ctx.memory.checkRange(address, length, .write) catch |err| {
                if (ctx.memory.fault) |*fault| fault.completed = 0;
                return err;
            };
            if (comptime fixedBits(@TypeOf(args[4])) and @bitSizeOf(@TypeOf(args[4])) % 8 == 0 and @bitSizeOf(@TypeOf(args[4])) <= 512) {
                if (width != @bitSizeOf(@TypeOf(args[4]))) return error.InvalidModel;
                var bytes: [@bitSizeOf(@TypeOf(args[4])) / 8]u8 = undefined;
                inline for (0..bytes.len) |offset| bytes[offset] = @truncate(args[4] >> (offset * 8));
                try ctx.memory.write(address, &bytes);
                return true;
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
        .Slice => {
            if (comptime fixedBits(@TypeOf(args[0]))) {
                const offset = try offsetIndex(args[1]);
                const width = @bitSizeOf(@TypeOf(args[0]));
                if (extra <= width) {
                    if (offset > width - extra) return error.InvalidModel;
                    if (extra == 0) return fixedBitsResult(T, ctx, @as(u0, 0));
                    return fixedBitsResult(T, ctx, @as(std.meta.Int(.unsigned, extra), @truncate(args[0] >> @intCast(offset))));
                }
                return error.InvalidModel;
            }
            return coerce(T, ctx, try number.slice(allocator, try asBits(ctx, args[0]), try offsetIndex(args[1]), extra));
        },
        .SetSlice => return primitive(.UpdateBits, T, ctx, args),
        .Signed => return primitive(.Signed, T, ctx, args),
        .Unsigned => return primitive(.Unsigned, T, ctx, args),
        .ZeroExtend => return primitive(.ZeroExtend, T, ctx, .{ args[0], extra }),
        .BitsNot => return primitive(.NotBits, T, ctx, args),
        .BitsOr => return primitive(.OrBits, T, ctx, args),
        .BitsXor => return primitive(.XorBits, T, ctx, args),
        .BitsAnd => return primitive(.AndBits, T, ctx, args),
        .BitsAdd, .BitsSubtract => {
            if (comptime fixedBits(@TypeOf(args[0])) and fixedBits(@TypeOf(args[1]))) {
                if (@TypeOf(args[0]) != @TypeOf(args[1])) return error.InvalidModel;
                return fixedBitsResult(T, ctx, if (kind == .BitsAdd) args[0] +% args[1] else args[0] -% args[1]);
            }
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

// Error tags are local to each independently compiled Zig object.
pub fn entryStatus(result: Error!bool) u32 {
    const accepted = result catch |failure| return modelStatus(failure) + 2;
    return if (accepted) 0 else 1;
}

pub fn entryResult(status: u32) Error!bool {
    if (status < 2) return status == 0;
    return statusError(status - 2);
}

pub fn templateStatus(result: Error!void) u32 {
    result catch |failure| return modelStatus(failure);
    return 0;
}

pub fn templateResult(status: u32) Error!void {
    if (status != 0) return statusError(status);
}

/// Address-specific data for an AOT entry. Scalar words appear in state
/// write order followed by continuation argument order and the byte guard.
pub const RegionProgress = struct {
    stop: u64,
    available: u64,
    attempted: u64 = 0,
    completed: u64 = 0,
    pc: u64,
};

// Keep the scalar frame and temporary arena alive
// across these bounded calls and drain it once in X86.complete on every exit.
pub fn runRegion(ctx: anytype, site: Site, comptime rip: []const u8, comptime Frame: type, comptime steps: anytype) Error!bool {
    var frame: Frame = undefined;
    inline for (std.meta.fields(Frame)) |field| {
        @field(frame, field.name) = @field(ctx.state, field.name);
    }
    defer {
        inline for (std.meta.fields(Frame)) |field| {
            @field(ctx.state, field.name) = @field(frame, field.name);
        }
    }
    const progress = site.progress orelse return steps[0][1](ctx, &frame);
    inline for (steps) |step| {
        const pc = @field(frame, rip);
        if (pc != step[0] or pc == progress.stop or progress.attempted == progress.available)
            return progress.completed != 0;
        progress.pc = pc;
        progress.attempted += 1;
        if (!try step[1](ctx, &frame)) {
            // No effects or budget charge for the rejected instruction.
            progress.attempted -= 1;
            return progress.completed != 0;
        }
        try ctx.checkException();
        progress.completed += 1;
    }
    return true;
}

pub const Site = struct {
    progress: ?*RegionProgress = null,
    address: u64,
    bytes: []const u8,

    pub fn init(address: u64, data: []const u8, offset: u32) Site {
        return .{ .address = address, .bytes = data[offset..] };
    }

    pub fn tag(self: Site) u32 {
        return std.mem.readInt(u32, self.bytes[0..4], .little);
    }

    pub fn word(self: Site, comptime index: usize) u64 {
        const start = 4 + index * 8;
        return std.mem.readInt(u64, self.bytes[start..][0..8], .little);
    }

    pub fn matches(self: Site, ctx: anytype, comptime words: usize, comptime length: usize) bool {
        const start = 4 + words * 8;
        return ctx.memory.matches(self.address, self.bytes[start..][0..length]);
    }
};

pub const FaultReason = enum(u8) {
    divide_by_zero = 1,
    quotient_overflow = 2,
    instruction_length = 3,
    alignment = 4,
    protection = 5,
    invalid_opcode = 6,

    pub fn vector(self: FaultReason) u8 {
        return switch (self) {
            .divide_by_zero, .quotient_overflow => 0,
            .invalid_opcode => 6,
            else => 13,
        };
    }
};
