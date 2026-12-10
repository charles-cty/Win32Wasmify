const std = @import("std");
const crt = @import("crt.zig");
const vm = @import("semantics.zig");
const v = vm.rt;

const Bridge = struct {
    crt: ?*crt.Process,
    crt_domain: u32 = 1,
    threads: [4]crt.Thread = @splat(.{}),
    exit_code: ?u32 = null,
    calls: [16]u64 = @splat(0),
    count: usize = 0,
    locks: usize = 0,
    transfer: bool = false,
    change_behavior: bool = false,
    callback_depth: usize = 0,
    termination_guard: ?usize = null,
    termination_fault: bool = false,
    fault: bool = false,
    pub fn crtThread(self: *Bridge) *crt.Thread {
        return &self.threads[self.crt_domain];
    }
    pub fn lockLoader(self: *Bridge) v.Error!void {
        self.locks += 1;
    }
    pub fn unlockLoader(self: *Bridge) void {
        self.locks -= 1;
    }
    pub fn crtDefault(_: *const Bridge, unexpected: bool) v.Error!u64 {
        return if (unexpected) 0x1000 else 0x2000;
    }
    pub fn runCallbackConvention(self: *Bridge, address: u64, arguments: []const u64, widths: []const u8, cleanup: bool, frame: ?u64) v.Error!u64 {
        std.debug.assert(!cleanup and frame == null and self.locks == 0);
        if (address == 0x5000) {
            std.debug.assert(std.mem.eql(u64, arguments, &.{22}));
            std.debug.assert(std.mem.eql(u8, widths, &.{4}));
            std.debug.assert(self.crt.?.states[self.crt_domain].signals[22] == 0);
        } else std.debug.assert(arguments.len == 0 and widths.len == 0);
        self.calls[self.count] = address;
        self.count += 1;
        if (self.fault) {
            self.termination_fault = true;
            return error.ProcessExit;
        }
        if (self.transfer) return error.ContextTransfer;
        if (self.change_behavior) _ = try crt.abortBehavior(self, 0, 2);
        return 0;
    }
};

test "termination handlers separate domains and threads with native defaults" {
    var process: crt.Process = .{};
    var first: Bridge = .{ .crt = &process };
    var second: Bridge = .{ .crt = &process };
    for ([_]bool{ false, true }) |unexpected| {
        const default = try first.crtDefault(unexpected);
        for (1..4) |domain| {
            first.crt_domain = @intCast(domain);
            second.crt_domain = @intCast(domain);
            const initial: u64 = if (domain == 3) 0 else default;
            try std.testing.expectEqual(initial, try crt.terminationHandler(&first, null, unexpected));
            try std.testing.expectEqual(initial, try crt.terminationHandler(&first, 0x3000 + domain, unexpected));
            try std.testing.expectEqual(initial, try crt.terminationHandler(&second, null, unexpected));
        }
        for (1..4) |domain| {
            first.crt_domain = @intCast(domain);
            try std.testing.expectEqual(@as(u64, 0x3000 + domain), try crt.terminationHandler(&first, 0, unexpected));
            try std.testing.expectEqual(@as(u64, if (domain == 3) 0 else default), try crt.terminationHandler(&first, null, unexpected));
        }
    }
}

test "UCRT abort behavior shares domains while MSVCRT retains its initial mode" {
    var process: crt.Process = .{};
    var bridge: Bridge = .{ .crt = &process };
    var oracle: u32 = 2;
    var random = std.Random.DefaultPrng.init(0x418013ff);
    for (0..128) |index| {
        bridge.crt_domain = if (index % 2 == 0) 1 else 2;
        const flags = random.random().int(u32);
        const mask = random.random().int(u32);
        try std.testing.expectEqual(@as(u64, oracle), try crt.abortBehavior(&bridge, flags, mask));
        var next: u32 = 0;
        for (0..32) |bit| {
            const selected: u32 = @as(u32, 1) << @intCast(bit);
            if ((if (mask & selected != 0) flags else oracle) & selected != 0) next |= selected;
        }
        oracle = next;
        bridge.crt_domain = 3;
        try std.testing.expectEqual(@as(u64, 0), try crt.abortBehavior(&bridge, 0, 0));
    }
}

test "unexpected invokes terminate after returning handlers and preserves transfers" {
    var machine: vm.Context = .{ .memory = .{ .allocator = std.testing.allocator } };
    defer machine.memory.deinit();
    var process: crt.Process = .{};
    for (1..4) |domain| {
        var bridge: Bridge = .{ .crt = &process, .crt_domain = @intCast(domain) };
        _ = try crt.terminationHandler(&bridge, 0x3000, false);
        _ = try crt.terminationHandler(&bridge, 0x4000, true);
        try std.testing.expectError(error.ProcessExit, crt.terminate(&bridge, &machine, true));
        try std.testing.expectEqualSlices(u64, &.{ 0x4000, 0x3000 }, bridge.calls[0..bridge.count]);
        try std.testing.expectEqual(@as(?u32, if (domain == 3) 3 else 0xc0000409), bridge.exit_code);
        bridge.count = 0;
        bridge.exit_code = null;
        bridge.transfer = true;
        try std.testing.expectError(error.ContextTransfer, crt.terminate(&bridge, &machine, true));
        try std.testing.expectEqualSlices(u64, &.{0x4000}, bridge.calls[0..bridge.count]);
        try std.testing.expectEqual(@as(?u32, null), bridge.exit_code);
    }
}

test "abort resets SIGABRT and reads behavior after the callback" {
    var machine: vm.Context = .{ .memory = .{ .allocator = std.testing.allocator } };
    defer machine.memory.deinit();
    var process: crt.Process = .{};
    var bridge: Bridge = .{ .crt = &process };
    try std.testing.expectError(error.ProcessExit, crt.abort(&bridge, &machine));
    try std.testing.expectEqual(@as(?u32, 0xc0000409), bridge.exit_code);
    process.states[1].signals[22] = 1;
    try std.testing.expectError(error.ProcessExit, crt.abort(&bridge, &machine));
    try std.testing.expectEqual(@as(u64, 1), process.states[1].signals[22]);
    process.states[1].signals[22] = 0x5000;
    bridge.change_behavior = true;
    try std.testing.expectError(error.ProcessExit, crt.abort(&bridge, &machine));
    try std.testing.expectEqual(@as(?u32, 3), bridge.exit_code);
    try std.testing.expectEqual(@as(u64, 0), process.states[1].signals[22]);
    try std.testing.expectEqualSlices(u64, &.{0x5000}, bridge.calls[0..bridge.count]);
    bridge.transfer = true;
    bridge.exit_code = null;
    process.states[1].signals[22] = 0x5000;
    try std.testing.expectError(error.ContextTransfer, crt.abort(&bridge, &machine));
    try std.testing.expectEqual(@as(?u32, null), bridge.exit_code);
}

test "terminate handler faults enter abort without escaping to an outer filter" {
    var machine: vm.Context = .{ .memory = .{ .allocator = std.testing.allocator } };
    defer machine.memory.deinit();
    var process: crt.Process = .{};
    var bridge: Bridge = .{ .crt = &process, .fault = true };
    _ = try crt.abortBehavior(&bridge, 0, 2);
    _ = try crt.terminationHandler(&bridge, 0x3000, false);
    try std.testing.expectError(error.ProcessExit, crt.terminate(&bridge, &machine, false));
    try std.testing.expectEqual(@as(?u32, 3), bridge.exit_code);
    try std.testing.expect(!bridge.termination_fault);
    try std.testing.expectEqual(@as(?usize, null), bridge.termination_guard);
}
