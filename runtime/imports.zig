//! Loader-owned Win32 entries adapt APIs; architectural returns execute in Sail.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const abi = @import("abi.zig");
const X86 = @import("x86.zig").X86;
const lookup = @import("lookup.zig");
const profile = @import("profile.zig");
const loader = @import("loader.zig");
pub const Api = enum {
    get_last_error,
    set_last_error,
    exit_process,
    get_module_handle_a,
    get_module_handle_w,
    get_proc_address,
    load_library_a,
    load_library_w,
    free_library,
    sdk,
};
pub const Binding = struct { address: u64, api: Api, sdk_id: u32, parameters: []const abi.Parameter, result: abi.Result, code: []const u8 };
const SdkContext = extern struct {
    address_bits: u32,
    context: *anyopaque,
    callback: *const fn (*anyopaque, u64, [*]const u64, [*]const u8, u32, *u64) callconv(.c) u32,
    callback_status: u32 = 0,
};
extern fn wani_initialize_guest() u32;
extern fn wani_swap_last_error_storage(usize) usize;
extern fn wani_pe_abi() u64;
extern fn wani_pe_invoke(*SdkContext, u32, [*]const u64, u32, *u64) u32;
extern fn LdrLockLoaderLock(u32, ?*u32, *usize) u32;
extern fn LdrUnlockLoaderLock(u32, usize) u32;

