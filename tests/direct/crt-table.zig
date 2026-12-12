const std = @import("std");
const crt = @import("crt.zig");
const vm = @import("semantics.zig");
const v = vm.rt;

const Bridge = struct {
    allocator: v.Allocator,
    guest64: bool,
    crt: ?*crt.Process,
    machine: *vm.Context,
    table: u64 = 0x10000,
    trace: std.ArrayList(u64) = .empty,
    locks: usize = 0,
    pub fn runApplicationCallback(self: *Bridge, address: u64, args: []const u64, widths: []const u8) v.Error!u64 {
        return self.runCallbackConvention(address, args, widths, false, null);
    }

    pub fn lockLoader(self: *Bridge) v.Error!void {
        self.locks += 1;
    }
    pub fn unlockLoader(self: *Bridge) void {
        self.locks -= 1;
    }
    pub fn runCallbackConvention(self: *Bridge, address: u64, arguments: []const u64, widths: []const u8, callee_cleanup: bool, frame: ?u64) v.Error!u64 {
        std.debug.assert(arguments.len == 0 and widths.len == 0 and !callee_cleanup and frame == null);
        try self.trace.append(self.allocator, address);
        switch (address) {
            2 => for (100..170) |callback| {
                if (try crt.registerTable(self, self.machine, self.table, callback) != 0) return error.Assertion;
            },
            3 => return error.ContextTransfer,
            4 => {
                _ = crt.executeTable(self, self.machine, self.table) catch |failure| {
                    if (failure == error.Capability) return 0;
                    return failure;
                };
                return error.Assertion;
            },
            else => {},
        }
        return 99;
    }
};

test "CRT table storage grows during callbacks and preserves interrupted queues" {
    for ([_]bool{ false, true }) |guest64| {
        var machine: vm.Context = .{ .memory = .{ .allocator = std.testing.allocator } };
        defer machine.memory.deinit();
        var bytes: [64]u8 = @splat(0);
        try machine.memory.map(0x10000, &bytes, .read_write);
        var process: crt.Process = .{ .memory = &machine.memory };
        defer process.deinit(std.testing.allocator);
        var bridge: Bridge = .{ .allocator = std.testing.allocator, .guest64 = guest64, .crt = &process, .machine = &machine };
        defer bridge.trace.deinit(std.testing.allocator);
        try std.testing.expectEqual(@as(u64, 0), try crt.initializeTable(&bridge, &machine, bridge.table));
        try std.testing.expectEqual(@as(u64, 0), try crt.registerTable(&bridge, &machine, bridge.table, 1));
        try std.testing.expectEqual(@as(u64, 0), try crt.registerTable(&bridge, &machine, bridge.table, 2));
        try std.testing.expectEqual(@as(u64, 0), try crt.executeTable(&bridge, &machine, bridge.table));
        try std.testing.expectEqual(@as(usize, 72), bridge.trace.items.len);
        try std.testing.expectEqual(@as(u64, 2), bridge.trace.items[0]);
        for (bridge.trace.items[1..71], 0..) |address, index| try std.testing.expectEqual(@as(u64, 169 - index), address);
        try std.testing.expectEqual(@as(u64, 1), bridge.trace.items[71]);
        try std.testing.expectEqual(@as(usize, 0), process.allocations.items.len);
        try std.testing.expectError(error.Capability, crt.initializeTable(&bridge, &machine, std.math.maxInt(u64)));
        try std.testing.expectEqual(@as(usize, 0), bridge.locks);
        try std.testing.expectEqual(@as(usize, 1), machine.memory.mappings.items.len);
        bridge.trace.clearRetainingCapacity();
        _ = try crt.registerTable(&bridge, &machine, bridge.table, 1);
        _ = try crt.registerTable(&bridge, &machine, bridge.table, 3);
        try std.testing.expectError(error.ContextTransfer, crt.executeTable(&bridge, &machine, bridge.table));
        try std.testing.expectEqualSlices(u64, &.{3}, bridge.trace.items);
        _ = try crt.executeTable(&bridge, &machine, bridge.table);
        try std.testing.expectEqualSlices(u64, &.{ 3, 1 }, bridge.trace.items);
        _ = try crt.registerTable(&bridge, &machine, bridge.table, 4);
        _ = try crt.executeTable(&bridge, &machine, bridge.table);
        try std.testing.expectEqual(@as(usize, 0), bridge.locks);
        try std.testing.expectEqual(@as(usize, 0), process.executing_tables.items.len);
        try std.testing.expectEqual(@as(usize, 0), process.allocations.items.len);
        var failing = std.testing.FailingAllocator.init(std.testing.allocator, .{ .fail_index = 0 });
        machine.memory.allocator = failing.allocator();
        try std.testing.expectEqual(@as(u64, std.math.maxInt(u32)), try crt.registerTable(&bridge, &machine, bridge.table, 1));
        machine.memory.allocator = std.testing.allocator;
        try std.testing.expectEqual(@as(usize, 0), process.allocations.items.len);
        try std.testing.expectEqual(@as(usize, 1), machine.memory.mappings.items.len);
        _ = try crt.registerTable(&bridge, &machine, bridge.table, 1);
        _ = try crt.executeTable(&bridge, &machine, bridge.table);
        try std.testing.expectEqual(@as(usize, 0), bridge.locks);
    }
}

test "CRT table queues agree with an independent LIFO oracle at growth boundaries" {
    var random = std.Random.DefaultPrng.init(0x418013ff);
    for ([_]bool{ false, true }) |guest64| {
        var machine: vm.Context = .{ .memory = .{ .allocator = std.testing.allocator } };
        defer machine.memory.deinit();
        const bytes: [64]u8 = @splat(0);
        try machine.memory.map(0x10000, &bytes, .read_write);
        var process: crt.Process = .{ .memory = &machine.memory };
        defer process.deinit(std.testing.allocator);
        var bridge: Bridge = .{ .allocator = std.testing.allocator, .guest64 = guest64, .crt = &process, .machine = &machine };
        defer bridge.trace.deinit(std.testing.allocator);
        var expected: std.ArrayList(u64) = .empty;
        defer expected.deinit(std.testing.allocator);
        for (0..40) |iteration| {
            const sizes = [_]usize{ 0, 1, 31, 32, 33, 63, 64, 65, 127, 128, 129 };
            const count = sizes[iteration % sizes.len];
            _ = try crt.initializeTable(&bridge, &machine, bridge.table);
            for (0..count) |_| {
                const callback = if (random.random().boolean()) random.random().intRangeAtMost(u64, 1000, 9999) else 0;
                _ = try crt.registerTable(&bridge, &machine, bridge.table, callback);
                if (callback != 0) try expected.append(std.testing.allocator, callback);
                if (random.random().boolean()) _ = try crt.initializeTable(&bridge, &machine, bridge.table);
            }
            _ = try crt.executeTable(&bridge, &machine, bridge.table);
            try std.testing.expectEqual(expected.items.len, bridge.trace.items.len);
            for (bridge.trace.items, 0..) |address, index| try std.testing.expectEqual(expected.items[expected.items.len - index - 1], address);
            try std.testing.expectEqual(@as(usize, 0), process.allocations.items.len);
            try std.testing.expectEqual(@as(usize, 1), machine.memory.mappings.items.len);
            expected.clearRetainingCapacity();
            bridge.trace.clearRetainingCapacity();
        }
    }
}
