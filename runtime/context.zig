//! Windows CONTEXT records encode the guest ISA, independently of Wasm pointers.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;

pub const integer_names = [_][]const u8{ "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15" };
const offsets32 = [_]usize{ 176, 172, 168, 164, 196, 180, 160, 156 };

pub const Context = struct {
    guest64: bool,
    bytes: [1232]u8 = @splat(0),

    pub fn size(self: Context) usize {
        return if (self.guest64) 1232 else 716;
    }
    pub fn flags(self: *const Context) u32 {
        return self.get(u32, if (self.guest64) 48 else 0);
    }
    pub fn setFlags(self: *Context, flags_: u32) void {
        self.put(u32, if (self.guest64) 48 else 0, flags_);
    }
    pub fn pc(self: *const Context) u64 {
        return if (self.guest64) self.get(u64, 248) else self.get(u32, 184);
    }
    pub fn setPc(self: *Context, value: u64) void {
        if (self.guest64) self.put(u64, 248, value) else self.put(u32, 184, @truncate(value));
    }
    pub fn reg(self: *const Context, index: usize) u64 {
        return if (self.guest64) self.get(u64, 120 + index * 8) else self.get(u32, offsets32[index]);
    }
    pub fn setReg(self: *Context, index: usize, value: u64) void {
        if (self.guest64) self.put(u64, 120 + index * 8, value) else self.put(u32, offsets32[index], @truncate(value));
    }
    pub fn stack(self: *const Context) u64 {
        return self.reg(4);
    }
    pub fn setStack(self: *Context, value: u64) void {
        self.setReg(4, value);
    }

    pub fn get(self: *const Context, comptime T: type, offset: usize) T {
        return std.mem.readInt(T, self.bytes[offset..][0..@sizeOf(T)], .little);
    }
    pub fn put(self: *Context, comptime T: type, offset: usize, value: T) void {
        std.mem.writeInt(T, self.bytes[offset..][0..@sizeOf(T)], value, .little);
    }

    pub fn capture(machine: *vm.Context, guest64: bool) v.Error!Context {
        var result: Context = .{ .guest64 = guest64 };
        result.setFlags(if (guest64) 0x10000b else 0x10007);
        for (integer_names[0..if (guest64) @as(usize, 16) else 8], 0..) |name, index| result.setReg(index, try machine.scalarRegister(name));
        result.setPc(try machine.scalarRegister("rip"));
        result.put(u32, if (guest64) 68 else 192, @truncate(try machine.scalarRegister("rflags")));
        const segments = @field(machine.state, vm.registers.seg_visibles);
        const segment_offsets64 = [_]usize{ 60, 56, 66, 58, 62, 64 }; // ES, CS, SS, DS, FS, GS
        const segment_offsets32 = [_]usize{ 148, 188, 200, 152, 144, 140 };
        for (segments, 0..) |selector, index| {
            if (guest64) result.put(u16, segment_offsets64[index], selector) else result.put(u32, segment_offsets32[index], selector);
        }
        if (guest64) {
            const vectors = @field(machine.state, vm.registers.zmms);
            for (0..16) |index| result.put(u128, 416 + index * 16, @truncate(vectors[index]));
            result.put(u32, 52, 0x1f80);
            result.put(u32, 280, 0x1f80);
            result.put(u16, 256, 0x27f);
        }
        return result;
    }

    pub fn read(machine: *vm.Context, guest64: bool, address: u64) v.Error!Context {
        const result = try readRaw(machine, guest64, address);
        const arch: u32 = if (guest64) 0x100000 else 0x10000;
        if (result.flags() & 0x00ff0000 != arch) return error.Capability;
        return result;
    }

    pub fn readRaw(machine: *vm.Context, guest64: bool, address: u64) v.Error!Context {
        var result: Context = .{ .guest64 = guest64 };
        try machine.memory.readInto(address, result.bytes[0..result.size()], false);
        return result;
    }

    pub fn write(self: *const Context, machine: *vm.Context, address: u64) v.Error!void {
        try machine.memory.write(address, self.bytes[0..self.size()]);
    }

    pub fn apply(self: *const Context, machine: *vm.Context) v.Error!void {
        const flags_ = self.flags();
        if (flags_ & 2 != 0) {
            for (integer_names[0..if (self.guest64) @as(usize, 16) else 8], 0..) |name, index| {
                if (index == 4) continue;
                try machine.setScalarRegister(name, self.reg(index));
            }
        }
        if (flags_ & 1 != 0) {
            try machine.setScalarRegister("rsp", self.stack());
            try machine.setScalarRegister("rip", self.pc());
            try machine.setScalarRegister("rflags", self.get(u32, if (self.guest64) 68 else 192));
            if (!self.guest64) try machine.setScalarRegister("rbp", self.reg(5));
        }
        if (self.guest64 and flags_ & 8 != 0) {
            for (0..16) |index| {
                const old = @field(machine.state, vm.registers.zmms)[index];
                @field(machine.state, vm.registers.zmms)[index] = (old & ~@as(@TypeOf(old), std.math.maxInt(u128))) | self.get(u128, 416 + index * 16);
            }
        }
        // Clear only the model's pending fault; application state comes from the record.
        @field(machine.state, "g4") = false;
        machine.memory.fault = null;
        try v.commit(machine, false);
    }
};
