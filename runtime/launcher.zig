//! A direct entry harness for the selected memory profile.
const std = @import("std");
const builtin = @import("builtin");
const X86 = @import("x86.zig").X86;
const memory = @import("memory.zig");
pub var last_error: u32 = 0;
const Protection = struct { start: u32, length: u32, read: bool, write: bool, execute: bool };
const Image = struct {
    profile: enum { standard32, wani_native64 },
    guest64: bool,
    base: u64,
    entry: u64,
    stack_base: u64,
    stack_bytes: u32,
    stop: u64,
    protections: []const Protection,
};

pub fn run(model: []const u8, image: []const u8, bytes: []const u8) i32 {
    if (memory.native64) {
        if (builtin.cpu.arch != .wasm64) @compileError("wani_native64 requires wasm64");
    } else if (builtin.cpu.arch != .wasm32) @compileError("standard32 requires wasm32");
    last_error = 0;
    return execute(model, image, bytes) catch |err| {
        last_error = @intFromError(err);
        return -1;
    };
}

fn execute(model: []const u8, image: []const u8, bytes: []const u8) !i32 {
    const allocator = std.heap.wasm_allocator;
    const parsed = try std.json.parseFromSlice(Image, allocator, image, .{});
    defer parsed.deinit();
    const config = parsed.value;
    if ((config.profile == .wani_native64) != memory.native64) return error.InvalidModel;
    var cpu = try X86.init(allocator, model, config.guest64);
    defer cpu.deinit();
    try cpu.machine.memory.map(config.base, bytes, .read_write);
    for (config.protections) |protection| {
        try cpu.machine.memory.protect(config.base + protection.start, protection.length, .{
            .read = protection.read,
            .write = protection.write,
            .execute = protection.execute,
        });
    }
    const stack = try allocator.alloc(u8, config.stack_bytes);
    defer allocator.free(stack);
    @memset(stack, 0);
    try cpu.machine.memory.map(config.stack_base, stack, .read_write);
    const pointer = config.stack_base + config.stack_bytes - @as(u32, if (config.guest64) 40 else 4);
    var return_address: [8]u8 = undefined;
    std.mem.writeInt(u64, &return_address, config.stop, .little);
    try cpu.machine.memory.write(pointer, return_address[0..if (config.guest64) @as(usize, 8) else 4]);
    try cpu.configure("rip", config.entry);
    try cpu.configure("rsp", pointer);
    try cpu.runUntil(config.stop, 10_000_000);
    const result = (try (try cpu.machine.register("rax")).bv()).data.toInt(u64) catch return error.InvalidModel;
    return @bitCast(@as(u32, @truncate(result)));
}
