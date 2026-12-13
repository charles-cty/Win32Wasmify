//! WANI native-address mappings. Guest addresses stay integers until access.
const std = @import("std");
const v = @import("support.zig");
const Error = v.Error;
const Allocator = v.Allocator;
pub const native64 = true;
pub const Access = enum { read, write, execute };
pub const Permissions = packed struct(u8) {
    read: bool = false,
    write: bool = false,
    execute: bool = false,
    padding: u5 = 0,
    pub const read_write: Permissions = .{ .read = true, .write = true };
    pub const read_execute: Permissions = .{ .read = true, .execute = true };
};
pub const Fault = struct { address: u64, access: Access, completed: usize };
pub const Mapping = struct { start: u64, end: u64, permissions: Permissions, heap: ?u64 = null };
const Allocation = struct { address: u64, bytes: u64, mapped_address: u64, mapped_bytes: usize };
const Range = extern struct { address: u64, bytes: u64 };
extern "wani_v6" fn vm_allocate(range: *Range, kind: u32, protection: u32) u32;
extern "wani_v6" fn vm_free(range: *Range, kind: u32) u32;
const Region = extern struct { base: u64, allocation_base: u64, bytes: u64, allocation_bytes: u64, charged_bytes: u64, allocation_protect: u32, state: u32, protect: u32, kind: u32 };
extern "wani_v6" fn vm_query(address: u64, region: *Region) u32;
extern "wani_v6" fn vm_protect(range: *Range, protection: u32, previous: *u32) u32;

fn protection(permissions: Permissions) u32 {
    if (permissions.execute) return if (permissions.write) 0x40 else if (permissions.read) 0x20 else 0x10;
    if (permissions.write) return 4;
    if (permissions.read) return 2;
    return 1;
}

