//! Exercise the native memory backend against concurrent guest Stores.
const std = @import("std");
const Memory = @import("memory.zig").Memory;
const allocator = @import("allocation.zig").allocator;
extern fn wani_initialize_guest() u32;
extern fn wani_pe_shutdown_controls() void;
extern fn CreateThread(?*anyopaque, usize, *const fn (?*anyopaque) callconv(.c) u32, ?*anyopaque, u32, ?*u32) ?*anyopaque;
extern fn WaitForSingleObject(?*anyopaque, u32) u32;
extern fn CloseHandle(?*anyopaque) i32;

const Shared = struct { owner: *Memory, address: u64 };

var ready: std.atomic.Value(u32) = .init(0);
var stop: std.atomic.Value(u32) = .init(0);

fn writer(context: ?*anyopaque) callconv(.c) u32 {
    const shared: *Shared = @ptrCast(@alignCast(context));
    var memory: Memory = .{ .allocator = allocator, .shared_owner = shared.owner };
    defer memory.deinit();
    const address = shared.address;
    inline for (.{ u16, u32, u64 }, 1..) |Scalar, phase| {
        const first = std.math.maxInt(Scalar) / 3;
        const second = first * 2;
        var bytes: [@sizeOf(Scalar)]u8 = undefined;
        std.mem.writeInt(Scalar, &bytes, first, .little);
        memory.write(address, &bytes) catch return 1;
        ready.store(phase, .release);
        while (stop.load(.acquire) != phase) {
            std.mem.writeInt(Scalar, &bytes, second, .little);
            memory.write(address, &bytes) catch return 2;
            std.mem.writeInt(Scalar, &bytes, first, .little);
            memory.write(address, &bytes) catch return 3;
        }
    }
    return 0;
}

fn adder(context: ?*anyopaque) callconv(.c) u32 {
    const shared: *Shared = @ptrCast(@alignCast(context));
    var memory: Memory = .{ .allocator = allocator, .shared_owner = shared.owner };
    defer memory.deinit();
    inline for (.{ 1, 2, 4, 8 }, 0..) |bytes, index| {
        for (0..20000) |_| _ = memory.fetchAdd(shared.address + index * 16, bytes, 1) catch return 14;
    }
    return 0;
}

pub export fn wani_main() u32 {
    _ = wani_initialize_guest();
    defer wani_pe_shutdown_controls();
    var memory: Memory = .{ .allocator = allocator };
    defer memory.deinit();
    const address = memory.allocate(65536, .read_write, false) catch return 4;
    var shared: Shared = .{ .owner = &memory, .address = address };
    const thread = CreateThread(null, 0, writer, &shared, 0, null) orelse return 5;
    defer _ = CloseHandle(thread);
    inline for (.{ u16, u32, u64 }, 1..) |Scalar, phase| {
        while (ready.load(.acquire) != phase) {}
        var bytes: [@sizeOf(Scalar)]u8 = undefined;
        for (0..50000) |_| {
            memory.readInto(address, &bytes, false) catch return 6;
            const value = std.mem.readInt(Scalar, &bytes, .little);
            const first = std.math.maxInt(Scalar) / 3;
            if (value != first and value != first * 2) return 7;
        }
        stop.store(phase, .release);
    }
    if (WaitForSingleObject(thread, 10000) != 0) return 8;
    const counter = address + 64;
    memory.write(counter, &(@as([64]u8, @splat(0)))) catch return 15;
    shared.address = counter;
    const other = CreateThread(null, 0, adder, &shared, 0, null) orelse return 16;
    defer _ = CloseHandle(other);
    inline for (.{ 1, 2, 4, 8 }, 0..) |bytes, index| {
        for (0..20000) |_| _ = memory.fetchAdd(counter + index * 16, bytes, 1) catch return 17;
    }
    if (WaitForSingleObject(other, 10000) != 0) return 18;
    inline for (.{ u8, u16, u32, u64 }, 0..) |Scalar, index| {
        var total: [@sizeOf(Scalar)]u8 = undefined;
        memory.readInto(counter + index * 16, &total, false) catch return 19;
        if (std.mem.readInt(Scalar, &total, .little) != @as(Scalar, @truncate(@as(u64, 40000)))) return 20;
    }
    // Check both sides of alignment and page boundaries with asymmetric bytes.
    const pattern = [_]u8{ 0x13, 0x80, 0x41, 0xff, 0x6e, 0xa9, 0x05, 0xd2 };
    for ([_]u64{ 0, 1, 2, 3, 4, 7, 8, 4093, 4095, 4096 }) |offset| {
        memory.write(address + offset, &pattern) catch return 9;
        var actual: [pattern.len]u8 = undefined;
        memory.readInto(address + offset, &actual, false) catch return 10;
        if (!std.mem.eql(u8, &actual, &pattern)) return 11;
    }
    return 0;
}
