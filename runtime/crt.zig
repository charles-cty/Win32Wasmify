//! CRT initialization tables contain guest function addresses at the guest width.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const exceptions = @import("exceptions.zig");
const profile = @import("profile.zig");
const mem = @import("memory.zig");

const Table = struct { first: u64, last: u64, end: u64 };
const Allocation = struct { address: u64, bytes: usize };

pub const Thread = struct {
    invalid_handler: u64 = 0,
    terminate_handler: u64 = 0,
    unexpected_handler: u64 = 0,
    exception_signals: [3]u64 = @splat(0),
};
pub const State = struct {
    invalid_handler: u64 = 0,
    purecall_handler: u64 = 0,
    signals: [23]u64 = @splat(0),
};

extern fn _cexit() void;
extern fn ExitProcess(u32) noreturn;
extern fn wani_crt_dll_main(?*anyopaque, u32, ?*anyopaque) c_int;

pub fn detach() void {
    if (comptime profile.uses_sdk) {
        _ = wani_crt_dll_main(null, 0, @ptrFromInt(1));
    }
}

pub const Process = struct {
    memory: ?*mem.Memory = null,
    allocations: std.ArrayList(Allocation) = .empty,
    executing_tables: std.ArrayList(u64) = .empty,
    tls_callback: u64 = 0,
    states: [4]State = @splat(.{}),
    abort_behavior: [2]u32 = .{ 2, 0 },
    normal: std.ArrayList(u64) = .empty,
    quick: std.ArrayList(u64) = .empty,

    pub fn deinit(self: *Process, allocator: v.Allocator) void {
        self.allocations.deinit(allocator);
        self.executing_tables.deinit(allocator);
        self.normal.deinit(allocator);
        self.quick.deinit(allocator);
    }
};

pub fn invalidHandler(bridge: anytype, address: ?u64, thread: bool) v.Error!u64 {
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const process = bridge.crt orelse return error.InvalidModel;
    const slot = if (thread) &bridge.crtThread().invalid_handler else &process.states[bridge.crt_domain].invalid_handler;
    const previous = slot.*;
    if (address) |value| slot.* = value;
    return previous;
}

pub fn failFast(bridge: anytype) v.Error!u64 {
    bridge.exit_code = 0xc0000409;
    if (comptime profile.uses_sdk) ExitProcess(0xc0000409);
    return error.ProcessExit;
}

pub fn invalidParameter(bridge: anytype, arguments: []const u64, noreturn_: bool) v.Error!u64 {
    const local = try invalidHandler(bridge, null, true);
    const handler = if (local != 0) local else try invalidHandler(bridge, null, false);
    if (handler == 0) return failFast(bridge);
    _ = try bridge.runCallbackConvention(handler, arguments, &.{ 0, 0, 0, 4, 0 }, false, null);
    if (noreturn_) return failFast(bridge);
    return 0;
}

fn width(bridge: anytype) u64 {
    return if (bridge.guest64) 8 else 4;
}

pub fn purecallHandler(bridge: anytype, address: ?u64) v.Error!u64 {
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const process = bridge.crt orelse return error.InvalidModel;
    const state = &process.states[bridge.crt_domain];
    const previous = state.purecall_handler;
    if (address) |value| state.purecall_handler = value;
    return previous;
}

pub fn purecall(bridge: anytype) v.Error!u64 {
    const handler = try purecallHandler(bridge, null);
    if (handler != 0)
        _ = try bridge.runCallbackConvention(handler, &.{}, &.{}, false, null);
    return failFast(bridge);
}

pub fn terminationHandler(bridge: anytype, address: ?u64, unexpected: bool) v.Error!u64 {
    const thread = bridge.crtThread();
    const slot = if (unexpected) &thread.unexpected_handler else &thread.terminate_handler;
    const previous = if (slot.* != 0 or bridge.crt_domain == 3) slot.* else try bridge.crtDefault(unexpected);
    if (address) |value| slot.* = value;
    return previous;
}

pub fn abortBehavior(bridge: anytype, flags: u32, mask: u32) v.Error!u64 {
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const process = bridge.crt orelse return error.InvalidModel;
    const slot = &process.abort_behavior[if (bridge.crt_domain == 3) @as(usize, 1) else 0];
    const previous = slot.*;
    slot.* = (previous & ~mask) | (flags & mask);
    return previous;
}

pub fn abort(bridge: anytype, machine: *vm.Context) v.Error!u64 {
    try @import("signals.zig").abortSignal(bridge);
    const behavior = try abortBehavior(bridge, 0, 0);
    if (bridge.crt_domain != 3 and behavior & 2 != 0) return failFast(bridge);
    bridge.exit_code = 3;
    _ = machine;
    return error.ProcessExit;
}

