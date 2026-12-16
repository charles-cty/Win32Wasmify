//! A direct entry harness for the selected memory profile.
const std = @import("std");
const builtin = @import("builtin");
const X86 = @import("x86.zig").X86;
const memory = @import("memory.zig");
const imports = @import("imports.zig");
const profile = @import("profile.zig");
const startup = @import("startup.zig");
extern "wani_v6" fn sdk_abi(*u64) u32;
extern fn wani_initialize_guest() u32;
extern fn ExitProcess(u32) noreturn;
extern fn GetStdHandle(u32) ?*anyopaque;
extern fn WriteFile(?*anyopaque, [*]const u8, u32, *u32, ?*anyopaque) i32;
pub var last_error: u32 = 0;
pub var last_fused_steps: u64 = 0;
pub var last_retired: u64 = 0;
pub var last_model_steps: u64 = 0;
pub var last_imports: u64 = 0;
pub var last_callbacks: u64 = 0;
pub var last_dll_calls: u64 = 0;
pub var last_loader_status: u64 = 0;
pub var last_pc: u64 = 0;
pub var last_fault: u64 = 0;
pub var last_exception_code: u64 = 0;
pub var last_exception_address: u64 = 0;
pub var last_exception_parameter: u64 = 0;
const Protection = struct { start: u32, length: u32, read: bool, write: bool, execute: bool };
const Module = struct { state: startup.Module, offset: usize, bytes: usize, protections: []const Protection };
pub const Image = struct {
    profile: enum { standard32, wani_native64 },
    guest64: bool,
    stack_base: u64,
    stack_bytes: u32,
    stop: u64,
    modules: []const Module,
    lookup: []const @import("lookup.zig").Module,
    api_sets: []const @import("lookup.zig").Alias,
    thunk_base: u64,
    imports: []const imports.Binding,
    thread: startup.Thread,
    files: []const @import("library.zig").File,
};

// Shared state has a stable address even after the primary thread exits.
pub const Process = struct {
    cpu: X86,
    exceptions: @import("exceptions.zig").Process,
    crt: @import("crt.zig").Process,
    bridge: imports.Bridge,
    execution: @import("flow.zig").Context,
    modules: []startup.Module,
    manager: @import("loader.zig").Manager,
    controls: @import("control.zig").Process,
    counts: startup.Counts,
};

pub fn run(config: Image, bytes: []const u8, thunks: []const u8, thread: []const u8, files: []const u8) i32 {
    if (memory.native64) {
        if (builtin.cpu.arch != .wasm64) @compileError("wani_native64 requires wasm64");
    } else if (builtin.cpu.arch != .wasm32) @compileError("standard32 requires wasm32");
    last_error = 0;
    last_fused_steps = 0;
    last_retired = 0;
    last_model_steps = 0;
    last_imports = 0;
    last_callbacks = 0;
    last_dll_calls = 0;
    last_loader_status = 0;
    last_pc = 0;
    last_fault = 0;
    last_exception_code = 0;
    last_exception_address = 0;
    last_exception_parameter = 0;
    return execute(config, bytes, thunks, thread, files) catch |err| {
        if (comptime profile.uses_sdk) {
            var buffer: [192]u8 = undefined;
            const message = std.fmt.bufPrint(&buffer, "win32wasmify: {s} at guest PC 0x{x}, fault address 0x{x}\n", .{ @errorName(err), last_pc, last_fault }) catch unreachable;
            var written: u32 = 0;
            _ = WriteFile(GetStdHandle(0xfffffff4), message.ptr, @intCast(message.len), &written, null);
        }
        if (err == error.DllInitFailed) {
            last_loader_status = 0xc0000142;
            return @bitCast(@as(u32, 0xc0000142));
        }
        last_error = @import("support.zig").modelStatus(err);
        return -1;
    };
}

