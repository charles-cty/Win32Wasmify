const std = @import("std");
const model = @import("model");
const vm = model.runtime;
const v = vm.values;

test "full model initializes and executes exact integer functions" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const allocator = arena.allocator();
    const result = try machine.call("pow2", &.{.{ .integer = try v.scalar(allocator, 200) }});
    const expected = try v.decimal(allocator, "1606938044258990275541962092341162602522202993782792835301376");
    try std.testing.expect((try result.int()).order(expected) == .eq);
    const wide = try machine.call("bits_of_int", &.{
        .{ .integer = try v.arithmetic(allocator, .subtract, try v.scalar(allocator, 0), expected) },
        .{ .integer = try v.scalar(allocator, 257) },
    });
    const signed = try v.signed(allocator, try wide.bv());
    try std.testing.expect(signed.order(expected.negate()) == .eq);
    machine.limits.instructions = 1;
    try std.testing.expectError(error.Limit, machine.call("bits_of_int", &.{
        .{ .integer = try v.scalar(allocator, 0) }, .{ .integer = try v.scalar(allocator, 64) },
    }));
    machine.limits.instructions = 10_000_000;
    const resumed = try machine.call("pow2", &.{.{ .integer = try v.scalar(allocator, 9) }});
    try std.testing.expectEqual(@as(u64, 512), try (try resumed.int()).toInt(u64));
}

test "decoder executes overlapping streams" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const allocator = arena.allocator();
    _ = try machine.call("__SetConfig", &.{ .{ .string = "set64bit" }, .{ .integer = try v.scalar(allocator, 1) } });
    _ = try machine.call("__SetConfig", &.{ .{ .string = "app_view" }, .{ .integer = try v.scalar(allocator, 1) } });
    _ = try machine.call("__SetConfig", &.{ .{ .string = "rip" }, .{ .integer = try v.scalar(allocator, 0x10000) } });
    try machine.memory.map(0x10000, &.{ 0xeb, 0x01, 0xb8, 0xb0, 0x5a, 0x90, 0x90 }, .read_execute);
    for (0..4) |_| {
        _ = machine.call("x86_fetch_decode_execute", &.{.unit}) catch |err| {
            std.debug.print("failure {s}: {s} at {d}, {s}\n", .{ @errorName(err), try machine.program.name(machine.last_function.?), machine.last_pc, machine.last_message });
            return err;
        };
    }
    try std.testing.expectEqual(@as(u64, 0x10007), try (try machine.register("rip")).bits.data.toInt(u64));
    try std.testing.expectEqual(@as(u64, 0x5a), try (try machine.register("rax")).bits.data.toInt(u64));
    try machine.memory.map(0x11000, &.{0xcc}, .read_execute);
    _ = try machine.call("__SetConfig", &.{ .{ .string = "rip" }, .{ .integer = try v.scalar(allocator, 0x11000) } });
    try std.testing.expectError(error.Capability, machine.call("x86_fetch_decode_execute", &.{.unit}));
    try std.testing.expectError(error.Capability, machine.call("pow2", &.{.{ .integer = try v.scalar(allocator, 9) }}));
    const before = machine.compiled_calls;
    const bit = try v.bitvector(allocator, 1, try v.scalar(allocator, 1));
    try std.testing.expectError(error.Capability, machine.call("bits_to_bool", &.{bit}));
    try std.testing.expectEqual(before + 1, machine.compiled_calls);
}

test "software mappings preserve aliases, execute permission and partial writes" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const allocator = arena.allocator();
    var memory: vm.memory.Memory = .{ .allocator = std.testing.allocator };
    defer memory.deinit();
    try memory.map(0x10000, &.{ 1, 2, 3, 4 }, .read_write);
    try memory.alias(0x20000, 0x10001, 2, .{ .execute = true });
    try std.testing.expectEqualSlices(u8, &.{ 2, 3 }, try memory.read(allocator, 0x20000, 2, true));
    try std.testing.expectError(error.MemoryFault, memory.read(allocator, 0x20000, 1, false));
    try std.testing.expectEqual(vm.memory.Access.read, memory.fault.?.access);
    try memory.protect(0x10002, 1, .read_execute);
    try std.testing.expectError(error.MemoryFault, memory.write(0x10001, &.{ 0xa1, 0xa2, 0xa3 }));
    try std.testing.expectEqual(@as(usize, 1), memory.fault.?.completed);
    try std.testing.expectEqual(@as(u64, 0x10002), memory.fault.?.address);
    try std.testing.expectEqualSlices(u8, &.{ 0xa1, 3 }, try memory.read(allocator, 0x20000, 2, true));
    const before = memory.mappings.items.len;
    try memory.protect(0x10001, 0, .{});
    try std.testing.expectEqual(before, memory.mappings.items.len);
    try std.testing.expectEqualSlices(u8, &.{}, try memory.read(allocator, std.math.maxInt(u64), 0, false));
}

test "exact integer operations cover signed division and zero-width vectors" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const allocator = arena.allocator();
    const minimum: i257 = std.math.minInt(i257);
    const quotient = try v.arithmetic(allocator, .divide, try v.scalar(allocator, minimum), try v.scalar(allocator, -1));
    try std.testing.expectEqual(@as(u257, 1) << 256, try quotient.toInt(u257));
    const remainder = try v.arithmetic(allocator, .remainder, try v.scalar(allocator, -17), try v.scalar(allocator, -7));
    try std.testing.expectEqual(@as(i64, -3), try remainder.toInt(i64));
    const shifted = try v.shift(allocator, false, try v.scalar(allocator, -129), 4);
    try std.testing.expectEqual(@as(i64, -9), try shifted.toInt(i64));
    const zero = try v.bitvector(allocator, 0, try v.scalar(allocator, -9));
    try std.testing.expectEqual(@as(u64, 0), try zero.bits.data.toInt(u64));
    const source = try v.bitvector(allocator, 257, try v.scalar(allocator, 0));
    const updated = try v.update(allocator, source.bits, 257, zero.bits);
    try std.testing.expect(v.equal(source, updated));
    try std.testing.expectError(error.InvalidModel, v.slice(allocator, source.bits, 258, 0));
}
