const std = @import("std");
const crt = @import("crt.zig");
const signals = @import("signals.zig");
const vm = @import("semantics.zig");
const v = vm.rt;
const Bridge = struct {
    crt: ?*crt.Process,
    guest64: bool,
    thread_base: u64,
    thread_state: crt.Thread = .{ .invalid_handler = 0x3333 },
    crt_domain: u32 = 1,
    locks: usize = 0,
    calls: usize = 0,
    arguments: [5]u64 = @splat(0),
    count: usize = 0,
    expected: u64 = 0,
    machine: *vm.Context,
    exit_code: ?u32 = null,
    transfer: bool = false,
    pub fn crtThread(self: *Bridge) *crt.Thread {
        return &self.thread_state;
    }
    pub fn lockLoader(self: *Bridge) v.Error!void {
        self.locks += 1;
    }
    pub fn unlockLoader(self: *Bridge) void {
        self.locks -= 1;
    }
    pub fn runCallbackConvention(self: *Bridge, _: u64, args: []const u64, widths: []const u8, cleanup: bool, frame: ?u64) v.Error!u64 {
        std.debug.assert(!cleanup and frame == null and self.locks == 0);
        for (widths) |width| std.debug.assert(width == 4 or args.len == 5);
        if (args.len != 5)
            std.debug.assert(self.expected == try @import("exceptions.zig").pointer(self.machine, self.guest64, signals.pointers(self)));
        if (args.len == 2) std.debug.assert(args[1] == try @import("unwind.zig").read(u32, self.machine, self.thread_base + 0x1818));
        self.calls += 1;
        self.count = args.len;
        @memcpy(self.arguments[0..args.len], args);
        if (self.transfer) return error.ContextTransfer;
        return 0;
    }
};

test "CRT filters preserve thread state and signal callback outcomes" {
    for ([_]bool{ false, true }) |guest64| {
        var machine: vm.Context = .{ .memory = .{ .allocator = std.testing.allocator } };
        defer machine.memory.deinit();
        try machine.memory.map(0x1000, &@as([0x5000]u8, @splat(0)), .read_write);
        var process: crt.Process = .{};
        var first: Bridge = .{ .crt = &process, .guest64 = guest64, .thread_base = 0x1000, .machine = &machine };
        var second: Bridge = .{ .crt = &process, .guest64 = guest64, .thread_base = 0x3000, .machine = &machine };
        try std.testing.expectEqual(@as(u64, 0), try signals.register(&first, 11, 0x1234));
        try std.testing.expectEqual(@as(u64, 0), try signals.register(&second, 11, 1));
        try std.testing.expectEqual(@as(u64, 0), try signals.register(&first, 15, 1));
        try std.testing.expectEqual(@as(u64, 1), try signals.register(&second, 15, 0));
        const pointer = @import("exceptions.zig");
        try pointer.putPointer(&machine, guest64, signals.pointers(&first), 0x1111);
        try pointer.putPointer(&machine, guest64, signals.pointers(&second), 0x2222);
        first.expected = 0x4180;
        first.transfer = true;
        try std.testing.expectError(error.ContextTransfer, signals.filter(&first, &machine, 0xc0000005, first.expected, false));
        try std.testing.expectEqual(@as(u64, 0x1111), try pointer.pointer(&machine, guest64, signals.pointers(&first)));
        try std.testing.expectEqual(@as(u64, 0), try signals.filter(&first, &machine, 0xc0000005, 0, false));
        try std.testing.expectEqual(@as(u64, 0xffffffff), try signals.filter(&second, &machine, 0xc0000005, 0, false));
        try std.testing.expectEqual(@as(u64, 0x2222), try pointer.pointer(&machine, guest64, signals.pointers(&second)));
        first.transfer = false;
        const subtypes = [_]u32{ 0x82, 0x83, 0x86, 0x81, 0x84, 0x8a, 0x85 };
        try @import("unwind.zig").write(u32, &machine, first.thread_base + 0x1818, 0x1234);
        for (subtypes, 0..) |subtype, index| {
            _ = try signals.register(&first, 8, 0x1234);
            try std.testing.expectEqual(@as(u64, 0xffffffff), try signals.filter(&first, &machine, @intCast(0xc000008d + index), first.expected, false));
            try std.testing.expectEqual(@as(usize, 2), first.count);
            try std.testing.expectEqualSlices(u64, &.{ 8, subtype }, first.arguments[0..2]);
            try std.testing.expectEqual(@as(u32, 0x1234), try @import("unwind.zig").read(u32, &machine, first.thread_base + 0x1818));
            try std.testing.expectEqual(@as(u64, 0), try signals.filter(&first, &machine, @intCast(0xc000008d + index), 0, false));
        }
        _ = try signals.register(&first, 4, 0x1234);
        try std.testing.expectEqual(@as(u64, 0), try signals.filter(&first, &machine, 0xc0000094, 0, false));
        try std.testing.expectEqual(@as(u64, 0), try signals.filter(&first, &machine, 0xc000001d, 0, true));
        first.expected = 0;
        try std.testing.expectEqual(@as(u64, 0), try signals.raise(&first, &machine, 4, false));
        try std.testing.expectEqual(@as(u64, 0x1111), try pointer.pointer(&machine, guest64, signals.pointers(&first)));
        try std.testing.expectError(error.ProcessExit, signals.raise(&first, &machine, 4, false));
        try std.testing.expectEqual(@as(?u32, 3), first.exit_code);
        try std.testing.expectEqual(@as(u64, 0), try signals.raise(&first, &machine, 2, true));
        _ = try signals.register(&first, 2, 1);
        try std.testing.expectEqual(@as(u64, 1), try signals.raise(&second, &machine, 2, true));
        const calls = first.calls;
        _ = try signals.register(&first, 0, 0x1234);
        try std.testing.expectEqual(calls, first.calls);
        try std.testing.expectEqual(@as(u64, 0xffffffff), try signals.raise(&first, &machine, 0, false));
        try std.testing.expectEqual(calls + 1, first.calls);
    }
}