pub fn terminate(bridge: anytype, machine: *vm.Context, unexpected: bool) v.Error!u64 {
    const thread = bridge.crtThread();
    const handler = if (unexpected) thread.unexpected_handler else thread.terminate_handler;
    if (handler != 0 and (bridge.crt_domain == 3 or handler != try bridge.crtDefault(unexpected))) {
        const previous_guard = bridge.termination_guard;
        if (!unexpected) bridge.termination_guard = bridge.callback_depth + 1;
        defer bridge.termination_guard = previous_guard;
        _ = bridge.runCallbackConvention(handler, &.{}, &.{}, false, null) catch |failure| {
            if (failure != error.ProcessExit or !bridge.termination_fault) return failure;
            bridge.termination_fault = false;
            bridge.termination_guard = previous_guard;
            return abort(bridge, machine);
        };
    }
    if (unexpected) return terminate(bridge, machine, false);
    return abort(bridge, machine);
}

fn emptyTable(bridge: anytype) Table {
    // Fields are opaque to the CRT caller. Use a guest-width empty sentinel.
    const sentinel: u64 = if (bridge.guest64) std.math.maxInt(u64) else std.math.maxInt(u32);
    return .{ .first = sentinel, .last = sentinel, .end = sentinel };
}

fn readTable(bridge: anytype, machine: *vm.Context, address: u64) v.Error!Table {
    const last_slot = std.math.add(u64, address, width(bridge)) catch return error.Capability;
    const end_slot = std.math.add(u64, last_slot, width(bridge)) catch return error.Capability;
    return .{
        .first = try exceptions.pointer(machine, bridge.guest64, address),
        .last = try exceptions.pointer(machine, bridge.guest64, last_slot),
        .end = try exceptions.pointer(machine, bridge.guest64, end_slot),
    };
}

fn writeTable(bridge: anytype, machine: *vm.Context, address: u64, table: Table) v.Error!void {
    const last_slot = std.math.add(u64, address, width(bridge)) catch return error.Capability;
    const end_slot = std.math.add(u64, last_slot, width(bridge)) catch return error.Capability;
    try exceptions.putPointer(machine, bridge.guest64, address, table.first);
    try exceptions.putPointer(machine, bridge.guest64, last_slot, table.last);
    try exceptions.putPointer(machine, bridge.guest64, end_slot, table.end);
}

fn tableSize(bridge: anytype, table: Table) v.Error!usize {
    if (table.last < table.first or table.end < table.last or
        (table.end - table.first) % width(bridge) != 0 or
        (table.last - table.first) % width(bridge) != 0) return error.Capability;
    const count = (table.end - table.first) / width(bridge);
    if (count > 1_000_000) return error.Limit;
    return @intCast(count);
}

fn allocateTable(bridge: anytype, count: usize) v.Error!Allocation {
    const process = bridge.crt orelse return error.InvalidModel;
    const memory = process.memory orelse return error.InvalidModel;
    try process.allocations.ensureUnusedCapacity(bridge.allocator, 1);
    const bytes = count * @as(usize, @intCast(width(bridge)));
    const address = if (comptime mem.native64)
        try memory.allocate(bytes, .read_write, !bridge.guest64)
    else standard: {
        // Standard execution keeps guest addresses separate from Wasm pointers.
        // Search complete extents so a table cannot overlap an image or stack.
        var candidate: u64 = 0x10000;
        while (true) {
            const end = std.math.add(u64, candidate, bytes) catch return error.OutOfMemory;
            if (end > 0x1_0000_0000) return error.OutOfMemory;
            var next = candidate;
            for (memory.mappings.items) |mapping| {
                if (mapping.start < end and candidate < mapping.end) next = @max(next, mapping.end);
            }
            if (next == candidate) break;
            candidate = std.mem.alignForward(u64, next, 16);
        }
        const zero = try bridge.allocator.alloc(u8, bytes);
        defer bridge.allocator.free(zero);
        @memset(zero, 0);
        try memory.map(candidate, zero, .read_write);
        break :standard candidate;
    };
    const allocation: Allocation = .{ .address = address, .bytes = bytes };
    process.allocations.appendAssumeCapacity(allocation);
    return allocation;
}

fn releaseTable(bridge: anytype, table: Table) v.Error!void {
    const process = bridge.crt orelse return error.InvalidModel;
    for (process.allocations.items, 0..) |allocation, index| {
        if (allocation.address != table.first) continue;
        if (allocation.bytes != table.end - table.first) return error.Capability;
        try process.memory.?.unmap(allocation.address, allocation.bytes);
        _ = process.allocations.orderedRemove(index);
        return;
    }
    return error.Capability;
}

pub fn initializeTable(bridge: anytype, machine: *vm.Context, address: u64) v.Error!u64 {
    if (address == 0) return std.math.maxInt(u32);
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const table = try readTable(bridge, machine, address);
    if (table.first == table.end) try writeTable(bridge, machine, address, emptyTable(bridge));
    return 0;
}

