const std = @import("std");
const compare = @import("compare.zig");
const crt = @import("crt.zig");
const vm = @import("semantics.zig");
const v = vm.rt;

const Bridge = struct {
    guest64: bool,
    crt: ?*crt.Process,
    crt_domain: u32 = 1,
    thread_state: crt.Thread = .{},
    exit_code: ?u32 = null,
    machine: *vm.Context,
    calls: usize = 0,
    invalid_calls: usize = 0,
    secure: bool = false,
    expected_context: u64 = 0xffffffff418013ff,
    descending: bool = false,
    transfer: bool = false,
    nested: bool = false,
    pub fn crtThread(self: *Bridge) *crt.Thread {
        return &self.thread_state;
    }
    pub fn runApplicationCallback(self: *Bridge, address: u64, arguments: []const u64, widths: []const u8) v.Error!u64 {
        return self.runCallbackConvention(address, arguments, widths, false, null);
    }

    pub fn lockLoader(_: *Bridge) v.Error!void {}
    pub fn unlockLoader(_: *Bridge) void {}
    pub fn runCallbackConvention(self: *Bridge, address: u64, arguments: []const u64, widths: []const u8, cleanup: bool, frame: ?u64) v.Error!u64 {
        std.debug.assert(!cleanup and frame == null);
        if (address == 9) {
            std.debug.assert(std.mem.eql(u8, widths, &.{ 0, 0, 0, 4, 0 }));
            for (arguments) |arg| std.debug.assert(arg == 0);
            self.invalid_calls += 1;
            return 0;
        }
        std.debug.assert(address == 7);
        std.debug.assert(std.mem.eql(u8, widths, if (self.secure) &.{ 0, 0, 0 } else &.{ 0, 0 }));
        const shift: usize = if (self.secure) 1 else 0;
        if (self.secure) std.debug.assert(arguments[0] == self.expected_context);
        self.calls += 1;
        if (self.transfer) return error.ContextTransfer;
        if (self.nested) {
            self.nested = false;
            const was_secure = self.secure;
            self.secure = false;
            _ = try compare.sort(self, self.machine, &.{ 0x14000, 3, 1, 7 }, false);
            self.secure = was_secure;
        }
        var left: [1]u8 = undefined;
        var right: [1]u8 = undefined;
        try self.machine.memory.readInto(arguments[shift], &left, false);
        try self.machine.memory.readInto(arguments[shift + 1], &right, false);
        const less = if (self.descending) left[0] > right[0] else left[0] < right[0];
        const result: i32 = if (left[0] == right[0]) 0 else if (less) std.math.minInt(i32) else std.math.maxInt(i32);
        return @as(u32, @bitCast(result));
    }
};

test "sort and search match an independent oracle across widths, records and duplicates" {
    var random = std.Random.DefaultPrng.init(0x418013ff);
    for ([_]bool{ false, true }) |guest64| {
        var machine: vm.Context = .{ .memory = .{ .allocator = std.testing.allocator } };
        defer machine.memory.deinit();
        var bytes: [0x5000]u8 = @splat(0);
        try machine.memory.map(0x10000, &bytes, .read_write);
        var process: crt.Process = .{};
        defer process.deinit(std.testing.allocator);
        var bridge: Bridge = .{ .guest64 = guest64, .crt = &process, .machine = &machine };
        for (0..72) |iteration| {
            const counts = [_]usize{ 0, 1, 2, 3, 7, 8, 9, 31, 32, 33, 65, 129 };
            const sizes = [_]usize{ 1, 3, 257, 513 };
            const count = counts[iteration % counts.len];
            const size = sizes[(iteration / counts.len) % sizes.len];
            if (count * size > 0x4000) continue;
            bridge.secure = iteration % 2 == 0;
            bridge.descending = iteration % 3 == 0;
            var histogram: [256]usize = @splat(0);
            for (0..count) |index| {
                const value = random.random().intRangeAtMost(u8, 0, 15);
                histogram[value] += 1;
                @memset(bytes[index * size ..][0..size], value);
            }
            try machine.memory.write(0x10000, bytes[0 .. count * size]);
            bridge.nested = true;
            try machine.memory.write(0x14000, &.{ 3, 1, 2 });
            _ = try compare.sort(&bridge, &machine, &.{ 0x10000, count, size, 7, 0xffffffff418013ff }, bridge.secure);
            try machine.memory.readInto(0x10000, bytes[0 .. count * size], false);
            var expected: usize = if (bridge.descending) 255 else 0;
            for (0..count) |index| {
                while (histogram[expected] == 0) {
                    if (bridge.descending) expected -= 1 else expected += 1;
                }
                for (bytes[index * size ..][0..size]) |byte| try std.testing.expectEqual(@as(u8, @intCast(expected)), byte);
                histogram[expected] -= 1;
            }
            for (0..17) |key| {
                try machine.memory.write(0x14010, &.{@intCast(key)});
                const found = try compare.search(&bridge, &machine, &.{ 0x14010, 0x10000, count, size, 7, 0xffffffff418013ff }, bridge.secure);
                const exists = for (0..count) |index| {
                    if (bytes[index * size] == key) break true;
                } else false;
                try std.testing.expectEqual(exists, found != 0);
                if (found != 0) {
                    try std.testing.expect(found >= 0x10000 and found < 0x10000 + count * size);
                    try std.testing.expectEqual(@as(u64, 0), (found - 0x10000) % size);
                    try std.testing.expectEqual(@as(u8, @intCast(key)), bytes[@intCast(found - 0x10000)]);
                }
            }
        }
    }
}

