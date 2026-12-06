const std = @import("std");
const X86 = @import("x86.zig").X86;
const model = @import("semantics.zig");

fn require(condition: bool) !void {
    if (!condition) return error.WrongResult;
}

fn exercise(allocator: std.mem.Allocator) !void {
    for ([_]bool{ false, true }) |guest64| {
        var cpu = try X86.init(allocator, guest64);
        defer cpu.deinit();
        try cpu.machine.memory.map(0x10000, &.{ 0xb8, 0xff, 0xff, 0xff, 0xff, 0x83, 0xc0, 1 }, .read_execute);
        try cpu.configure("rax", 0xa15c000012345678);
        try cpu.configure("rip", 0x10000);
        try cpu.step();
        try require(try cpu.machine.scalarRegister("rax") == 0xffffffff);
        try cpu.step();
        try require(try cpu.machine.scalarRegister("rax") == 0);
        try require(try cpu.pc() == 0x10008);
        const flags = @field(cpu.machine.state, model.registers.rflags);
        const flag_bits = @field(flags, std.meta.fields(@TypeOf(flags))[0].name);
        try require(flag_bits & 0x41 == 0x41);

        // The valid entry is inside the immediate of another instruction.
        try cpu.machine.memory.map(0x20000, &.{ 0xb8, 0xb0, 0x7f, 0x90, 0x90 }, .read_execute);
        try cpu.configure("rax", 0x123400);
        try cpu.configure("rip", 0x20001);
        try cpu.step();
        try require(try cpu.machine.scalarRegister("rax") == 0x12347f);
        try require(try cpu.pc() == 0x20003);
        try cpu.machine.memory.protect(0x20000, 5, .read_write);
        try cpu.machine.memory.write(0x20002, &.{0x81});
        try cpu.machine.memory.protect(0x20000, 5, .read_execute);
        try cpu.configure("rip", 0x20001);
        try cpu.step();
        try require(try cpu.machine.scalarRegister("rax") == 0x123481);
    }
    var cpu = try X86.init(allocator, true);
    defer cpu.deinit();
    try cpu.machine.memory.map(0x10000, &.{ 0xe8, 0, 0, 0, 0, 0x58, 0x48, 0x83, 0xc0, 7, 0x50, 0xc3, 0xb0, 0x5a }, .read_execute);
    try cpu.machine.memory.map(0x30000, &(@as([256]u8, @splat(0))), .read_write);
    try cpu.configure("rip", 0x10000);
    try cpu.configure("rsp", 0x30100);
    try cpu.runUntil(0x1000e, 8);
    try require(try cpu.machine.scalarRegister("rax") == 0x1005a);
    try require(try cpu.machine.scalarRegister("rsp") == 0x30100);
}

test "compiled decoder preserves width, flags, overlap, mutation and guest return targets" {
    try exercise(std.testing.allocator);
}

export fn validate() u32 {
    const builtin = @import("builtin");
    const allocator = if (builtin.cpu.arch == .wasm32 or builtin.cpu.arch == .wasm64) std.heap.wasm_allocator else std.heap.page_allocator;
    exercise(allocator) catch return 1;
    return 0;
}
