//! CRT initialization tables contain guest function addresses at the guest width.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const exceptions = @import("exceptions.zig");
const profile = @import("profile.zig");

extern fn _cexit() void;
extern fn ExitProcess(u32) noreturn;
extern fn wani_crt_dll_main(?*anyopaque, u32, ?*anyopaque) c_int;

pub fn detach() void {
    if (comptime profile.uses_sdk) {
        _ = wani_crt_dll_main(null, 0, @ptrFromInt(1));
    }
}

pub const Process = struct {
    tls_callback: u64 = 0,
    normal: std.ArrayList(u64) = .empty,
    quick: std.ArrayList(u64) = .empty,

    pub fn deinit(self: *Process, allocator: v.Allocator) void {
        self.normal.deinit(allocator);
        self.quick.deinit(allocator);
    }
};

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
        _ = try bridge.runCallbackConvention(address, &.{}, &.{}, false, null);
    }
    return error.Limit;
}

pub fn initialize(bridge: anytype, machine: *vm.Context, first: u64, last: u64, checked: bool) v.Error!u64 {
    if (first >= last) return 0;
    const width: u64 = if (bridge.guest64) 8 else 4;
    if ((last - first) % width != 0) return error.Capability;
    if ((last - first) / width > 1_000_000) return error.Limit;
    var cursor = first;
    while (cursor != last) : (cursor = std.math.add(u64, cursor, width) catch return error.Capability) {
        // Read each entry after its predecessor returns: constructors can change
        // later entries or run another initialization table recursively.
        const address = try exceptions.pointer(machine, bridge.guest64, cursor);
        if (address == 0) continue;
        const result: u32 = @truncate(try bridge.runCallbackConvention(address, &.{}, &.{}, false, null));
        if (checked and result != 0) return result;
    }
    return 0;
}
