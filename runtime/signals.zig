//! CRT signal registrations and SEH filters execute guest callbacks.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const ex = @import("exceptions.zig");
const profile = @import("profile.zig");
extern fn _set_errno(c_int) c_int;

pub fn valid(number: u32) bool {
    return switch (number) {
        2, 4, 8, 11, 15, 21, 22 => true,
        else => false,
    };
}

fn exceptionIndex(number: u32) ?usize {
    return switch (number) {
        11 => 0,
        4 => 1,
        8 => 2,
        else => null,
    };
}

fn slot(bridge: anytype, number: u32) v.Error!*u64 {
    if (exceptionIndex(number)) |index| return &bridge.crtThread().exception_signals[index];
    const process = bridge.crt orelse return error.InvalidModel;
    return &process.states[bridge.crt_domain].signals[number];
}

fn invalid(bridge: anytype) v.Error!void {
    _ = try @import("crt.zig").invalidParameter(bridge, &.{ 0, 0, 0, 0, 0 }, false);
    if (comptime profile.uses_sdk) _ = _set_errno(22);
}

pub fn register(bridge: anytype, number: u32, handler: u64) v.Error!u64 {
    const error_handler: u64 = if (bridge.guest64) std.math.maxInt(u64) else std.math.maxInt(u32);
    if (!valid(number) or handler == error_handler) {
        if (comptime profile.uses_sdk) _ = _set_errno(22);
        return error_handler;
    }
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const entry = try slot(bridge, number);
    const previous = entry.*;
    entry.* = handler;
    return previous;
}

fn take(bridge: anytype, number: u32) v.Error!u64 {
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const entry = try slot(bridge, number);
    const handler = entry.*;
    if (handler > 1) entry.* = 0;
    return handler;
}

pub fn pointers(bridge: anytype) u64 {
    return bridge.thread_base + 0x1810 + @as(u64, bridge.crt_domain - 1) * 0x20;
}

fn callback(bridge: anytype, machine: *vm.Context, handler: u64, number: u32, subtype: u32, address: u64) v.Error!void {
    const current = pointers(bridge);
    const previous = try ex.pointer(machine, bridge.guest64, current);
    try ex.putPointer(machine, bridge.guest64, current, address);
    defer ex.putPointer(machine, bridge.guest64, current, previous) catch @panic("Cannot restore CRT exception pointers");
    if (number == 8) {
        const code_address = pointers(bridge) + 8;
        const previous_code = try @import("unwind.zig").read(u32, machine, code_address);
        try @import("unwind.zig").write(u32, machine, code_address, subtype);
        defer @import("unwind.zig").write(u32, machine, code_address, previous_code) catch @panic("Cannot restore CRT floating-point code");
        _ = try bridge.runCallbackConvention(handler, &.{ number, subtype }, &.{ 4, 4 }, false, null);
    } else {
        _ = try bridge.runCallbackConvention(handler, &.{number}, &.{4}, false, null);
    }
}

pub fn raise(bridge: anytype, machine: *vm.Context, number: u32, console: bool) v.Error!u64 {
    if (!valid(number)) {
        try invalid(bridge);
        return std.math.maxInt(u32);
    }
    const handler = try take(bridge, number);
    if (handler == 0) {
        if (console) return 0;
        bridge.exit_code = 3;
        return error.ProcessExit;
    }
    if (handler > 1) {
        if (exceptionIndex(number) != null) {
            try callback(bridge, machine, handler, number, 0x8c, 0);
        } else {
            _ = try bridge.runCallbackConvention(handler, &.{number}, &.{4}, false, null);
        }
    }
    return if (console) 1 else 0;
}

pub fn abortSignal(bridge: anytype) v.Error!void {
    const handler = try take(bridge, 22);
    if (handler > 1)
        _ = try bridge.runCallbackConvention(handler, &.{22}, &.{4}, false, null);
}

pub fn filter(bridge: anytype, machine: *vm.Context, code: u32, address: u64, dll: bool) v.Error!u64 {
    if (dll) return 0;
    const number: u32 = switch (code) {
        0xc0000005 => 11,
        0xc000001d, 0xc0000096 => 4,
        0xc000008d...0xc0000093 => 8,
        else => return 0,
    };
    const subtype: u32 = switch (code) {
        0xc000008d => 0x82,
        0xc000008e => 0x83,
        0xc000008f => 0x86,
        0xc0000090 => 0x81,
        0xc0000091 => 0x84,
        0xc0000092 => 0x8a,
        0xc0000093 => 0x85,
        else => 0,
    };
    const handler = try take(bridge, number);
    if (handler == 0) return 0;
    if (handler != 1) try callback(bridge, machine, handler, number, subtype, address);
    return std.math.maxInt(u32);
}
