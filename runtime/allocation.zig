//! Native profiles use the SDK allocator shared by all guest Stores.
const std = @import("std");
const profile = @import("profile.zig");
extern fn _aligned_malloc(usize, usize) ?*anyopaque;
extern fn _aligned_free(?*anyopaque) void;

pub const allocator: std.mem.Allocator = if (profile.uses_sdk) .{
    .ptr = undefined,
    .vtable = &.{ .alloc = allocate, .resize = std.mem.Allocator.noResize, .remap = std.mem.Allocator.noRemap, .free = release },
} else std.heap.wasm_allocator;

fn allocate(_: *anyopaque, bytes: usize, alignment: std.mem.Alignment, _: usize) ?[*]u8 {
    return @ptrCast(_aligned_malloc(bytes, @max(alignment.toByteUnits(), @alignOf(usize))) orelse return null);
}

fn release(_: *anyopaque, bytes: []u8, _: std.mem.Alignment, _: usize) void {
    _aligned_free(bytes.ptr);
}
