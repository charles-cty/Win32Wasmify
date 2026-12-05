//! Borrowed views of the model archive. No model nodes are allocated at load.
const std = @import("std");
pub const Error = error{InvalidModel};
pub const Value = union(enum) {
    null,
    bool: bool,
    integer: i64,
    number_string: []const u8,
    string: []const u8,
    array: Array,
    object: Object,
};

const Archive = struct {
    bytes: []const u8,

    fn word(self: Archive, offset: usize) Error!u32 {
        if (offset > self.bytes.len or self.bytes.len - offset < 4) return error.InvalidModel;
        return std.mem.readInt(u32, self.bytes[offset..][0..4], .little);
    }
    fn string(self: Archive, index: usize) Error![]const u8 {
        if (index >= try self.word(20)) return error.InvalidModel;
        const strings = try self.word(16);
        const offset = try self.word(strings + index * 8);
        const length = try self.word(strings + index * 8 + 4);
        if (offset > self.bytes.len or length > self.bytes.len - offset) return error.InvalidModel;
        return self.bytes[offset..][0..length];
    }
    fn value(self: Archive, offset: usize) Error!Value {
        if (offset < try self.word(24) or offset >= self.bytes.len) return error.InvalidModel;
        return switch (self.bytes[offset]) {
            0 => .null,
            1 => .{ .bool = false },
            2 => .{ .bool = true },
            3 => blk: {
                var bits: u64 = 0;
                var cursor = offset + 1;
                var shift: u7 = 0;
                while (true) {
                    if (cursor >= self.bytes.len or shift > 63) return error.InvalidModel;
                    const byte = self.bytes[cursor];
                    if (shift == 63 and byte > 1) return error.InvalidModel;
                    bits |= @as(u64, byte & 127) << @as(u6, @intCast(shift));
                    if (byte & 128 == 0) break;
                    shift += 7;
                    cursor += 1;
                }
                const sign: i64 = -@as(i64, @intCast(bits & 1));
                break :blk .{ .integer = @as(i64, @intCast(bits >> 1)) ^ sign };
            },
            4 => .{ .number_string = try self.string(try self.word(offset + 1)) },
            5 => .{ .string = try self.string(try self.word(offset + 1)) },
            6, 7 => |tag| blk: {
                const count = try self.word(offset + 1);
                const stride: usize = if (tag == 6) 4 else 8;
                if (self.bytes.len - offset < 5 or count > (self.bytes.len - offset - 5) / stride) return error.InvalidModel;
                const children: u32 = @intCast(offset + 5);
                break :blk if (tag == 6) .{ .array = .{ .archive = self, .offset = children, .len = count } } else .{ .object = .{ .archive = self, .offset = children, .len = count } };
            },
            else => error.InvalidModel,
        };
    }
};

pub fn root(bytes: []const u8) Error!Value {
    if (bytes.len < 28 or bytes.len > std.math.maxInt(u32) or !std.mem.eql(u8, bytes[0..8], "W32MODEL")) return error.InvalidModel;
    const archive: Archive = .{ .bytes = bytes };
    if (try archive.word(8) != 1) return error.InvalidModel;
    const strings = try archive.word(16);
    if (strings > bytes.len or try archive.word(20) > (bytes.len - strings) / 8) return error.InvalidModel;
    return archive.value(try archive.word(12));
}

/// Equal archive bytes and object positions identify the same saved frame data.
pub fn sameObject(left: Value, right: Value) bool {
    if (left != .object or right != .object or left.object.offset != right.object.offset or left.object.len != right.object.len) return false;
    const a = left.object.archive.bytes;
    const b = right.object.archive.bytes;
    return (a.ptr == b.ptr and a.len == b.len) or std.mem.eql(u8, a, b);
}

pub const Array = struct {
    archive: Archive,
    offset: u32,
    len: u32,
    pub fn at(self: Array, index: usize) Error!Value {
        if (index >= self.len) return error.InvalidModel;
        const child = try self.archive.word(@as(usize, self.offset) + index * 4);
        if (child >= self.offset - 5) return error.InvalidModel;
        return self.archive.value(child);
    }
};

pub const Object = struct {
    archive: Archive,
    offset: u32,
    len: u32,
    pub fn count(self: Object) usize {
        return self.len;
    }
    pub fn get(self: Object, key: []const u8) ?Value {
        var low: usize = 0;
        var high: usize = self.len;
        while (low < high) {
            const middle = low + (high - low) / 2;
            const symbol = self.archive.word(self.offset + middle * 8) catch return null;
            const name = self.archive.string(symbol) catch return null;
            switch (std.mem.order(u8, name, key)) {
                .lt => low = middle + 1,
                .gt => high = middle,
                .eq => {
                    const child = self.archive.word(self.offset + middle * 8 + 4) catch return null;
                    if (child >= self.offset - 5) return null;
                    return self.archive.value(child) catch null;
                },
            }
        }
        return null;
    }
    pub fn iterator(self: Object) Iterator {
        return .{ .object = self };
    }
};

const Iterator = struct {
    object: Object,
    index: usize = 0,
    key: []const u8 = "",
    value: Value = .null,
    pub fn next(self: *Iterator) ?struct { key_ptr: *const []const u8, value_ptr: *const Value } {
        if (self.index >= self.object.len) return null;
        const archive = self.object.archive;
        const offset = self.object.offset + self.index * 8;
        self.index += 1;
        self.key = archive.string(archive.word(offset) catch return null) catch return null;
        const child = archive.word(offset + 4) catch return null;
        if (child >= self.object.offset - 5) return null;
        self.value = archive.value(child) catch return null;
        return .{ .key_ptr = &self.key, .value_ptr = &self.value };
    }
};
