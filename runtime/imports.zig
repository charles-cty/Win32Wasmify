//! Loader-owned Win32 entries adapt APIs; architectural returns execute in Sail.
const std = @import("std");
const vm = @import("machine.zig");
const v = vm.values;
const abi = @import("abi.zig");
const X86 = @import("x86.zig").X86;
const lookup = @import("lookup.zig");
const profile = @import("profile.zig");
const loader = @import("loader.zig");
pub const Api = enum {
    get_last_error,
    set_last_error,
    get_std_handle,
    close_handle,
    read_file,
    write_file,
    flush_file_buffers,
    create_file_w,
    create_file_a,
    get_file_type,
    set_file_pointer_ex,
    get_file_size_ex,
    get_current_process_id,
    get_current_thread_id,
    get_tick_count,
    get_tick_count64,
    query_performance_counter,
    query_performance_frequency,
    sleep,
    exit_process,
    get_module_handle_a,
    get_module_handle_w,
    get_proc_address,
    load_library_a,
    load_library_w,
    free_library,
};
pub const Binding = struct { address: u64, api: Api, parameters: []const abi.Parameter, result: abi.Result, code: []const u8 };
extern fn w32w_sdk_initialize() void;
extern fn w32w_swap_last_error_storage(u64) u64;
extern fn w32w_GetStdHandle(u32) u64;
extern fn w32w_CloseHandle(u64) u32;
extern fn w32w_FlushFileBuffers(u64) u32;
extern fn w32w_GetFileType(u64) u32;
extern fn w32w_ReadFile(u64, u64, u32, u64) u32;
extern fn w32w_WriteFile(u64, u64, u32, u64) u32;
extern fn w32w_CreateFileW(u64, u32, u32, u32, u32, u64) u64;
extern fn w32w_CreateFileA(u64, u32, u32, u32, u32, u64) u64;
extern fn w32w_SetFilePointerEx(u64, u64, ?*u64, u32) u32;
extern fn w32w_GetFileSizeEx(u64, *u64) u32;
extern fn w32w_QueryPerformanceCounter(*u64) u32;
extern fn w32w_QueryPerformanceFrequency(*u64) u32;
extern fn w32w_GetCurrentProcessId() u32;
extern fn w32w_GetCurrentThreadId() u32;
extern fn w32w_GetTickCount() u32;
extern fn w32w_GetTickCount64() u64;
extern fn w32w_Sleep(u32) void;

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

    pub fn selectLastError(self: *Bridge, address: u64) u64 {
        _ = self;
        return if (comptime profile.uses_sdk) w32w_swap_last_error_storage(address) else 0;
    }

    pub fn initialize(self: *Bridge) void {
        _ = self;
        if (comptime profile.uses_sdk) w32w_sdk_initialize();
    }
    pub fn hook(self: *Bridge) X86.ImportHook {
        return .{ .context = self, .before = before, .after = after };
    }
    fn before(context: *anyopaque, machine: *vm.Machine, address: u64) v.Error!X86.Action {
        const self: *Bridge = @ptrCast(@alignCast(context));
        if (self.loader) |manager| {
            if (manager.accepts(address)) {
                try manager.returned(machine);
                return self.advanceLoader(machine);
            }
        }
        if (self.pending_return) |pending| {
            if (pending == address) return .proceed;
            self.pending_return = null;
        }
        for (self.entries) |entry| {
            if (entry.address != address or !machine.memory.matches(address, entry.code)) continue;
            var arena = std.heap.ArenaAllocator.init(self.allocator);
            defer arena.deinit();
            const arguments = try abi.arguments(arena.allocator(), machine, self.guest64, entry.parameters);
            if (entry.api == .load_library_a or entry.api == .load_library_w or entry.api == .free_library) {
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
            const value = try self.invoke(arena.allocator(), machine, entry.api, arguments);
            try abi.result(arena.allocator(), machine, self.guest64, entry.result, value);
            self.pending_return = address;
            self.calls = std.math.add(u64, self.calls, 1) catch return error.Limit;
            return .proceed;
        }
        return .proceed;
    }

    fn advanceLoader(self: *Bridge, machine: *vm.Machine) v.Error!X86.Action {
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
        return .redirect;
    }

    pub fn notifyLoaded(self: *Bridge, context: *@import("flow.zig").Context, reason: u32, reserved: u64, tls: bool) v.Error!void {
        const manager = self.loader orelse return;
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

    fn lastError(self: *const Bridge, machine: *vm.Machine) v.Error!u32 {
        var bytes: [4]u8 = undefined;
        try machine.memory.readInto(self.last_error_address, &bytes, false);
        return std.mem.readInt(u32, &bytes, .little);
    }
    fn after(context: *anyopaque, address: u64) void {
        const self: *Bridge = @ptrCast(@alignCast(context));
        if (self.pending_return == address) self.pending_return = null;
    }

    fn output(machine: *vm.Machine, address: u64, length: usize) v.Error!void {
        if (address != 0) try machine.memory.checkRange(address, length, .write);
    }
    fn put64(machine: *vm.Machine, address: u64, value: u64) v.Error!void {
        var bytes: [8]u8 = undefined;
        std.mem.writeInt(u64, &bytes, value, .little);
        try machine.memory.write(address, &bytes);
    }
    fn string(allocator: v.Allocator, machine: *vm.Machine, address: u64, comptime wide: bool) v.Error!u64 {
        if (address == 0) return 0;
        const Unit = if (wide) u16 else u8;
        var result: std.ArrayList(Unit) = .empty;
        for (0..32768) |index| {
            const current = std.math.add(u64, address, index * @sizeOf(Unit)) catch return error.MemoryFault;
            const bytes = try machine.memory.read(allocator, current, @sizeOf(Unit), false);
            const value = if (wide) std.mem.readInt(u16, bytes[0..2], .little) else bytes[0];
            try result.append(allocator, value);
            if (value == 0) return @intFromPtr(result.items.ptr);
        }
        return error.Limit;
    }

    fn invoke(self: *Bridge, allocator: v.Allocator, machine: *vm.Machine, api: Api, args: []const u64) v.Error!u64 {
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
                    try self.currentRegistry().handle(&machine.memory, allocator, args[0], true)
                else
                    try self.currentRegistry().handle(&machine.memory, allocator, args[0], false);
                if (value == 0) try self.setLastError(machine, 126);
                return value;
            },
            .get_proc_address => {
                switch (try self.currentRegistry().procedure(&machine.memory, allocator, args[0], args[1])) {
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
            else => return if (comptime profile.uses_sdk) self.invokeSdk(allocator, machine, api, args) else error.Capability,
        }
    }
    fn setLastError(self: *Bridge, machine: *vm.Machine, value: u32) v.Error!void {
        var bytes: [4]u8 = undefined;
        std.mem.writeInt(u32, &bytes, value, .little);
        try machine.memory.write(self.last_error_address, &bytes);
    }
    fn invokeSdk(self: *Bridge, allocator: v.Allocator, machine: *vm.Machine, api: Api, args: []const u64) v.Error!u64 {
        return switch (api) {
            .get_last_error, .set_last_error, .get_module_handle_a, .get_module_handle_w, .get_proc_address, .exit_process, .load_library_a, .load_library_w, .free_library => unreachable,
            .get_std_handle => w32w_GetStdHandle(@intCast(args[0])),
            .close_handle => w32w_CloseHandle(abi.handle(self.guest64, args[0])),
            .flush_file_buffers => w32w_FlushFileBuffers(abi.handle(self.guest64, args[0])),
            .get_file_type => w32w_GetFileType(abi.handle(self.guest64, args[0])),
            .get_current_process_id => w32w_GetCurrentProcessId(),
            .get_current_thread_id => w32w_GetCurrentThreadId(),
            .get_tick_count => w32w_GetTickCount(),
            .get_tick_count64 => w32w_GetTickCount64(),
            .sleep => blk: {
                w32w_Sleep(@intCast(args[0]));
                break :blk 0;
            },
            .read_file, .write_file => blk: {
                if (args[4] != 0) return error.Capability;
                // Preserve aliases between the data buffer and the DWORD result.
                if (args[3] % @alignOf(u32) != 0) return error.Capability;
                try machine.memory.checkRange(args[1], @intCast(args[2]), if (api == .read_file) .write else .read);
                try output(machine, args[3], 4);
                const handle = abi.handle(self.guest64, args[0]);
                break :blk if (api == .read_file) w32w_ReadFile(handle, args[1], @intCast(args[2]), args[3]) else w32w_WriteFile(handle, args[1], @intCast(args[2]), args[3]);
            },
            .create_file_w, .create_file_a => blk: {
                if (args[3] != 0) return error.Capability;
                const name = if (api == .create_file_w) try string(allocator, machine, args[0], true) else try string(allocator, machine, args[0], false);
                const template_file = abi.handle(self.guest64, args[6]);
                break :blk if (api == .create_file_w) w32w_CreateFileW(name, @intCast(args[1]), @intCast(args[2]), @intCast(args[4]), @intCast(args[5]), template_file) else w32w_CreateFileA(name, @intCast(args[1]), @intCast(args[2]), @intCast(args[4]), @intCast(args[5]), template_file);
            },
            .set_file_pointer_ex => blk: {
                try output(machine, args[2], 8);
                var position: u64 = undefined;
                const ok = w32w_SetFilePointerEx(abi.handle(self.guest64, args[0]), args[1], if (args[2] == 0) null else &position, @intCast(args[3]));
                if (ok != 0 and args[2] != 0) try put64(machine, args[2], position);
                break :blk ok;
            },
            .get_file_size_ex => blk: {
                if (args[1] == 0) return error.Capability;
                try output(machine, args[1], 8);
                var size: u64 = undefined;
                const ok = w32w_GetFileSizeEx(abi.handle(self.guest64, args[0]), &size);
                if (ok != 0) try put64(machine, args[1], size);
                break :blk ok;
            },
            .query_performance_counter, .query_performance_frequency => blk: {
                if (args[0] == 0) return error.Capability;
                try output(machine, args[0], 8);
                var value: u64 = undefined;
                const ok = if (api == .query_performance_counter) w32w_QueryPerformanceCounter(&value) else w32w_QueryPerformanceFrequency(&value);
                if (ok != 0) try put64(machine, args[0], value);
                break :blk ok;
            },
        };
    }
};