pub const Bridge = struct {
    allocator: v.Allocator,
    guest64: bool,
    entries: []const Binding,
    registry: lookup.Registry = .{},
    loader: ?*loader.Manager = null,
    last_error_address: u64 = 0,
    pending_return: ?u64 = null,
    calls: u64 = 0,
    exit_code: ?u32 = null,
    execution: ?*@import("flow.zig").Context = null,
    active_machine: ?*vm.Context = null,
    thread_base: u64 = 0,
    loader_locks: u32 = 0,
    loader_cookie: usize = 0,
    previous_loader_base: u64 = 0,

    pub fn lockLoader(self: *Bridge) v.Error!void {
        if (comptime profile.uses_sdk) {
            var cookie: usize = 0;
            if (LdrLockLoaderLock(0, null, &cookie) != 0) return error.Capability;
            if (self.loader_locks == 0) {
                self.loader_cookie = cookie;
                if (self.loader) |manager| {
                    self.previous_loader_base = manager.thread_base;
                    manager.thread_base = self.thread_base;
                }
            }
            self.loader_locks += 1;
        }
    }

    pub fn unlockLoader(self: *Bridge) void {
        if (comptime profile.uses_sdk) {
            std.debug.assert(self.loader_locks != 0);
            self.loader_locks -= 1;
            if (self.loader_locks == 0) if (self.loader) |manager| {
                manager.thread_base = self.previous_loader_base;
            };
            if (LdrUnlockLoaderLock(0, self.loader_cookie) != 0) @trap();
        }
    }

    pub fn selectLastError(self: *Bridge, address: u64) u64 {
        _ = self;
        return if (comptime profile.uses_sdk) wani_swap_last_error_storage(@intCast(address)) else 0;
    }

    pub fn initialize(self: *Bridge) v.Error!void {
        _ = self;
        if (comptime profile.uses_sdk) {
            if (wani_pe_abi() != profile.sdk_abi) return error.InvalidModel;
            _ = wani_initialize_guest();
        }
    }
    pub fn hook(self: *Bridge) X86.ImportHook {
        return .{ .context = self, .before = before, .after = after };
    }
    fn entryAt(self: *const Bridge, address: u64) ?Binding {
        var low: usize = 0;
        var high = self.entries.len;
        while (low < high) {
            const index = low + (high - low) / 2;
            const entry = self.entries[index];
            if (entry.address == address) return entry;
            if (entry.address < address) low = index + 1 else high = index;
        }
        return null;
    }
    fn before(context: *anyopaque, machine: *vm.Context, address: u64) v.Error!X86.Action {
        const self: *Bridge = @ptrCast(@alignCast(context));
        if (self.loader) |manager| {
            if (address == manager.continuation and manager.accepts(address)) {
                try manager.returned(machine);
                return self.advanceLoader(machine);
            }
        }
        if (self.pending_return) |pending| {
            if (pending == address) return .proceed;
            self.pending_return = null;
        }
        if (self.entryAt(address)) |entry| {
            if (!machine.memory.matches(address, entry.code)) return .proceed;
            var arena = std.heap.ArenaAllocator.init(self.allocator);
            defer arena.deinit();
            const arguments = try abi.arguments(arena.allocator(), machine, self.guest64, entry.parameters);
            if (entry.api == .load_library_a or entry.api == .load_library_w or entry.api == .free_library) {
                try self.lockLoader();
                errdefer self.unlockLoader();
                const manager = self.loader orelse return error.Capability;
                self.calls = std.math.add(u64, self.calls, 1) catch return error.Limit;
                if (entry.api == .free_library) {
                    try manager.free(address, arguments[0]);
                } else {
                    if (arguments[0] == 0) return error.Capability;
                    const name = if (entry.api == .load_library_w)
                        try lookup.ascii(&machine.memory, arena.allocator(), arguments[0], true)
                    else
                        try lookup.ascii(&machine.memory, arena.allocator(), arguments[0], false);
                    const saved_error = try self.lastError(machine);
                    try manager.load(machine, address, name);
                    // Runtime file I/O uses the SDK. Guest callbacks keep their
                    // own LastError writes after this internal preparation.
                    try self.setLastError(machine, saved_error);
                }
                return self.advanceLoader(machine);
            }
            const queries_loader = entry.api == .get_module_handle_a or entry.api == .get_module_handle_w or entry.api == .get_proc_address;
            if (queries_loader) try self.lockLoader();
            defer if (queries_loader) self.unlockLoader();
            const value = try self.invoke(machine, entry, arguments);
            try abi.result(arena.allocator(), machine, self.guest64, entry.result, value);
            self.pending_return = address;
            self.calls = std.math.add(u64, self.calls, 1) catch return error.Limit;
            return .proceed;
        }
        return .proceed;
    }

    fn advanceLoader(self: *Bridge, machine: *vm.Context) v.Error!X86.Action {
        const manager = self.loader orelse return error.InvalidModel;
        const completed = (try manager.advance(machine)) orelse return .redirect;
        if (completed.kind == .notification) {
            var arena = std.heap.ArenaAllocator.init(self.allocator);
            defer arena.deinit();
            try abi.setRegister(arena.allocator(), machine, "rip", completed.entry);
            return .redirect;
        }
        if (completed.failure) |failure| try self.setLastError(machine, failure);
        var arena = std.heap.ArenaAllocator.init(self.allocator);
        defer arena.deinit();
        try abi.result(arena.allocator(), machine, self.guest64, if (completed.kind == .load) .handle else .u32, completed.value);
        self.pending_return = completed.entry;
        self.unlockLoader();
        return .redirect;
    }

    pub fn notifyLoaded(self: *Bridge, context: *@import("flow.zig").Context, reason: u32, reserved: u64, tls: bool) v.Error!void {
        const manager = self.loader orelse return;
        try self.lockLoader();
        defer self.unlockLoader();
        try manager.notify(context.stop, reason, reserved, tls);
        _ = try self.advanceLoader(&context.cpu.machine);
        if (@import("execution_options").regions) {
            @import("regions.zig").run(context);
        } else {
            @import("blocks.zig").run(context);
        }
        if (context.failure) |failure| return failure;
    }

    fn currentRegistry(self: *const Bridge) lookup.Registry {
        return if (self.loader) |manager| manager.registry() else self.registry;
    }

    fn lastError(self: *const Bridge, machine: *vm.Context) v.Error!u32 {
        var bytes: [4]u8 = undefined;
        try machine.memory.readInto(self.last_error_address, &bytes, false);
        return std.mem.readInt(u32, &bytes, .little);
    }
    fn after(context: *anyopaque, address: u64) void {
        const self: *Bridge = @ptrCast(@alignCast(context));
        if (self.pending_return == address) self.pending_return = null;
    }

    fn invoke(self: *Bridge, machine: *vm.Context, binding: Binding, args: []const u64) v.Error!u64 {
        const api = binding.api;
        switch (api) {
            .get_last_error => {
                var bytes: [4]u8 = undefined;
                try machine.memory.readInto(self.last_error_address, &bytes, false);
                return std.mem.readInt(u32, &bytes, .little);
            },
            .set_last_error => {
                try self.setLastError(machine, @intCast(args[0]));
                return 0;
            },
            .get_module_handle_a, .get_module_handle_w => {
                const value = if (api == .get_module_handle_w)
                    try self.currentRegistry().handle(&machine.memory, self.allocator, args[0], true)
                else
                    try self.currentRegistry().handle(&machine.memory, self.allocator, args[0], false);
                if (value == 0) try self.setLastError(machine, 126);
                return value;
            },
            .get_proc_address => {
                switch (try self.currentRegistry().procedure(&machine.memory, self.allocator, args[0], args[1])) {
                    .found => |value| return value,
                    .missing => |failure| {
                        try self.setLastError(machine, @intFromEnum(failure));
                        return 0;
                    },
                }
            },
            .exit_process => {
                self.exit_code = @intCast(args[0]);
                return error.ProcessExit;
            },
            else => return if (comptime profile.uses_sdk) self.invokeSdk(machine, binding.sdk_id, args) else error.Capability,
        }
    }
    fn setLastError(self: *Bridge, machine: *vm.Context, value: u32) v.Error!void {
        var bytes: [4]u8 = undefined;
        std.mem.writeInt(u32, &bytes, value, .little);
        try machine.memory.write(self.last_error_address, &bytes);
    }
    fn invokeSdk(self: *Bridge, machine: *vm.Context, id: u32, args: []const u64) v.Error!u64 {
        const previous = self.active_machine;
        self.active_machine = machine;
        defer self.active_machine = previous;
        var context: SdkContext = .{ .address_bits = if (self.guest64) 64 else 32, .context = self, .callback = sdkCallback };
        var result: u64 = 0;
        const status = wani_pe_invoke(&context, id, args.ptr, @intCast(args.len), &result);
        if (status != 0) return v.statusError(status);
        return result;
    }

    fn sdkCallback(user_context: *anyopaque, address: u64, arguments: [*]const u64, widths: [*]const u8, count: u32, result: *u64) callconv(.c) u32 {
        const self: *Bridge = @ptrCast(@alignCast(user_context));
        result.* = self.runCallback(address, arguments[0..count], widths[0..count]) catch |failure| return v.modelStatus(failure);
        return 0;
    }

    pub fn runCallback(self: *Bridge, address: u64, arguments: []const u64, widths: []const u8) v.Error!u64 {
        const execution = self.execution orelse return error.InvalidModel;
        const machine = self.active_machine orelse return error.InvalidModel;
        const continuation = execution.stop + 0x200;
        var frame = try @import("callback.zig").Frame.beginTyped(machine, self.guest64, continuation, address, arguments, widths);
        defer frame.deinit();
        const pending = self.pending_return;
        self.pending_return = null;
        defer self.pending_return = pending;
        var nested = execution.*;
        nested.stop = continuation;
        nested.failure = null;
        self.execution = &nested;
        defer self.execution = execution;
        if (@import("execution_options").regions) @import("regions.zig").run(&nested) else @import("blocks.zig").run(&nested);
        execution.remaining = nested.remaining;
        if (nested.failure) |failure| return failure;
        return frame.complete(machine);
    }
};