pub fn registerTable(bridge: anytype, machine: *vm.Context, address: u64, callback: u64) v.Error!u64 {
    if (address == 0) return std.math.maxInt(u32);
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    var table = try readTable(bridge, machine, address);
    const capacity = try tableSize(bridge, table);
    if (table.last == table.end) {
        const count = if (capacity == 0) 32 else std.math.mul(usize, capacity, 2) catch return error.Limit;
        if (count > 1_000_000) return error.Limit;
        const allocation = allocateTable(bridge, count) catch |failure| {
            if (failure == error.OutOfMemory) return std.math.maxInt(u32);
            return failure;
        };
        const old = table;
        const used = table.last - table.first;
        var offset: u64 = 0;
        while (offset < used) : (offset += width(bridge)) {
            const value = try exceptions.pointer(machine, bridge.guest64, old.first + offset);
            try exceptions.putPointer(machine, bridge.guest64, allocation.address + offset, value);
        }
        table = .{ .first = allocation.address, .last = allocation.address + used, .end = allocation.address + allocation.bytes };
        try writeTable(bridge, machine, address, table);
        if (capacity != 0) try releaseTable(bridge, old);
    }
    try exceptions.putPointer(machine, bridge.guest64, table.last, callback);
    table.last += width(bridge);
    try writeTable(bridge, machine, address, table);
    return 0;
}

pub fn executeTable(bridge: anytype, machine: *vm.Context, address: u64) v.Error!u64 {
    if (address == 0) return std.math.maxInt(u32);
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const process = bridge.crt orelse return error.InvalidModel;
    for (process.executing_tables.items) |active| if (active == address) return error.Capability;
    try process.executing_tables.append(bridge.allocator, address);
    defer _ = process.executing_tables.pop();
    for (0..1_000_000) |_| {
        var table = try readTable(bridge, machine, address);
        const capacity = try tableSize(bridge, table);
        if (table.first == table.last) {
            if (capacity != 0) try releaseTable(bridge, table);
            try writeTable(bridge, machine, address, emptyTable(bridge));
            return 0;
        }
        table.last -= width(bridge);
        const callback = try exceptions.pointer(machine, bridge.guest64, table.last);
        try exceptions.putPointer(machine, bridge.guest64, table.last, 0);
        try writeTable(bridge, machine, address, table);
        if (callback != 0) _ = try bridge.runApplicationCallback(callback, &.{}, &.{});
        // Re-read after callbacks: registration, recursion and nonlocal transfers
        // can change the table or replace its allocation.
    }
    return error.Limit;
}

pub fn registerTls(bridge: anytype, address: u64) v.Error!u64 {
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const process = bridge.crt orelse return error.InvalidModel;
    if (process.tls_callback != 0) {
        // UCRT treats registering a second callback as a fatal programmer error.
        bridge.exit_code = 0xc0000409;
        if (comptime profile.uses_sdk) ExitProcess(bridge.exit_code.?);
        return error.ProcessExit;
    }
    process.tls_callback = address;
    return 0;
}

pub fn registerExit(bridge: anytype, address: u64, quick: bool, pointer_result: bool) v.Error!u64 {
    if (address == 0) return 0;
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const process = bridge.crt orelse return error.InvalidModel;
    const callbacks = if (quick) &process.quick else &process.normal;
    callbacks.append(bridge.allocator, address) catch return if (pointer_result) 0 else std.math.maxInt(u32);
    return if (pointer_result) address else 0;
}

pub fn cleanup(bridge: anytype, quick: bool) v.Error!u64 {
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const process = bridge.crt orelse return error.InvalidModel;
    if (!quick and process.tls_callback != 0) {
        _ = try bridge.runCallback(process.tls_callback, &.{ 0, 0, 0 }, &.{ 0, 4, 0 });
    }
    const callbacks = if (quick) &process.quick else &process.normal;
    for (0..1_000_000) |_| {
        const address = callbacks.pop() orelse {
            if (comptime profile.uses_sdk) {
                // Native SDK cleanup owns its own Wasm callbacks and stream state.
                // Guest callbacks have already executed through the x86 engine.
                if (!quick) _cexit();
            }
            return 0;
        };
        _ = try bridge.runApplicationCallback(address, &.{}, &.{});
    }
    return error.Limit;
}

pub fn initialize(bridge: anytype, machine: *vm.Context, first: u64, last: u64, checked: bool) v.Error!u64 {
    if (first >= last) return 0;
    const pointer_bytes = width(bridge);
    if ((last - first) % pointer_bytes != 0) return error.Capability;
    if ((last - first) / pointer_bytes > 1_000_000) return error.Limit;
    var cursor = first;
    while (cursor != last) : (cursor = std.math.add(u64, cursor, pointer_bytes) catch return error.Capability) {
        // Read each entry after its predecessor returns: constructors can change
        // later entries or run another initialization table recursively.
        const address = try exceptions.pointer(machine, bridge.guest64, cursor);
        if (address == 0) continue;
        const result: u32 = @truncate(try bridge.runCallbackConvention(address, &.{}, &.{}, false, null));
        if (checked and result != 0) return result;
    }
    return 0;
}
