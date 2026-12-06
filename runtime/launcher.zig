//! A direct entry harness for the selected memory profile.
const std = @import("std");
const builtin = @import("builtin");
const X86 = @import("x86.zig").X86;
const memory = @import("memory.zig");
const imports = @import("imports.zig");
const profile = @import("profile.zig");
const startup = @import("startup.zig");
pub var last_error: u32 = 0;
pub var last_staged: u64 = 0;
pub var last_fallback: u64 = 0;
pub var last_compiled: u64 = 0;
pub var last_lowered: u64 = 0;
pub var last_effects: u64 = 0;
pub var last_promoted: u64 = 0;
pub var last_imports: u64 = 0;
pub var last_callbacks: u64 = 0;
pub var last_dll_calls: u64 = 0;
pub var last_loader_status: u64 = 0;
const Protection = struct { start: u32, length: u32, read: bool, write: bool, execute: bool };
const Module = struct { state: startup.Module, offset: usize, bytes: usize, protections: []const Protection };
const Image = struct {
    profile: enum { standard32, wani_native64 },
    guest64: bool,
    stack_base: u64,
    stack_bytes: u32,
    stop: u64,
    modules: []const Module,
    lookup: []const @import("lookup.zig").Module,
    thunk_base: u64,
    imports: []const imports.Binding,
    thread: startup.Thread,
    files: []const @import("library.zig").File,
};

pub fn run(model: []const u8, stages: []const u8, image: []const u8, bytes: []const u8, thunks: []const u8, thread: []const u8, files: []const u8) i32 {
    if (memory.native64) {
        if (builtin.cpu.arch != .wasm64) @compileError("wani_native64 requires wasm64");
    } else if (builtin.cpu.arch != .wasm32) @compileError("standard32 requires wasm32");
    last_error = 0;
    last_staged = 0;
    last_fallback = 0;
    last_compiled = 0;
    last_lowered = 0;
    last_effects = 0;
    last_promoted = 0;
    last_imports = 0;
    last_callbacks = 0;
    last_dll_calls = 0;
    last_loader_status = 0;
    return execute(model, stages, image, bytes, thunks, thread, files) catch |err| {
        if (err == error.DllInitFailed) {
            last_loader_status = 0xc0000142;
            return @bitCast(@as(u32, 0xc0000142));
        }
        last_error = @intFromError(err);
        return -1;
    };
}

fn execute(model: []const u8, stages: []const u8, image: []const u8, bytes: []const u8, thunks: []const u8, thread: []const u8, files: []const u8) !i32 {
    const allocator = std.heap.wasm_allocator;
    const parsed = try std.json.parseFromSlice(Image, allocator, image, .{});
    defer parsed.deinit();
    const config = parsed.value;
    if ((config.profile == .wani_native64) != memory.native64) return error.InvalidModel;
    var cpu = try X86.init(allocator, model, config.guest64);
    defer cpu.deinit();
    var bridge: imports.Bridge = .{ .allocator = allocator, .guest64 = config.guest64, .entries = config.imports, .registry = .{ .modules = config.lookup }, .last_error_address = config.thread.last_error };
    defer {
        last_staged = cpu.staged_instructions;
        last_fallback = cpu.fallback_instructions;
        last_compiled = cpu.machine.compiled_calls;
        last_lowered = cpu.machine.lowered_instructions;
        last_effects = cpu.machine.effect_instructions;
        last_promoted = cpu.machine.promoted_instructions;
        last_imports = bridge.calls;
    }
    const data = @import("value.zig");
    const archive = try @import("data.zig").root(stages);
    if (try data.natural(try data.object(archive, "schema")) != 1) return error.InvalidModel;
    cpu.stages = try data.object(archive, "entries");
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
        bridge.initialize();
        cpu.imports = bridge.hook();
    }
    defer allocator.free(stack);
    @memset(stack, 0);
    try cpu.machine.memory.map(config.stack_base, stack, .read_write);
    try startup.initialize(&cpu, config.guest64, config.thread, thread);
    const previous_error = if (profile.has_imports) bridge.selectLastError(config.thread.last_error) else 0;
    defer {
        if (profile.has_imports) _ = bridge.selectLastError(previous_error);
    }
    cpu.machine.compiled_calls = 0;
    cpu.machine.lowered_instructions = 0;
    cpu.machine.effect_instructions = 0;
    cpu.machine.promoted_instructions = 0;
    var context: @import("flow.zig").Context = .{ .cpu = &cpu, .stop = config.stop, .remaining = 10_000_000 };
    const stack_top = config.stack_base + config.stack_bytes;
    const modules = try allocator.alloc(startup.Module, config.modules.len);
    defer allocator.free(modules);
    for (config.modules, modules) |module, *state| state.* = module.state;
    var manager = try @import("loader.zig").Manager.init(allocator, config.guest64, config.thread.base, config.stop + 0x100, config.lookup, modules);
    defer manager.deinit();
    manager.source = .{ .files = config.files, .bytes = files };
    bridge.loader = &manager;
    var counts: startup.Counts = .{};
    defer {
        last_callbacks = counts.callbacks + manager.callbacks;
        last_dll_calls = counts.dll_calls + manager.dll_calls;
    }
    const result = try startup.process(&context, config.guest64, modules, stack_top, &bridge.exit_code, &counts, if (profile.has_imports) &bridge else null);
    return @bitCast(@as(u32, @truncate(result)));
}
