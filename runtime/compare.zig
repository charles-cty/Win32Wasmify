//! CRT array algorithms use guest memory and interruptible cdecl comparisons.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const profile = @import("profile.zig");
extern fn _set_errno(c_int) c_int;

fn invalid(bridge: anytype) v.Error!u64 {
    if (comptime profile.uses_sdk) _ = _set_errno(22);
    _ = try @import("crt.zig").invalidParameter(bridge, &.{ 0, 0, 0, 0, 0 }, false);
    return 0;
}

const Array = struct {
    base: u64,
    count: u64,
    size: u64,
    callback: u64,
    context: ?u64,

    fn element(self: Array, index: u64) v.Error!u64 {
        const offset = std.math.mul(u64, index, self.size) catch return error.Capability;
        return std.math.add(u64, self.base, offset) catch return error.Capability;
    }

    fn compare(self: Array, bridge: anytype, left: u64, right: u64) v.Error!i32 {
        const result = if (self.context) |context|
            try bridge.runCallbackConvention(self.callback, &.{ context, left, right }, &.{ 0, 0, 0 }, false, null)
        else
            try bridge.runCallbackConvention(self.callback, &.{ left, right }, &.{ 0, 0 }, false, null);
        return @bitCast(@as(u32, @truncate(result)));
    }

    fn swap(self: Array, machine: *vm.Context, first: u64, second: u64) v.Error!void {
        if (first == second) return;
        const left = try self.element(first);
        const right = try self.element(second);
        var offset: u64 = 0;
        while (offset < self.size) {
            const count: usize = @intCast(@min(self.size - offset, 256));
            var a: [256]u8 = undefined;
            var b: [256]u8 = undefined;
            const x = std.math.add(u64, left, offset) catch return error.Capability;
            const y = std.math.add(u64, right, offset) catch return error.Capability;
            try machine.memory.readInto(x, a[0..count], false);
            try machine.memory.readInto(y, b[0..count], false);
            try machine.memory.write(x, b[0..count]);
            try machine.memory.write(y, a[0..count]);
            offset += count;
        }
    }

    fn sift(self: Array, bridge: anytype, machine: *vm.Context, start: u64, end: u64) v.Error!void {
        var root = start;
        while (root < end / 2) {
            var child = root * 2 + 1;
            if (child + 1 < end and try self.compare(bridge, try self.element(child), try self.element(child + 1)) < 0)
                child += 1;
            if (try self.compare(bridge, try self.element(root), try self.element(child)) >= 0) return;
            try self.swap(machine, root, child);
            root = child;
        }
    }
};

pub fn sort(bridge: anytype, machine: *vm.Context, arguments: []const u64, secure: bool) v.Error!u64 {
    const array: Array = .{ .base = arguments[0], .count = arguments[1], .size = arguments[2], .callback = arguments[3], .context = if (secure) arguments[4] else null };
    if ((array.base == 0 and array.count != 0) or array.size == 0 or array.callback == 0) return invalid(bridge);
    const maximum: u64 = if (bridge.guest64) std.math.maxInt(u64) else std.math.maxInt(u32);
    if (array.count > maximum / array.size) return error.Capability;
    if (array.count < 2) return 0;
    // In-place heapsort bounds storage and comparisons without retaining element
    // copies across callbacks. A callback transfer returns before any next swap.
    var start = array.count / 2;
    while (start != 0) {
        start -= 1;
        try array.sift(bridge, machine, start, array.count);
    }
    var end = array.count;
    while (end > 1) {
        end -= 1;
        try array.swap(machine, 0, end);
        try array.sift(bridge, machine, 0, end);
    }
    return 0;
}

pub fn search(bridge: anytype, machine: *vm.Context, arguments: []const u64, secure: bool) v.Error!u64 {
    _ = machine;
    const array: Array = .{ .base = arguments[1], .count = arguments[2], .size = arguments[3], .callback = arguments[4], .context = if (secure) arguments[5] else null };
    if ((array.base == 0 and array.count != 0) or array.size == 0 or array.callback == 0) return invalid(bridge);
    var first: u64 = 0;
    var last = array.count;
    while (first < last) {
        const middle = first + (last - first - 1) / 2;
        const address = try array.element(middle);
        const order = try array.compare(bridge, arguments[0], address);
        if (order == 0) return address;
        if (order < 0) last = middle else first = middle + 1;
    }
    return 0;
}
