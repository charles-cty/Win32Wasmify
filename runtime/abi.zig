//! Integer argument placement at Windows machine ABI boundaries.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
pub const Parameter = enum { u32, u64, pointer, handle, size };
pub const Result = enum { void, u32, u64, handle, pointer, size };

pub fn register(machine: *const vm.Context, name: []const u8) v.Error!u64 {
    return machine.scalarRegister(name);
}

pub fn arguments(allocator: v.Allocator, machine: *vm.Context, guest64: bool, parameters: []const Parameter) v.Error![]const u64 {
    const registers = [_][]const u8{ "rcx", "rdx", "r8", "r9" };
    const stack = try register(machine, "rsp");
    var offset: u64 = if (guest64) 40 else 4;
    const decoded = try allocator.alloc(u64, parameters.len);
    for (parameters, decoded, 0..) |parameter, *value, index| {
        if (guest64 and index < registers.len) {
            value.* = try register(machine, registers[index]);
        } else {
            const length: usize = if (guest64 or parameter == .u64) 8 else 4;
            const address = if (guest64) stack +% offset else @as(u64, @as(u32, @truncate(stack)) +% @as(u32, @intCast(offset)));
            const bytes = try machine.memory.read(allocator, address, length, false);
            value.* = if (length == 8) std.mem.readInt(u64, bytes[0..8], .little) else std.mem.readInt(u32, bytes[0..4], .little);
            offset += length;
        }
        if (parameter == .u32 or (!guest64 and parameter != .u64)) value.* = @as(u32, @truncate(value.*));
    }
    return decoded;
}

pub fn setRegister(allocator: v.Allocator, machine: *vm.Context, name: []const u8, value: u64) v.Error!void {
    _ = allocator;
    try machine.setScalarRegister(name, value);
}

pub fn result(allocator: v.Allocator, machine: *vm.Context, guest64: bool, kind: Result, value: u64) v.Error!void {
    switch (kind) {
        .void => {},
        .u32 => try setRegister(allocator, machine, "rax", @as(u32, @truncate(value))),
        .size => try setRegister(allocator, machine, "rax", if (guest64) value else @as(u32, @truncate(value))),
        .pointer => {
            if (!guest64 and value > std.math.maxInt(u32)) return error.Capability;
            try setRegister(allocator, machine, "rax", value);
        },
        .handle => {
            if (!guest64 and value > std.math.maxInt(u32) and value < std.math.maxInt(u64) - 5) return error.Capability;
            try setRegister(allocator, machine, "rax", if (guest64) value else @as(u32, @truncate(value)));
        },
        .u64 => {
            try setRegister(allocator, machine, "rax", if (guest64) value else @as(u32, @truncate(value)));
            if (!guest64) try setRegister(allocator, machine, "rdx", value >> 32);
        },
    }
}

pub fn handle(guest64: bool, value: u64) u64 {
    if (!guest64 and value >= std.math.maxInt(u32) - 5) return @bitCast(@as(i64, @as(i32, @bitCast(@as(u32, @truncate(value))))));
    return value;
}
