//! Loader-owned Win32 entries adapt APIs; architectural returns execute in Sail.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const abi = @import("abi.zig");
const X86 = @import("x86.zig").X86;
const lookup = @import("lookup.zig");
const profile = @import("profile.zig");
const loader = @import("loader.zig");
const exceptions = @import("exceptions.zig");
const matherr = @import("matherr.zig");
const Context = @import("context.zig").Context;
const unwind = @import("unwind.zig");
extern fn strlen([*:0]const u8) usize;
extern fn wcslen([*:0]const u16) usize;
pub const Api = enum {
    get_startup_info_w,
    get_startup_info_a,
    get_command_line_w,
    get_command_line_a,
    get_environment_strings_w,
    get_environment_strings_a,
    free_environment_strings,
    heap_allocate,
    heap_reallocate,
    heap_free,
    heap_destroy,
    rtl_heap_destroy,
    is_debugger_present,
    get_last_error,
    tls_alloc,
    tls_free,
    tls_get_value,
    tls_set_value,
    fls_alloc,
    fls_free,
    fls_get_value,
    fls_get_value2,
    initialize_critical_section,
    rtl_initialize_critical_section,
    fls_set_value,
    exit_thread,
    free_library_and_exit_thread,
    set_user_matherr,
    set_last_error,
    exit_process,
    get_module_handle_a,
    get_module_handle_w,
    get_module_handle_ex_a,
    get_module_handle_ex_w,
    get_module_file_name_a,
    get_module_file_name_w,
    pc_to_file_header,
    get_proc_address,
    load_library_a,
    load_library_w,
    load_library_ex_a,
    load_library_ex_w,
    free_library,
    resolve_delay_loaded_api,
    delay_load_failure_hook,
    raise_exception,
    rtl_raise_exception,
    rtl_raise_status,
    capture_context,
    restore_context,
    continue_context,
    add_vectored_exception_handler,
    remove_vectored_exception_handler,
    add_vectored_continue_handler,
    remove_vectored_continue_handler,
    set_unhandled_exception_filter,
    unhandled_exception_filter,
    lookup_function_entry,
    virtual_unwind,
    unwind,
    unwind_ex,
    c_specific_handler,
    setjmp,
    setjmp3,
    longjmp,
    except_handler4,
    except_handler3,
    local_unwind2,
    local_unwind4,
    cxx_throw,
    cxx_frame_handler,
    current_exception,
    current_exception_context,
    initterm,
    initterm_e,
    register_tls_atexit,
    crt_table_initialize,
    crt_table_register,
    crt_table_execute,
    invalid_parameter,
    purecall,
    purecall_handler_get,
    purecall_handler_set,
    crt_signal,
    crt_raise,
    crt_exception_pointers,
    crt_fpecode,
    crt_filter_exe,
    crt_filter_dll,
    crt_terminate,
    terminate_handler_set,
    terminate_handler_get,
    crt_unexpected,
    unexpected_handler_set,
    unexpected_handler_get,
    crt_abort,
    abort_behavior,
    crt_sort,
    crt_sort_s,
    crt_search,
    crt_search_s,
    invalid_parameter_noinfo,
    invalid_parameter_noreturn,
    invalid_handler_get,
    invalid_handler_set,
    invalid_thread_handler_get,
    invalid_thread_handler_set,
    crt_atexit,
    crt_onexit,
    crt_at_quick_exit,
    crt_cexit,
    crt_c_exit,
    crt_exit,
    crt_quick_exit,
    sdk,
};
pub const Binding = struct { address: u64, api: Api, sdk_id: u32, crt_domain: u32, parameters: []const abi.Parameter, result: abi.Result, code: []const u8 };
const SdkContext = extern struct {
    address_bits: u32,
    context: *anyopaque,
    callback: *const fn (*anyopaque, u64, [*]const u64, [*]const u8, u32, *u64) callconv(.c) u32,
    callback_status: u32 = 0,
    invalid_parameter: ?*const fn (*anyopaque, [*]const u64) callconv(.c) u32 = null,
    crt_domain: u32,
    read_memory: ?*const fn (*anyopaque, u64, [*]u8, u32) callconv(.c) u32 = null,
    write_memory: ?*const fn (*anyopaque, u64, [*]const u8, u32) callconv(.c) u32 = null,
    math_error: *const fn (*anyopaque, *matherr.Exception, *c_int) callconv(.c) u32,
};
extern fn wani_pe_select_context(?*SdkContext) ?*SdkContext;
extern fn wani_crt_select_domain(u32) u32;
extern fn wani_crt_thread_data_get() ?*anyopaque;
extern fn wani_crt_thread_data_bytes() usize;
extern fn wani_crt_float_select(?*v.FloatState) ?*v.FloatState;
extern fn wani_initialize_guest() u32;
extern fn wani_swap_last_error_storage(usize) usize;
extern fn wani_pe_abi() u64;
extern fn wani_pe_invoke(*SdkContext, u32, [*]const u64, u32, *u64) u32;
extern fn LdrLockLoaderLock(u32, ?*u32, *usize) u32;
extern fn LdrUnlockLoaderLock(u32, usize) u32;

