const std = @import("std");
const testing = std.testing;
const vm = @import("semantics.zig");
const tls = @import("tls.zig");
const matherr = @import("matherr.zig");
const crt = @import("crt.zig");
const mem = @import("unwind.zig");
const pointer = @import("exceptions.zig").pointer;

test "FLS spans its full index range and keeps values written before allocation" {
    const fls = @import("fls.zig");
    var process: fls.Process = .{};
    defer process.deinit(testing.allocator);
    try testing.expectEqual(0, process.get(17, 1).value);
    try testing.expectEqual(0, process.get(17, 1).last_error.?);
    try testing.expectEqual(87, process.get(17, 0).last_error.?);
    var failing = testing.FailingAllocator.init(testing.allocator, .{ .fail_index = 0 });
    const denied = try process.allocate(failing.allocator(), 17, 0);
    try testing.expectEqual(0xffffffff, denied.value);
    try testing.expectEqual(8, denied.last_error.?);
    try testing.expectEqual(0, process.threads.items.len);
    for ([_]u64{ 1, 127, 128, 4079 }) |index| {
        try testing.expectEqual(1, (try process.set(testing.allocator, 17, index, 0xfedcba9876543210)).value);
        try testing.expectEqual(0xfedcba9876543210, process.get(17, index).value);
        try testing.expectEqual(0, process.get(23, index).value);
    }
    for (1..fls.limit) |index| try testing.expectEqual(index, (try process.allocate(testing.allocator, 17, 0)).value);
    const exhausted = try process.allocate(testing.allocator, 17, 0);
    try testing.expectEqual(0xffffffff, exhausted.value);
    try testing.expectEqual(8, exhausted.last_error.?);
    try testing.expectEqual(0xfedcba9876543210, process.get(17, 1).value);
    try testing.expectEqual(87, (try process.set(testing.allocator, 17, fls.limit, 11)).last_error.?);
    try testing.expectEqual(1, (try process.set(testing.allocator, 23, 1, 0x1234567887654321)).value);
    var no_callbacks = struct {
        pub fn runCallback(_: *@This(), _: u64, _: []const u64, _: []const u8) vm.rt.Error!u64 {
            @panic("A null FLS destructor must not be called");
        }
    }{};
    try testing.expectEqual(1, (try process.free(&no_callbacks, 1)).value);
    try testing.expectEqual(0, process.get(17, 1).value);
    try testing.expectEqual(0, process.get(23, 1).value);
    try testing.expectEqual(87, (try process.free(&no_callbacks, 1)).last_error.?);
    try testing.expectEqual(1, (try process.allocate(testing.allocator, 17, 0)).value);
}

test "module file names preserve UTF-16 boundaries and leave trailing memory unchanged" {
    const lookup = @import("lookup.zig");
    var machine = vm.Context.init(testing.allocator);
    defer machine.deinit();
    try machine.memory.map(0x30000, &@as([64]u8, @splat(0xa5)), .read_write);
    const registry: lookup.Registry = .{ .directory = "C:/", .modules = &.{
        .{ .name = "雪😀.exe", .base = 0x10000, .bytes = 0x2000, .sdk = false },
    } };
    try testing.expect(registry.byAddress(0xffff) == null);
    try testing.expectEqual(0x10000, registry.byAddress(0x10000).?.base);
    try testing.expectEqual(0x10000, registry.byAddress(0x11fff).?.base);
    try testing.expect(registry.byAddress(0x12000) == null);
    const expected = [_]u16{ 'C', ':', '\\', 0x96ea, 0xd83d, 0xde00, '.', 'e', 'x', 'e', 0 };
    const complete = try registry.fileName(&machine.memory, testing.allocator, 0, 0x30000, 11, true);
    try testing.expectEqual(10, complete.length);
    try testing.expectEqual(0, complete.last_error);
    var output: [24]u8 = undefined;
    try machine.memory.readInto(0x30000, &output, false);
    for (expected, 0..) |unit, index| try testing.expectEqual(unit, std.mem.readInt(u16, output[index * 2 ..][0..2], .little));
    try testing.expectEqualSlices(u8, &.{ 0xa5, 0xa5 }, output[22..]);
    const shortened = try registry.fileName(&machine.memory, testing.allocator, 0, 0x30020, 5, true);
    try testing.expectEqual(5, shortened.length);
    try testing.expectEqual(122, shortened.last_error);
    var boundary: [4]u8 = undefined;
    try machine.memory.readInto(0x30028, &boundary, false);
    try testing.expectEqualSlices(u8, &.{ 0, 0, 0xa5, 0xa5 }, &boundary);
}

