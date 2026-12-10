//! Guest exception search and continuation. Host failures stay outside this protocol.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const Context = @import("context.zig").Context;
const unwind = @import("unwind.zig");

pub const Handler = struct { token: u64, address: u64, continuation: bool };
pub const Process = struct {
    handlers: std.ArrayList(Handler) = .empty,
    next_token: u32 = 1,
    filter: u64 = 0,

    pub fn deinit(self: *Process, allocator: v.Allocator) void {
        self.handlers.deinit(allocator);
    }
    pub fn add(self: *Process, allocator: v.Allocator, first: bool, address: u64, continuation: bool) v.Error!u64 {
        if (self.next_token == std.math.maxInt(u32)) return error.Limit;
        const token = self.next_token;
        self.next_token += 1;
        const item: Handler = .{ .token = token, .address = address, .continuation = continuation };
        if (first) try self.handlers.insert(allocator, 0, item) else try self.handlers.append(allocator, item);
        return token;
    }
    pub fn remove(self: *Process, token: u64, continuation: bool) u64 {
        for (self.handlers.items, 0..) |item, index| if (item.token == token and item.continuation == continuation) {
            _ = self.handlers.orderedRemove(index);
            return 1;
        };
        return 0;
    }
};

pub fn pointer(machine: *vm.Context, guest64: bool, address: u64) v.Error!u64 {
    return if (guest64) try unwind.read(u64, machine, address) else try unwind.read(u32, machine, address);
}
pub fn putPointer(machine: *vm.Context, guest64: bool, address: u64, value: u64) v.Error!void {
    if (guest64) try unwind.write(u64, machine, address, value) else {
        if (value > std.math.maxInt(u32)) return error.Capability;
        try unwind.write(u32, machine, address, @intCast(value));
    }
}

pub const Record = struct {
    code: u32,
    flags: u32 = 0,
    nested: u64 = 0,
    address: u64 = 0,
    arguments: []const u64 = &.{},

    pub fn write(self: Record, machine: *vm.Context, guest64: bool, location: u64) v.Error!void {
        if (self.arguments.len > 15) return error.Capability;
        var bytes: [152]u8 = @splat(0);
        std.mem.writeInt(u32, bytes[0..4], self.code, .little);
        std.mem.writeInt(u32, bytes[4..8], self.flags, .little);
        const width: usize = if (guest64) 8 else 4;
        std.mem.writeInt(u32, bytes[8 + 2 * width ..][0..4], @intCast(self.arguments.len), .little);
        try machine.memory.write(location, bytes[0..if (guest64) @as(usize, 152) else 80]);
        try putPointer(machine, guest64, location + 8, self.nested);
        try putPointer(machine, guest64, location + 8 + width, self.address);
        const information: u64 = if (guest64) 32 else 20;
        for (self.arguments, 0..) |value, index| try putPointer(machine, guest64, location + information + index * width, value);
    }
};

pub fn captureCaller(machine: *vm.Context, guest64: bool, pop_arguments: u64) v.Error!Context {
    var context = try Context.capture(machine, guest64);
    context.setPc(try pointer(machine, guest64, context.stack()));
    context.setStack(std.math.add(u64, context.stack(), if (guest64) 8 else 4 + pop_arguments) catch return error.MemoryFault);
    return context;
}

pub fn transfer(bridge: anytype, machine: *vm.Context, context: *const Context, owner: ?usize) v.Error!u64 {
    var target = bridge.callback_depth;
    while (target != 0 and context.stack() >= bridge.callback_stacks[target - 1]) : (target -= 1) {}
    if (owner) |depth| target = @min(target, depth);
    try context.apply(machine);
    bridge.transfer_depth = target;
    bridge.pending_return = null;
    return error.ContextTransfer;
}

