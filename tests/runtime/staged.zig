const std = @import("std");
const model = @import("model");
const vm = model.runtime;
const v = vm.values;
const X86 = model.cpu.X86;
const fixture = @import("fixture");

pub fn setup(allocator: std.mem.Allocator, source: v.Node, guest64: bool) !X86 {
    var cpu = try X86.init(allocator, model.data, guest64);
    errdefer cpu.deinit();
    cpu.stages = try v.object(try vm.model_data.root(model.stages), "entries");
    const code = try v.items(try v.object(source, "code"));
    const bytes = try allocator.alloc(u8, code.len);
    defer allocator.free(bytes);
    for (bytes, 0..) |*byte, index| byte.* = @intCast(try v.natural(try code.at(index)));
    const address = try v.address(try v.object(source, "address"));
    try cpu.machine.memory.map(address, bytes, .{ .execute = true });
    try cpu.machine.memory.map(0x20000, &@as([256]u8, @splat(0)), .read_write);
    try cpu.configure("rip", address);
    try cpu.configure("rax", try std.fmt.parseInt(u64, try v.text(try v.object(source, "rax")), 10));
    try cpu.configure("rsp", 0x20100);
    try cpu.configure("rflags", try v.address(try v.object(source, "rflags")));
    return cpu;
}

test "staged execution agrees with original host model on complete register state and stack" {
    const expected = try vm.model_data.root(fixture.data);
    var iterator = expected.object.iterator();
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    while (iterator.next()) |case| {
        const guest64 = (try v.object(case.value_ptr.*, "guest64")).bool;
        var cpu = try setup(std.testing.allocator, case.value_ptr.*, guest64);
        defer cpu.deinit();
        var generic = try setup(std.testing.allocator, case.value_ptr.*, guest64);
        defer generic.deinit();
        generic.machine.compiled_enabled = false;
        try generic.step();
        try cpu.step();
        try std.testing.expectEqual(@as(u64, 1), cpu.staged_instructions);
        const lowered = try v.object(case.value_ptr.*, "lowered");
        try std.testing.expectEqual(@as(u64, if (lowered.bool) 1 else 0), cpu.machine.lowered_instructions);
        const globals = try v.object(case.value_ptr.*, "globals");
        var registers = globals.object.iterator();
        while (registers.next()) |register| {
            const symbol = try std.fmt.parseInt(u32, register.key_ptr.*, 10);
            const wanted = try v.literal(arena.allocator(), register.value_ptr.*);
            try std.testing.expect(v.equal(try generic.machine.global(symbol), wanted));
            if (!v.equal(try cpu.machine.global(symbol), wanted)) {
                std.debug.print("{s}: register {s} differs\n", .{ case.key_ptr.*, try cpu.machine.program.name(symbol) });
                return error.TestUnexpectedResult;
            }
        }
        const bytes = try cpu.machine.memory.read(arena.allocator(), 0x200f8, 8, false);
        const stack = try v.items(try v.object(case.value_ptr.*, "stack"));
        for (bytes, 0..) |byte, index| try std.testing.expectEqual(try v.natural(try stack.at(index)), byte);
        const messages = try v.items(try v.object(case.value_ptr.*, "events"));
        var index: usize = 0;
        for (cpu.machine.events.items) |event| if (event == .log) {
            try std.testing.expect(index < messages.len);
            try std.testing.expectEqualStrings(try v.text(try messages.at(index)), event.log);
            index += 1;
        };
        try std.testing.expectEqual(messages.len, index);
    }
}

test "code alias writes invalidate a staged entry and preserve generic execution" {
    const case = try v.object(try vm.model_data.root(fixture.data), "mov8_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.alias(0x30000, address, 2, .read_write);
    try cpu.machine.memory.write(0x30001, &.{0x33});
    try cpu.step();
    try std.testing.expectEqual(@as(u64, 0), cpu.staged_instructions);
    try std.testing.expectEqual(@as(u64, 1), cpu.fallback_instructions);
    try std.testing.expectEqual(@as(u64, 0x1122334455667733), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
}

test "execute protection failure resumes through the original fault boundary" {
    const case = try v.object(try vm.model_data.root(fixture.data), "mov8_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.protect(address + 1, 1, .read_write);
    try std.testing.expectError(error.MemoryFault, cpu.step());
    try std.testing.expectEqual(address + 1, cpu.machine.memory.fault.?.address);
    try std.testing.expectEqual(vm.memory.Access.execute, cpu.machine.memory.fault.?.access);
    try std.testing.expectEqual(@as(u64, 0), cpu.staged_instructions);
}

test "decode context mismatch selects the current 32-bit model state" {
    const case = try v.object(try vm.model_data.root(fixture.data), "mov64_clear");
    var cpu = try setup(std.testing.allocator, case, false);
    defer cpu.deinit();
    try cpu.step();
    try std.testing.expectEqual(@as(u64, 0), cpu.staged_instructions);
    try std.testing.expectEqual(@as(u64, 1), cpu.fallback_instructions);
    try std.testing.expectEqual(@as(u64, 0xc33ca55a), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
}

test "a changed shorter instruction does not fetch the old immediate" {
    const case = try v.object(try vm.model_data.root(fixture.data), "mov8_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.alias(0x30000, address, 1, .read_write);
    try cpu.machine.memory.write(0x30000, &.{0x90});
    try cpu.machine.memory.protect(address + 1, 1, .{});
    try cpu.step();
    try std.testing.expectEqual(address + 1, try cpu.pc());
    try std.testing.expect(cpu.machine.memory.fault == null);
    try std.testing.expectEqual(@as(u64, 0), cpu.staged_instructions);
    try std.testing.expectEqual(@as(u64, 0x1122334455667788), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
}

test "bytes fetched after the first dynamic register read are guarded" {
    const case = try v.object(try vm.model_data.root(fixture.data), "add64_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.alias(0x30000, address + 3, 1, .read_write);
    try cpu.machine.memory.write(0x30000, &.{2});
    try cpu.step();
    try std.testing.expectEqual(@as(u64, 0), cpu.machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 1), cpu.fallback_instructions);
    try std.testing.expectEqual(@as(u64, 1), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
    try std.testing.expectEqual(address + 4, try cpu.pc());
}

test "an unused guarded immediate does not create an early execute fault" {
    const case = try v.object(try vm.model_data.root(fixture.data), "branch_set");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.protect(address + 1, 1, .{});
    try cpu.step();
    try std.testing.expectEqual(address + 2, try cpu.pc());
    try std.testing.expectEqual(@as(u64, 0), cpu.machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 1), cpu.fallback_instructions);
    try std.testing.expect(cpu.machine.memory.fault == null);
}

test "a required guarded immediate faults through normal execution" {
    const case = try v.object(try vm.model_data.root(fixture.data), "add64_clear");
    var cpu = try setup(std.testing.allocator, case, true);
    defer cpu.deinit();
    const address = try v.address(try v.object(case, "address"));
    try cpu.machine.memory.protect(address + 3, 1, .{});
    try std.testing.expectError(error.MemoryFault, cpu.step());
    try std.testing.expectEqual(address + 3, cpu.machine.memory.fault.?.address);
    try std.testing.expectEqual(vm.memory.Access.execute, cpu.machine.memory.fault.?.access);
    try std.testing.expectEqual(@as(u64, 0), cpu.machine.lowered_instructions);
    try std.testing.expectEqual(std.math.maxInt(u64), try (try cpu.machine.register("rax")).bits.data.toInt(u64));
}