pub const Bridge = struct {
    const Jump = struct { buffer: u64, depth: usize };
    allocator: v.Allocator,
    guest64: bool,
    entries: []const Binding,
    registry: lookup.Registry = .{},
    loader: ?*loader.Manager = null,
    last_error_address: u64 = 0,
    pending_return: ?u64 = null,
    calls: u64 = 0,
    exit_code: ?u32 = null,
    unload_exit: ?struct { entry: u64, code: u32 } = null,
    execution: ?*@import("flow.zig").Context = null,
    active_machine: ?*vm.Context = null,
    thread_base: u64 = 0,
    loader_locks: u32 = 0,
    loader_cookie: usize = 0,
    previous_loader_base: u64 = 0,
    exceptions: ?*exceptions.Process = null,
    crt: ?*@import("crt.zig").Process = null,
    crt_domain: u32 = 1,
    crt_threads: [4]@import("crt.zig").Thread = @splat(.{}),
    callback_depth: usize = 0,
    callback_stacks: [64]u64 = @splat(0),
    callback_origins: [64]@import("context.zig").Context = undefined,
    callback_continuations: [64]u64 = undefined,
    transfer_depth: ?usize = null,
    exception_depth: usize = 0,
    termination_guard: ?usize = null,
    termination_fault: bool = false,
    jumps: std.ArrayList(Jump) = .empty,
    dispatch_origin: ?*const Context = null,
    dispatch_owner: ?usize = null,
    cpp_catches: [64]@import("cpp.zig").Catch = undefined,
    cpp_depth: usize = 0,
    cpp_target: ?@import("cpp.zig").Target = null,
    last_exception_code: u32 = 0,
    last_exception_address: u64 = 0,
    last_exception_parameter: u64 = 0,

    pub fn crtThread(self: *Bridge) *@import("crt.zig").Thread {
        return &self.crt_threads[self.crt_domain];
    }

    pub fn saveJump(self: *Bridge, buffer: u64) v.Error!void {
        for (self.jumps.items) |*jump| if (jump.buffer == buffer) {
            jump.depth = self.callback_depth;
            return;
        };
        try self.jumps.append(self.allocator, .{ .buffer = buffer, .depth = self.callback_depth });
    }

    pub fn jumpDepth(self: *const Bridge, buffer: u64) ?usize {
        for (self.jumps.items) |jump| if (jump.buffer == buffer) return jump.depth;
        return null;
    }

    pub fn deinit(self: *Bridge) void {
        self.jumps.deinit(self.allocator);
    }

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

    pub fn faultHook(self: *Bridge) X86.FaultHook {
        return .{ .context = self, .dispatch = dispatchFailure };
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
            if (entry.api == .load_library_a or entry.api == .load_library_w or entry.api == .load_library_ex_a or entry.api == .load_library_ex_w or entry.api == .free_library or entry.api == .free_library_and_exit_thread) {
                try self.lockLoader();
                var completed = false;
                errdefer if (!completed) self.unlockLoader();
                const manager = self.loader orelse return error.Capability;
                self.calls = std.math.add(u64, self.calls, 1) catch return error.Limit;
                if (entry.api == .free_library or entry.api == .free_library_and_exit_thread) {
                    if (entry.api == .free_library_and_exit_thread) self.unload_exit = .{ .entry = address, .code = @intCast(arguments[1]) };
                    try manager.free(address, arguments[0]);
                } else {
                    const name = if (arguments[0] == 0) null else if (entry.api == .load_library_w or entry.api == .load_library_ex_w)
                        try lookup.ascii(&machine.memory, arena.allocator(), arguments[0], true)
                    else
                        try lookup.ascii(&machine.memory, arena.allocator(), arguments[0], false);
                    const saved_error = try self.lastError(machine);
                    const extended = entry.api == .load_library_ex_a or entry.api == .load_library_ex_w;
                    try manager.load(machine, address, name, if (extended) @intCast(arguments[2]) else 0, if (extended) arguments[1] else 0);
                    // Runtime file I/O uses the SDK. Guest callbacks keep their
                    // own LastError writes after this internal preparation.
                    try self.setLastError(machine, saved_error);
                }
                return self.advanceLoader(machine) catch |failure| {
                    completed = failure == error.ThreadExit;
                    return failure;
                };
            }
            const queries_loader = switch (entry.api) {
                .get_module_handle_a, .get_module_handle_w, .get_module_handle_ex_a, .get_module_handle_ex_w, .get_module_file_name_a, .get_module_file_name_w, .pc_to_file_header, .get_proc_address => true,
                else => false,
            };
            if (queries_loader) try self.lockLoader();
            defer if (queries_loader) self.unlockLoader();
            const previous_machine = self.active_machine;
            self.active_machine = machine;
            defer self.active_machine = previous_machine;
            const previous_domain = self.crt_domain;
            if (entry.crt_domain == 2 or entry.crt_domain == 3 or
                (entry.crt_domain == 1 and self.crt_domain == 3)) self.crt_domain = entry.crt_domain;
            defer self.crt_domain = previous_domain;
            const previous_sdk_domain = if (comptime profile.uses_sdk) wani_crt_select_domain(self.crt_domain) else 0;
            defer if (comptime profile.uses_sdk) {
                _ = wani_crt_select_domain(previous_sdk_domain);
            };
            const value = self.invoke(machine, entry, arguments) catch |failure| {
                if (failure == error.ContextTransfer and self.transfer_depth == self.callback_depth) {
                    self.transfer_depth = null;
                    self.pending_return = null;
                    return .redirect;
                }
                return failure;
            };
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
        if (self.unload_exit) |exit| if (completed.kind == .free and completed.entry == exit.entry) {
            self.unload_exit = null;
            self.unlockLoader();
            self.exit_code = exit.code;
            return error.ThreadExit;
        };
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
        @import("flow.zig").run(context);
        if (context.failure) |failure| return failure;
    }

    pub fn currentRegistry(self: *const Bridge) lookup.Registry {
        return if (self.loader) |manager| manager.registry() else self.registry;
    }

    pub fn crtDefault(self: *const Bridge, unexpected: bool) v.Error!u64 {
        const target: Api = if (unexpected) .crt_terminate else .crt_abort;
        for (self.entries) |entry| if (entry.api == target and entry.crt_domain == 1) return entry.address;
        return error.InvalidModel;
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
            .get_startup_info_w, .get_startup_info_a => {
                const result = if (comptime profile.uses_sdk) try self.invokeSdk(machine, binding.sdk_id, args) else return error.Capability;
                if (comptime @import("memory.zig").native64) {
                    const width: u64 = if (self.guest64) 8 else 4;
                    const owner = machine.memory.shared_owner orelse &machine.memory;
                    for (1..4) |index| {
                        const address = try exceptions.pointer(machine, self.guest64, args[0] + index * width);
                        if (address == 0) continue;
                        const bytes: usize = if (api == .get_startup_info_w)
                            (wcslen(@ptrFromInt(address)) + 1) * 2
                        else
                            strlen(@ptrFromInt(address)) + 1;
                        try owner.borrow(address, bytes);
                    }
                    const reserved_bytes = try unwind.read(u16, machine, args[0] + if (self.guest64) @as(u64, 66) else 50);
                    const reserved = try exceptions.pointer(machine, self.guest64, args[0] + if (self.guest64) @as(u64, 72) else 52);
                    if (reserved_bytes != 0 and reserved != 0) try owner.borrow(reserved, reserved_bytes);
                }
                return result;
            },
            .get_command_line_w, .get_command_line_a => {
                try self.lockLoader();
                defer self.unlockLoader();
                const result = if (comptime profile.uses_sdk) try self.invokeSdk(machine, binding.sdk_id, args) else return error.Capability;
                if (comptime @import("memory.zig").native64) {
                    if (result != 0) {
                        const bytes = if (api == .get_command_line_w)
                            (wcslen(@ptrFromInt(result)) + 1) * 2
                        else
                            strlen(@ptrFromInt(result)) + 1;
                        const owner = machine.memory.shared_owner orelse &machine.memory;
                        try owner.borrow(result, bytes);
                    }
                }
                return result;
            },
            .get_environment_strings_w, .get_environment_strings_a, .free_environment_strings => {
                try self.lockLoader();
                defer self.unlockLoader();
                const result = if (comptime profile.uses_sdk) try self.invokeSdk(machine, binding.sdk_id, args) else return error.Capability;
                if (comptime @import("memory.zig").native64) {
                    if (result != 0) {
                        if (api == .free_environment_strings) {
                            try machine.memory.resizeBorrow(args[0], 0, 0);
                        } else {
                            // Environment blocks end with an extra NUL after the last string.
                            var units: usize = 0;
                            if (api == .get_environment_strings_w) {
                                const strings: [*]const u16 = @ptrFromInt(result);
                                while (strings[units] != 0) units += wcslen(@ptrCast(strings + units)) + 1;
                                units = (units + 1) * 2;
                            } else {
                                const strings: [*]const u8 = @ptrFromInt(result);
                                while (strings[units] != 0) units += strlen(@ptrCast(strings + units)) + 1;
                                units += 1;
                            }
                            try machine.memory.resizeBorrow(result, units, 0);
                        }
                    }
                }
                return result;
            },
            .heap_allocate, .heap_reallocate, .heap_free => {
                try self.lockLoader();
                defer self.unlockLoader();
                const result = if (comptime profile.uses_sdk) try self.invokeSdk(machine, binding.sdk_id, args) else return error.Capability;
                if (comptime @import("memory.zig").native64) {
                    if (result != 0) {
                        if (api == .heap_free or (api == .heap_reallocate and result != args[2]))
                            try machine.memory.resizeBorrow(args[2], 0, args[0]);
                        if (api != .heap_free) {
                            const bytes = if (api == .heap_allocate) args[2] else args[3];
                            try machine.memory.resizeBorrow(result, @intCast(@max(bytes, 1)), args[0]);
                        }
                    }
                }
                return result;
            },
            .heap_destroy, .rtl_heap_destroy => {
                try self.lockLoader();
                defer self.unlockLoader();
                const result = if (comptime profile.uses_sdk) try self.invokeSdk(machine, binding.sdk_id, args) else return error.Capability;
                if (comptime @import("memory.zig").native64) {
                    if ((api == .heap_destroy and result != 0) or (api == .rtl_heap_destroy and result == 0)) machine.memory.releaseHeap(args[0]);
                }
                return result;
            },
            .initialize_critical_section, .rtl_initialize_critical_section => {
                const result = if (comptime profile.uses_sdk) try self.invokeSdk(machine, binding.sdk_id, args) else return error.Capability;
                // SDK debug records have a guest-width layout and can be read
                // by the application, including below reserved linear memory.
                const success = if (api == .rtl_initialize_critical_section) @as(i32, @bitCast(@as(u32, @truncate(result)))) >= 0 else binding.result == .void or result != 0;
                if (!success) return result;
                const debug = try exceptions.pointer(machine, self.guest64, args[0]);
                const absent: u64 = if (self.guest64) std.math.maxInt(u64) else std.math.maxInt(u32);
                if (debug != 0 and debug != absent) {
                    if (comptime @import("memory.zig").native64) try machine.memory.borrow(debug, if (self.guest64) 48 else 32);
                }
                return result;
            },
            .is_debugger_present => {
                const peb = try exceptions.pointer(machine, self.guest64, self.thread_base + @as(u64, if (self.guest64) 0x60 else 0x30));
                var present: [1]u8 = undefined;
                try machine.memory.readInto(peb + 2, &present, false);
                return present[0];
            },
            .set_user_matherr => {
                try matherr.register(self, args[0]);
                return 0;
            },
            .tls_alloc, .tls_free, .tls_get_value, .tls_set_value => {
                try self.lockLoader();
                defer self.unlockLoader();
                const slots = &self.loader.?.dynamic_tls;
                const result = switch (api) {
                    .tls_alloc => try slots.allocate(machine),
                    .tls_free => try slots.free(machine, args[0]),
                    .tls_get_value => try slots.get(machine, self.thread_base, args[0]),
                    .tls_set_value => try slots.set(machine, self.thread_base, args[0], args[1]),
                    else => unreachable,
                };
                if (result.last_error) |code| try self.setLastError(machine, code);
                return result.value;
            },
            .get_last_error => {
                var bytes: [4]u8 = undefined;
                try machine.memory.readInto(self.last_error_address, &bytes, false);
                return std.mem.readInt(u32, &bytes, .little);
            },
            .fls_alloc, .fls_free, .fls_get_value, .fls_get_value2, .fls_set_value => {
                try self.lockLoader();
                defer self.unlockLoader();
                const slots = &self.loader.?.fls;
                const result = switch (api) {
                    .fls_alloc => try slots.allocate(self.allocator, self.thread_base, args[0]),
                    .fls_free => try slots.free(self, args[0]),
                    .fls_get_value, .fls_get_value2 => slots.get(self.thread_base, args[0]),
                    .fls_set_value => try slots.set(self.allocator, self.thread_base, args[0], args[1]),
                    else => unreachable,
                };
                if (api != .fls_get_value2) if (result.last_error) |code| try self.setLastError(machine, code);
                return result.value;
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
            .get_module_handle_ex_a, .get_module_handle_ex_w => {
                if (args[2] == 0) {
                    try self.setLastError(machine, 87);
                    return 0;
                }
                const flags: u32 = @intCast(args[0]);
                var value: u64 = 0;
                var failure: ?u32 = null;
                if (flags & ~@as(u32, 7) != 0 or flags & 3 == 3) failure = 87 else {
                    const registry = self.currentRegistry();
                    const loaded = if (args[1] == 0) registry.byHandle(0) else if (flags & 4 != 0) registry.byAddress(args[1]) else named: {
                        const base = if (api == .get_module_handle_ex_w)
                            try registry.handle(&machine.memory, self.allocator, args[1], true)
                        else
                            try registry.handle(&machine.memory, self.allocator, args[1], false);
                        break :named if (base == 0) null else registry.byHandle(base);
                    };
                    if (loaded) |module| {
                        value = module.base;
                        if (flags & 2 == 0) try self.loader.?.retainHandle(value, flags & 1 != 0);
                    } else failure = 126;
                }
                try exceptions.putPointer(machine, self.guest64, args[2], value);
                if (failure) |code| try self.setLastError(machine, code);
                return @intFromBool(value != 0);
            },
            .get_module_file_name_a, .get_module_file_name_w => {
                const registry = self.currentRegistry();
                const result = if (api == .get_module_file_name_w)
                    try registry.fileName(&machine.memory, self.allocator, args[0], args[1], @intCast(args[2]), true)
                else
                    try registry.fileName(&machine.memory, self.allocator, args[0], args[1], @intCast(args[2]), false);
                try self.setLastError(machine, result.last_error);
                return result.length;
            },
            .pc_to_file_header => {
                const module = self.currentRegistry().byAddress(args[0]);
                const base = if (module) |loaded| loaded.base else 0;
                try exceptions.putPointer(machine, self.guest64, args[1], base);
                return base;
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
            .exit_thread => {
                self.exit_code = @intCast(args[0]);
                return error.ThreadExit;
            },
            .free_library_and_exit_thread => unreachable,
            .resolve_delay_loaded_api => return self.resolveDelay(machine, args),
            .delay_load_failure_hook => {
                const original = try exceptions.captureCaller(machine, self.guest64, 8);
                return exceptions.dispatch(self, machine, .{ .code = 0xc06d007e, .flags = 1, .address = original.pc(), .arguments = args }, original);
            },
            .raise_exception, .rtl_raise_status => {
                const original = try exceptions.captureCaller(machine, self.guest64, if (api == .raise_exception) @as(u64, 16) else 4);
                var information: [15]u64 = @splat(0);
                const count: usize = if (api == .raise_exception) @min(args[2], 15) else 0;
                if (api == .raise_exception) for (information[0..count], 0..) |*value, index| {
                    value.* = try exceptions.pointer(machine, self.guest64, args[3] + index * if (self.guest64) @as(u64, 8) else 4);
                };
                return exceptions.dispatch(self, machine, .{ .code = @truncate(args[0]), .flags = if (api == .raise_exception) @as(u32, @truncate(args[1])) & 1 else 1, .address = original.pc(), .arguments = information[0..count] }, original);
            },
            .rtl_raise_exception => {
                const original = try exceptions.captureCaller(machine, self.guest64, 4);
                const width: u64 = if (self.guest64) 8 else 4;
                const count = try unwind.read(u32, machine, args[0] + 8 + width * 2);
                if (count > 15) return error.Capability;
                var information: [15]u64 = @splat(0);
                for (information[0..count], 0..) |*value, index| value.* = try exceptions.pointer(machine, self.guest64, args[0] + (if (self.guest64) @as(u64, 32) else 20) + index * width);
                return exceptions.dispatch(self, machine, .{ .code = try unwind.read(u32, machine, args[0]), .flags = try unwind.read(u32, machine, args[0] + 4), .nested = try exceptions.pointer(machine, self.guest64, args[0] + 8), .address = original.pc(), .arguments = information[0..count] }, original);
            },
            .capture_context => {
                var context = try exceptions.captureCaller(machine, self.guest64, 4);
                if (!self.guest64) {
                    // The public x86 API captures integer and segment state.
                    context.setFlags(0x10007);
                    const frame = try abi.register(machine, "rbp");
                    context.setReg(5, try unwind.read(u32, machine, frame));
                    context.setPc(try unwind.read(u32, machine, frame + 4));
                    context.setStack(frame + 8);
                }
                try context.write(machine, args[0]);
                return 0;
            },
            .continue_context => {
                const context = try Context.read(machine, self.guest64, args[0]);
                return exceptions.transfer(self, machine, &context, null);
            },
            .restore_context => return @import("seh.zig").restoreContext(self, machine, args[0], args[1]),
            .add_vectored_exception_handler, .add_vectored_continue_handler => {
                try self.lockLoader();
                defer self.unlockLoader();
                return (self.exceptions orelse return error.InvalidModel).add(self.allocator, args[0] != 0, args[1], api == .add_vectored_continue_handler);
            },
            .remove_vectored_exception_handler, .remove_vectored_continue_handler => {
                try self.lockLoader();
                defer self.unlockLoader();
                return (self.exceptions orelse return error.InvalidModel).remove(args[0], api == .remove_vectored_continue_handler);
            },
            .set_unhandled_exception_filter => {
                try self.lockLoader();
                defer self.unlockLoader();
                const process = self.exceptions orelse return error.InvalidModel;
                const previous = process.filter;
                process.filter = args[0];
                return previous;
            },
            .unhandled_exception_filter => {
                try self.lockLoader();
                const filter = (self.exceptions orelse return error.InvalidModel).filter;
                self.unlockLoader();
                return if (filter == 0) 1 else self.runCallback(filter, &.{args[0]}, &.{0});
            },
            .lookup_function_entry => {
                const function = (try unwind.find(machine, self.currentRegistry(), args[0])) orelse return 0;
                try exceptions.putPointer(machine, self.guest64, args[1], function.image.base);
                return function.address;
            },
            .virtual_unwind => {
                if (!self.guest64) return error.Capability;
                var context = try Context.readRaw(machine, true, args[4]);
                var function: ?unwind.Function = null;
                if (args[3] != 0) {
                    for (self.currentRegistry().modules) |image| if (image.base == args[1]) {
                        if (args[3] < image.base) return error.Capability;
                        function = try unwind.functionAt(machine, image, args[3] - image.base);
                        break;
                    };
                    if (function == null) return error.Capability;
                }
                const result = try unwind.virtual(machine, function, args[2], &context, @truncate(args[0]));
                try context.write(machine, args[4]);
                if (args[5] != 0) try exceptions.putPointer(machine, true, args[5], result.data);
                try exceptions.putPointer(machine, true, args[6], result.frame);
                if (args[7] != 0) {
                    for (result.vector_slots, 0..) |value, index| if (value != 0) {
                        try unwind.write(u64, machine, args[7] + index * 8, value);
                    };
                    for (result.integer_slots, 0..) |value, index| if (value != 0) {
                        try unwind.write(u64, machine, args[7] + 128 + index * 8, value);
                    };
                }
                return result.handler;
            },
            .unwind, .unwind_ex => return @import("seh.zig").unwindApi(self, machine, args, api == .unwind_ex),
            .c_specific_handler => return @import("seh.zig").specific(self, machine, args),
            .setjmp, .setjmp3 => return @import("seh.zig").jumpSave(self, machine, args[0], args[1], api == .setjmp3),
            .longjmp => return @import("seh.zig").jumpRestore(self, machine, args[0], @truncate(args[1])),
            .except_handler4 => return @import("seh.zig").handler4(self, machine, args),
            .except_handler3 => return @import("seh.zig").handler3(self, machine, args),
            .local_unwind2 => {
                try @import("seh.zig").localUnwind(self, machine, args[0], @truncate(args[1]), null);
                return 0;
            },
            .local_unwind4 => {
                try @import("seh.zig").localUnwind(self, machine, args[1], @truncate(args[2]), args[0]);
                return 0;
            },
            .initterm, .initterm_e => return @import("crt.zig").initialize(self, machine, args[0], args[1], api == .initterm_e),
            .register_tls_atexit => return @import("crt.zig").registerTls(self, args[0]),
            .crt_table_initialize => return @import("crt.zig").initializeTable(self, machine, args[0]),
            .crt_table_register => return @import("crt.zig").registerTable(self, machine, args[0], args[1]),
            .crt_table_execute => return @import("crt.zig").executeTable(self, machine, args[0]),
            .invalid_parameter => return @import("crt.zig").invalidParameter(self, args, false),
            .purecall => return @import("crt.zig").purecall(self),
            .crt_terminate, .crt_unexpected => return @import("crt.zig").terminate(self, machine, api == .crt_unexpected),
            .crt_abort => return @import("crt.zig").abort(self, machine),
            .abort_behavior => return @import("crt.zig").abortBehavior(self, @truncate(args[0]), @truncate(args[1])),
            .terminate_handler_get, .unexpected_handler_get => return @import("crt.zig").terminationHandler(self, null, api == .unexpected_handler_get),
            .terminate_handler_set, .unexpected_handler_set => return @import("crt.zig").terminationHandler(self, args[0], api == .unexpected_handler_set),
            .crt_sort, .crt_sort_s => return @import("compare.zig").sort(self, machine, args, api == .crt_sort_s),
            .crt_search, .crt_search_s => return @import("compare.zig").search(self, machine, args, api == .crt_search_s),
            .crt_signal => return @import("signals.zig").register(self, @truncate(args[0]), args[1]),
            .crt_raise => return @import("signals.zig").raise(self, machine, @truncate(args[0]), false),
            .crt_exception_pointers => return @import("signals.zig").pointers(self),
            .crt_fpecode => return @import("signals.zig").pointers(self) + 8,
            .crt_filter_exe, .crt_filter_dll => return @import("signals.zig").filter(self, machine, @truncate(args[0]), args[1], api == .crt_filter_dll),
            .purecall_handler_get => return @import("crt.zig").purecallHandler(self, null),
            .purecall_handler_set => return @import("crt.zig").purecallHandler(self, args[0]),
            .invalid_parameter_noinfo, .invalid_parameter_noreturn => return @import("crt.zig").invalidParameter(self, &.{ 0, 0, 0, 0, 0 }, api == .invalid_parameter_noreturn),
            .invalid_handler_get, .invalid_thread_handler_get => return @import("crt.zig").invalidHandler(self, null, api == .invalid_thread_handler_get),
            .invalid_handler_set, .invalid_thread_handler_set => return @import("crt.zig").invalidHandler(self, args[0], api == .invalid_thread_handler_set),
            .crt_atexit, .crt_onexit, .crt_at_quick_exit => return @import("crt.zig").registerExit(self, args[0], api == .crt_at_quick_exit, api == .crt_onexit),
            .crt_cexit => return @import("crt.zig").cleanup(self, false),
            .crt_c_exit => return 0,
            .crt_exit, .crt_quick_exit => {
                _ = try @import("crt.zig").cleanup(self, api == .crt_quick_exit);
                self.exit_code = @truncate(args[0]);
                return error.ProcessExit;
            },
            .cxx_throw => return @import("cpp.zig").raise(self, machine, args[0], args[1]),
            .cxx_frame_handler => return @import("cpp.zig").handler(self, machine, args),
            .current_exception, .current_exception_context => {
                const slot = self.thread_base + if (api == .current_exception) @as(u64, 0x1800) else 0x1808;
                const value = if (self.cpp_depth == 0) 0 else if (api == .current_exception) self.cpp_catches[self.cpp_depth - 1].record else self.cpp_catches[self.cpp_depth - 1].context;
                try exceptions.putPointer(machine, self.guest64, slot, value);
                return slot;
            },
            else => return if (comptime profile.uses_sdk) self.invokeSdk(machine, binding.sdk_id, args) else error.Capability,
        }
    }

    fn loadSynchronous(self: *Bridge, machine: *vm.Context, name: []const u8) v.Error!loader.Completion {
        try self.lockLoader();
        defer self.unlockLoader();
        const manager = self.loader orelse return error.InvalidModel;
        try manager.load(machine, try abi.register(machine, "rip"), name, 0, 0);
        while (true) {
            if (try manager.advance(machine)) |completed| return completed;
            try self.executeUntil(manager.continuation);
            try manager.returned(machine);
        }
    }

    fn resolveDelay(self: *Bridge, machine: *vm.Context, args: []const u64) v.Error!u64 {
        if (args[5] != 0) return error.Capability;
        const registry = self.currentRegistry();
        var image: ?lookup.Module = null;
        for (registry.modules) |candidate| if (candidate.base == args[0] and !candidate.sdk) {
            image = candidate;
            break;
        };
        const request = try @import("delay.zig").Request.read(&machine.memory, image orelse return error.Capability, args[1], args[4], self.guest64);
        var arena = std.heap.ArenaAllocator.init(self.allocator);
        defer arena.deinit();
        const name = try lookup.ascii(&machine.memory, arena.allocator(), request.name, false);
        const saved_error = try self.lastError(machine);
        var module = try request.module(&machine.memory);
        var status: u32 = 0;
        if (module == 0) {
            const completed = try self.loadSynchronous(machine, name);
            if (completed.failure) |failure| {
                status = failure;
            } else {
                module = completed.value;
                try request.write(&machine.memory, request.module_slot, module);
            }
        }
        try self.setLastError(machine, saved_error);
        if (status == 0) {
            switch (try self.currentRegistry().procedure(&machine.memory, arena.allocator(), module, request.procedure)) {
                .found => |target| {
                    try request.write(&machine.memory, request.slot, target);
                    return target;
                },
                .missing => |failure| {
                    status = if (failure == .ordinal) 182 else 127;
                },
            }
        }
        if (args[2] != 0) {
            // DELAYLOAD_INFO has a union whose native pointer width controls alignment.
            const bytes: u64 = if (self.guest64) 72 else 36;
            const stack = (try abi.register(machine, "rsp") - bytes - 64) & ~@as(u64, 15);
            var record: [72]u8 = @splat(0);
            std.mem.writeInt(u32, record[0..4], @intCast(bytes), .little);
            const width: usize = if (self.guest64) 8 else 4;
            const pointers = [_]u64{ request.descriptor, request.slot, request.name };
            for (pointers, 0..) |value, index| @memcpy(record[(index + 1) * width ..][0..width], std.mem.asBytes(&value)[0..width]);
            std.mem.writeInt(u32, record[4 * width ..][0..4], @intFromBool(request.by_name), .little);
            const values = [_]u64{ request.procedure, module, 0 };
            for (values, 0..) |value, index| @memcpy(record[(index + 5) * width ..][0..width], std.mem.asBytes(&value)[0..width]);
            std.mem.writeInt(u32, record[8 * width ..][0..4], status, .little);
            try machine.memory.write(stack, record[0..@intCast(bytes)]);
            // Keep the borrowed record above the nested callback's stack frame.
            const caller_stack = try abi.register(machine, "rsp");
            try abi.setRegister(self.allocator, machine, "rsp", stack);
            defer if (self.transfer_depth == null) {
                abi.setRegister(self.allocator, machine, "rsp", caller_stack) catch @panic("Cannot restore callback stack");
            };
            return self.runCallback(args[2], &.{ 4, stack }, &.{ 0, 0 });
        }
        if (args[3] != 0) return self.runCallback(args[3], &.{ request.name, request.procedure }, &.{ 0, 0 });
        return error.Capability;
    }
    fn setLastError(self: *Bridge, machine: *vm.Context, value: u32) v.Error!void {
        var bytes: [4]u8 = undefined;
        std.mem.writeInt(u32, &bytes, value, .little);
        try machine.memory.write(self.last_error_address, &bytes);
    }

    fn dispatchFailure(user_context: *anyopaque, machine: *vm.Context, failure: v.Error, address: u64) v.Error!void {
        const self: *Bridge = @ptrCast(@alignCast(user_context));
        const previous = self.active_machine;
        self.active_machine = machine;
        defer self.active_machine = previous;
        var context = try Context.capture(machine, self.guest64);
        context.setPc(address);
        var information: [2]u64 = .{ 0, 0 };
        var code: u32 = 0xc000001d;
        var count: usize = 0;
        if (failure == error.MemoryFault) {
            const fault = machine.memory.fault orelse return failure;
            code = 0xc0000005;
            count = 2;
            information = .{ switch (fault.access) {
                .read => 0,
                .write => 1,
                .execute => 8,
            }, fault.address };
        } else if (std.mem.indexOf(u8, machine.last_message, ":de") != null) {
            code = 0xc0000094;
        } else if (std.mem.indexOf(u8, machine.last_message, ":mf") != null) {
            const floating: v.FloatState = .{
                .x87_status = @intCast(try machine.scalarRegister("x87_status")),
                .x87_control = @intCast(try machine.scalarRegister("x87_control")),
            };
            code = floating.x87ExceptionCode() orelse return error.InvalidModel;
        } else if (std.mem.indexOf(u8, machine.last_message, ":gp") != null) {
            code = 0xc0000005;
        }
        _ = exceptions.dispatch(self, machine, .{ .code = code, .address = address, .arguments = information[0..count] }, context) catch |unhandled| {
            if (unhandled == error.ContextTransfer and self.transfer_depth == self.callback_depth) {
                self.transfer_depth = null;
                return;
            }
            return unhandled;
        };
    }
    fn invokeSdk(self: *Bridge, machine: *vm.Context, id: u32, args: []const u64) v.Error!u64 {
        machine.floating.address_bits = if (self.guest64) 64 else 32;
        const previous_floating = wani_crt_float_select(&machine.floating);
        defer _ = wani_crt_float_select(previous_floating);
        const previous = self.active_machine;
        self.active_machine = machine;
        defer self.active_machine = previous;
        var context: SdkContext = .{ .address_bits = if (self.guest64) 64 else 32, .context = self, .callback = sdkCallback, .invalid_parameter = sdkInvalidParameter, .crt_domain = self.crt_domain, .read_memory = sdkReadMemory, .write_memory = sdkWriteMemory, .math_error = sdkMathError };
        const previous_context = wani_pe_select_context(&context);
        defer _ = wani_pe_select_context(previous_context);
        var result: u64 = 0;
        const status = wani_pe_invoke(&context, id, args.ptr, @intCast(args.len), &result);
        if (comptime @import("memory.zig").native64) {
            if (wani_crt_thread_data_get()) |data|
                try machine.memory.borrow(@intFromPtr(data), wani_crt_thread_data_bytes());
        }
        if (context.callback_status != 0) return v.statusError(context.callback_status);
        if (status != 0) return v.statusError(status);
        return result;
    }

    fn sdkCallback(user_context: *anyopaque, address: u64, arguments: [*]const u64, widths: [*]const u8, count: u32, result: *u64) callconv(.c) u32 {
        const self: *Bridge = @ptrCast(@alignCast(user_context));
        result.* = self.runCallback(address, arguments[0..count], widths[0..count]) catch |failure| return v.modelStatus(failure);
        return 0;
    }

    fn sdkReadMemory(user_context: *anyopaque, address: u64, bytes: [*]u8, count: u32) callconv(.c) u32 {
        const self: *Bridge = @ptrCast(@alignCast(user_context));
        const machine = self.active_machine orelse return v.modelStatus(error.InvalidModel);
        machine.memory.readInto(address, bytes[0..count], false) catch |failure| return v.modelStatus(failure);
        return 0;
    }

    fn sdkWriteMemory(user_context: *anyopaque, address: u64, bytes: [*]const u8, count: u32) callconv(.c) u32 {
        const self: *Bridge = @ptrCast(@alignCast(user_context));
        const machine = self.active_machine orelse return v.modelStatus(error.InvalidModel);
        machine.memory.write(address, bytes[0..count]) catch |failure| return v.modelStatus(failure);
        return 0;
    }

    fn sdkMathError(user_context: *anyopaque, record: *matherr.Exception, handled: *c_int) callconv(.c) u32 {
        const self: *Bridge = @ptrCast(@alignCast(user_context));
        handled.* = matherr.dispatch(self, record) catch |failure| return v.modelStatus(failure);
        return 0;
    }

    fn sdkInvalidParameter(user_context: *anyopaque, arguments: [*]const u64) callconv(.c) u32 {
        const self: *Bridge = @ptrCast(@alignCast(user_context));
        // Release SDK parameter checks supply no diagnostic strings. A future
        // SDK build with such strings needs guest-width string storage.
        if (arguments[0] != 0 or arguments[1] != 0 or arguments[2] != 0) return v.modelStatus(error.Capability);
        _ = @import("crt.zig").invalidParameter(self, arguments[0..5], false) catch |failure| return v.modelStatus(failure);
        return 0;
    }

    pub fn runCallback(self: *Bridge, address: u64, arguments: []const u64, widths: []const u8) v.Error!u64 {
        return self.runCallbackConvention(address, arguments, widths, true, null);
    }

    pub fn runApplicationCallback(self: *Bridge, address: u64, arguments: []const u64, widths: []const u8) v.Error!u64 {
        const previous_domain = self.crt_domain;
        self.crt_domain = 1;
        defer self.crt_domain = previous_domain;
        const previous_sdk = if (comptime profile.uses_sdk) wani_crt_select_domain(1) else 0;
        defer if (comptime profile.uses_sdk) {
            _ = wani_crt_select_domain(previous_sdk);
        };
        return self.runCallbackConvention(address, arguments, widths, false, null);
    }

    pub fn runCallbackConvention(self: *Bridge, address: u64, arguments: []const u64, widths: []const u8, callee_cleanup: bool, frame_pointer: ?u64) v.Error!u64 {
        const execution = self.execution orelse return error.InvalidModel;
        const machine = self.active_machine orelse return error.InvalidModel;
        if (self.callback_depth == self.callback_stacks.len) return error.Limit;
        self.callback_stacks[self.callback_depth] = try abi.register(machine, "rsp");
        self.callback_origins[self.callback_depth] = try exceptions.captureCaller(machine, self.guest64, 0);
        const continuation = execution.stop + 0x200;
        self.callback_continuations[self.callback_depth] = continuation;
        self.callback_depth += 1;
        defer self.callback_depth -= 1;
        var frame = try @import("callback.zig").Frame.beginConvention(machine, self.guest64, continuation, address, arguments, widths, callee_cleanup);
        defer frame.deinit();
        if (frame_pointer) |value| try machine.setScalarRegister("rbp", value);
        const pending = self.pending_return;
        self.pending_return = null;
        var returned = false;
        defer {
            self.pending_return = if (returned) pending else null;
        }
        try self.executeUntil(continuation);
        const result = try frame.complete(machine);
        returned = true;
        return result;
    }

    fn executeUntil(self: *Bridge, stop: u64) v.Error!void {
        const execution = self.execution orelse return error.InvalidModel;
        var nested = execution.*;
        nested.stop = stop;
        nested.failure = null;
        self.execution = &nested;
        defer self.execution = execution;
        @import("flow.zig").run(&nested);
        execution.remaining = nested.remaining;
        if (nested.failure) |failure| return failure;
    }
};
