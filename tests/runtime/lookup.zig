const std = @import("std");
const lookup = @import("lookup.zig");
const Memory = @import("memory.zig").Memory;
const expectEqual = std.testing.expectEqual;

fn found(result: lookup.Result) !u64 {
    return switch (result) {
        .found => |value| value,
        .missing => 0,
    };
}

fn read32(memory: *Memory, address: u64) !u32 {
    var bytes: [4]u8 = undefined;
    try memory.readInto(address, &bytes, false);
    return std.mem.readInt(u32, &bytes, .little);
}
fn put32(memory: *Memory, address: u64, value: u32) !void {
    var bytes: [4]u8 = undefined;
    std.mem.writeInt(u32, &bytes, value, .little);
    try memory.write(address, &bytes);
}

test "compiled PE exports support ordinal aliases, live EAT writes, data and faults" {
    const files = [_][]const u8{ @embedFile("exports32.mem"), @embedFile("exports64.mem") };
    for (files, [_]u64{ 0x60000000, 0x162000000 }) |file, base| {
        var memory: Memory = .{ .allocator = std.testing.allocator };
        defer memory.deinit();
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        const allocator = arena.allocator();
        try memory.map(base, file, .read_write);
        const module: lookup.Module = .{ .name = "exports.dll", .base = base, .bytes = file.len, .sdk = false };
        const registry: lookup.Registry = .{ .modules = &.{module} };
        const named = try found(try registry.resolve(&memory, allocator, module, .{ .name = "named" }));
        try std.testing.expect(named >= base);
        try expectEqual(named, try found(try registry.resolve(&memory, allocator, module, .{ .ordinal = 7 })));
        try expectEqual(named, try found(try registry.resolve(&memory, allocator, module, .{ .name = "alias" })));
        try expectEqual(named, try found(try registry.resolve(&memory, allocator, module, .{ .name = "forwarded" })));
        try expectEqual(named, try found(try registry.resolve(&memory, allocator, module, .{ .name = "dotted.name" })));
        try expectEqual(named, try found(try registry.resolve(&memory, allocator, module, .{ .name = "with_extension" })));
        try std.testing.expectError(error.Capability, registry.resolve(&memory, allocator, module, .{ .name = "with_dot" }));
        try expectEqual(@as(u64, 0), try found(try registry.resolve(&memory, allocator, module, .{ .name = "Named" })));
        try expectEqual(@as(u64, 0), try found(try registry.resolve(&memory, allocator, module, .{ .ordinal = 0xffff })));
        try expectEqual(lookup.Failure.ordinal, (try registry.resolve(&memory, allocator, module, .{ .ordinal = 4 })).missing);
        try expectEqual(lookup.Failure.ordinal, (try registry.resolve(&memory, allocator, module, .{ .ordinal = 0xffff })).missing);
        try std.testing.expectError(error.Limit, registry.resolve(&memory, allocator, module, .{ .name = "cycle" }));
        const data = try found(try registry.resolve(&memory, allocator, module, .{ .name = "exported_data" }));
        try expectEqual(@as(u32, 0x91a2b3c4), try read32(&memory, data));
        const pe = try read32(&memory, base + 0x3c);
        const directories: u64 = base + pe + 24 + (if (base > 0xffffffff) @as(u64, 112) else 96);
        const exports = base + try read32(&memory, directories);
        const eat = base + try read32(&memory, exports + 28);
        const ordinal_base = try read32(&memory, exports + 16);
        const slot = eat + (3 - ordinal_base) * 4;
        try put32(&memory, slot, @intCast(data - base));
        try expectEqual(data, try found(try registry.resolve(&memory, allocator, module, .{ .name = "named" })));
        try put32(&memory, slot, 0);
        try expectEqual(@as(u64, 0), try found(try registry.resolve(&memory, allocator, module, .{ .name = "named" })));
        try expectEqual(lookup.Failure.procedure, (try registry.resolve(&memory, allocator, module, .{ .name = "named" })).missing);
        try put32(&memory, slot, @intCast(named - base));
        const forwarded_slot = eat + (11 - ordinal_base) * 4;
        const forwarder = base + try read32(&memory, forwarded_slot);
        try memory.write(forwarder, "exports.#7\x00");
        try expectEqual(named, try found(try registry.resolve(&memory, allocator, module, .{ .name = "forwarded" })));
        try memory.write(forwarder, "exports.#4\x00");
        try expectEqual(lookup.Failure.ordinal, (try registry.resolve(&memory, allocator, module, .{ .name = "forwarded" })).missing);
        // The caller name terminator can be the final byte of a readable mapping.
        try memory.map(0x40000, "named\x00", .read_write);
        try expectEqual(named, (try registry.procedure(&memory, allocator, base, 0x40000)).found);
        try memory.protect(0x40005, 1, .{});
        try std.testing.expectError(error.MemoryFault, registry.procedure(&memory, allocator, base, 0x40000));
        try expectEqual(@as(u64, 0x40005), memory.fault.?.address);
        try memory.protect(eat, 4, .{});
        // Use the first ordinal so the EAT read crosses precisely the protected byte.
        try std.testing.expectError(error.MemoryFault, registry.resolve(&memory, allocator, module, .{ .ordinal = @intCast(ordinal_base) }));
        try expectEqual(eat, memory.fault.?.address);
    }
}

test "module names and SDK forwarders retain guest pointer identities" {
    var memory: Memory = .{ .allocator = std.testing.allocator };
    defer memory.deinit();
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const allocator = arena.allocator();
    const sdk = @embedFile("sdk.mem");
    try memory.map(0x70000000, sdk, .read_execute);
    try memory.map(0x20000, "KeRnEl32\x00GetLastError\x00", .read_write);
    const modules = [_]lookup.Module{
        .{ .name = "main.exe", .base = 0x140000000, .bytes = 0x1000, .sdk = false },
        .{ .name = "kernel32.dll", .base = 0x70000000, .bytes = 0x3000, .sdk = true },
        .{ .name = "kernelbase.dll", .base = 0x70003000, .bytes = 0x3000, .sdk = true },
    };
    const registry: lookup.Registry = .{ .modules = &modules };
    try expectEqual(@as(u64, 0x140000000), try registry.handle(&memory, allocator, 0, false));
    try expectEqual(@as(u64, 0x70000000), try registry.handle(&memory, allocator, 0x20000, false));
    try std.testing.expect(try registry.module("kernel32.") == null);
    try std.testing.expect(try registry.module("absent") == null);
    try std.testing.expectError(error.Capability, registry.module("C:\\Windows\\kernel32.dll"));
    try std.testing.expectError(error.Capability, registry.module("\xc3\xa9.dll"));
    const target = (try registry.procedure(&memory, allocator, modules[1].base, 0x20009)).found;
    try std.testing.expect(target >= 0x70001000 and target < 0x70002000);
    try expectEqual(target, (try registry.procedure(&memory, allocator, modules[2].base, 0x20009)).found);
    try std.testing.expectError(error.Capability, registry.resolve(&memory, allocator, modules[1], .{ .ordinal = 1 }));
    try std.testing.expectError(error.Capability, registry.resolve(&memory, allocator, modules[1], .{ .name = "UnmodeledWindowsFunction" }));
    try memory.map(0x30000, &.{ 'K', 0, 'E', 0, 'R', 0, 'N', 0, 'E', 0, 'L', 0, '3', 0, '2', 0, 0, 0 }, .read_write);
    try expectEqual(@as(u64, 0x70000000), try registry.handle(&memory, allocator, 0x30000, true));
}
