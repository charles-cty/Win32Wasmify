//! PE thread state and calls from the loader into guest machine code.
const std = @import("std");
const X86 = @import("x86.zig").X86;
const abi = @import("abi.zig");
const flow = @import("flow.zig");
const memory = @import("memory.zig");
const v = @import("support.zig");
const profile = @import("profile.zig");
extern fn wani_pe_complete_thread() u32;
extern fn LdrLockLoaderLock(u32, ?*u32, *usize) u32;
extern fn LdrUnlockLoaderLock(u32, usize) u32;
extern fn ExitThread(u32) noreturn;
extern "wani_v6" fn process_exit_prepare() u32;

pub const Thread = struct { base: u64, last_error: u64 };
pub const Module = @import("loader.zig").Initial;
pub const Counts = struct { callbacks: u64 = 0, dll_calls: u64 = 0 };
extern "wani_v6" fn process_id(*u32) u32;
extern "wani_v6" fn thread_id(*u32) u32;

pub fn initialize(cpu: *X86, guest64: bool, thread: Thread, bytes: []const u8) v.Error!void {
    try cpu.machine.memory.map(thread.base, bytes, .read_write);
    if (memory.native64) {
        var process_identity: u32 = 0;
        if (process_id(&process_identity) != 0) return error.Capability;
        const width: u64 = if (guest64) 8 else 4;
        try pointer(cpu, guest64, thread.base + 8 * width, process_identity);
        var thread_identity: u32 = 0;
        if (thread_id(&thread_identity) != 0) return error.Capability;
        try pointer(cpu, guest64, thread.base + 9 * width, thread_identity);
    }
    try cpu.threadBase(guest64, thread.base);
}

fn pointer(cpu: *X86, guest64: bool, address: u64, value: u64) v.Error!void {
    var bytes: [8]u8 = undefined;
    std.mem.writeInt(u64, &bytes, value, .little);
    try cpu.machine.memory.write(address, bytes[0..if (guest64) @as(usize, 8) else 4]);
}

pub fn invoke(context: *flow.Context, guest64: bool, address: u64, stack_top: u64, arguments: []const u64) v.Error!u64 {
    std.debug.assert(arguments.len <= 4);
    const cpu = context.cpu;
    const stack = stack_top - if (guest64) @as(u64, 40) else (arguments.len + 1) * 4;
    try pointer(cpu, guest64, stack, context.stop);
    const names = [_][]const u8{ "rcx", "rdx", "r8", "r9" };
    for (arguments, 0..) |argument, index| {
        if (guest64) {
            try cpu.configure(names[index], argument);
        } else {
            try pointer(cpu, false, stack + 4 + index * 4, argument);
        }
    }
    try cpu.configure("rsp", stack);
    try cpu.configure("rip", address);
    @import("flow.zig").run(context);
    if (context.failure) |failure| return failure;
    return abi.register(&cpu.machine, "rax");
}

pub fn callbacks(context: *flow.Context, guest64: bool, module: Module, stack_top: u64, reason: u32) v.Error!u64 {
    const directory = module.tls_directory orelse return 0;
    const width: u64 = if (guest64) 8 else 4;
    var address = try readPointer(context.cpu, guest64, directory + 3 * width);
    if (address == 0) return 0;
    var count: u64 = 0;
    while (count < 1_000_000) : (count += 1) {
        const target = try readPointer(context.cpu, guest64, address);
        if (target == 0) return count;
        _ = try invoke(context, guest64, target, stack_top, &.{ module.base, reason, 0 });
        address = std.math.add(u64, address, width) catch return error.Capability;
    }
    return error.Limit;
}

fn notify(context: *flow.Context, guest64: bool, module: Module, stack_top: u64, reason: u32, reserved: u64, tls: bool, counts: *Counts) v.Error!bool {
    if (tls) counts.callbacks += try callbacks(context, guest64, module, stack_top, reason);
    const entry = module.entry orelse return true;
    const result = try invoke(context, guest64, entry, stack_top, &.{ module.base, reason, reserved });
    counts.dll_calls += 1;
    return @as(u32, @truncate(result)) != 0;
}

fn detach(context: *flow.Context, guest64: bool, modules: []const Module, stack_top: u64, reason: u32, reserved: u64, tls: bool, counts: *Counts) v.Error!void {
    var index = modules.len;
    while (index > 0) {
        index -= 1;
        _ = try notify(context, guest64, modules[index], stack_top, reason, reserved, tls, counts);
    }
}

