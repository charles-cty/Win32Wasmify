const std = @import("std");
const model = @import("model");
const abi = model.abi;
const X86 = model.cpu.X86;

test "Windows integer arguments preserve widths, register slots and shadow space" {
    for ([_]bool{ false, true }) |guest64| {
        var cpu = try X86.init(std.testing.allocator, model.data, guest64);
        defer cpu.deinit();
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        const allocator = arena.allocator();
        var stack: [128]u8 = @splat(0);
        if (guest64) {
            std.mem.writeInt(u64, stack[0..8], 0x18000, .little);
            std.mem.writeInt(u64, stack[40..48], 0xfedcba9855667788, .little);
            try abi.setRegister(allocator, &cpu.machine, "rcx", 0xffffffff11223344);
            try abi.setRegister(allocator, &cpu.machine, "rdx", 0x80000001aabbccdd);
            try abi.setRegister(allocator, &cpu.machine, "r8", 0x1122334455667788);
            try abi.setRegister(allocator, &cpu.machine, "r9", std.math.maxInt(u64));
        } else {
            std.mem.writeInt(u32, stack[0..4], 0x18000, .little);
            std.mem.writeInt(u32, stack[4..8], 0x11223344, .little);
            std.mem.writeInt(u64, stack[8..16], 0x80000001aabbccdd, .little);
            std.mem.writeInt(u32, stack[16..20], 0x55667788, .little);
            std.mem.writeInt(u32, stack[20..24], std.math.maxInt(u32), .little);
            std.mem.writeInt(u32, stack[24..28], 0x55667788, .little);
        }
        try cpu.machine.memory.map(0x40000, &stack, .read_write);
        try cpu.configure("rsp", 0x40000);
        const arguments = try abi.arguments(allocator, &cpu.machine, guest64, &.{ .u32, .u64, .pointer, .handle, .u32 });
        try std.testing.expectEqual(@as(u64, 0x11223344), arguments[0]);
        try std.testing.expectEqual(@as(u64, 0x80000001aabbccdd), arguments[1]);
        try std.testing.expectEqual(@as(u64, if (guest64) 0x1122334455667788 else 0x55667788), arguments[2]);
        try std.testing.expectEqual(@as(u64, 0x55667788), arguments[4]);
        try std.testing.expectEqual(std.math.maxInt(u64), abi.handle(guest64, arguments[3]));
        try std.testing.expectEqual(@as(u64, 0xfffffff0), abi.handle(false, 0xfffffff0));
        try std.testing.expectEqual(@as(u64, 0xfffffff9), abi.handle(false, 0xfffffff9));
        try abi.result(allocator, &cpu.machine, guest64, .u64, 0xfedcba9876543210);
        try std.testing.expectEqual(@as(u64, if (guest64) 0xfedcba9876543210 else 0x76543210), try abi.register(&cpu.machine, "rax"));
        if (!guest64) {
            try std.testing.expectEqual(@as(u64, 0xfedcba98), try abi.register(&cpu.machine, "rdx"));
            try std.testing.expectError(error.Capability, abi.result(allocator, &cpu.machine, false, .handle, 1 << 40));
            try std.testing.expectEqual(@as(u64, 0x76543210), try abi.register(&cpu.machine, "rax"));
        }
        const code: []const u8 = if (guest64) &.{0xc3} else &.{ 0xc2, 24, 0 };
        try cpu.machine.memory.map(0x10000, code, .read_execute);
        try cpu.configure("rip", 0x10000);
        try cpu.step();
        try std.testing.expectEqual(@as(u64, 0x18000), try cpu.pc());
        try std.testing.expectEqual(@as(u64, if (guest64) 0x40008 else 0x4001c), try abi.register(&cpu.machine, "rsp"));
    }
}

test "buffer checks stop at the first denied byte and accept an empty range" {
    var memory: model.runtime.memory.Memory = .{ .allocator = std.testing.allocator };
    defer memory.deinit();
    try memory.map(0x10000, &.{ 1, 2, 3, 4 }, .read_write);
    try memory.map(0x10004, &.{ 5, 6, 7, 8 }, .read_write);
    try memory.checkRange(0x10000, 8, .write);
    try memory.checkRange(std.math.maxInt(u64), 0, .read);
    try memory.protect(0x10006, 1, .read_execute);
    try std.testing.expectError(error.MemoryFault, memory.checkRange(0x10001, 6, .write));
    try std.testing.expectEqual(@as(u64, 0x10006), memory.fault.?.address);
    try std.testing.expectEqual(@as(usize, 5), memory.fault.?.completed);
}
