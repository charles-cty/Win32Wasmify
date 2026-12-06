const std = @import("std");
const pe = @import("pe.zig");
const library = @import("library.zig");
const Memory = @import("memory.zig").Memory;
const memory_profile = @import("memory.zig");
const lookup = @import("lookup.zig");
extern fn w32w_sdk_initialize() void;

export fn wani_main() i32 {
    if (comptime @import("profile.zig").uses_sdk) w32w_sdk_initialize();
    return run() catch -1;
}
fn run() !i32 {
    const allocator = std.heap.wasm_allocator;
    var memory: Memory = .{ .allocator = allocator };
    defer memory.deinit();
    inline for ([_]bool{ false, true }) |guest64| {
        const name = if (guest64) "exports64.dll" else "exports32.dll";
        const file = try source().open(allocator, name);
        if (file != .content) return @bitCast(file.failure);
        defer file.content.deinit(allocator);
        var image = try pe.Image.parse(allocator, file.content.bytes, guest64, .{});
        defer image.deinit();
        const base: u64 = if (guest64) 0x250000000 else 0x50000000;
        try image.relocate(base);
        for (0..2) |_| {
            try image.install(&memory);
            var arena = std.heap.ArenaAllocator.init(allocator);
            defer arena.deinit();
            const module: lookup.Module = .{ .name = name, .base = base, .bytes = image.bytes.len, .sdk = false };
            const registry: lookup.Registry = .{ .modules = &.{module} };
            const pointer = (try registry.resolve(&memory, arena.allocator(), module, .{ .name = "exported_pointer" })).found;
            const data = (try registry.resolve(&memory, arena.allocator(), module, .{ .name = "exported_data" })).found;
            var value: [8]u8 = @splat(0);
            try memory.readInto(pointer, value[0..if (guest64) @as(usize, 8) else 4], false);
            if (std.mem.readInt(u64, &value, .little) != data) return 2;
            var number: [4]u8 = undefined;
            try memory.readInto(data, &number, false);
            if (std.mem.readInt(u32, &number, .little) != 0x91a2b3c4) return 3;
            try memory.unmap(base, image.bytes.len);
            if (memory.mapping(base) != null) return 4;
            memory.readInto(data, &number, false) catch |err| {
                if (err != error.MemoryFault or memory.fault.?.address != data) return 5;
                continue;
            };
            return 6;
        }
    }
    const absent = try source().open(allocator, "w32w-absent.dll");
    if (absent != .failure or absent.failure != 126) return 7;
    return 13;
}

fn source() library.Source {
    if (comptime memory_profile.native64) {
        return .{};
    } else {
        const file32 = @embedFile("exports32.dll");
        const file64 = @embedFile("exports64.dll");
        const payload = comptime file32.* ++ file64.*;
        return .{
            .files = &.{
                .{ .name = "exports32.dll", .offset = 0, .bytes = file32.len },
                .{ .name = "exports64.dll", .offset = file32.len, .bytes = file64.len },
            },
            .bytes = &payload,
        };
    }
}