pub fn process(context: *flow.Context, guest64: bool, modules: []const Module, stack_top: u64, exit_code: *const ?u32, counts: *Counts, bridge: ?*@import("imports.zig").Bridge) v.Error!u64 {
    std.debug.assert(modules.len > 0);
    {
        if (bridge) |imports| try imports.lockLoader();
        defer if (bridge) |imports| imports.unlockLoader();
        var attached: usize = 1;
        while (attached < modules.len) : (attached += 1) {
            if (!try notify(context, guest64, modules[attached], stack_top, 1, 1, true, counts)) {
                return error.DllInitFailed;
            }
        }
        counts.callbacks += try callbacks(context, guest64, modules[0], stack_top, 1);
    }
    const entry = modules[0].entry orelse return error.InvalidModel;
    var explicit_exit = false;
    var thread_exit = false;
    const result = invoke(context, guest64, entry, stack_top, &.{}) catch |failure| exit: {
        if (failure != error.ProcessExit and failure != error.ThreadExit) return failure;
        context.failure = null;
        explicit_exit = failure == error.ProcessExit;
        thread_exit = failure == error.ThreadExit;
        break :exit exit_code.* orelse return error.InvalidModel;
    };
    if (!explicit_exit) {
        var cookie: usize = 0;
        if (comptime profile.uses_sdk) if (LdrLockLoaderLock(0, null, &cookie) != 0) return error.Capability;
        try finishThread(context, guest64, modules, stack_top, counts, bridge, !thread_exit);
        if (comptime profile.uses_sdk) {
            const remaining = wani_pe_complete_thread();
            if (LdrUnlockLoaderLock(0, cookie) != 0) @trap();
            if (remaining != 0) ExitThread(@truncate(result));
        }
    }
    try finishProcess(context, guest64, modules, stack_top, counts, bridge, explicit_exit);
    return result;
}

pub fn finishThread(context: *flow.Context, guest64: bool, modules: []const Module, stack_top: u64, counts: *Counts, bridge: ?*@import("imports.zig").Bridge, primary: bool) v.Error!void {
    if (bridge) |imports| try cleanupFls(context, imports, stack_top);
    if (bridge) |imports| try imports.lockLoader();
    defer if (bridge) |imports| imports.unlockLoader();
    if (!primary) counts.callbacks += try callbacks(context, guest64, modules[0], stack_top, 3);
    if (bridge) |imports| try imports.notifyLoaded(context, 3, 0, true);
    try detach(context, guest64, modules[1..], stack_top, 3, 0, true, counts);
}

pub fn finishProcess(context: *flow.Context, guest64: bool, modules: []const Module, stack_top: u64, counts: *Counts, bridge: ?*@import("imports.zig").Bridge, explicit_exit: bool) v.Error!void {
    if (comptime profile.uses_sdk) {
        if (process_exit_prepare() != 0) return error.Capability;
    }
    if (explicit_exit) if (bridge) |imports| try cleanupFls(context, imports, stack_top);
    if (bridge) |imports| try imports.lockLoader();
    defer if (bridge) |imports| imports.unlockLoader();
    counts.callbacks += try callbacks(context, guest64, modules[0], stack_top, 0);
    if (bridge) |imports| try imports.notifyLoaded(context, 0, 1, explicit_exit);
    try detach(context, guest64, modules[1..], stack_top, 0, 1, explicit_exit, counts);
}

pub fn threadNotify(context: *flow.Context, guest64: bool, modules: []const Module, stack_top: u64, reason: u32, counts: *Counts) v.Error!void {
    if (reason == 2) {
        for (modules[1..]) |module| _ = try notify(context, guest64, module, stack_top, reason, 0, true, counts);
        counts.callbacks += try callbacks(context, guest64, modules[0], stack_top, reason);
    } else {
        counts.callbacks += try callbacks(context, guest64, modules[0], stack_top, reason);
        try detach(context, guest64, modules[1..], stack_top, reason, 0, true, counts);
    }
}

pub fn cleanupFls(context: *flow.Context, bridge: *@import("imports.zig").Bridge, stack_top: u64) v.Error!void {
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    const Caller = struct {
        context: *flow.Context,
        guest64: bool,
        stack_top: u64,
        pub fn invoke(self: @This(), address: u64, value: u64) v.Error!void {
            _ = try @import("startup.zig").invoke(self.context, self.guest64, address, self.stack_top, &.{value});
        }
    };
    try bridge.loader.?.fls.cleanup(bridge.allocator, bridge.thread_base, Caller{ .context = context, .guest64 = bridge.guest64, .stack_top = stack_top });
}

fn readPointer(cpu: *X86, guest64: bool, address: u64) v.Error!u64 {
    var bytes: [8]u8 = @splat(0);
    try cpu.machine.memory.readInto(address, bytes[0..if (guest64) @as(usize, 8) else 4], false);
    return std.mem.readInt(u64, &bytes, .little);
}
