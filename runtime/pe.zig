//! Runtime PE mapping. ISA execution and instruction discovery are separate.
const std = @import("std");
const mem = @import("memory.zig");
const v = @import("support.zig");
pub const Error = v.Error || error{ InvalidImage, WrongArchitecture, UnrelocatableImage, UnsupportedImage };
pub const Directory = struct { rva: u32 = 0, bytes: u32 = 0 };
pub const Section = struct { rva: u32, length: u32, file_offset: u32, file_bytes: u32, permissions: mem.Permissions };
pub const Import = struct { library: []const u8, symbol: @import("lookup.zig").Symbol, iat: u32 };
pub const Tls = struct { directory: u64, template: []const u8, template_address: u64, index: u64, alignment: u32 };
pub const Protection = struct { rva: u32, length: u32, permissions: mem.Permissions };
pub const Limits = struct { image_bytes: u32 = 512 * 1024 * 1024, entries: usize = 1_000_000, string_bytes: usize = 65536 };

pub const Image = struct {
    allocator: v.Allocator,
    guest64: bool,
    is_dll: bool,
    preferred: u64,
    base: u64,
    entry_rva: u32,
    stripped: bool,
    bytes: []u8,
    directories: []Directory,
    protections: []Protection,
    limits: Limits,

    pub fn deinit(self: *Image) void {
        self.allocator.free(self.protections);
        self.allocator.free(self.directories);
        self.allocator.free(self.bytes);
    }

    pub fn parse(allocator: v.Allocator, file: []const u8, guest64: bool, limits: Limits) Error!Image {
        if (try get(u16, file, 0) != 0x5a4d) return error.InvalidImage;
        const pe: usize = try get(u32, file, 0x3c);
        if (try get(u32, file, pe) != 0x4550) return error.InvalidImage;
        const machine = try get(u16, file, pe + 4);
        const sections: usize = try get(u16, file, pe + 6);
        const optional_bytes: usize = try get(u16, file, pe + 20);
        const characteristics = try get(u16, file, pe + 22);
        const optional = try slice(file, pe + 24, optional_bytes);
        const magic = try get(u16, optional, 0);
        const width64 = switch (machine) {
            0x14c => false,
            0x8664 => true,
            else => return error.WrongArchitecture,
        };
        if (width64 != guest64) return error.WrongArchitecture;
        if (magic != @as(u16, if (guest64) 0x20b else 0x10b)) return error.InvalidImage;
        const directory_offset: usize = if (guest64) 112 else 96;
        if (optional.len < directory_offset) return error.InvalidImage;
        const preferred: u64 = if (guest64) try get(u64, optional, 24) else try get(u32, optional, 28);
        const entry = try get(u32, optional, 16);
        const section_alignment = try get(u32, optional, 32);
        const file_alignment = try get(u32, optional, 36);
        const size = try get(u32, optional, 56);
        const headers = try get(u32, optional, 60);
        if (!std.math.isPowerOfTwo(section_alignment) or !std.math.isPowerOfTwo(file_alignment) or section_alignment < file_alignment) return error.InvalidImage;
        if (section_alignment < 4096 and section_alignment != file_alignment) return error.InvalidImage;
        if (size == 0 or size % section_alignment != 0 or headers == 0 or headers > size or entry >= size or sections == 0) return error.InvalidImage;
        if (size > limits.image_bytes) return error.Limit;
        try extent(preferred, size, guest64);
        _ = try slice(file, 0, headers);
        const count: usize = try get(u32, optional, directory_offset - 4);
        if (count > (optional.len - directory_offset) / 8) return error.InvalidImage;
        const directories = try allocator.alloc(Directory, count);
        errdefer allocator.free(directories);
        for (directories, 0..) |*directory_, index| {
            directory_.* = .{ .rva = try get(u32, optional, directory_offset + index * 8), .bytes = try get(u32, optional, directory_offset + index * 8 + 4) };
            if (directory_.bytes != 0) {
                const bound: u64 = if (index == 4) file.len else size;
                if (@as(u64, directory_.rva) + directory_.bytes > bound) return error.InvalidImage;
            }
        }
        const section_table = try slice(file, pe + 24 + optional_bytes, sections * 40);
        if (pe + 24 + optional_bytes + section_table.len > headers) return error.InvalidImage;
        const records = try allocator.alloc(Section, sections);
        defer allocator.free(records);
        for (records, 0..) |*record, index| {
            const header = section_table[index * 40 ..][0..40];
            const flags = try get(u32, header, 36);
            const raw = try get(u32, header, 16);
            record.* = .{
                .rva = try get(u32, header, 12),
                .length = @max(try get(u32, header, 8), raw),
                .file_offset = try get(u32, header, 20),
                .file_bytes = raw,
                .permissions = .{ .read = flags & 0x40000000 != 0, .write = flags & 0x80000000 != 0, .execute = flags & 0x20000000 != 0 },
            };
            if (record.rva % section_alignment != 0 or @as(u64, record.rva) + record.length > size) return error.InvalidImage;
            if (raw != 0) {
                if (record.file_offset % file_alignment != 0) return error.InvalidImage;
                _ = try slice(file, record.file_offset, raw);
            }
            if (record.length != 0) {
                if (record.rva < headers) return error.InvalidImage;
                for (records[0..index]) |other| {
                    if (other.length != 0 and record.rva < @as(u64, other.rva) + other.length and other.rva < @as(u64, record.rva) + record.length) return error.InvalidImage;
                }
            }
        }
        const bytes = try allocator.alloc(u8, size);
        errdefer allocator.free(bytes);
        @memset(bytes, 0);
        @memcpy(bytes[0..headers], file[0..headers]);
        const pages = try allocator.alloc(mem.Permissions, (@as(usize, size) + 4095) / 4096);
        defer allocator.free(pages);
        @memset(pages, .{});
        for (pages[0 .. (@as(usize, headers) + 4095) / 4096]) |*page| page.read = true;
        for (records) |section| {
            if (section.file_bytes != 0) @memcpy(bytes[section.rva..][0..section.file_bytes], file[section.file_offset..][0..section.file_bytes]);
            if (section.length == 0) continue;
            const end = (@as(usize, section.rva) + section.length + 4095) / 4096;
            for (pages[section.rva / 4096 .. end]) |*page| {
                page.read = page.read or section.permissions.read;
                page.write = page.write or section.permissions.write;
                page.execute = page.execute or section.permissions.execute;
            }
        }
        var protections: std.ArrayList(Protection) = .empty;
        errdefer protections.deinit(allocator);
        var first: usize = 0;
        while (first < pages.len) {
            var last = first + 1;
            while (last < pages.len and @as(u8, @bitCast(pages[first])) == @as(u8, @bitCast(pages[last]))) : (last += 1) {}
            try protections.append(allocator, .{ .rva = @intCast(first * 4096), .length = @intCast(@min(last * 4096, size) - first * 4096), .permissions = pages[first] });
            first = last;
        }
        return .{ .allocator = allocator, .guest64 = guest64, .is_dll = characteristics & 0x2000 != 0, .preferred = preferred, .base = preferred, .entry_rva = entry, .stripped = characteristics & 1 != 0, .bytes = bytes, .directories = directories, .protections = try protections.toOwnedSlice(allocator), .limits = limits };
    }

    pub fn directory(self: Image, index: usize) Directory {
        return if (index < self.directories.len) self.directories[index] else .{};
    }

    pub fn relocate(self: *Image, base: u64) Error!void {
        try extent(base, self.bytes.len, self.guest64);
        if (base == self.base) return;
        const table = self.directory(5);
        if (self.stripped or table.bytes == 0) return error.UnrelocatableImage;
        const delta = base -% self.base;
        // Validate the complete relocation stream before changing the image.
        var patches: std.ArrayList(struct { offset: usize, width: usize }) = .empty;
        defer patches.deinit(self.allocator);
        const records = try slice(self.bytes, table.rva, table.bytes);
        var cursor: usize = 0;
        while (cursor < records.len) {
            const page = try get(u32, records, cursor);
            const size: usize = try get(u32, records, cursor + 4);
            if (size < 8 or size % 2 != 0) return error.InvalidImage;
            const block = try slice(records, cursor, size);
            var offset: usize = 8;
            while (offset < block.len) : (offset += 2) {
                if (patches.items.len == self.limits.entries) return error.Limit;
                const item = try get(u16, block, offset);
                const kind = item >> 12;
                if (kind == 0) continue;
                const width: usize = if (self.guest64 and kind == 10) 8 else if (!self.guest64 and kind == 3) 4 else return error.UnsupportedImage;
                const address: u64 = @as(u64, page) + (item & 0xfff);
                _ = try slice(self.bytes, address, width);
                try patches.append(self.allocator, .{ .offset = @intCast(address), .width = width });
            }
            cursor += size;
        }
        for (patches.items) |patch| {
            if (patch.width == 8) {
                put(u64, self.bytes, patch.offset, (try get(u64, self.bytes, patch.offset)) +% delta);
            } else {
                put(u32, self.bytes, patch.offset, (try get(u32, self.bytes, patch.offset)) +% @as(u32, @truncate(delta)));
            }
        }
        self.base = base;
    }

    pub fn imports(self: Image, allocator: v.Allocator) Error![]Import {
        const directory_ = self.directory(1);
        if (directory_.bytes == 0) return &.{};
        const records = try slice(self.bytes, directory_.rva, directory_.bytes);
        const width: usize = if (self.guest64) 8 else 4;
        var result: std.ArrayList(Import) = .empty;
        errdefer result.deinit(allocator);
        var cursor: usize = 0;
        while (cursor < records.len) : (cursor += 20) {
            const descriptor = try slice(records, cursor, 20);
            if (std.mem.allEqual(u8, descriptor, 0)) return result.toOwnedSlice(allocator);
            const name = try self.string(try get(u32, descriptor, 12));
            const iat = try get(u32, descriptor, 16);
            const original = try get(u32, descriptor, 0);
            const lookup = if (original == 0) iat else original;
            if (name.len == 0 or iat == 0) return error.InvalidImage;
            var terminated = false;
            for (0..self.limits.entries) |index| {
                const offset: u64 = @as(u64, lookup) + index * width;
                const item = if (self.guest64) try get(u64, self.bytes, offset) else try get(u32, self.bytes, offset);
                if (item == 0) {
                    terminated = true;
                    break;
                }
                if (result.items.len == self.limits.entries) return error.Limit;
                const target: u64 = @as(u64, iat) + index * width;
                _ = try slice(self.bytes, target, width);
                const mask: u64 = if (self.guest64) @as(u64, 1) << 63 else @as(u64, 1) << 31;
                const symbol: @import("lookup.zig").Symbol = if (item & mask != 0) .{ .ordinal = @truncate(item) } else .{ .name = try self.string(std.math.add(u64, item, 2) catch return error.InvalidImage) };
                try result.append(allocator, .{ .library = name, .symbol = symbol, .iat = @intCast(target) });
            }
            if (!terminated) return error.Limit;
        }
        return error.InvalidImage;
    }

    pub fn tls(self: Image) Error!?Tls {
        const table = self.directory(9);
        if (table.bytes == 0) return null;
        const width: usize = if (self.guest64) 8 else 4;
        if (table.bytes < 4 * width + 8) return error.InvalidImage;
        const start = try self.pointer(@as(u64, table.rva));
        const end = try self.pointer(@as(u64, table.rva) + width);
        const index = try self.pointer(@as(u64, table.rva) + 2 * width);
        const zero = try get(u32, self.bytes, @as(u64, table.rva) + 4 * width);
        if (zero != 0) return error.UnsupportedImage;
        const flags = try get(u32, self.bytes, @as(u64, table.rva) + 4 * width + 4);
        const encoded = (flags >> 20) & 15;
        if (encoded == 15 or end < start or index < self.base) return error.InvalidImage;
        _ = try slice(self.bytes, index - self.base, 4);
        const template = if (start == 0 and end == 0) &.{} else blk: {
            if (start < self.base) return error.InvalidImage;
            break :blk try slice(self.bytes, start - self.base, end - start);
        };
        return .{ .directory = self.base + table.rva, .template = template, .template_address = start, .index = index, .alignment = if (encoded == 0) 16 else @as(u32, 1) << @as(u5, @intCast(encoded - 1)) };
    }

    pub fn validateDelays(self: Image) Error!void {
        const directory_ = self.directory(13);
        if (directory_.bytes == 0) return;
        const records = try slice(self.bytes, directory_.rva, directory_.bytes);
        const width: u64 = if (self.guest64) 8 else 4;
        var cursor: usize = 0;
        var total: usize = 0;
        while (cursor < records.len) : (cursor += 32) {
            const descriptor = try slice(records, cursor, 32);
            if (std.mem.allEqual(u8, descriptor, 0)) return;
            const attributes = try get(u32, descriptor, 0);
            if (attributes > 1) return error.InvalidImage;
            const name = try self.string(try self.delayRva(try get(u32, descriptor, 4), attributes));
            if (name.len == 0) return error.InvalidImage;
            const module = try self.delayRva(try get(u32, descriptor, 8), attributes);
            _ = try slice(self.bytes, module, width);
            const iat = try self.delayRva(try get(u32, descriptor, 12), attributes);
            const names = try self.delayRva(try get(u32, descriptor, 16), attributes);
            var terminated = false;
            for (0..self.limits.entries) |index| {
                const displacement = index * width;
                const value = try self.pointer(std.math.add(u64, names, displacement) catch return error.InvalidImage);
                _ = try slice(self.bytes, std.math.add(u64, iat, displacement) catch return error.InvalidImage, width);
                for ([_]usize{ 20, 24 }) |field| {
                    const optional = try get(u32, descriptor, field);
                    if (optional != 0) _ = try slice(self.bytes, std.math.add(u64, try self.delayRva(optional, attributes), displacement) catch return error.InvalidImage, width);
                }
                if (value == 0) {
                    terminated = true;
                    break;
                }
                if (total == self.limits.entries) return error.Limit;
                total += 1;
                const mask: u64 = if (self.guest64) @as(u64, 1) << 63 else @as(u64, 1) << 31;
                if (value & mask != 0) {
                    if (value & ~(mask | 0xffff) != 0) return error.InvalidImage;
                } else {
                    const rva = try self.delayRva(value, attributes);
                    _ = try self.string(std.math.add(u64, rva, 2) catch return error.InvalidImage);
                }
            }
            if (!terminated) return error.Limit;
        }
        return error.InvalidImage;
    }

    fn delayRva(self: Image, value: u64, attributes: u32) Error!u64 {
        if (value == 0) return error.InvalidImage;
        const rva = if (attributes == 1) value else std.math.sub(u64, value, self.base) catch return error.InvalidImage;
        if (rva >= self.bytes.len) return error.InvalidImage;
        return rva;
    }

    pub fn install(self: Image, memory: *mem.Memory) Error!void {
        try memory.map(self.base, self.bytes, .read_write);
        errdefer memory.unmap(self.base, self.bytes.len) catch @panic("Cannot release a partially mapped PE image");
        for (self.protections) |protection| try memory.protect(self.base + protection.rva, protection.length, protection.permissions);
    }

    pub fn pointer(self: Image, offset: u64) Error!u64 {
        return if (self.guest64) try get(u64, self.bytes, offset) else try get(u32, self.bytes, offset);
    }

    pub fn string(self: Image, offset: u64) Error![]const u8 {
        if (offset >= self.bytes.len) return error.InvalidImage;
        const bytes = try slice(self.bytes, offset, @min(self.limits.string_bytes, self.bytes.len - @as(usize, @intCast(offset))));
        const end = std.mem.indexOfScalar(u8, bytes, 0) orelse return error.InvalidImage;
        return bytes[0..end];
    }
};

pub fn extent(base: u64, size: usize, guest64: bool) Error!void {
    const end = std.math.add(u64, base, size) catch return error.InvalidImage;
    if (!guest64 and end > @as(u64, 1) << 32) return error.InvalidImage;
}
pub fn slice(bytes: []const u8, offset: u64, length: u64) Error![]const u8 {
    if (offset > bytes.len or length > bytes.len - offset) return error.InvalidImage;
    return bytes[@intCast(offset)..][0..@intCast(length)];
}
pub fn get(comptime T: type, bytes: []const u8, offset: u64) Error!T {
    const data = try slice(bytes, offset, @sizeOf(T));
    return std.mem.readInt(T, data[0..@sizeOf(T)], .little);
}
pub fn put(comptime T: type, bytes: []u8, offset: usize, value: T) void {
    std.mem.writeInt(T, bytes[offset..][0..@sizeOf(T)], value, .little);
}