test "dynamic TLS spans both TEB layouts and clears every live thread on reuse" {
    for ([_]bool{ false, true }) |guest64| {
        var machine = vm.Context.init(testing.allocator);
        defer machine.deinit();
        var slots: tls.Process = .{ .guest64 = guest64 };
        defer slots.threads.deinit(testing.allocator);
        const first = 0x30000;
        const second = 0x50000;
        for ([_]u64{ first, second }) |base| {
            try machine.memory.map(base, &@as([8192]u8, @splat(0)), .read_write);
            try slots.attach(testing.allocator, base);
        }
        for (0..1088) |index| {
            const allocated = try slots.allocate(&machine);
            try testing.expectEqual(index, allocated.value);
            try testing.expect(allocated.last_error == null);
        }
        const exhausted = try slots.allocate(&machine);
        try testing.expectEqual(0xffffffff, exhausted.value);
        try testing.expectEqual(8, exhausted.last_error.?);
        const extension: u64 = if (guest64) 0x1780 else 0xf94;
        try testing.expectEqual(0, try pointer(&machine, guest64, first + extension));
        {
            var failing = testing.FailingAllocator.init(testing.allocator, .{ .fail_index = 0 });
            machine.memory.allocator = failing.allocator();
            defer machine.memory.allocator = testing.allocator;
            const empty = try slots.get(&machine, first, 64);
            try testing.expectEqual(0, empty.value);
            try testing.expectEqual(0, empty.last_error.?);
            const failed = try slots.set(&machine, first, 64, 42);
            try testing.expectEqual(0, failed.value);
            try testing.expectEqual(8, failed.last_error.?);
            try testing.expectEqual(0, try pointer(&machine, guest64, first + extension));
            try testing.expectEqual(1, (try slots.set(&machine, first, 63, 19)).value);
        }
        try testing.expectEqual(19, (try slots.get(&machine, first, 63)).value);
        const value: u64 = if (guest64) 0x1234567887654321 else 0xfedcba98;
        for ([_]usize{ 0, 63, 64, 1087 }) |index| {
            try testing.expectEqual(1, (try slots.set(&machine, first, index, value)).value);
            try testing.expectEqual(0, (try slots.get(&machine, second, index)).value);
            try testing.expectEqual(1, (try slots.set(&machine, second, index, 19)).value);
            try testing.expectEqual(value, (try slots.get(&machine, first, index)).value);
            const base = if (index < 64) first + @as(u64, if (guest64) 0x1480 else 0xe10) else try pointer(&machine, guest64, first + extension);
            const offset = if (index < 64) index else index - 64;
            const address = base + offset * @as(u64, if (guest64) 8 else 4);
            try testing.expectEqual(value, try pointer(&machine, guest64, address));
            try testing.expectEqual(1, (try slots.free(&machine, index)).value);
            try testing.expectEqual(0, try pointer(&machine, guest64, address));
            try testing.expectEqual(0, (try slots.get(&machine, second, index)).value);
            try testing.expectEqual(87, (try slots.free(&machine, index)).last_error.?);
            try testing.expectEqual(1, (try slots.set(&machine, first, index, 23)).value);
            try testing.expectEqual(23, (try slots.get(&machine, first, index)).value);
            try testing.expectEqual(index, (try slots.allocate(&machine)).value);
            try testing.expectEqual(0, (try slots.get(&machine, first, index)).value);
        }
        slots.detach(second);
        try machine.memory.unmap(second, 8192);
        try testing.expectEqual(1, (try slots.free(&machine, 63)).value);
        try testing.expectEqual(87, (try slots.get(&machine, first, 1088)).last_error.?);
    }
}

