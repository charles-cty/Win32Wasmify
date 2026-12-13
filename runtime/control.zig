//! Console events enter independent x86 machines on WANI control threads.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const X86 = @import("x86.zig").X86;
const imports = @import("imports.zig");
const startup = @import("startup.zig");
const flow = @import("flow.zig");
const allocator = @import("allocation.zig").allocator;
const Executor = extern struct {
    address_bits: u32,
    context: *anyopaque,
    enter: *const fn (*anyopaque, *?*anyopaque) callconv(.c) u32,
    invoke: *const fn (*anyopaque, u64, [*]const u64, [*]const u8, u32, *u64) callconv(.c) u32,
    leave: *const fn (*anyopaque) callconv(.c) void,
    signal: *const fn (*anyopaque, u32, *u32) callconv(.c) u32,
    worker: *const fn (*anyopaque, u64, u64) callconv(.c) u32,
};
extern fn wani_pe_register_control_executor(*const Executor) u32;
extern fn wani_pe_shutdown_controls() void;
extern fn LdrLockLoaderLock(u32, ?*u32, *usize) u32;
extern fn LdrUnlockLoaderLock(u32, usize) u32;
extern fn ExitProcess(u32) noreturn;
extern fn wani_pe_complete_thread() u32;
extern "wani_v6" fn thread_id(*u32) u32;
extern "wani_v6" fn process_id(*u32) u32;

pub const Process = struct {
    config: @import("launcher.zig").Image,
    template: []const u8,
    checkpoint: vm.Context.Checkpoint,
    bridge: *imports.Bridge,
    cpu: *X86,
    modules: []const startup.Module,

    pub fn initialize(self: *Process, config: @import("launcher.zig").Image, template: []const u8, cpu: *X86, bridge: *imports.Bridge, modules: []const startup.Module) v.Error!void {
        self.* = .{ .config = config, .template = template, .checkpoint = try cpu.machine.checkpoint(), .bridge = bridge, .cpu = cpu, .modules = modules };
        errdefer self.checkpoint.deinit();
        const executor: Executor = .{ .address_bits = if (config.guest64) 64 else 32, .context = self, .enter = enter, .invoke = invoke, .leave = leave, .signal = signal, .worker = worker };
        if (wani_pe_register_control_executor(&executor) != 0) return error.Capability;
    }

    pub fn deinitialize(self: *Process) void {
        wani_pe_shutdown_controls();
        self.checkpoint.deinit();
    }
};

const Thread = struct {
    process: *Process,
    cpu: X86,
    bridge: imports.Bridge,
    execution: flow.Context,
    stack_top: u64,
    loader_cookie: usize,
    previous_base: u64,
    previous_error: u64,
    counts: startup.Counts = .{},
};

fn pointer(cpu: *X86, guest64: bool, address: u64, value: u64) v.Error!void {
    if (!guest64 and value > std.math.maxInt(u32)) return error.Capability;
    var bytes: [8]u8 = undefined;
    std.mem.writeInt(u64, &bytes, value, .little);
    try cpu.machine.memory.write(address, bytes[0..if (guest64) @as(usize, 8) else 4]);
}

fn create(process: *Process) v.Error!*Thread {
    const thread = try allocator.create(Thread);
    errdefer allocator.destroy(thread);
    var cookie: usize = 0;
    if (LdrLockLoaderLock(0, null, &cookie) != 0) return error.Capability;
    errdefer if (LdrUnlockLoaderLock(0, cookie) != 0) @trap();
    thread.* = .{ .process = process, .cpu = try X86.init(allocator), .bridge = .{ .allocator = allocator, .guest64 = process.config.guest64, .entries = process.bridge.entries, .loader = process.bridge.loader }, .execution = undefined, .stack_top = 0, .loader_cookie = cookie, .previous_base = process.bridge.loader.?.thread_base, .previous_error = 0 };
    errdefer thread.cpu.deinit();
    errdefer thread.bridge.deinit();
    try thread.cpu.machine.restoreCheckpoint(&process.checkpoint);
    const guest64 = process.config.guest64;
    const stack = try thread.cpu.machine.memory.allocate(1024 * 1024, .read_write, !guest64);
    thread.stack_top = stack + 1024 * 1024;
    const base = try thread.cpu.machine.memory.allocate(process.template.len, .read_write, !guest64);
    try thread.cpu.machine.memory.write(base, process.template);
    const width: u64 = if (guest64) 8 else 4;
    try pointer(&thread.cpu, guest64, base + width, thread.stack_top);
    try pointer(&thread.cpu, guest64, base + 2 * width, stack);
    try pointer(&thread.cpu, guest64, base + 6 * width, base);
    var process_identity: u32 = 0;
    if (process_id(&process_identity) != 0) return error.Capability;
    try pointer(&thread.cpu, guest64, base + 8 * width, process_identity);
    var thread_identity: u32 = 0;
    if (thread_id(&thread_identity) != 0) return error.Capability;
    try pointer(&thread.cpu, guest64, base + 9 * width, thread_identity);
    try pointer(&thread.cpu, guest64, base + 11 * width, base + 0x3000);
    try pointer(&thread.cpu, guest64, base + 12 * width, process.config.thread.base + 0x2000);
    try pointer(&thread.cpu, guest64, base + 13 * width, 0);
    try thread.cpu.threadBase(guest64, base);
    try thread.cpu.configure("rsp", thread.stack_top);
    thread.execution = .{ .cpu = &thread.cpu, .stop = process.config.stop, .remaining = std.math.maxInt(u64) };
    thread.bridge.execution = &thread.execution;
    thread.bridge.exceptions = process.bridge.exceptions;
    thread.bridge.crt = process.bridge.crt;
    thread.bridge.active_machine = &thread.cpu.machine;
    thread.bridge.last_error_address = base + 13 * width;
    thread.bridge.thread_base = base;
    thread.cpu.imports = thread.bridge.hook();
    thread.cpu.faults = thread.bridge.faultHook();
    const manager = thread.bridge.loader.?;
    try manager.dynamic_tls.attach(allocator, base);
    errdefer manager.dynamic_tls.detach(base);
    try manager.initializeThread(&thread.cpu.machine, base);
    manager.thread_base = base;
    errdefer manager.thread_base = thread.previous_base;
    thread.cpu.machine.memory.shared_owner = &process.cpu.machine.memory;
    thread.previous_error = thread.bridge.selectLastError(thread.bridge.last_error_address);
    errdefer _ = thread.bridge.selectLastError(thread.previous_error);
    try startup.threadNotify(&thread.execution, guest64, process.modules, thread.stack_top, 2, &thread.counts);
    try thread.bridge.notifyLoaded(&thread.execution, 2, 0, true);
    // External callbacks need a readable caller return slot after notifications.
    const caller_stack = thread.stack_top - @as(u64, if (guest64) 40 else 4);
    try pointer(&thread.cpu, guest64, caller_stack, process.config.stop);
    try thread.cpu.configure("rsp", caller_stack);
    manager.thread_base = thread.previous_base;
    if (LdrUnlockLoaderLock(0, cookie) != 0) @trap();
    return thread;
}