pub const Memory = struct {
    allocator: Allocator,
    allocations: std.ArrayList(Allocation) = .empty,
    mappings: std.ArrayList(Mapping) = .empty,
    fault: ?Fault = null,
    last_status: u32 = 0,
    shared_owner: ?*Memory = null,

    pub fn allocate(self: *Memory, bytes: usize, permissions: Permissions, address32: bool) Error!u64 {
        try self.allocations.ensureUnusedCapacity(self.allocator, 1);
        try self.mappings.ensureUnusedCapacity(self.allocator, 1);
        var range: Range = .{ .address = 0, .bytes = bytes };
        try self.status(vm_allocate(&range, 0x3000 | (if (address32) @as(u32, 0x80000000) else 0), protection(permissions)));
        self.allocations.appendAssumeCapacity(.{ .address = range.address, .bytes = range.bytes, .mapped_address = range.address, .mapped_bytes = bytes });
        self.mappings.appendAssumeCapacity(.{ .start = range.address, .end = range.address + bytes, .permissions = permissions });
        return range.address;
    }

    fn status(self: *Memory, result: u32) Error!void {
        self.last_status = result;
        if (result == 0) return;
        if (result == 0xc0000017 or result == 0xc0000044) return error.OutOfMemory;
        return error.Capability;
    }

    pub fn deinit(self: *Memory) void {
        for (self.allocations.items) |allocation| {
            var range: Range = .{ .address = allocation.address, .bytes = 0 };
            if (vm_free(&range, 0x8000) != 0) @trap();
        }
        self.allocations.deinit(self.allocator);
        self.mappings.deinit(self.allocator);
    }

    pub fn mapping(self: *const Memory, address: u64) ?Mapping {
        var region: Region = undefined;
        if (vm_query(address, &region) != 0 or region.state != 0x1000 or region.protect & 0x100 != 0) return null;
        if (region.allocation_base < 0x10010000) {
            const owned = self.ownedMapping(address) orelse return null;
            const end = @min(region.base + region.bytes, owned.end);
            region.base = @max(region.base, owned.start);
            region.bytes = end - region.base;
        }
        const flags = region.protect & 0xff;
        return .{ .start = region.base, .end = region.base + region.bytes, .permissions = .{
            .read = flags == 2 or flags == 4 or flags == 8 or flags == 0x20 or flags == 0x40 or flags == 0x80,
            .write = flags == 4 or flags == 8 or flags == 0x40 or flags == 0x80,
            .execute = flags == 0x10 or flags == 0x20 or flags == 0x40 or flags == 0x80,
        } };
    }

    fn ownedMapping(self: *const Memory, address: u64) ?Mapping {
        for (self.mappings.items) |entry| {
            if (entry.start <= address and address < entry.end) return entry;
        }
        return if (self.shared_owner) |owner| owner.ownedMapping(address) else null;
    }

    pub fn borrow(self: *Memory, address: u64, bytes: usize) Error!void {
        if (bytes == 0) return error.InvalidModel;
        const end = std.math.add(u64, address, bytes) catch return error.InvalidModel;
        if (self.ownedMapping(address)) |entry| {
            if (end <= entry.end) return;
            return error.InvalidModel;
        }
        try self.mappings.append(self.allocator, .{ .start = address, .end = end, .permissions = .read_write });
    }

    pub fn available(self: *const Memory, address: u64, bytes: usize) bool {
        _ = self;
        const end = std.math.add(u64, address, bytes) catch return false;
        var cursor = address;
        while (cursor < end) {
            var region: Region = undefined;
            if (vm_query(cursor, &region) != 0 or region.state != 0x10000 or region.bytes == 0) return false;
            cursor = @min(end, region.base + region.bytes);
        }
        return true;
    }

    // Heap operations publish process-wide extents and revoke freed storage.
    pub fn resizeBorrow(self: *Memory, address: u64, bytes: usize, heap: u64) Error!void {
        if (self.shared_owner) |owner| return owner.resizeBorrow(address, bytes, heap);
        for (self.allocations.items) |allocation| if (allocation.mapped_address == address) return error.InvalidModel;
        for (self.mappings.items, 0..) |*entry, index| {
            if (entry.start != address) continue;
            if (bytes == 0) {
                _ = self.mappings.orderedRemove(index);
            } else {
                entry.end = std.math.add(u64, address, bytes) catch return error.InvalidModel;
                entry.heap = heap;
            }
            return;
        }
        if (bytes != 0) {
            const end = std.math.add(u64, address, bytes) catch return error.InvalidModel;
            for (self.mappings.items) |entry| if (address < entry.end and entry.start < end) return error.InvalidModel;
            try self.mappings.append(self.allocator, .{ .start = address, .end = end, .permissions = .read_write, .heap = heap });
        }
    }

    pub fn releaseHeap(self: *Memory, heap: u64) void {
        if (self.shared_owner) |owner| return owner.releaseHeap(heap);
        var index: usize = 0;
        while (index < self.mappings.items.len) {
            if (self.mappings.items[index].heap == heap) {
                _ = self.mappings.orderedRemove(index);
            } else index += 1;
        }
    }

    pub noinline fn matches(self: *const Memory, address: u64, expected: []const u8) bool {
        for (expected, 0..) |byte, index| {
            const current = std.math.add(u64, address, index) catch return false;
            const entry = self.mapping(current) orelse return false;
            if (!entry.permissions.execute) return false;
            const source: *allowzero align(1) const volatile u8 = @ptrFromInt(current);
            if (source.* != byte) return false;
        }
        return true;
    }

    pub fn map(self: *Memory, address: u64, bytes: []const u8, permissions: Permissions) Error!void {
        if (self.shared_owner) |owner| return owner.map(address, bytes, permissions);
        if (@bitSizeOf(usize) != 64) @compileError("WANI native memory requires a 64-bit Wasm address type");
        if (bytes.len == 0) return error.InvalidModel;
        const end = std.math.add(u64, address, bytes.len) catch return error.InvalidModel;
        for (self.mappings.items) |entry| if (address < entry.end and entry.start < end) return error.InvalidModel;
        try self.allocations.ensureUnusedCapacity(self.allocator, 1);
        try self.mappings.ensureUnusedCapacity(self.allocator, 1);
        var range: Range = .{ .address = address, .bytes = bytes.len };
        try self.status(vm_allocate(&range, 0x3000, 4));
        self.allocations.appendAssumeCapacity(.{ .address = range.address, .bytes = range.bytes, .mapped_address = address, .mapped_bytes = bytes.len });
        if (range.address > address or end - range.address > range.bytes) return error.InvalidModel;
        self.mappings.appendAssumeCapacity(.{ .start = address, .end = end, .permissions = .read_write });
        for (bytes, 0..) |byte, index| {
            const target: *allowzero align(1) volatile u8 = @ptrFromInt(address + index);
            target.* = byte;
        }
        try self.protect(address, bytes.len, permissions);
    }

    pub fn unmap(self: *Memory, address: u64, length: usize) Error!void {
        if (self.shared_owner) |owner| return owner.unmap(address, length);
        for (self.allocations.items, 0..) |allocation, index| {
            if (allocation.mapped_address != address or allocation.mapped_bytes != length) continue;
            var range: Range = .{ .address = allocation.address, .bytes = 0 };
            try self.status(vm_free(&range, 0x8000));
            _ = self.allocations.orderedRemove(index);
            const end = address + length;
            var mapping_index: usize = 0;
            while (mapping_index < self.mappings.items.len) {
                const entry = self.mappings.items[mapping_index];
                if (address <= entry.start and entry.end <= end) {
                    _ = self.mappings.orderedRemove(mapping_index);
                } else {
                    mapping_index += 1;
                }
            }
            return;
        }
        return error.InvalidModel;
    }

    pub fn alias(self: *Memory, address: u64, source: u64, length: usize, permissions: Permissions) Error!void {
        _ = self;
        _ = address;
        _ = source;
        _ = length;
        _ = permissions;
        // Native aliases use WANI section views. Private allocations cannot be
        // remapped as arbitrary byte-granularity aliases.
        return error.Capability;
    }

    pub fn protect(self: *Memory, address: u64, length: usize, permissions: Permissions) Error!void {
        if (self.shared_owner) |owner| return owner.protect(address, length, permissions);
        if (length == 0) return;
        const end = std.math.add(u64, address, length) catch return error.InvalidModel;
        var cursor = address;
        while (cursor < end) {
            const current = self.mapping(cursor) orelse return error.InvalidModel;
            cursor = @min(end, current.end);
        }
        var updated: std.ArrayList(Mapping) = .empty;
        errdefer updated.deinit(self.allocator);
        for (self.mappings.items) |entry| {
            if (entry.end <= address or entry.start >= end) {
                try updated.append(self.allocator, entry);
                continue;
            }
            const low = @max(address, entry.start);
            const high = @min(end, entry.end);
            if (entry.start < low) try updated.append(self.allocator, .{ .start = entry.start, .end = low, .permissions = entry.permissions });
            try updated.append(self.allocator, .{ .start = low, .end = high, .permissions = permissions });
            if (high < entry.end) try updated.append(self.allocator, .{ .start = high, .end = entry.end, .permissions = entry.permissions });
        }
        var range: Range = .{ .address = address, .bytes = length };
        var previous: u32 = 0;
        try self.status(vm_protect(&range, protection(permissions), &previous));
        self.mappings.deinit(self.allocator);
        self.mappings = updated;
    }

    fn access(self: *Memory, address: u64, kind: Access, completed: usize) Error!u64 {
        const current = std.math.add(u64, address, completed) catch {
            self.fault = .{ .address = address, .access = kind, .completed = completed };
            return error.MemoryFault;
        };
        self.fault = .{ .address = current, .access = kind, .completed = completed };
        const entry = self.mapping(current) orelse return error.MemoryFault;
        const allowed = switch (kind) {
            .read => entry.permissions.read,
            .write => entry.permissions.write,
            .execute => entry.permissions.execute,
        };
        if (!allowed) return error.MemoryFault;
        self.fault = null;
        return current;
    }

    pub fn read(self: *Memory, allocator: Allocator, address: u64, length: usize, execute: bool) Error![]const u8 {
        const bytes = try allocator.alloc(u8, length);
        try self.readInto(address, bytes, execute);
        return bytes;
    }

    pub fn readInto(self: *Memory, address: u64, bytes: []u8, execute: bool) Error!void {
        // Keep naturally aligned scalar accesses in one native operation.
        // Control machines share these locations with the primary machine.
        inline for (.{ u8, u16, u32, u64 }) |Scalar| {
            if (bytes.len == @sizeOf(Scalar) and address % @alignOf(Scalar) == 0) {
                const current = try self.access(address, if (execute) .execute else .read, 0);
                if (@sizeOf(Scalar) <= self.mapping(current).?.end - current) {
                    const source: *const volatile Scalar = @ptrFromInt(current);
                    std.mem.writeInt(Scalar, bytes[0..@sizeOf(Scalar)], source.*, .little);
                    return;
                }
            }
        }
        var completed: usize = 0;
        while (completed < bytes.len) {
            const current = try self.access(address, if (execute) .execute else .read, completed);
            const entry = self.mapping(current).?;
            const count: usize = @intCast(@min(bytes.len - completed, entry.end - current));
            for (bytes[completed..][0..count], 0..) |*byte, index| {
                const source: *allowzero align(1) const volatile u8 = @ptrFromInt(current + index);
                byte.* = source.*;
            }
            completed += count;
        }
    }

    pub fn checkRange(self: *Memory, address: u64, length: usize, kind: Access) Error!void {
        var completed: usize = 0;
        while (completed < length) {
            const current = try self.access(address, kind, completed);
            const entry = self.mapping(current).?;
            completed += @intCast(@min(length - completed, entry.end - current));
        }
    }

    pub fn fetchAdd(self: *Memory, address: u64, bytes: u8, addend: u64) Error!u64 {
        inline for (.{ u8, u16, u32, u64 }) |Scalar| {
            if (bytes == @sizeOf(Scalar)) {
                if (address % @alignOf(Scalar) != 0) return error.Capability;
                try self.checkRange(address, bytes, .read);
                try self.checkRange(address, bytes, .write);
                const target: *Scalar = @ptrFromInt(address);
                return @atomicRmw(Scalar, target, .Add, @truncate(addend), .seq_cst);
            }
        }
        return error.InvalidModel;
    }

    pub fn write(self: *Memory, address: u64, bytes: []const u8) Error!void {
        inline for (.{ u8, u16, u32, u64 }) |Scalar| {
            if (bytes.len == @sizeOf(Scalar) and address % @alignOf(Scalar) == 0) {
                const current = try self.access(address, .write, 0);
                if (@sizeOf(Scalar) <= self.mapping(current).?.end - current) {
                    const target: *volatile Scalar = @ptrFromInt(current);
                    target.* = std.mem.readInt(Scalar, bytes[0..@sizeOf(Scalar)], .little);
                    return;
                }
            }
        }
        var completed: usize = 0;
        while (completed < bytes.len) {
            const current = try self.access(address, .write, completed);
            const entry = self.mapping(current).?;
            const count: usize = @intCast(@min(bytes.len - completed, entry.end - current));
            for (bytes[completed..][0..count], 0..) |byte, index| {
                const target: *allowzero align(1) volatile u8 = @ptrFromInt(current + index);
                target.* = byte;
            }
            completed += count;
        }
    }
};