const Bridge = struct {
    guest64: bool,
    crt: ?*crt.Process,
    crt_domain: u32 = 1,
    active_machine: ?*vm.Context,
    locked: bool = false,
    transfer: bool = false,
    pub fn lockLoader(self: *Bridge) vm.rt.Error!void {
        std.debug.assert(!self.locked);
        self.locked = true;
    }
    pub fn unlockLoader(self: *Bridge) void {
        self.locked = false;
    }
    pub fn runCallbackConvention(self: *Bridge, target: u64, args: []const u64, widths: []const u8, cleanup: bool, _: ?u64) vm.rt.Error!u64 {
        std.debug.assert(!self.locked and !cleanup);
        const machine = self.active_machine.?;
        var frame = try @import("callback.zig").Frame.beginConvention(machine, self.guest64, 0x1234, target, args, widths, cleanup);
        defer frame.deinit();
        const sp = machine.state.rsp;
        const record = if (self.guest64) machine.state.rcx else try mem.read(u32, machine, sp + 4);
        const fields: u64 = if (self.guest64) 16 else 8;
        const name = try pointer(machine, self.guest64, record + fields / 2);
        var text: [5]u8 = undefined;
        try machine.memory.readInto(name, &text, false);
        if (!std.mem.eql(u8, &text, "sqrt\x00") or try mem.read(u32, machine, record) != 1 or
            try mem.read(u64, machine, record + fields) != 0xc012000000000000 or
            try mem.read(u64, machine, record + fields + 8) != 0x8000000000000000 or
            try mem.read(u64, machine, record + fields + 16) != 0xfff8000000000123) return error.InvalidModel;
        try mem.write(u64, machine, record + fields + 16, 0x400e000000000000);
        if (self.transfer) return error.ContextTransfer;
        try matherr.register(self, 0);
        machine.state.rax = machine.state.rip;
        machine.state.rip = try pointer(machine, self.guest64, sp);
        machine.state.rsp += if (self.guest64) @as(u64, 8) else 4;
        return frame.complete(machine);
    }
};

test "math error cdecl callback receives guest pointers and can replace retval and unregister" {
    const initial: matherr.Exception = .{
        .kind = 1,
        .name = "sqrt",
        .arg1 = 0xc012000000000000,
        .arg2 = 0x8000000000000000,
        .retval = 0xfff8000000000123,
    };
    for ([_]bool{ false, true }) |guest64| {
        var machine = vm.Context.init(testing.allocator);
        defer machine.deinit();
        machine.state = .{};
        try machine.memory.map(0x20000, &@as([4096]u8, @splat(0)), .read_write);
        var process: crt.Process = .{};
        var bridge: Bridge = .{ .guest64 = guest64, .crt = &process, .active_machine = &machine };
        try matherr.register(&bridge, 17);
        bridge.crt_domain = 3;
        try matherr.register(&bridge, 23);
        for ([_]u32{ 1, 3 }, [_]i32{ 17, 23 }) |domain, expected| {
            bridge.crt_domain = domain;
            var record = initial;
            try testing.expectEqual(expected, try matherr.dispatch(&bridge, &record));
            try testing.expectEqual(0x400e000000000000, record.retval);
            try testing.expectEqual(0x21000, machine.state.rsp);
            try testing.expectEqual(0, try matherr.dispatch(&bridge, &record));
        }
        // A nonlocal transfer leaves the interrupted SDK result untouched.
        bridge.transfer = true;
        try matherr.register(&bridge, 29);
        var interrupted = initial;
        try testing.expectError(error.ContextTransfer, matherr.dispatch(&bridge, &interrupted));
        try testing.expectEqual(initial.retval, interrupted.retval);
        try testing.expect(!bridge.locked);
    }
}
