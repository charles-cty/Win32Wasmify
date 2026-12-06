const std = @import("std");
const pe = @import("pe.zig");
const Memory = @import("memory.zig").Memory;
const library = @import("library.zig");
const Import = struct { library: []const u8, name: ?[]const u8, ordinal: ?u16, iat: u32 };
const Protection = struct { rva: u32, length: u32, read: bool, write: bool, execute: bool };
const Row = struct { guest64: bool, bases: [2]u64, imports: []Import, protections: []Protection, pointer: ?u32, data: ?u32 };

test "runtime PE mapping matches the host loader for both widths and relocation directions" {
    const parsed = try std.json.parseFromSlice([]Row, std.testing.allocator, @embedFile("cases.json"), .{});
    defer parsed.deinit();
    inline for (0..10) |index| {
        const row = parsed.value[index];
        const raw = @embedFile(std.fmt.comptimePrint("{d}.raw", .{index}));
        inline for (0..2) |direction| {
            var image = try pe.Image.parse(std.testing.allocator, raw, row.guest64, .{});
            defer image.deinit();
            try image.relocate(row.bases[direction]);
            const expected = @embedFile(std.fmt.comptimePrint("{d}-{d}.mem", .{ index, direction }));
            try std.testing.expectEqualSlices(u8, expected, image.bytes);
            var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
            defer arena.deinit();
            const imports = try image.imports(arena.allocator());
            try std.testing.expectEqual(row.imports.len, imports.len);
            for (row.imports, imports) |reference, actual| {
                try std.testing.expectEqualStrings(reference.library, actual.library);
                try std.testing.expectEqual(reference.iat, actual.iat);
                if (reference.name) |name| try std.testing.expectEqualStrings(name, actual.symbol.name) else try std.testing.expectEqual(reference.ordinal.?, actual.symbol.ordinal);
            }
            try std.testing.expectEqual(row.protections.len, image.protections.len);
            for (row.protections, image.protections) |reference, actual| {
                try std.testing.expectEqual(reference.rva, actual.rva);
                try std.testing.expectEqual(reference.length, actual.length);
                try std.testing.expectEqual(reference.read, actual.permissions.read);
                try std.testing.expectEqual(reference.write, actual.permissions.write);
                try std.testing.expectEqual(reference.execute, actual.permissions.execute);
            }
            if (try image.tls()) |tls| {
                try std.testing.expect(tls.index >= image.base);
                try std.testing.expect(tls.directory >= image.base);
                try std.testing.expect(tls.template.len > 0);
            }
            var memory: Memory = .{ .allocator = std.testing.allocator };
            defer memory.deinit();
            try image.install(&memory);
            try memory.unmap(image.base, image.bytes.len);
            try std.testing.expect(memory.mapping(image.base) == null);
            try image.install(&memory);
            try std.testing.expectEqual(@as(usize, 1), memory.backings.items.len);
        }
    }
}

test "structured relocation samples preserve pointers at guest address boundaries" {
    const parsed = try std.json.parseFromSlice([]Row, std.testing.allocator, @embedFile("cases.json"), .{});
    defer parsed.deinit();
    var random = std.Random.DefaultPrng.init(0x9123fedcba987654);
    inline for ([_]usize{ 2, 3 }) |index| {
        const row = parsed.value[index];
        var image = try pe.Image.parse(std.testing.allocator, @embedFile(std.fmt.comptimePrint("{d}.raw", .{index})), row.guest64, .{});
        defer image.deinit();
        for (0..64) |_| {
            const bits = random.random().int(u32);
            const base: u64 = if (row.guest64) 0x100000000 + @as(u64, bits) * 0x10000 else 0x10000 + (@as(u64, bits) % 0xd000) * 0x10000;
            try image.relocate(base);
            try std.testing.expectEqual(base + row.data.?, try image.pointer(row.pointer.?));
        }
        if (!row.guest64) {
            const last = (@as(u64, 1) << 32) - image.bytes.len;
            try image.relocate(last);
            try std.testing.expectEqual(last + row.data.?, try image.pointer(row.pointer.?));
            try std.testing.expectError(error.InvalidImage, image.relocate(last + 1));
        }
    }
}

test "truncated headers, resource limits and invalid relocation blocks fail before mutation" {
    const raw = @embedFile("2.raw");
    for ([_]usize{ 0, 1, 2, 0x3c, 0x3f, 0x40, 0x80, 0x100 }) |length| {
        try std.testing.expectError(error.InvalidImage, pe.Image.parse(std.testing.allocator, raw[0..length], false, .{}));
    }
    try std.testing.expectError(error.WrongArchitecture, pe.Image.parse(std.testing.allocator, raw, true, .{}));
    try std.testing.expectError(error.Limit, pe.Image.parse(std.testing.allocator, raw, false, .{ .image_bytes = 1 }));
    var image = try pe.Image.parse(std.testing.allocator, raw, false, .{});
    defer image.deinit();
    const table = image.directory(5);
    pe.put(u32, image.bytes, table.rva + 4, 7);
    const original = try std.testing.allocator.dupe(u8, image.bytes);
    defer std.testing.allocator.free(original);
    try std.testing.expectError(error.InvalidImage, image.relocate(image.base + 0x10000));
    try std.testing.expectEqualSlices(u8, original, image.bytes);
    try std.testing.expectEqual(image.preferred, image.base);
}

test "unmap preserves aliases, rejects partial views and reuses backing slots" {
    var memory: Memory = .{ .allocator = std.testing.allocator };
    defer memory.deinit();
    try memory.map(0x10000, &.{ 0x91, 0xa6, 0x3c, 0xe5 }, .read_write);
    try memory.alias(0x20000, 0x10001, 2, .read_write);
    try std.testing.expectError(error.InvalidModel, memory.unmap(0x10001, 2));
    try memory.unmap(0x10000, 4);
    var bytes: [2]u8 = undefined;
    try memory.readInto(0x20000, &bytes, false);
    try std.testing.expectEqualSlices(u8, &.{ 0xa6, 0x3c }, &bytes);
    try memory.unmap(0x20000, 2);
    for (0..64) |_| {
        try memory.map(0x10000, &.{ 0xc3, 0x5a }, .read_execute);
        try std.testing.expect(memory.matches(0x10000, &.{0xc3}));
        try memory.unmap(0x10000, 2);
        try std.testing.expect(!memory.matches(0x10000, &.{0xc3}));
    }
    try std.testing.expectEqual(@as(usize, 1), memory.backings.items.len);
}

test "supplied DLL bytes are borrowed and portable missing files need no native imports" {
    const source: library.Source = .{ .files = &.{.{ .name = "payload.dll", .offset = 1, .bytes = 3 }}, .bytes = &.{ 0, 0x91, 0xa6, 0xc3, 0xff } };
    const result = try source.open(std.testing.allocator, "PaYlOaD.DlL");
    defer result.content.deinit(std.testing.allocator);
    try std.testing.expectEqualSlices(u8, &.{ 0x91, 0xa6, 0xc3 }, result.content.bytes);
    try std.testing.expect(!result.content.owned);
    try std.testing.expectEqual(@as(u32, 126), (try source.open(std.testing.allocator, "absent.dll")).failure);
    try std.testing.expectError(error.Limit, (library.Source{ .files = source.files, .bytes = source.bytes, .limit = 2 }).open(std.testing.allocator, "payload.dll"));
    try std.testing.expectError(error.InvalidModel, (library.Source{ .files = source.files, .bytes = &.{} }).open(std.testing.allocator, "payload.dll"));
}
