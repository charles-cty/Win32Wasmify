const std = @import("std");
const crt = @import("crt.zig");
const v = @import("semantics.zig").rt;

const Bridge = struct {
    crt: ?*crt.Process,
    crt_domain: u32 = 1,
    thread_state: crt.Thread = .{},
    exit_code: ?u32 = null,
    calls: u32 = 0,
    address: u64 = 0,
    arguments: [5]u64 = @splat(0),
    locks: usize = 0,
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
    pub fn runCallbackConvention(self: *Bridge, address: u64, args: []const u64, widths: []const u8, callee_cleanup: bool, frame: ?u64) v.Error!u64 {
        std.debug.assert(!callee_cleanup and frame == null and self.locks == 0);
        std.debug.assert(std.mem.eql(u8, widths, if (args.len == 0) &.{} else &.{ 0, 0, 0, 4, 0 }));
        self.calls += 1;
        self.address = address;
        if (args.len != 0) @memcpy(&self.arguments, args);
        if (self.transfer) return error.ContextTransfer;
        return 0;
    }
};

test "CRT process handlers isolate domains and remain shared between threads" {
    var process: crt.Process = .{};
    var first: Bridge = .{ .crt = &process };
    var second: Bridge = .{ .crt = &process };
    for (1..4) |domain| {
        first.crt_domain = @intCast(domain);
        try std.testing.expectEqual(@as(u64, 0), try crt.invalidHandler(&first, 0x1000 + domain, false));
        try std.testing.expectEqual(@as(u64, 0), try crt.purecallHandler(&first, 0x2000 + domain));
    }
    for (1..4) |domain| {
        second.crt_domain = @intCast(domain);
        try std.testing.expectEqual(@as(u64, 0x1000 + domain), try crt.invalidHandler(&second, null, false));
        try std.testing.expectEqual(@as(u64, 0x2000 + domain), try crt.purecallHandler(&second, null));
    }
}

test "invalid parameter handlers share process state and isolate thread overrides" {
    var process: crt.Process = .{};
    var first: Bridge = .{ .crt = &process };
    var second: Bridge = .{ .crt = &process };
    const args = [_]u64{ 0x1000, 0x2000, 0x3000, 0x418013ff, 0xfffffffffffffffd };
    try std.testing.expectEqual(@as(u64, 0), try crt.invalidHandler(&first, 0x1234, false));
    try std.testing.expectEqual(@as(u64, 0x1234), try crt.invalidHandler(&second, null, false));
    try std.testing.expectEqual(@as(u64, 0), try crt.invalidHandler(&first, 0x5678, true));
    try std.testing.expectEqual(@as(u64, 0), try crt.invalidHandler(&second, null, true));
    _ = try crt.invalidParameter(&first, &args, false);
    _ = try crt.invalidParameter(&second, &args, false);
    try std.testing.expectEqual(@as(u64, 0x5678), first.address);
    try std.testing.expectEqual(@as(u64, 0x1234), second.address);
    try std.testing.expectEqualSlices(u64, &args, &first.arguments);
    try std.testing.expectEqual(@as(u64, 0x5678), try crt.invalidHandler(&first, 0, true));
    first.transfer = true;
    try std.testing.expectError(error.ContextTransfer, crt.invalidParameter(&first, &args, true));
    try std.testing.expectEqual(@as(?u32, null), first.exit_code);
    first.transfer = false;
    try std.testing.expectError(error.ProcessExit, crt.invalidParameter(&first, &args, true));
    try std.testing.expectEqual(@as(?u32, 0xc0000409), first.exit_code);
    _ = try crt.invalidHandler(&second, 0, false);
    const calls = second.calls;
    try std.testing.expectError(error.ProcessExit, crt.invalidParameter(&second, &args, false));
    try std.testing.expectEqual(calls, second.calls);
    try std.testing.expectEqual(@as(?u32, 0xc0000409), second.exit_code);
    try std.testing.expectEqual(@as(usize, 0), first.locks);
    try std.testing.expectEqual(@as(usize, 0), second.locks);
}

test "purecall uses the shared handler and preserves callback transfers" {
    var process: crt.Process = .{};
    var first: Bridge = .{ .crt = &process };
    var second: Bridge = .{ .crt = &process };
    try std.testing.expectEqual(@as(u64, 0), try crt.purecallHandler(&first, 0x1234));
    try std.testing.expectEqual(@as(u64, 0x1234), try crt.purecallHandler(&second, null));
    second.transfer = true;
    try std.testing.expectError(error.ContextTransfer, crt.purecall(&second));
    try std.testing.expectEqual(@as(?u32, null), second.exit_code);
    try std.testing.expectEqual(@as(u64, 0x1234), second.address);
    second.transfer = false;
    try std.testing.expectError(error.ProcessExit, crt.purecall(&second));
    try std.testing.expectEqual(@as(?u32, 0xc0000409), second.exit_code);
    try std.testing.expectEqual(@as(u64, 0x1234), try crt.purecallHandler(&first, 0));
    try std.testing.expectError(error.ProcessExit, crt.purecall(&first));
    try std.testing.expectEqual(@as(u32, 0), first.calls);
    try std.testing.expectEqual(@as(?u32, 0xc0000409), first.exit_code);
}
