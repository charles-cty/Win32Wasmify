//! Software guest mappings for the standard linear-memory execution profile.
const std = @import("std");
const values = @import("support.zig");
const Error = values.Error;
const Allocator = values.Allocator;
pub const native64 = false;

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
pub const Mapping = struct { start: u64, end: u64, backing: usize, offset: usize, permissions: Permissions };
const Backing = struct { bytes: []u8, generation: u64 = 0 };

const Fetch = struct {
    address: u64 = 0,
    backing: usize = 0,
    generation: u64 = 0,
    length: usize = 0,
    bytes: [15]u8 = undefined,
};

pub const Memory = struct {
    fetches: [32]Fetch = @splat(.{}),
    fetch_hits: u64 = 0,
    version_guards: bool = true,

    allocator: Allocator,
    backings: std.ArrayList(Backing) = .empty,
    mappings: std.ArrayList(Mapping) = .empty,
    fault: ?Fault = null,

    pub fn deinit(self: *Memory) void {
        for (self.backings.items) |backing| self.allocator.free(backing.bytes);
        self.backings.deinit(self.allocator);
        self.mappings.deinit(self.allocator);
    }

    fn extent(self: *const Memory, address: u64, length: usize) Error!u64 {
        if (length == 0) return error.InvalidModel;
        const end = std.math.add(u64, address, length) catch return error.InvalidModel;
        for (self.mappings.items) |entry| {
            if (entry.start < end and address < entry.end) return error.InvalidModel;
        }
        return end;
    }

    pub fn allocate(self: *Memory, bytes: usize, permissions: Permissions, address32: bool) Error!u64 {
        // Standard execution keeps guest addresses separate from Wasm pointers.
        // Keep each allocation disjoint from complete image and stack extents.
        var candidate: u64 = 0x10000;
        while (true) {
            const end = std.math.add(u64, candidate, bytes) catch return error.OutOfMemory;
            if (address32 and end > 0x1_0000_0000) return error.OutOfMemory;
            var next = candidate;
            for (self.mappings.items) |entry| {
                if (entry.start < end and candidate < entry.end) next = @max(next, entry.end);
            }
            if (next == candidate) break;
            if (next > std.math.maxInt(u64) - 15) return error.OutOfMemory;
            candidate = std.mem.alignForward(u64, next, 16);
        }
        const backing = try self.addMapping(candidate, bytes, permissions);
        @memset(backing, 0);
        return candidate;
    }

    pub fn map(self: *Memory, address: u64, bytes: []const u8, permissions: Permissions) Error!void {
        const backing = try self.addMapping(address, bytes.len, permissions);
        @memcpy(backing, bytes);
    }

    fn addMapping(self: *Memory, address: u64, length: usize, permissions: Permissions) Error![]u8 {
        const end = try self.extent(address, length);
        const copy = try self.allocator.alloc(u8, length);
        errdefer self.allocator.free(copy);
        try self.mappings.ensureUnusedCapacity(self.allocator, 1);
        var backing: ?usize = null;
        for (self.backings.items, 0..) |*entry, index| {
            if (entry.bytes.len == 0) {
                entry.* = .{ .bytes = copy };
                backing = index;
                break;
            }
        }
        if (backing == null) {
            try self.backings.append(self.allocator, .{ .bytes = copy });
            backing = self.backings.items.len - 1;
        }
        self.mappings.appendAssumeCapacity(.{ .start = address, .end = end, .backing = backing.?, .offset = 0, .permissions = permissions });
        return copy;
    }

    /// Release complete mappings in the requested range. Aliases outside it retain their bytes.
    pub fn unmap(self: *Memory, address: u64, length: usize) Error!void {
        if (length == 0) return error.InvalidModel;
        const end = std.math.add(u64, address, length) catch return error.InvalidModel;
        var cursor = address;
        while (cursor < end) {
            const entry = self.mapping(cursor) orelse return error.InvalidModel;
            if (entry.start < address or entry.end > end) return error.InvalidModel;
            cursor = entry.end;
        }
        self.fetches = @splat(.{});
        var index: usize = 0;
        while (index < self.mappings.items.len) {
            const entry = self.mappings.items[index];
            if (address <= entry.start and entry.end <= end) {
                _ = self.mappings.orderedRemove(index);
            } else {
                index += 1;
            }
        }
        for (self.backings.items, 0..) |*backing, id| {
            var retained = false;
            for (self.mappings.items) |entry| if (entry.backing == id) {
                retained = true;
                break;
            };
            if (!retained and backing.bytes.len != 0) {
                self.allocator.free(backing.bytes);
                backing.* = .{ .bytes = &.{} };
            }
        }
    }

    pub fn alias(self: *Memory, address: u64, source: u64, length: usize, permissions: Permissions) Error!void {
        const end = try self.extent(address, length);
        const original = self.mapping(source) orelse return error.InvalidModel;
        const source_end = std.math.add(u64, source, length) catch return error.InvalidModel;
        if (source_end > original.end) return error.InvalidModel;
        try self.mappings.append(self.allocator, .{ .start = address, .end = end, .backing = original.backing, .offset = original.offset + @as(usize, @intCast(source - original.start)), .permissions = permissions });
    }

    pub fn protect(self: *Memory, address: u64, length: usize, permissions: Permissions) Error!void {
        if (length == 0) return;
        const end = std.math.add(u64, address, length) catch return error.InvalidModel;
        var cursor = address;
        while (cursor < end) {
            const current = self.mapping(cursor) orelse return error.InvalidModel;
            cursor = @min(end, current.end);
        }
        var updated: std.ArrayList(Mapping) = .empty;
        errdefer updated.deinit(self.allocator);
        for (self.mappings.items) |mapping_| {
            if (mapping_.end <= address or mapping_.start >= end) {
                try updated.append(self.allocator, mapping_);
                continue;
            }
            const low = @max(address, mapping_.start);
            const high = @min(end, mapping_.end);
            if (mapping_.start < low) {
                var before = mapping_;
                before.end = low;
                try updated.append(self.allocator, before);
            }
            var changed = mapping_;
            changed.start = low;
            changed.end = high;
            changed.offset += @intCast(low - mapping_.start);
            changed.permissions = permissions;
            try updated.append(self.allocator, changed);
            if (high < mapping_.end) {
                var after = mapping_;
                after.start = high;
                after.offset += @intCast(high - mapping_.start);
                try updated.append(self.allocator, after);
            }
        }
        self.mappings.deinit(self.allocator);
        self.mappings = updated;
        self.fetches = @splat(.{});
    }

    pub fn mapping(self: *const Memory, address: u64) ?Mapping {
        for (self.mappings.items) |candidate| {
            if (candidate.start <= address and address < candidate.end) return candidate;
        }
        return null;
    }

    /// A failed guard has no guest-visible fault or committed memory effect.
    pub noinline fn matches(self: *Memory, address: u64, expected: []const u8) bool {
        // New mappings cannot overlap an existing one. Unmap and protect
        // discard all checked spans. Alias writes share the backing counter.
        if (self.version_guards and expected.len != 0 and expected.len <= 15 and
            (address & 4095) + expected.len <= 4096)
        {
            const slot = &self.fetches[@intCast(address & 31)];
            if (slot.length == expected.len and slot.address == address and
                self.backings.items[slot.backing].generation == slot.generation)
            {
                self.fetch_hits +%= 1;
                return std.mem.eql(u8, slot.bytes[0..slot.length], expected);
            }
            const entry = self.mapping(address) orelse return false;
            if (!entry.permissions.execute) return false;
            if (expected.len <= entry.end - address) {
                const backing = self.backings.items[entry.backing];
                const offset = entry.offset + @as(usize, @intCast(address - entry.start));
                const bytes = backing.bytes[offset..][0..expected.len];
                if (!std.mem.eql(u8, bytes, expected)) return false;
                slot.* = .{ .address = address, .length = expected.len, .backing = entry.backing, .generation = backing.generation };
                @memcpy(slot.bytes[0..expected.len], bytes);
                return true;
            }
        }
        for (expected, 0..) |byte, index| {
            const current = std.math.add(u64, address, index) catch return false;
            const entry = self.mapping(current) orelse return false;
            if (!entry.permissions.execute) return false;
            if (self.backings.items[entry.backing].bytes[entry.offset + @as(usize, @intCast(current - entry.start))] != byte) return false;
        }
        return true;
    }

    fn access(self: *Memory, address: u64, kind: Access, completed: usize) Error!Mapping {
        const current = std.math.add(u64, address, completed) catch {
            self.fault = .{ .address = address, .access = kind, .completed = completed };
            return error.MemoryFault;
        };
        self.fault = .{ .address = current, .access = kind, .completed = completed };
        const result = self.mapping(current) orelse return error.MemoryFault;
        const allowed = switch (kind) {
            .read => result.permissions.read,
            .write => result.permissions.write,
            .execute => result.permissions.execute,
        };
        if (!allowed) return error.MemoryFault;
        self.fault = null;
        return result;
    }

    pub fn read(self: *Memory, allocator: Allocator, address: u64, length: usize, execute: bool) Error![]const u8 {
        const bytes = try allocator.alloc(u8, length);
        try self.readInto(address, bytes, execute);
        return bytes;
    }

    pub fn readInto(self: *Memory, address: u64, bytes: []u8, execute: bool) Error!void {
        for (bytes, 0..) |*byte, completed| {
            const entry = try self.access(address, if (execute) .execute else .read, completed);
            byte.* = self.backings.items[entry.backing].bytes[entry.offset + @as(usize, @intCast(address + completed - entry.start))];
        }
    }

    pub fn checkRange(self: *Memory, address: u64, length: usize, kind: Access) Error!void {
        var completed: usize = 0;
        while (completed < length) {
            const entry = try self.access(address, kind, completed);
            const current = address + completed;
            completed += @intCast(@min(length - completed, entry.end - current));
        }
    }

    pub fn write(self: *Memory, address: u64, bytes: []const u8) Error!void {
        for (bytes, 0..) |byte, completed| {
            const entry = try self.access(address, .write, completed);
            const backing = &self.backings.items[entry.backing];
            backing.generation = std.math.add(u64, backing.generation, 1) catch return error.Limit;
            backing.bytes[entry.offset + @as(usize, @intCast(address + completed - entry.start))] = byte;
        }
    }
};

