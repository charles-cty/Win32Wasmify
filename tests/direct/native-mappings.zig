const std = @import("std");
const mem = @import("native_memory.zig");
const Region = extern struct {
    base: u64,
    allocation_base: u64,
    bytes: u64,
    allocation_bytes: u64,
    charged_bytes: u64,
    allocation_protect: u32,
    state: u32,
    protect: u32,
    kind: u32,
};
var protection: u32 = 4;
var scalar_bytes: [8]u8 align(8) = @splat(0x5a);
export fn vm_query(address: u64, output: *Region) u32 {
    const scalar_base = @intFromPtr(&scalar_bytes);
    if (scalar_base <= address and address < scalar_base + 3) {
        output.* = .{ .base = scalar_base, .allocation_base = scalar_base, .bytes = 3, .allocation_bytes = 8, .charged_bytes = 8, .allocation_protect = 4, .state = 0x1000, .protect = 4, .kind = 0x20000 };
        return 0;
    }
    if (address < 0x10000 or address >= 0x20000000) return 0xc000000d;
    output.* = .{ .base = address & ~@as(u64, 0xfff), .allocation_base = if (address < 0x8100000) 0x10000 else address & ~@as(u64, 0xffff), .bytes = 0x1000, .allocation_bytes = 0x10000, .charged_bytes = 0x10000, .allocation_protect = 4, .state = 0x1000, .protect = protection, .kind = 0x20000 };
    return 0;
}

test "only the native linear window requires executor ownership" {
    var owner: mem.Memory = .{ .allocator = std.testing.allocator };
    defer owner.mappings.deinit(std.testing.allocator);
    var thread: mem.Memory = .{ .allocator = std.testing.allocator, .shared_owner = &owner };
    defer thread.mappings.deinit(std.testing.allocator);
    try std.testing.expect(thread.mapping(0x10000) == null);
    try owner.mappings.append(std.testing.allocator, .{ .start = 0x20000, .end = 0x23f13, .permissions = .read_write });
    try thread.mappings.append(std.testing.allocator, .{ .start = 0x30000, .end = 0x34000, .permissions = .read_write });
    try std.testing.expect(thread.mapping(0x1ffff) == null);
    try std.testing.expect(thread.mapping(0x20000) != null);
    try std.testing.expectEqual(@as(u64, 0x23f13), thread.mapping(0x23f12).?.end);
    try std.testing.expect(thread.mapping(0x23f13) == null);
    try std.testing.expectError(error.MemoryFault, thread.checkRange(0x23f10, 4, .read));
    try std.testing.expectEqual(@as(usize, 3), thread.fault.?.completed);
    try thread.checkRange(0x23f10, 3, .read);
    try std.testing.expect(thread.mapping(0x30000) != null);
    try std.testing.expect(thread.mapping(0x33fff) != null);
    try std.testing.expect(thread.mapping(0x34000) == null);
    protection = 0x104;
    try std.testing.expect(thread.mapping(0x30000) == null);
    protection = 2;
    const read_only = thread.mapping(0x30000).?;
    try std.testing.expect(read_only.permissions.read and !read_only.permissions.write);
    protection = 4;
    thread.mappings.clearRetainingCapacity();
    try std.testing.expect(thread.mapping(0x30000) == null);
    try std.testing.expect(thread.mapping(0x80fffff) == null);
    try thread.checkRange(0x8140000, 4, .write);
    protection = 0x20;
    try thread.checkRange(0x8140000, 6, .execute);
    try std.testing.expectError(error.MemoryFault, thread.checkRange(0x8140000, 4, .write));
    protection = 4;
    try std.testing.expect(thread.mapping(0x10010000) != null);
    try std.testing.expect(thread.mapping(0x20000000) == null);
    var bytes: [4]u8 = @splat(0);
    const scalar_base = @intFromPtr(&scalar_bytes);
    try thread.mappings.append(std.testing.allocator, .{ .start = scalar_base, .end = scalar_base + 3, .permissions = .read_write });
    try std.testing.expectError(error.MemoryFault, thread.readInto(scalar_base, &bytes, false));
    try std.testing.expectEqual(@as(usize, 3), thread.fault.?.completed);
    try std.testing.expectEqualSlices(u8, &.{ 0x5a, 0x5a, 0x5a, 0 }, &bytes);
    try std.testing.expectError(error.MemoryFault, thread.write(scalar_base, &.{ 1, 2, 3, 4 }));
    try std.testing.expectEqual(@as(usize, 3), thread.fault.?.completed);
    try std.testing.expectEqualSlices(u8, &.{ 1, 2, 3, 0x5a }, scalar_bytes[0..4]);
}

test "borrowed SDK storage exposes only its declared extent without owning release" {
    var memory: mem.Memory = .{ .allocator = std.testing.allocator };
    defer memory.mappings.deinit(std.testing.allocator);
    try memory.borrow(0x8010000, 0x213);
    try memory.borrow(0x8010000, 0x213);
    try std.testing.expectEqual(@as(usize, 0), memory.allocations.items.len);
    try std.testing.expectEqual(@as(usize, 1), memory.mappings.items.len);
    try std.testing.expect(memory.mapping(0x800ffff) == null);
    try std.testing.expect(memory.mapping(0x8010212) != null);
    try std.testing.expect(memory.mapping(0x8010213) == null);
    try memory.checkRange(0x801020f, 4, .read);
    try std.testing.expectError(error.MemoryFault, memory.checkRange(0x8010210, 4, .read));
    try std.testing.expectError(error.InvalidModel, memory.borrow(0x8010000, 0x214));
    var thread: mem.Memory = .{ .allocator = std.testing.allocator, .shared_owner = &memory };
    try thread.resizeBorrow(0x8010000, 0x214, 17);
    try std.testing.expect(memory.mapping(0x8010213) != null);
    try memory.resizeBorrow(0x8010000, 17, 17);
    try std.testing.expect(thread.mapping(0x8010010) != null);
    try std.testing.expect(thread.mapping(0x8010011) == null);
    try thread.resizeBorrow(0x8010000, 0, 17);
    try std.testing.expect(memory.mapping(0x8010000) == null);
    try std.testing.expectEqual(@as(usize, 0), memory.allocations.items.len);
    try thread.resizeBorrow(0x8010000, 31, 17);
    try thread.resizeBorrow(0x8020000, 71, 19);
    try std.testing.expectError(error.InvalidModel, thread.resizeBorrow(0x8020001, 1, 17));
    thread.releaseHeap(17);
    try std.testing.expect(memory.mapping(0x8010000) == null);
    try std.testing.expect(memory.mapping(0x8020000) != null);
}
