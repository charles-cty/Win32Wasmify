//! PE thread state and calls from the loader into guest machine code.
const std = @import("std");
const X86 = @import("x86.zig").X86;
const abi = @import("abi.zig");
const flow = @import("flow.zig");
const memory = @import("memory.zig");
const v = @import("value.zig");

pub const Thread = struct { base: u64, last_error: u64, tls_directory: ?u64 };
extern "wani_v5" fn process_id(*u32) u32;
extern "wani_v5" fn thread_id() u32;

pub fn initialize(cpu: *X86, guest64: bool, thread: Thread, bytes: []const u8) v.Error!void {
    try cpu.machine.memory.map(thread.base, bytes, .read_write);
    if (memory.native64) {
        var process: u32 = 0;
        if (process_id(&process) != 0) return error.Capability;
        const width: u64 = if (guest64) 8 else 4;
        try pointer(cpu, guest64, thread.base + 8 * width, process);
        try pointer(cpu, guest64, thread.base + 9 * width, thread_id());
    }
    try cpu.threadBase(guest64, thread.base);
}

fn pointer(cpu: *X86, guest64: bool, address: u64, value: u64) v.Error!void {
    var bytes: [8]u8 = undefined;
    std.mem.writeInt(u64, &bytes, value, .little);
    try cpu.machine.memory.write(address, bytes[0..if (guest64) @as(usize, 8) else 4]);
}

pub fn invoke(context: *flow.Context, guest64: bool, address: u64, stack_top: u64, arguments: []const u64) v.Error!u64 {
    std.debug.assert(arguments.len <= 4);
    const cpu = context.cpu;
    const stack = stack_top - if (guest64) @as(u64, 40) else (arguments.len + 1) * 4;
    try pointer(cpu, guest64, stack, context.stop);
    const names = [_][]const u8{ "rcx", "rdx", "r8", "r9" };
    for (arguments, 0..) |argument, index| {
        if (guest64) {
            try cpu.configure(names[index], argument);
        } else {
            try pointer(cpu, false, stack + 4 + index * 4, argument);
        }
    }
    try cpu.configure("rsp", stack);
    try cpu.configure("rip", address);
    if (@import("execution_options").regions) {
        @import("regions.zig").run(context);
    } else {
        @import("blocks.zig").run(context);
    }
    if (context.failure) |failure| return failure;
    return abi.register(&cpu.machine, "rax");
}

pub fn callbacks(context: *flow.Context, guest64: bool, thread: Thread, module: u64, stack_top: u64, reason: u32) v.Error!u64 {
    const directory = thread.tls_directory orelse return 0;
    const width: u64 = if (guest64) 8 else 4;
    var address = try readPointer(context.cpu, guest64, directory + 3 * width);
    if (address == 0) return 0;
    var count: u64 = 0;
    while (count < 1_000_000) : (count += 1) {
        const target = try readPointer(context.cpu, guest64, address);
        if (target == 0) return count;
        _ = try invoke(context, guest64, target, stack_top, &.{ module, reason, 0 });
        address = std.math.add(u64, address, width) catch return error.Capability;
    }
    return error.Limit;
}

fn readPointer(cpu: *X86, guest64: bool, address: u64) v.Error!u64 {
    var bytes: [8]u8 = @splat(0);
    try cpu.machine.memory.readInto(address, bytes[0..if (guest64) @as(usize, 8) else 4], false);
    return std.mem.readInt(u64, &bytes, .little);
}
