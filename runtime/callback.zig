//! Guest callback frames suspend an API call without nesting the host executor.
const std = @import("std");
const vm = @import("machine.zig");
const v = vm.values;
const abi = @import("abi.zig");

pub const Frame = struct {
    saved: vm.Machine.Checkpoint,
    continuation: u64,
    return_stack: u64,

    pub fn begin(machine: *vm.Machine, guest64: bool, continuation: u64, target: u64, arguments: []const u64) v.Error!Frame {
        std.debug.assert(arguments.len <= 4);
        var saved = try machine.checkpoint();
        errdefer saved.deinit();
        var temporary = std.heap.ArenaAllocator.init(machine.allocator);
        defer temporary.deinit();
        const allocator = temporary.allocator();
        const caller_stack = try abi.register(machine, "rsp");
        const aligned = caller_stack & ~@as(u64, 15);
        const reserved: u64 = 64 + if (guest64) @as(u64, 40) else (arguments.len + 1) * 4;
        const stack = std.math.sub(u64, aligned, reserved) catch return error.MemoryFault;
        if (!guest64 and (continuation > std.math.maxInt(u32) or target > std.math.maxInt(u32))) return error.Capability;
        try pointer(machine, guest64, stack, continuation);
        const registers = [_][]const u8{ "rcx", "rdx", "r8", "r9" };
        for (arguments, 0..) |argument, index| {
            if (guest64) try abi.setRegister(allocator, machine, registers[index], argument) else try pointer(machine, false, stack + 4 + index * 4, argument);
        }
        try abi.setRegister(allocator, machine, "rsp", stack);
        try abi.setRegister(allocator, machine, "rip", target);
        return .{ .saved = saved, .continuation = continuation, .return_stack = stack + if (guest64) @as(u64, 8) else (arguments.len + 1) * 4 };
    }

    pub fn complete(self: *Frame, machine: *vm.Machine) v.Error!u64 {
        if (try abi.register(machine, "rip") != self.continuation) return error.InvalidModel;
        if (try abi.register(machine, "rsp") != self.return_stack) return error.Capability;
        const result = try abi.register(machine, "rax");
        try machine.restoreCheckpoint(&self.saved);
        return result;
    }

    pub fn deinit(self: *Frame) void {
        self.saved.deinit();
    }
};

fn pointer(machine: *vm.Machine, guest64: bool, address: u64, value: u64) v.Error!void {
    if (!guest64 and value > std.math.maxInt(u32)) return error.Capability;
    var bytes: [8]u8 = undefined;
    std.mem.writeInt(u64, &bytes, value, .little);
    try machine.memory.write(address, bytes[0..if (guest64) @as(usize, 8) else 4]);
}
