//! Dynamic TLS uses the Windows TEB layout. Module TLS has a separate vector.
//! The loader lock protects allocation and the live TEB list across machines.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const exceptions = @import("exceptions.zig");

const fixed = 64;
const expanded = 1024;
const limit = fixed + expanded;
const Result = struct {
    value: u64,
    last_error: ?u32 = null,
};
const invalid: Result = .{ .value = 0, .last_error = 87 };

pub const Process = struct {
    guest64: bool,
    used: std.StaticBitSet(limit) = .initEmpty(),
    threads: std.ArrayList(u64) = .empty,

    pub fn attach(self: *Process, allocator: v.Allocator, teb: u64) v.Error!void {
        try self.threads.append(allocator, teb);
    }

    pub fn detach(self: *Process, teb: u64) void {
        const index = std.mem.indexOfScalar(u64, self.threads.items, teb).?;
        _ = self.threads.swapRemove(index);
    }

    fn slot(self: *const Process, machine: *vm.Context, teb: u64, index: u64, create: bool) v.Error!?u64 {
        const width: usize = if (self.guest64) 8 else 4;
        if (index < fixed) {
            const offset: u64 = if (self.guest64) 0x1480 else 0xe10;
            return teb + offset + width * index;
        }
        const pointer = teb + @as(u64, if (self.guest64) 0x1780 else 0xf94);
        var base = try exceptions.pointer(machine, self.guest64, pointer);
        if (base == 0) {
            if (!create) return null;
            base = try machine.memory.allocate(expanded * width, .read_write, !self.guest64);
            try exceptions.putPointer(machine, self.guest64, pointer, base);
        }
        return std.math.add(u64, base, (index - fixed) * width) catch return error.Capability;
    }

    fn clear(self: *const Process, machine: *vm.Context, index: usize) v.Error!void {
        for (self.threads.items) |teb| {
            if (try self.slot(machine, teb, index, false)) |address|
                try exceptions.putPointer(machine, self.guest64, address, 0);
        }
    }

    pub fn allocate(self: *Process, machine: *vm.Context) v.Error!Result {
        const index = self.used.complement().findFirstSet() orelse
            return .{ .value = std.math.maxInt(u32), .last_error = 8 };
        try self.clear(machine, index);
        self.used.set(index);
        return .{ .value = index };
    }

    pub fn free(self: *Process, machine: *vm.Context, index: u64) v.Error!Result {
        if (index >= limit or !self.used.isSet(@intCast(index))) return invalid;
        try self.clear(machine, @intCast(index));
        self.used.unset(@intCast(index));
        return .{ .value = 1 };
    }

    // Windows validates the index range on get/set, even for unallocated slots.
    pub fn get(self: *const Process, machine: *vm.Context, teb: u64, index: u64) v.Error!Result {
        if (index >= limit) return invalid;
        const address = try self.slot(machine, teb, index, false);
        const value = if (address) |at| try exceptions.pointer(machine, self.guest64, at) else 0;
        return .{ .value = value, .last_error = 0 };
    }

    pub fn set(self: *const Process, machine: *vm.Context, teb: u64, index: u64, value: u64) v.Error!Result {
        if (index >= limit) return invalid;
        const address = self.slot(machine, teb, index, true) catch |failure| {
            if (failure == error.OutOfMemory) return .{ .value = 0, .last_error = 8 };
            return failure;
        };
        try exceptions.putPointer(machine, self.guest64, address.?, value);
        return .{ .value = 1 };
    }
};
