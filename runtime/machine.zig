//! Explicit model frames keep guest control transfers off the Wasm call stack.
const std = @import("std");
pub const values = @import("value.zig");
pub const model_data = @import("data.zig");
pub const memory = @import("memory.zig");
const Program = @import("program.zig").Program;
const primitives = @import("primitive.zig");
const semantics = @import("semantics.zig");
pub const Value = values.Value;
pub const Error = values.Error;
const Allocator = values.Allocator;
const Node = values.Node;
const object = values.object;
const indexed = values.indexed;
const items = values.items;
const natural = values.natural;
const tagged = values.tagged;
const Local = struct { symbol: u32, ty: Node, value: Value };
const Global = struct {
    symbol: u32,
    ty: Node,
    value: Value,
    storage: std.heap.ArenaAllocator,
    dirty: bool = false,
};
const Frame = struct {
    function: ?u32,
    body: values.Array,
    result: Node,
    locals: std.ArrayList(Local) = .empty,
    global_bindings: ?values.Array = null,
    pc: usize = 0,
    destination: ?Node = null,
};
pub const Event = union(enum) {
    announce_write: struct { address: u64, length: usize },
    log: []const u8,
};
pub const Limits = struct { instructions: u64 = 10_000_000, frames: usize = 4096, bit_width: u32 = 1_048_576, vector_length: usize = 1_048_576 };