fn enter(context: *anyopaque, output: *?*anyopaque) callconv(.c) u32 {
    const process: *Process = @ptrCast(@alignCast(context));
    output.* = create(process) catch |failure| return v.modelStatus(failure);
    return 0;
}

fn invoke(context: *anyopaque, address: u64, arguments: [*]const u64, widths: [*]const u8, count: u32, result: *u64) callconv(.c) u32 {
    const thread: *Thread = @ptrCast(@alignCast(context));
    result.* = thread.bridge.runCallback(address, arguments[0..count], widths[0..count]) catch |failure| {
        if (failure == error.ProcessExit) exitProcess(thread);
        if (failure == error.ThreadExit) {
            result.* = 1;
            return 0;
        }
        return v.modelStatus(failure);
    };
    return 0;
}

fn exitProcess(thread: *Thread) noreturn {
    thread.execution.failure = null;
    startup.finishProcess(&thread.execution, thread.process.config.guest64, thread.process.modules, thread.stack_top, &thread.counts, &thread.bridge, true) catch ExitProcess(1);
    @import("crt.zig").detach();
    ExitProcess(thread.bridge.exit_code orelse 1);
}

fn leave(context: *anyopaque) callconv(.c) void {
    const thread: *Thread = @ptrCast(@alignCast(context));
    startup.finishThread(&thread.execution, thread.process.config.guest64, thread.process.modules, thread.stack_top, &thread.counts, &thread.bridge, false) catch ExitProcess(1);
    release(thread);
}

fn release(thread: *Thread) void {
    var cookie: usize = 0;
    if (LdrLockLoaderLock(0, null, &cookie) != 0) @trap();
    thread.bridge.loader.?.thread_base = thread.previous_base;
    _ = thread.bridge.selectLastError(thread.previous_error);
    thread.bridge.loader.?.dynamic_tls.detach(thread.bridge.thread_base);
    thread.cpu.deinit();
    thread.bridge.deinit();
    allocator.destroy(thread);
    if (LdrUnlockLoaderLock(0, cookie) != 0) @trap();
}

fn worker(context: *anyopaque, address: u64, argument: u64) callconv(.c) u32 {
    const process: *Process = @ptrCast(@alignCast(context));
    const thread = create(process) catch ExitProcess(1);
    const result = startup.invoke(&thread.execution, process.config.guest64, address, thread.stack_top, &.{argument}) catch |failure| exit: {
        thread.execution.failure = null;
        if (failure == error.ProcessExit) exitProcess(thread);
        if (failure != error.ThreadExit) ExitProcess(v.modelStatus(failure));
        break :exit thread.bridge.exit_code orelse 1;
    };
    // Publish completion only after other finished machines released their
    // process references under this same loader lock.
    var cookie: usize = 0;
    if (LdrLockLoaderLock(0, null, &cookie) != 0) @trap();
    startup.finishThread(&thread.execution, process.config.guest64, process.modules, thread.stack_top, &thread.counts, &thread.bridge, false) catch ExitProcess(1);
    if (wani_pe_complete_thread() == 0) {
        if (LdrUnlockLoaderLock(0, cookie) != 0) @trap();
        startup.finishProcess(&thread.execution, process.config.guest64, process.modules, thread.stack_top, &thread.counts, &thread.bridge, false) catch ExitProcess(1);
        @import("crt.zig").detach();
        ExitProcess(@truncate(result));
    }
    release(thread);
    if (LdrUnlockLoaderLock(0, cookie) != 0) @trap();
    return @truncate(result);
}

fn signal(context: *anyopaque, number: u32, handled: *u32) callconv(.c) u32 {
    const thread: *Thread = @ptrCast(@alignCast(context));
    const result = @import("signals.zig").raise(&thread.bridge, &thread.cpu.machine, number, true) catch |failure| {
        if (failure == error.ProcessExit) exitProcess(thread);
        if (failure == error.ThreadExit) {
            handled.* = 1;
            return 0;
        }
        return v.modelStatus(failure);
    };
    handled.* = @intCast(result);
    return 0;
}