test "fetch guards observe aliases, execute revocation, address reuse and page splits" {
    var m = Memory{ .allocator = std.testing.allocator };
    defer m.deinit();
    try m.map(0x1000, "abc", .read_execute);
    try m.alias(0x2000, 0x1000, 3, .read_write);
    try std.testing.expect(m.matches(0x1000, "abc"));
    try std.testing.expect(!m.matches(0x1000, "def"));
    try std.testing.expectEqual(1, m.fetch_hits);
    try m.write(0x2000, "def");
    try std.testing.expect(!m.matches(0x1000, "abc"));
    try std.testing.expect(m.matches(0x1000, "def"));
    try m.protect(0x1000, 3, .read_write);
    try std.testing.expect(!m.matches(0x1000, "def"));
    try m.protect(0x1000, 3, .read_execute);
    try std.testing.expect(m.matches(0x1000, "def"));
    try m.unmap(0x1000, 3);
    try m.map(0x1000, "ghi", .read_execute);
    try std.testing.expect(!m.matches(0x1000, "def"));
    try std.testing.expect(m.matches(0x1000, "ghi"));
    try m.unmap(0x1000, 3);
    try m.map(0x1000, "abc", .read_execute);
    try std.testing.expect(!m.matches(0x1000, "ghi"));
    try m.map(0x0fff, "z", .read_execute);
    try std.testing.expect(m.matches(0xfff, "za"));
    try m.protect(0x1000, 1, .read_write);
    try std.testing.expect(!m.matches(0xfff, "za"));
}