pub const Machine = struct {
    pub const Checkpoint = struct {
        owner: *Machine,
        storage: std.heap.ArenaAllocator,
        registers: []const values.Field,
        pub fn deinit(self: *Checkpoint) void {
            self.storage.deinit();
        }
    };
    allocator: Allocator,
    program: Program,
    symbols: std.StringHashMapUnmanaged(u32) = .empty,
    globals: std.ArrayList(Global) = .empty,
    frames: std.ArrayList(Frame) = .empty,
    events: std.ArrayList(Event) = .empty,
    state: std.heap.ArenaAllocator,
    work: std.heap.ArenaAllocator,
    memory: memory.Memory,
    limits: Limits = .{},
    instructions_executed: u64 = 0,
    compiled_enabled: bool = true,
    compiled_calls: u64 = 0,
    lowered_enabled: bool = true,
    lowered_instructions: u64 = 0,
    effect_instructions: u64 = 0,
    promotion_enabled: bool = true,
    promoted_instructions: u64 = 0,
    promotion: semantics.instruction_set.Promotion = .{},
    last_function: ?u32 = null,
    last_pc: usize = 0,
    last_message: []const u8 = "",

    pub fn init(allocator: Allocator, data: []const u8) !Machine {
        var self: Machine = .{
            .allocator = allocator,
            .program = try Program.init(allocator, data),
            .state = std.heap.ArenaAllocator.init(allocator),
            .work = std.heap.ArenaAllocator.init(allocator),
            .memory = .{ .allocator = allocator },
            .compiled_enabled = (data.ptr == semantics.data.ptr and data.len == semantics.data.len) or std.mem.eql(u8, data, semantics.data),
        };
        errdefer self.deinit();
        const names = try items(try object(self.program.archive, "decoded_names"));
        try self.symbols.ensureTotalCapacity(allocator, names.len);
        for (0..names.len) |index| {
            const name = try values.text(try names.at(index));
            const entry = self.symbols.getOrPutAssumeCapacity(name);
            // Preserve Program.find's first-match rule for decoded aliases.
            if (!entry.found_existing) entry.value_ptr.* = @intCast(index);
        }
        const types = try object(self.program.archive, "global_types");
        var iterator = types.object.iterator();
        while (iterator.next()) |entry| {
            const symbol = std.fmt.parseInt(u32, entry.key_ptr.*, 10) catch return error.InvalidModel;
            var storage = std.heap.ArenaAllocator.init(allocator);
            errdefer storage.deinit();
            const value = try self.program.zero(storage.allocator(), entry.value_ptr.*);
            try self.globals.append(allocator, .{ .symbol = symbol, .ty = entry.value_ptr.*, .value = value, .storage = storage });
        }
        const initializers = try items(try object(self.program.model, "initializers"));
        for (0..initializers.len) |index| {
            const initializer = try initializers.at(index);
            const initial_frame: Frame = .{
                .function = null,
                .body = try items(try object(initializer, "body")),
                .result = .{ .string = "Unit" },
                .global_bindings = try items(try object(initializer, "bindings")),
            };
            _ = try self.run(initial_frame);
            _ = try self.finish(.unit);
        }
        return self;
    }

    pub fn deinit(self: *Machine) void {
        for (self.events.items) |event| if (event == .log) self.allocator.free(event.log);
        self.events.deinit(self.allocator);
        self.symbols.deinit(self.allocator);
        for (self.globals.items) |*entry| entry.storage.deinit();
        self.globals.deinit(self.allocator);
        self.frames.deinit(self.allocator);
        self.memory.deinit();
        self.state.deinit();
        self.work.deinit();
    }

    /// The returned value remains valid until the next call or deinit.
    pub fn call(self: *Machine, name: []const u8, arguments: []const Value) Error!Value {
        const function = self.symbols.get(name) orelse return error.Capability;
        var storage = std.heap.ArenaAllocator.init(self.allocator);
        defer storage.deinit();
        const inputs = if (self.promotion.hasWrites()) inputs: {
            const copies = try storage.allocator().alloc(Value, arguments.len);
            for (arguments, copies) |argument, *copy| copy.* = try values.clone(storage.allocator(), argument);
            break :inputs copies;
        } else arguments;
        try self.materialize();
        self.promotion.invalidate();
        self.last_message = "";
        self.frames.clearRetainingCapacity();
        const result = self.invoke(function, inputs) catch |failure| {
            _ = try self.finish(.unit);
            return failure;
        };
        self.checkException() catch |failure| {
            _ = try self.finish(.unit);
            return failure;
        };
        return self.finish(result);
    }

    /// Resume only after all static inputs match. Mismatches leave architectural
    /// state intact and select full model execution at the original guest PC.
    pub fn resumeStage(self: *Machine, entry: Node) Error!bool {
        if (!try self.stageMatches(entry)) return false;
        if (try self.loweredStage(entry)) return true;
        try self.materialize();
        self.promotion.invalidate();
        self.restore(entry) catch |failure| {
            _ = try self.finish(.unit);
            return failure;
        };
        return true;
    }

    fn stageMatches(self: *Machine, entry: Node) Error!bool {
        const inputs = try object(entry, "inputs");
        var iterator = inputs.object.iterator();
        while (iterator.next()) |input| {
            const symbol = std.fmt.parseInt(u32, input.key_ptr.*, 10) catch return error.InvalidModel;
            const expected = try values.literal(self.work.allocator(), input.value_ptr.*);
            if (self.promotion.matches(symbol, expected)) |matches| {
                if (!matches) return false;
            } else if (!values.equal(try self.rawGlobal(symbol), expected)) return false;
        }
        const fetches = try items(try object(entry, "fetches"));
        for (0..fetches.len) |index| {
            const fetch = try fetches.at(index);
            const address = try values.address(try object(fetch, "address"));
            const bytes = try items(try object(fetch, "bytes"));
            const expected = try self.work.allocator().alloc(u8, bytes.len);
            for (expected, 0..) |*byte, offset| byte.* = @intCast(try natural(try bytes.at(offset)));
            if (!self.memory.matches(address, expected)) return false;
        }
        return true;
    }

    fn loweredStage(self: *Machine, entry: Node) Error!bool {
        if (comptime semantics.instructions.len == 0) return false;
        if (!self.compiled_enabled or !self.lowered_enabled) return false;
        const address = try values.address(try object(entry, "address"));
        var low: usize = 0;
        var high: usize = semantics.instructions.len;
        while (low < high) {
            const middle = low + (high - low) / 2;
            const compiled = semantics.instructions[middle];
            if (compiled.address < address) {
                low = middle + 1;
                continue;
            }
            if (compiled.address > address) {
                high = middle;
                continue;
            }
            if (compiled.steps > self.limits.instructions or compiled.frames > self.limits.frames or compiled.bit_width > self.limits.bit_width or self.limits.vector_length < 1_048_576) return false;
            const entries = try object(try model_data.root(semantics.stages), "entries");
            const expected = try object(entries, compiled.key);
            if (!model_data.sameObject(entry, expected)) return false;
            var context: PromotionState = .{ .machine = self, .entry = entry };
            if (self.promotion_enabled and try compiled.promote(&self.promotion, .{
                .context = &context,
                .read = PromotionState.read,
                .begin = PromotionState.begin,
                .log = PromotionState.log,
            })) {
                self.instructions_executed = std.math.add(u64, self.instructions_executed, compiled.steps) catch return error.Limit;
                self.lowered_instructions = std.math.add(u64, self.lowered_instructions, 1) catch return error.Limit;
                self.promoted_instructions = std.math.add(u64, self.promoted_instructions, 1) catch return error.Limit;
                _ = self.work.reset(.retain_capacity);
                return true;
            }
            try self.materialize();
            self.promotion.invalidate();
            const arguments = try self.work.allocator().alloc(Value, compiled.inputs.len);
            for (compiled.inputs, arguments) |symbol, *argument| argument.* = try self.rawGlobal(symbol);
            if (compiled.effect) |effect| {
                const executed = effect(self.work.allocator(), &self.program, arguments, .{
                    .allocator = self.work.allocator(),
                    .context = &context,
                    .memory = &self.memory,
                    .begin = PromotionState.begin,
                    .write = PromotionState.write,
                    .message = PromotionState.log,
                    .announcement = PromotionState.announce,
                }) catch |failure| {
                    _ = try self.finish(.unit);
                    return failure;
                };
                if (!executed) return false;
                self.instructions_executed = std.math.add(u64, self.instructions_executed, compiled.steps) catch return error.Limit;
                self.lowered_instructions = std.math.add(u64, self.lowered_instructions, 1) catch return error.Limit;
                self.effect_instructions = std.math.add(u64, self.effect_instructions, 1) catch return error.Limit;
                self.checkException() catch |failure| {
                    _ = try self.finish(.unit);
                    return failure;
                };
                _ = try self.finish(.unit);
                return true;
            }
            const call_ = compiled.call orelse return error.InvalidModel;
            const result = try call_(self.work.allocator(), &self.program, arguments) orelse return false;
            self.last_message = "";
            self.frames.clearRetainingCapacity();
            const events = try items(try object(entry, "events"));
            for (0..events.len) |index| try self.log(try values.text(try events.at(index)));
            for (result.events) |event| if (event.enabled) {
                try self.log(event.message);
            };
            for (result.writes) |write_| {
                var found = false;
                for (self.globals.items) |*global_| if (global_.symbol == write_.symbol) {
                    global_.value = write_.value;
                    global_.dirty = true;
                    found = true;
                    break;
                };
                if (!found) return error.InvalidModel;
            }
            self.instructions_executed = std.math.add(u64, self.instructions_executed, compiled.steps) catch return error.Limit;
            self.lowered_instructions = std.math.add(u64, self.lowered_instructions, 1) catch return error.Limit;
            try self.checkException();
            _ = try self.finish(.unit);
            return true;
        }
        return false;
    }

    fn restore(self: *Machine, entry: Node) Error!void {
        self.last_message = "";
        self.frames.clearRetainingCapacity();
        const events = try items(try object(entry, "events"));
        for (0..events.len) |index| try self.log(try values.text(try events.at(index)));
        const frames = try items(try object(entry, "frames"));
        if (frames.len > self.limits.frames) return error.Limit;
        for (0..frames.len) |index| {
            const source = try frames.at(index);
            const function = try natural(try object(source, "function"));
            const definition = try self.program.get("functions", function);
            const destination = try object(source, "destination");
            var frame_: Frame = .{
                .function = function,
                .body = try items(try object(definition, "body")),
                .result = try object(definition, "result"),
                .pc = try natural(try object(source, "pc")),
                .destination = if (destination == .null) null else destination,
            };
            const locals = try items(try object(source, "locals"));
            for (0..locals.len) |offset| {
                const local = try locals.at(offset);
                const ty = try object(local, "ty");
                try frame_.locals.append(self.work.allocator(), .{
                    .symbol = try natural(try object(local, "symbol")),
                    .ty = ty,
                    .value = try self.program.coerce(self.work.allocator(), try values.literal(self.work.allocator(), try object(local, "value")), ty),
                });
            }
            try self.frames.append(self.allocator, frame_);
        }
        const writes = try object(entry, "writes");
        var iterator = writes.object.iterator();
        while (iterator.next()) |write_| {
            const symbol = std.fmt.parseInt(u32, write_.key_ptr.*, 10) catch return error.InvalidModel;
            const ty = try self.program.auxiliary("global_types", symbol);
            const value = try self.program.coerce(self.work.allocator(), try values.literal(self.work.allocator(), write_.value_ptr.*), ty);
            var found = false;
            for (self.globals.items) |*global_| if (global_.symbol == symbol) {
                global_.value = value;
                global_.dirty = true;
                found = true;
                break;
            };
            if (!found) return error.InvalidModel;
        }
        const result = if (frames.len == 0) Value.unit else try self.runFrames();
        try self.checkException();
        _ = try self.finish(result);
    }

    fn invoke(self: *Machine, function: u32, arguments: []const Value) Error!Value {
        if (try self.compiledCall(function, arguments, self.limits.instructions)) |value| return value;
        const definition = self.program.get("functions", function) catch {
            const signature = try self.program.get("signatures", function);
            const types = try items(try object(signature, "parameters"));
            if (types.len != arguments.len) return error.InvalidModel;
            const converted = try self.work.allocator().alloc(Value, arguments.len);
            for (arguments, converted, 0..) |argument, *destination, index| destination.* = try self.program.coerce(self.work.allocator(), argument, try types.at(index));
            return self.native(function, converted, try object(signature, "result"));
        };
        return self.run(try self.frame(function, definition, arguments, null));
    }

    fn compiledCall(self: *Machine, function: u32, arguments: []const Value, remaining: u64) Error!?Value {
        if (!self.compiled_enabled or function >= semantics.dispatch.len) return null;
        const entry = semantics.dispatch[function] orelse return null;
        if (entry.steps > remaining or entry.frames > self.limits.frames -| self.frames.items.len or entry.bit_width > self.limits.bit_width) return null;
        const result = try entry.call(self.work.allocator(), &self.program, arguments) orelse return null;
        self.instructions_executed = std.math.add(u64, self.instructions_executed, entry.steps) catch return error.Limit;
        self.compiled_calls = std.math.add(u64, self.compiled_calls, 1) catch return error.Limit;
        return result;
    }

    fn checkException(self: *Machine) Error!void {
        if (try (try self.rawGlobal(4)).boolValue()) {
            const exception = try self.rawGlobal(3);
            if (exception == .variant and exception.variant.payload.* == .string) {
                const message = exception.variant.payload.string;
                self.last_message = message;
                if (std.mem.startsWith(u8, message, "Model error: ")) return error.Capability;
                if (std.mem.startsWith(u8, message, "Fault: ")) return error.ArchitecturalFault;
                return error.ModelExit;
            }
            return error.InvalidModel;
        }
    }

    fn finish(self: *Machine, result: Value) Error!Value {
        var next = std.heap.ArenaAllocator.init(self.allocator);
        errdefer next.deinit();
        const retained = try values.clone(next.allocator(), result);
        const message = try next.allocator().dupe(u8, self.last_message);
        try self.persistGlobals();
        self.last_message = message;
        self.state.deinit();
        self.state = next;
        self.frames.clearRetainingCapacity();
        _ = self.work.reset(.retain_capacity);
        return retained;
    }

    fn persistGlobals(self: *Machine) Error!void {
        const Saved = struct { index: usize, value: Value, storage: std.heap.ArenaAllocator };
        var saved: std.ArrayList(Saved) = .empty;
        defer saved.deinit(self.allocator);
        errdefer for (saved.items) |*entry| entry.storage.deinit();
        // Clone every changed value before releasing any old storage. A value
        // can borrow another register's old payload during a swap or field update.
        for (self.globals.items, 0..) |entry, index| {
            if (!entry.dirty) continue;
            var storage = std.heap.ArenaAllocator.init(self.allocator);
            errdefer storage.deinit();
            const value = try values.clone(storage.allocator(), entry.value);
            try saved.append(self.allocator, .{ .index = index, .value = value, .storage = storage });
        }
        for (saved.items) |entry| {
            const destination = &self.globals.items[entry.index];
            destination.storage.deinit();
            destination.storage = entry.storage;
            destination.value = entry.value;
            destination.dirty = false;
        }
    }

    fn rawGlobal(self: *const Machine, symbol: u32) Error!Value {
        for (self.globals.items) |entry| if (entry.symbol == symbol) return entry.value;
        return error.InvalidModel;
    }

    pub fn materialize(self: *Machine) Error!void {
        if (!self.promotion.hasWrites()) return;
        const writes = try self.promotion.materialize(self.work.allocator());
        for (writes) |write_| {
            var found = false;
            for (self.globals.items) |*entry| if (entry.symbol == write_.symbol) {
                entry.value = write_.value;
                entry.dirty = true;
                found = true;
                break;
            };
            if (!found) return error.InvalidModel;
        }
        try self.persistGlobals();
        self.promotion.saved();
        _ = self.work.reset(.retain_capacity);
    }

    pub fn global(self: *Machine, symbol: u32) Error!Value {
        try self.materialize();
        return self.rawGlobal(symbol);
    }

    /// Preserve the model's declared architectural state, without copying guest memory.
    pub fn checkpoint(self: *Machine) Error!Checkpoint {
        if (self.frames.items.len != 0) return error.InvalidModel;
        try self.materialize();
        var storage = std.heap.ArenaAllocator.init(self.allocator);
        errdefer storage.deinit();
        const allocator = storage.allocator();
        const declared = try items(try object(self.program.archive, "architectural_globals"));
        const registers = try allocator.alloc(values.Field, declared.len + 2);
        for (registers, 0..) |*entry, index| {
            const symbol = if (index < declared.len) try natural(try declared.at(index)) else @as(u32, @intCast(index - declared.len + 3));
            entry.* = .{ .symbol = symbol, .value = try values.clone(allocator, try self.rawGlobal(symbol)) };
        }
        return .{ .owner = self, .storage = storage, .registers = registers };
    }

    pub fn restoreCheckpoint(self: *Machine, saved: *const Checkpoint) Error!void {
        if (saved.owner != self or self.frames.items.len != 0) return error.InvalidModel;
        try self.materialize();
        const Replacement = struct { index: usize, storage: std.heap.ArenaAllocator, value: Value };
        var replacements: std.ArrayList(Replacement) = .empty;
        defer replacements.deinit(self.allocator);
        errdefer for (replacements.items) |*entry| entry.storage.deinit();
        for (saved.registers) |register_| {
            var found = false;
            for (self.globals.items, 0..) |entry, index| {
                if (entry.symbol != register_.symbol) continue;
                var storage = std.heap.ArenaAllocator.init(self.allocator);
                errdefer storage.deinit();
                const value = try values.clone(storage.allocator(), register_.value);
                try replacements.append(self.allocator, .{ .index = index, .storage = storage, .value = value });
                found = true;
                break;
            }
            if (!found) return error.InvalidModel;
        }
        for (replacements.items) |entry| {
            const destination = &self.globals.items[entry.index];
            destination.storage.deinit();
            destination.storage = entry.storage;
            destination.value = entry.value;
            destination.dirty = false;
        }
        self.promotion.invalidate();
    }

    pub fn scalarRegister(self: *const Machine, name: []const u8) Error!u64 {
        const symbol = self.symbols.get(name) orelse return error.Capability;
        if (try self.promotion.scalar(symbol)) |value| return value;
        return (try (try self.rawGlobal(symbol)).bv()).data.toInt(u64) catch error.InvalidModel;
    }

    pub fn register(self: *Machine, name: []const u8) Error!Value {
        return self.global(self.symbols.get(name) orelse return error.Capability);
    }

    pub fn setRegister(self: *Machine, name: []const u8, source: Value) Error!void {
        const symbol = self.symbols.get(name) orelse return error.Capability;
        for (self.globals.items) |*entry| if (entry.symbol == symbol) {
            var storage = std.heap.ArenaAllocator.init(self.allocator);
            errdefer storage.deinit();
            const value = try self.program.coerce(storage.allocator(), source, entry.ty);
            const retained = try values.clone(storage.allocator(), value);
            try self.materialize();
            self.promotion.invalidate();
            entry.storage.deinit();
            entry.storage = storage;
            entry.value = retained;
            entry.dirty = false;
            return;
        };
        return error.InvalidModel;
    }

    pub fn width(self: *const Machine, value: Value) Error!u32 {
        const result = (try value.int()).toInt(u32) catch return error.InvalidModel;
        if (result > self.limits.bit_width) return error.Limit;
        return result;
    }

    pub fn length(self: *const Machine, value: Value) Error!usize {
        const result = (try value.int()).toInt(usize) catch return error.InvalidModel;
        if (result > self.limits.vector_length) return error.Limit;
        return result;
    }

    pub fn log(self: *Machine, message: []const u8) Error!void {
        const copy = try self.allocator.dupe(u8, message);
        errdefer self.allocator.free(copy);
        try self.events.append(self.allocator, .{ .log = copy });
    }

    fn frame(self: *Machine, function: u32, definition: Node, arguments: []const Value, destination: ?Node) Error!Frame {
        const parameters = try items(try object(definition, "parameters"));
        if (parameters.len != arguments.len) return error.InvalidModel;
        var result: Frame = .{
            .function = function,
            .body = try items(try object(definition, "body")),
            .result = try object(definition, "result"),
            .destination = destination,
        };
        try result.locals.append(self.work.allocator(), .{ .symbol = 0, .ty = result.result, .value = .{ .uninitialized = result.result } });
        for (arguments, 0..) |argument, index| {
            const pair = try items(try parameters.at(index));
            try result.locals.append(self.work.allocator(), .{
                .symbol = try natural((try pair.at(0))),
                .ty = (try pair.at(1)),
                .value = try self.program.coerce(self.work.allocator(), argument, (try pair.at(1))),
            });
        }
        return result;
    }

    fn run(self: *Machine, root: Frame) Error!Value {
        try self.frames.append(self.allocator, root);
        return self.runFrames();
    }

    fn runFrames(self: *Machine) Error!Value {
        const start = self.instructions_executed;
        while (self.frames.items.len != 0) {
            if (self.instructions_executed - start >= self.limits.instructions) return error.Limit;
            self.instructions_executed = std.math.add(u64, self.instructions_executed, 1) catch return error.Limit;
            const current = &self.frames.items[self.frames.items.len - 1];
            self.last_function = current.function;
            self.last_pc = current.pc;
            if (current.pc >= current.body.len) return error.InvalidModel;
            const instruction = try tagged(try object(try current.body.at(current.pc), "kind"));
            const Kind = enum { Declare, Initialize, Copy, Constant, Branch, Jump, Monomorphize, Call, Return, Arbitrary, Exit };
            switch (std.meta.stringToEnum(Kind, instruction.name) orelse return error.InvalidModel) {
                .Declare, .Initialize => |kind| {
                    const operands = try items(instruction.payload);
                    const symbol = try natural(try operands.at(0));
                    const ty = try operands.at(1);
                    const value: Value = if (kind == .Initialize) try self.expression(current, try operands.at(2)) else .{ .uninitialized = ty };
                    if (!try isGlobalBinding(current, symbol)) {
                        var replaced = false;
                        for (current.locals.items) |*local| {
                            if (local.symbol == symbol) {
                                local.ty = ty;
                                local.value = value;
                                replaced = true;
                                break;
                            }
                        }
                        if (!replaced) try current.locals.append(self.work.allocator(), .{ .symbol = symbol, .ty = ty, .value = value });
                    }
                    if (kind == .Initialize) try self.assignSymbol(current, symbol, try self.program.coerce(self.work.allocator(), value, ty));
                    current.pc += 1;
                },
                .Copy => {
                    const pair = try items(instruction.payload);
                    try self.assign(current, (try pair.at(0)), try self.expression(current, (try pair.at(1))));
                    current.pc += 1;
                },
                .Constant => {
                    const pair = try items(instruction.payload);
                    try self.assign(current, try pair.at(0), try values.literal(self.work.allocator(), try pair.at(1)));
                    current.pc += 1;
                },
                .Branch => {
                    const pair = try items(instruction.payload);
                    current.pc = if (try (try self.expression(current, (try pair.at(0)))).boolValue()) try natural((try pair.at(1))) else current.pc + 1;
                },
                .Jump => current.pc = try natural(instruction.payload),
                .Monomorphize => current.pc += 1,
                .Call => {
                    const function = try natural(try object(instruction.payload, "function"));
                    const expressions = try items(try object(instruction.payload, "arguments"));
                    const arguments = try self.work.allocator().alloc(Value, expressions.len);
                    for (arguments, 0..) |*argument, index| argument.* = try self.expression(current, try expressions.at(index));
                    const destination = try object(instruction.payload, "destination");
                    if (try self.compiledCall(function, arguments, self.limits.instructions - (self.instructions_executed - start))) |value| {
                        try self.assign(current, destination, value);
                        current.pc += 1;
                    } else if (self.program.get("functions", function)) |definition| {
                        const next = try self.frame(function, definition, arguments, destination);
                        if (self.frames.items.len >= self.limits.frames) return error.Limit;
                        try self.frames.append(self.allocator, next);
                    } else |_| {
                        const result_type = try self.locationType(current, destination);
                        try self.assign(current, destination, try self.native(function, arguments, result_type));
                        current.pc += 1;
                    }
                },
                .Return, .Arbitrary => |kind| {
                    const result_type = try tagged(current.result);
                    const value = if (kind == .Arbitrary) try self.program.zero(self.work.allocator(), current.result) else if (std.mem.eql(u8, result_type.name, "Unit")) Value.unit else try self.program.coerce(self.work.allocator(), try self.read(current, 0), current.result);
                    const completed = self.frames.pop().?;
                    if (self.frames.items.len == 0) return value;
                    const parent = &self.frames.items[self.frames.items.len - 1];
                    try self.assign(parent, completed.destination orelse return error.InvalidModel, value);
                    parent.pc += 1;
                },
                .Exit => return error.ModelExit,
            }
        }
        return error.InvalidModel;
    }

    fn read(self: *const Machine, current: *const Frame, symbol: u32) Error!Value {
        const value = try self.raw(current, symbol);
        if (value == .uninitialized) return error.InvalidModel;
        return value;
    }

    fn raw(self: *const Machine, current: *const Frame, symbol: u32) Error!Value {
        for (current.locals.items) |entry| if (entry.symbol == symbol) return entry.value;
        if (symbol == 9) return .{ .list = &.{} };
        if (self.rawGlobal(symbol)) |value| return value else |_| {}
        const ty = try natural(try self.program.auxiliary("enum_members", symbol));
        return .{ .enumeration = .{ .ty = ty, .member = symbol } };
    }

    fn expression(self: *Machine, current: *Frame, source: Node) Error!Value {
        const tag = try tagged(source);
        const Kind = enum { Read, Reference, Bool, Bits, String, Unit, Integer, Undefined, Struct, Field, ConstructorMismatch, Unwrap, Operation };
        return switch (std.meta.stringToEnum(Kind, tag.name) orelse return error.InvalidModel) {
            .Read => try self.read(current, try natural(tag.payload)),
            .Reference => .{ .reference = try natural(tag.payload) },
            .Bool => if (tag.payload == .bool) .{ .boolean = tag.payload.bool } else error.InvalidModel,
            .Unit => .unit,
            .String => .{ .string = try values.text(tag.payload) },
            .Integer => .{ .integer = try values.decimal(self.work.allocator(), try values.text(tag.payload)) },
            .Bits => blk: {
                const width_ = try natural(try object(tag.payload, "width"));
                const literal = try object(tag.payload, "value");
                const integer = switch (literal) {
                    .integer => |value| try values.scalar(self.work.allocator(), value),
                    .number_string => |value| try values.decimal(self.work.allocator(), value),
                    else => return error.InvalidModel,
                };
                break :blk try values.bitvector(self.work.allocator(), width_, integer);
            },
            .Undefined => try self.program.zero(self.work.allocator(), tag.payload),
            .Struct => blk: {
                const pair = try items(tag.payload);
                const ty = try natural((try pair.at(0)));
                const sources = try items((try pair.at(1)));
                const types = try items(try self.program.get("structs", ty));
                if (sources.len != types.len) return error.InvalidModel;
                const fields = try self.work.allocator().alloc(values.Field, sources.len);
                for (fields, 0..) |*field, index| {
                    const parts = try items(try sources.at(index));
                    const symbol = try natural((try parts.at(0)));
                    field.* = .{ .symbol = symbol, .value = try self.program.coerce(self.work.allocator(), try self.expression(current, (try parts.at(1))), try self.program.fieldType(ty, symbol)) };
                }
                break :blk .{ .record = .{ .ty = ty, .fields = fields } };
            },
            .Field => blk: {
                const pair = try items(tag.payload);
                break :blk try (try self.expression(current, (try pair.at(0)))).field(try natural((try pair.at(1))));
            },
            .ConstructorMismatch, .Unwrap => |kind| blk: {
                const pair = try items(tag.payload);
                const constructor = try natural((try pair.at(0)));
                const value = try self.expression(current, (try pair.at(1)));
                if (value != .variant) return error.InvalidModel;
                if (kind == .ConstructorMismatch) break :blk .{ .boolean = constructor != value.variant.constructor };
                if (constructor != value.variant.constructor) return error.InvalidModel;
                break :blk value.variant.payload.*;
            },
            .Operation => blk: {
                const pair = try items(tag.payload);
                const operation = try tagged((try pair.at(0)));
                const sources = try items((try pair.at(1)));
                const arguments = try self.work.allocator().alloc(Value, sources.len);
                for (arguments, 0..) |*argument, index| argument.* = try self.expression(current, try sources.at(index));
                break :blk try primitives.operation(self, operation, arguments);
            },
        };
    }

    fn locationType(self: *const Machine, current: *const Frame, location: Node) Error!Node {
        const tag = try tagged(location);
        if (std.mem.eql(u8, tag.name, "Variable")) {
            const symbol = try natural(tag.payload);
            for (current.locals.items) |entry| if (entry.symbol == symbol) return entry.ty;
            return self.program.auxiliary("global_types", symbol);
        }
        if (std.mem.eql(u8, tag.name, "Field")) {
            const pair = try items(tag.payload);
            const parent = try tagged(try self.locationType(current, (try pair.at(0))));
            if (!std.mem.eql(u8, parent.name, "Struct")) return error.InvalidModel;
            return self.program.fieldType(try natural(parent.payload), try natural((try pair.at(1))));
        }
        if (std.mem.eql(u8, tag.name, "Dereference")) {
            const parent = try tagged(try self.locationType(current, tag.payload));
            if (!std.mem.eql(u8, parent.name, "Reference")) return error.InvalidModel;
            return parent.payload;
        }
        return error.InvalidModel;
    }

    fn load(self: *const Machine, current: *const Frame, location: Node) Error!Value {
        const tag = try tagged(location);
        if (std.mem.eql(u8, tag.name, "Variable")) return self.raw(current, try natural(tag.payload));
        if (std.mem.eql(u8, tag.name, "Field")) {
            const pair = try items(tag.payload);
            return (try self.load(current, (try pair.at(0)))).field(try natural((try pair.at(1))));
        }
        if (std.mem.eql(u8, tag.name, "Dereference")) {
            const base = try self.load(current, tag.payload);
            if (base != .reference) return error.InvalidModel;
            return self.rawGlobal(base.reference);
        }
        return error.InvalidModel;
    }

    fn assignSymbol(self: *Machine, current: *Frame, symbol: u32, value: Value) Error!void {
        if (!try isGlobalBinding(current, symbol)) {
            for (current.locals.items) |*entry| if (entry.symbol == symbol) {
                entry.value = value;
                return;
            };
        }
        for (self.globals.items) |*entry| if (entry.symbol == symbol) {
            entry.value = value;
            entry.dirty = true;
            return;
        };
        return error.InvalidModel;
    }

    fn assign(self: *Machine, current: *Frame, location: Node, source: Value) Error!void {
        const value = try self.program.coerce(self.work.allocator(), source, try self.locationType(current, location));
        const tag = try tagged(location);
        if (std.mem.eql(u8, tag.name, "Variable")) return self.assignSymbol(current, try natural(tag.payload), value);
        if (std.mem.eql(u8, tag.name, "Field")) {
            const pair = try items(tag.payload);
            const base = try self.load(current, (try pair.at(0)));
            const record = if (base == .uninitialized) blk: {
                const parent = try tagged(base.uninitialized);
                if (!std.mem.eql(u8, parent.name, "Struct")) return error.InvalidModel;
                const ty = try natural(parent.payload);
                const types = try items(try self.program.get("structs", ty));
                const fields = try self.work.allocator().alloc(values.Field, types.len);
                for (fields, 0..) |*field, index| {
                    const parts = try items(try types.at(index));
                    field.* = .{ .symbol = try natural((try parts.at(0))), .value = .{ .uninitialized = (try parts.at(1)) } };
                }
                break :blk values.Record{ .ty = ty, .fields = fields };
            } else if (base == .record) base.record else return error.InvalidModel;
            const fields = try self.work.allocator().dupe(values.Field, record.fields);
            const symbol = try natural((try pair.at(1)));
            var found = false;
            for (fields) |*field| if (field.symbol == symbol) {
                field.value = value;
                found = true;
                break;
            };
            if (!found) return error.InvalidModel;
            return self.assign(current, (try pair.at(0)), .{ .record = .{ .ty = record.ty, .fields = fields } });
        }
        if (std.mem.eql(u8, tag.name, "Dereference")) {
            const base = try self.load(current, tag.payload);
            if (base != .reference) return error.InvalidModel;
            const ty = try self.program.auxiliary("global_types", base.reference);
            for (self.globals.items) |*entry| if (entry.symbol == base.reference) {
                entry.value = try self.program.coerce(self.work.allocator(), value, ty);
                entry.dirty = true;
                return;
            };
        }
        return error.InvalidModel;
    }

    fn native(self: *Machine, function: u32, arguments: []const Value, result: Node) Error!Value {
        if (self.program.get("externals", function)) |external| {
            const abstract = try object(external, "abstract_");
            if (abstract != .bool) return error.InvalidModel;
            if (abstract.bool) return error.Capability;
        } else |_| {}
        if (self.program.auxiliary("constructors", function)) |constructor| {
            if (arguments.len != 1) return error.InvalidModel;
            const payload = try self.work.allocator().create(Value);
            payload.* = try self.program.coerce(self.work.allocator(), arguments[0], try object(constructor, "payload"));
            return .{ .variant = .{ .ty = try natural(try object(constructor, "ty")), .constructor = function, .payload = payload } };
        } else |_| {}
        const primitive = try values.text(try self.program.auxiliary("primitives", function));
        return self.program.coerce(self.work.allocator(), try primitives.execute(self, primitive, arguments, result), result);
    }
};