fn vectored(bridge: anytype, machine: *vm.Context, pointers: u64, continuation: bool) v.Error!bool {
    const process = bridge.exceptions orelse return error.InvalidModel;
    try bridge.lockLoader();
    const handlers = bridge.allocator.dupe(Handler, process.handlers.items) catch |failure| {
        bridge.unlockLoader();
        return failure;
    };
    bridge.unlockLoader();
    defer bridge.allocator.free(handlers);
    for (handlers) |handler| {
        if (handler.continuation != continuation) continue;
        // A removed handler is omitted, including removal by an earlier callback.
        try bridge.lockLoader();
        var present = false;
        for (process.handlers.items) |current| if (current.token == handler.token) {
            present = true;
            break;
        };
        bridge.unlockLoader();
        if (!present) continue;
        const disposition: i32 = @bitCast(@as(u32, @truncate(try bridge.runCallback(handler.address, &.{pointers}, &.{0}))));
        if (disposition == -1) return true;
    }
    _ = machine;
    return false;
}

pub fn dispatch(bridge: anytype, machine: *vm.Context, record: Record, original: Context) v.Error!u64 {
    bridge.last_exception_code = record.code;
    bridge.last_exception_address = record.address;
    bridge.last_exception_parameter = if (record.code == 0xc0000005 and record.arguments.len == 2) record.arguments[1] else 0;
    const owner = bridge.callback_depth;
    const previous_origin = bridge.dispatch_origin;
    const previous_owner = bridge.dispatch_owner;
    bridge.dispatch_origin = &original;
    bridge.dispatch_owner = owner;
    defer {
        bridge.dispatch_origin = previous_origin;
        bridge.dispatch_owner = previous_owner;
    }
    if (bridge.exception_depth == 64) return error.Limit;
    bridge.exception_depth += 1;
    defer bridge.exception_depth -= 1;
    const scratch = (std.math.sub(u64, @min(original.stack(), try machine.scalarRegister("rsp")), 2048) catch return error.MemoryFault) & ~@as(u64, 15);
    const context_address = scratch;
    const record_address = scratch + 1232;
    const pointers = scratch + 1408;
    const dispatcher = scratch + 1440;
    try original.write(machine, context_address);
    try record.write(machine, bridge.guest64, record_address);
    try putPointer(machine, bridge.guest64, pointers, record_address);
    try putPointer(machine, bridge.guest64, pointers + if (bridge.guest64) @as(u64, 8) else 4, context_address);
    try machine.setScalarRegister("rsp", scratch);
    var handled = try vectored(bridge, machine, pointers, false);
    if (!handled and !bridge.guest64) {
        var frame = try pointer(machine, false, bridge.thread_base);
        const stack_base = try pointer(machine, false, bridge.thread_base + 4);
        const stack_limit = try pointer(machine, false, bridge.thread_base + 8);
        for (0..65536) |_| {
            if (frame == 0xffffffff) break;
            if (bridge.termination_guard) |depth| {
                if (frame >= bridge.callback_stacks[depth - 1]) break;
            }
            if (frame < stack_limit or frame > stack_base or stack_base - frame < 8 or frame & 3 != 0) {
                try unwind.write(u32, machine, record_address + 4, record.flags | 8);
                break;
            }
            const handler = try pointer(machine, false, frame + 4);
            try validateHandler(machine, bridge.currentRegistry(), handler);
            const disposition = try bridge.runCallbackConvention(handler, &.{ record_address, frame, context_address, dispatcher }, &.{ 0, 0, 0, 0 }, false, null);
            if (disposition == 0) {
                handled = true;
                break;
            }
            if (disposition != 1) return error.Capability;
            const next = try pointer(machine, false, frame);
            if (next != 0xffffffff and next <= frame) return error.Capability;
            frame = next;
        }
    } else if (!handled) {
        var walking = original;
        const walking_storage = (std.math.sub(u64, scratch, 1280) catch return error.MemoryFault) & ~@as(u64, 15);
        try machine.setScalarRegister("rsp", walking_storage - 128);
        for (0..65536) |_| {
            const pc = walking.pc();
            const stack = walking.stack();
            if (pc == 0) break;
            if (bridge.termination_guard) |depth| {
                if (pc == bridge.callback_continuations[depth - 1]) break;
            }
            const function = try unwind.find(machine, bridge.currentRegistry(), pc);
            const result = try unwind.virtual(machine, function, pc, &walking, 1);
            if (result.handler != 0) {
                try walking.write(machine, walking_storage);
                const entry = function orelse return error.InvalidModel;
                var bytes: [80]u8 = @splat(0);
                const fields = [_]u64{ pc, entry.image.base, entry.address, result.frame, 0, walking_storage, result.handler, result.data, 0 };
                for (fields, 0..) |value, index| std.mem.writeInt(u64, bytes[index * 8 ..][0..8], value, .little);
                try machine.memory.write(dispatcher, &bytes);
                const disposition = try bridge.runCallback(result.handler, &.{ record_address, result.frame, context_address, dispatcher }, &.{ 0, 0, 0, 0 });
                if (disposition == 0) {
                    handled = true;
                    break;
                }
                if (disposition != 1) return error.Capability;
            }
            if (walking.stack() <= stack) return error.Capability;
            const limit = try pointer(machine, true, bridge.thread_base + 8);
            if (walking.stack() >= limit) break;
        }
    }
    if (!handled and bridge.termination_guard != null) {
        bridge.termination_fault = true;
        return error.ProcessExit;
    }
    if (!handled) {
        const process = bridge.exceptions orelse return error.InvalidModel;
        try bridge.lockLoader();
        const filter = process.filter;
        bridge.unlockLoader();
        if (filter != 0) handled = @as(u32, @truncate(try bridge.runCallback(filter, &.{pointers}, &.{0}))) == 0xffffffff;
    }
    if (handled and record.flags & 1 == 0) {
        _ = try vectored(bridge, machine, pointers, true);
        const continued = try Context.read(machine, bridge.guest64, context_address);
        return transfer(bridge, machine, &continued, owner);
    }
    if (handled and record.code != 0xc0000025) {
        return dispatch(bridge, machine, .{ .code = 0xc0000025, .flags = 1, .nested = record_address, .address = original.pc() }, original);
    }
    bridge.exit_code = record.code;
    return error.ProcessExit;
}