test "comparison transfers stop writes and invalid parameters retain CRT behavior" {
    for ([_]bool{ false, true }) |guest64| {
        var machine: vm.Context = .{ .memory = .{ .allocator = std.testing.allocator } };
        defer machine.memory.deinit();
        try machine.memory.map(0x10000, &.{ 3, 1, 2 }, .read_write);
        var process: crt.Process = .{};
        process.states[1].invalid_handler = 9;
        defer process.deinit(std.testing.allocator);
        var bridge: Bridge = .{ .guest64 = guest64, .crt = &process, .machine = &machine, .transfer = true };
        try std.testing.expectError(error.ContextTransfer, compare.sort(&bridge, &machine, &.{ 0x10000, 3, 1, 7 }, false));
        var actual: [3]u8 = undefined;
        try machine.memory.readInto(0x10000, &actual, false);
        try std.testing.expectEqualSlices(u8, &.{ 3, 1, 2 }, &actual);
        try std.testing.expectEqual(@as(usize, 1), bridge.calls);
        try std.testing.expectError(error.ContextTransfer, compare.search(&bridge, &machine, &.{ 0x10000, 0x10000, 3, 1, 7 }, false));
        try std.testing.expectEqual(@as(usize, 2), bridge.calls);
        bridge.transfer = false;
        bridge.secure = true;
        bridge.expected_context = 0;
        _ = try compare.sort(&bridge, &machine, &.{ 0x10000, 3, 1, 7, 0 }, true);
        try std.testing.expectEqual(@as(u64, 0x10000), try compare.search(&bridge, &machine, &.{ 0x10000, 0x10000, 3, 1, 7, 0 }, true));
        bridge.expected_context = 0xffffffff418013ff;
        for (0..8) |variant| {
            const base: u64 = if (variant & 1 != 0) 0 else 0x10000;
            const count: u64 = if (variant & 2 != 0) 0 else 1;
            const size: u64 = if (variant & 4 != 0) 0 else 1;
            for ([_]bool{ false, true }) |secure| {
                bridge.secure = secure;
                const before = bridge.invalid_calls;
                _ = try compare.sort(&bridge, &machine, &.{ base, count, size, 7, 0xffffffff418013ff }, secure);
                const rejected = (base == 0 and count != 0) or size == 0;
                try std.testing.expectEqual(before + @intFromBool(rejected), bridge.invalid_calls);
                _ = try compare.search(&bridge, &machine, &.{ 0x10000, base, count, size, 0, 0 }, secure);
                try std.testing.expectEqual(before + @intFromBool(rejected) + 1, bridge.invalid_calls);
            }
        }
        bridge.secure = false;
        try std.testing.expectError(error.Capability, compare.sort(&bridge, &machine, &.{ 0x10000, std.math.maxInt(u64), 2, 7 }, false));
        try std.testing.expectError(error.MemoryFault, compare.sort(&bridge, &machine, &.{ 0x10000, 2, 2, 7 }, false));
        process.states[1].invalid_handler = 0;
        try std.testing.expectError(error.ProcessExit, compare.sort(&bridge, &machine, &.{ 0, 1, 1, 7 }, false));
        try std.testing.expectEqual(@as(?u32, 0xc0000409), bridge.exit_code);
    }
}