const PromotionState = struct {
    machine: *Machine,
    entry: Node,

    fn write(context: *anyopaque, symbol: u32, value: Value) Error!void {
        const self: *PromotionState = @ptrCast(@alignCast(context));
        for (self.machine.globals.items) |*entry| if (entry.symbol == symbol) {
            entry.value = value;
            entry.dirty = true;
            return;
        };
        return error.InvalidModel;
    }

    fn announce(context: *anyopaque, address: u64, length: usize) Error!void {
        const self: *PromotionState = @ptrCast(@alignCast(context));
        try self.machine.events.append(self.machine.allocator, .{ .announce_write = .{ .address = address, .length = length } });
    }

    fn read(context: *anyopaque, symbol: u32) Error!Value {
        const self: *PromotionState = @ptrCast(@alignCast(context));
        return self.machine.rawGlobal(symbol);
    }

    fn begin(context: *anyopaque) Error!void {
        const self: *PromotionState = @ptrCast(@alignCast(context));
        self.machine.last_message = "";
        self.machine.frames.clearRetainingCapacity();
        const events = try items(try object(self.entry, "events"));
        for (0..events.len) |index| try self.machine.log(try values.text(try events.at(index)));
    }

    fn log(context: *anyopaque, message: []const u8) Error!void {
        const self: *PromotionState = @ptrCast(@alignCast(context));
        try self.machine.log(message);
    }
};

fn isGlobalBinding(current: *const Frame, symbol: u32) Error!bool {
    const bindings = current.global_bindings orelse return false;
    for (0..bindings.len) |index| {
        const pair = try items(try bindings.at(index));
        if (try natural(try pair.at(0)) == symbol) return true;
    }
    return false;
}
