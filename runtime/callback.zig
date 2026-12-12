//! Guest callback frames suspend an API call without nesting the host executor.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const abi = @import("abi.zig");

// Reserve space above the callback arguments for a short-lived guest record.
pub const scratch_bytes = 64;

pub fn scratch(machine: *vm.Context) v.Error!u64 {
    const aligned = (try abi.register(machine, "rsp")) & ~@as(u64, 15);
    return std.math.sub(u64, aligned, scratch_bytes) catch return error.MemoryFault;
}

pub const Frame = struct {
    saved: vm.Context.Checkpoint,
    continuation: u64,
    return_stack: u64,

    pub fn begin(machine: *vm.Context, guest64: bool, continuation: u64, target: u64, arguments: []const u64) v.Error!Frame {
        const widths = [4]u8{ 0, 0, 0, 0 };
        std.debug.assert(arguments.len <= widths.len);
        return beginTyped(machine, guest64, continuation, target, arguments, widths[0..arguments.len]);
    }

    pub fn beginTyped(machine: *vm.Context, guest64: bool, continuation: u64, target: u64, arguments: []const u64, widths: []const u8) v.Error!Frame {
        return beginConvention(machine, guest64, continuation, target, arguments, widths, true);
    }

    pub fn beginConvention(machine: *vm.Context, guest64: bool, continuation: u64, target: u64, arguments: []const u64, widths: []const u8, callee_cleanup: bool) v.Error!Frame {
        std.debug.assert(arguments.len == widths.len and arguments.len <= 16);
        var saved = try machine.checkpoint();
        errdefer saved.deinit();
        var temporary = std.heap.ArenaAllocator.init(machine.allocator);
        defer temporary.deinit();
        const allocator = temporary.allocator();
        const top = try scratch(machine);
        var argument_bytes: u64 = 0;
        for (widths) |width| argument_bytes += if (guest64 or width == 8) 8 else 4;
        const reserved: u64 = if (guest64) std.mem.alignForward(u64, 40 + arguments.len * 8, 16) + 8 else argument_bytes + 4;
        const stack = std.math.sub(u64, top, reserved) catch return error.MemoryFault;
        if (!guest64 and (continuation > std.math.maxInt(u32) or target > std.math.maxInt(u32))) return error.Capability;
        try pointer(machine, guest64, stack, continuation);
        const registers = [_][]const u8{ "rcx", "rdx", "r8", "r9" };
        var offset: u64 = if (guest64) 40 else 4;
        for (arguments, widths, 0..) |argument, width, index| {
            if (guest64 and index < registers.len) {
                try abi.setRegister(allocator, machine, registers[index], argument);
            } else if (guest64 or width == 8) {
                var bytes: [8]u8 = undefined;
                std.mem.writeInt(u64, &bytes, argument, .little);
                try machine.memory.write(stack + offset, &bytes);
                offset += 8;
            } else {
                try pointer(machine, false, stack + offset, @as(u32, @truncate(argument)));
                offset += 4;
            }
        }
        try abi.setRegister(allocator, machine, "rsp", stack);
        try abi.setRegister(allocator, machine, "rip", target);
        return .{ .saved = saved, .continuation = continuation, .return_stack = stack + if (guest64) @as(u64, 8) else if (callee_cleanup) argument_bytes + 4 else 4 };
    }

    pub fn complete(self: *Frame, machine: *vm.Context) v.Error!u64 {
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

fn pointer(machine: *vm.Context, guest64: bool, address: u64, value: u64) v.Error!void {
    if (!guest64 and value > std.math.maxInt(u32)) return error.Capability;
    var bytes: [8]u8 = undefined;
    std.mem.writeInt(u64, &bytes, value, .little);
    try machine.memory.write(address, bytes[0..if (guest64) @as(usize, 8) else 4]);
}