fn execute(config: Image, bytes: []const u8, thunks: []const u8, thread: []const u8, files: []const u8) !i32 {
    if (comptime profile.uses_sdk) _ = wani_initialize_guest();
    const allocator = @import("allocation.zig").allocator;
    if ((config.profile == .wani_native64) != memory.native64) return error.InvalidModel;
    if (comptime memory.native64) {
        var expected: u64 = 0;
        if (sdk_abi(&expected) != 0 or (expected != 0 and expected != profile.sdk_abi)) return error.InvalidModel;
    }
    const owner = try allocator.create(Process);
    defer allocator.destroy(owner);
    owner.cpu = try X86.init(allocator);
    const cpu = &owner.cpu;
    defer cpu.deinit();
    defer {
        last_fused_steps = cpu.fused_steps;
        last_model_steps = cpu.model_steps;
        last_retired = cpu.guest_instructions;
        last_pc = cpu.pc() catch 0;
        last_fault = if (cpu.machine.memory.fault) |fault| fault.address else 0;
    }
    owner.exceptions = .{};
    const exceptions = &owner.exceptions;
    defer exceptions.deinit(allocator);
    owner.crt = .{ .memory = &cpu.machine.memory };
    const crt = &owner.crt;
    defer crt.deinit(allocator);
    owner.bridge = .{ .allocator = allocator, .guest64 = config.guest64, .entries = config.imports, .registry = .{ .modules = config.lookup }, .last_error_address = config.thread.last_error, .thread_base = config.thread.base };
    const bridge = &owner.bridge;
    bridge.exceptions = exceptions;
    cpu.faults = bridge.faultHook();
    defer bridge.deinit();
    bridge.crt = crt;
    bridge.registry.aliases = config.api_sets;
    defer {
        last_imports = bridge.calls;
        last_exception_code = bridge.last_exception_code;
        last_exception_address = bridge.last_exception_address;
        last_exception_parameter = bridge.last_exception_parameter;
    }
    for (config.modules) |module| {
        try cpu.machine.memory.map(module.state.base, bytes[module.offset..][0..module.bytes], .read_write);
        for (module.protections) |protection| {
            try cpu.machine.memory.protect(module.state.base + protection.start, protection.length, .{
                .read = protection.read,
                .write = protection.write,
                .execute = protection.execute,
            });
        }
    }
    const stack = try allocator.alloc(u8, config.stack_bytes);
    if (profile.has_imports) {
        try cpu.machine.memory.map(config.thunk_base, thunks, .read_execute);
        try bridge.initialize();
        cpu.imports = bridge.hook();
    }
    defer allocator.free(stack);
    @memset(stack, 0);
    try cpu.machine.memory.map(config.stack_base, stack, .read_write);
    try startup.initialize(cpu, config.guest64, config.thread, thread);
    const previous_error = if (profile.has_imports) bridge.selectLastError(config.thread.last_error) else 0;
    defer {
        if (profile.has_imports) _ = bridge.selectLastError(previous_error);
    }
    owner.execution = .{ .cpu = cpu, .stop = config.stop, .remaining = if (profile.uses_sdk) std.math.maxInt(u64) else 10_000_000 };
    const context = &owner.execution;
    bridge.execution = context;
    const stack_top = config.stack_base + config.stack_bytes;
    owner.modules = try allocator.alloc(startup.Module, config.modules.len);
    const modules = owner.modules;
    defer allocator.free(modules);
    for (config.modules, modules) |module, *state| state.* = module.state;
    owner.manager = try @import("loader.zig").Manager.init(allocator, config.guest64, config.thread.base, config.stop + 0x100, config.lookup, modules);
    const manager = &owner.manager;
    defer manager.deinit();
    manager.source = .{ .files = config.files, .bytes = files };
    bridge.loader = manager;
    manager.aliases = config.api_sets;
    const controls = &owner.controls;
    if (comptime profile.uses_sdk) try controls.initialize(config, thread, cpu, bridge, modules);
    defer if (comptime profile.uses_sdk) controls.deinitialize();
    owner.counts = .{};
    const counts = &owner.counts;
    defer {
        last_callbacks = counts.callbacks + manager.callbacks;
        last_dll_calls = counts.dll_calls + manager.dll_calls;
    }
    const result = try startup.process(context, config.guest64, modules, stack_top, &bridge.exit_code, counts, if (profile.has_imports) bridge else null);
    @import("crt.zig").detach();
    if (comptime profile.uses_sdk) ExitProcess(@truncate(result));
    return @bitCast(@as(u32, @truncate(result)));
}
