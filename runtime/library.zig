//! DLL input bytes. Supplied files overlay the native WANI application directory.
const std = @import("std");
const v = @import("support.zig");
const profile = @import("profile.zig");
pub const File = struct { name: []const u8, offset: usize, bytes: usize };
pub const Content = struct {
    bytes: []const u8,
    owned: bool,
    pub fn deinit(self: Content, allocator: v.Allocator) void {
        if (self.owned) allocator.free(self.bytes);
    }
};
pub const Result = union(enum) { content: Content, failure: u32 };
extern fn w32w_CreateFileW(u64, u32, u32, u32, u32, u64) u64;
extern fn w32w_GetFileSizeEx(u64, *u64) u32;
extern fn w32w_ReadFile(u64, u64, u32, u64) u32;
extern fn w32w_CloseHandle(u64) u32;
extern fn w32w_GetLastError() u32;

pub const Source = struct {
    files: []const File = &.{},
    bytes: []const u8 = &.{},
    directory: []const u8 = "input/",
    limit: usize = 512 * 1024 * 1024,

    pub fn open(self: Source, allocator: v.Allocator, name: []const u8) v.Error!Result {
        for (self.files) |file| {
            if (!std.ascii.eqlIgnoreCase(file.name, name)) continue;
            if (file.offset > self.bytes.len or file.bytes > self.bytes.len - file.offset) return error.InvalidModel;
            if (file.bytes > self.limit) return error.Limit;
            return .{ .content = .{ .bytes = self.bytes[file.offset..][0..file.bytes], .owned = false } };
        }
        if (comptime profile.uses_sdk) return self.openNative(allocator, name);
        return .{ .failure = 126 };
    }

    fn openNative(self: Source, allocator: v.Allocator, name: []const u8) v.Error!Result {
        // The caller resolves module search policy. This provider reads that relative path.
        const path = try std.mem.concat(allocator, u8, &.{ self.directory, name });
        defer allocator.free(path);
        const wide = std.unicode.utf8ToUtf16LeAllocZ(allocator, path) catch |err| return switch (err) {
            error.OutOfMemory => error.OutOfMemory,
            else => error.Capability,
        };
        defer allocator.free(wide);
        const handle = w32w_CreateFileW(@intFromPtr(wide.ptr), 0x80000000, 7, 3, 0x80, 0);
        if (handle == std.math.maxInt(u64)) return .{ .failure = switch (w32w_GetLastError()) {
            2, 3 => 126,
            else => |code| code,
        } };
        defer if (w32w_CloseHandle(handle) == 0) @panic("Cannot close a DLL source handle");
        var size: u64 = 0;
        if (w32w_GetFileSizeEx(handle, &size) == 0) return .{ .failure = w32w_GetLastError() };
        if (size > self.limit) return error.Limit;
        const bytes = try allocator.alloc(u8, @intCast(size));
        errdefer allocator.free(bytes);
        var completed: usize = 0;
        while (completed < bytes.len) {
            const count: u32 = @intCast(@min(bytes.len - completed, 1024 * 1024));
            var actual: u32 = 0;
            if (w32w_ReadFile(handle, @intFromPtr(bytes.ptr + completed), count, @intFromPtr(&actual)) == 0) {
                const failure = w32w_GetLastError();
                allocator.free(bytes);
                return .{ .failure = failure };
            }
            if (actual == 0) {
                allocator.free(bytes);
                return .{ .failure = 38 };
            }
            if (actual > count) return error.InvalidModel;
            completed += actual;
        }
        return .{ .content = .{ .bytes = bytes, .owned = true } };
    }
};
