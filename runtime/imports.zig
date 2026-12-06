//! Loader-bound Win32 entries call the WANI SDK, then execute a Sail return.
const std = @import("std");
const vm = @import("machine.zig");
const v = vm.values;
const abi = @import("abi.zig");
const X86 = @import("x86.zig").X86;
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
};
pub const Binding = struct { address: u64, api: Api, parameters: []const abi.Parameter, result: abi.Result, code: []const u8 };
extern fn w32w_sdk_initialize() void;
extern fn w32w_swap_last_error_storage(u64) u64;
extern fn w32w_GetLastError() u32;
extern fn w32w_SetLastError(u32) void;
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
    pending_return: ?u64 = null,
    calls: u64 = 0,
    exit_code: ?u32 = null,

    pub fn selectLastError(self: *Bridge, address: u64) u64 {
        return if (self.entries.len == 0) 0 else w32w_swap_last_error_storage(address);
    }

    pub fn initialize(self: *Bridge) void {
        if (self.entries.len != 0) w32w_sdk_initialize();
    }
    pub fn hook(self: *Bridge) X86.ImportHook {
        return .{ .context = self, .before = before, .after = after };
    }
    fn before(context: *anyopaque, machine: *vm.Machine, address: u64) v.Error!bool {
        const self: *Bridge = @ptrCast(@alignCast(context));
        if (self.pending_return) |pending| {
            if (pending == address) return true;
            self.pending_return = null;
        }
        for (self.entries) |entry| {
            if (entry.address != address or !machine.memory.matches(address, entry.code)) continue;
            var arena = std.heap.ArenaAllocator.init(self.allocator);
            defer arena.deinit();
            const arguments = try abi.arguments(arena.allocator(), machine, self.guest64, entry.parameters);
            const value = try self.invoke(arena.allocator(), machine, entry.api, arguments);
            try abi.result(arena.allocator(), machine, self.guest64, entry.result, value);
            self.pending_return = address;
            self.calls = std.math.add(u64, self.calls, 1) catch return error.Limit;
            return true;
        }
        return false;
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
        return switch (api) {
            .get_last_error => w32w_GetLastError(),
            .set_last_error => blk: {
                w32w_SetLastError(@intCast(args[0]));
                break :blk 0;
            },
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
            .exit_process => blk: {
                self.exit_code = @intCast(args[0]);
                break :blk error.ProcessExit;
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