pub fn validateHandler(machine: *vm.Context, registry: @import("lookup.zig").Registry, handler: u64) v.Error!void {
    for (registry.modules) |image| {
        if (image.sdk or handler < image.base or handler - image.base >= image.bytes) continue;
        const pe = try unwind.imageRead(u32, machine, image, 0x3c);
        const optional: u64 = @as(u64, pe) + 24;
        if (try unwind.imageRead(u16, machine, image, optional + 70) & 0x400 != 0) return error.Capability;
        if (try unwind.imageRead(u32, machine, image, optional + 92) <= 10) return;
        const rva = try unwind.imageRead(u32, machine, image, optional + 96 + 10 * 8);
        const bytes = try unwind.imageRead(u32, machine, image, optional + 100 + 10 * 8);
        if (bytes < 72) return;
        if (try unwind.imageRead(u32, machine, image, rva) < 72) return;
        const table = try unwind.imageRead(u32, machine, image, @as(u64, rva) + 64);
        const count = try unwind.imageRead(u32, machine, image, @as(u64, rva) + 68);
        if (table == 0 or count == 0) return;
        if (count > 1_000_000 or table < image.base) return error.Capability;
        var first: usize = 0;
        var last: usize = count;
        while (first < last) {
            const middle = first + (last - first) / 2;
            const target = try unwind.imageRead(u32, machine, image, table - image.base + middle * 4);
            if (handler - image.base == target) return;
            if (handler - image.base < target) last = middle else first = middle + 1;
        }
        return error.Capability;
    }
}
