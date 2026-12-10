//! PE32+ table-driven stack recovery reads guest records through checked memory.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const lookup = @import("lookup.zig");
const Context = @import("context.zig").Context;

pub const Function = struct { image: lookup.Module, address: u64, begin: u32, end: u32, unwind: u32 };
pub const Result = struct {
    frame: u64,
    handler: u64 = 0,
    data: u64 = 0,
    integer_slots: [16]u64 = @splat(0),
    vector_slots: [16]u64 = @splat(0),
};

pub fn read(comptime T: type, machine: *vm.Context, address: u64) v.Error!T {
    var bytes: [@sizeOf(T)]u8 = undefined;
    try machine.memory.readInto(address, &bytes, false);
    return std.mem.readInt(T, &bytes, .little);
}
pub fn write(comptime T: type, machine: *vm.Context, address: u64, value: T) v.Error!void {
    var bytes: [@sizeOf(T)]u8 = undefined;
    std.mem.writeInt(T, &bytes, value, .little);
    try machine.memory.write(address, &bytes);
}
pub fn imageRead(comptime T: type, machine: *vm.Context, image: lookup.Module, rva: u64) v.Error!T {
    if (rva > image.bytes or @sizeOf(T) > image.bytes - rva) return error.Capability;
    return read(T, machine, image.base + rva);
}
pub fn functionAt(machine: *vm.Context, image: lookup.Module, rva: u64) v.Error!Function {
    const begin = try imageRead(u32, machine, image, rva);
    const end = try imageRead(u32, machine, image, rva + 4);
    const unwind = try imageRead(u32, machine, image, rva + 8);
    if (begin >= end or end > image.bytes) return error.Capability;
    _ = try imageRead(u8, machine, image, unwind & ~@as(u32, 1));
    return .{ .image = image, .address = image.base + rva, .begin = begin, .end = end, .unwind = unwind };
}

pub fn find(machine: *vm.Context, registry: lookup.Registry, pc: u64) v.Error!?Function {
    for (registry.modules) |image| {
        if (image.sdk or pc < image.base or pc - image.base >= image.bytes) continue;
        const pe = try imageRead(u32, machine, image, 0x3c);
        const optional: u64 = @as(u64, pe) + 24;
        if (try imageRead(u16, machine, image, optional) != 0x20b) return error.Capability;
        if (try imageRead(u32, machine, image, optional + 108) <= 3) return null;
        const rva = try imageRead(u32, machine, image, optional + 112 + 3 * 8);
        const bytes = try imageRead(u32, machine, image, optional + 116 + 3 * 8);
        if (bytes % 12 != 0 or bytes / 12 > 1_000_000) return error.Capability;
        var first: usize = 0;
        var last: usize = bytes / 12;
        while (first < last) {
            const middle = first + (last - first) / 2;
            var function = try functionAt(machine, image, @as(u64, rva) + middle * 12);
            if (pc - image.base < function.begin) {
                last = middle;
                continue;
            }
            if (pc - image.base >= function.end) {
                first = middle + 1;
                continue;
            }
            for (0..256) |_| {
                if (function.unwind & 1 == 0) return function;
                function = try functionAt(machine, image, function.unwind & ~@as(u32, 1));
            }
            return error.Limit;
        }
        return null;
    }
    return null;
}

fn add(left: u64, right: u64) v.Error!u64 {
    return std.math.add(u64, left, right) catch error.MemoryFault;
}
fn pop(machine: *vm.Context, context: *Context) v.Error!void {
    context.setPc(try read(u64, machine, context.stack()));
    context.setStack(try add(context.stack(), 8));
}

pub fn virtual(machine: *vm.Context, original: ?Function, pc: u64, context: *Context, kind: u32) v.Error!Result {
    if (!context.guest64) return error.Capability;
    var result: Result = .{ .frame = context.stack() };
    var function = original orelse {
        try pop(machine, context);
        return result;
    };
    var chained = false;
    var machine_frame = false;
    for (0..256) |_| {
        const image = function.image;
        const info: u64 = function.unwind;
        const header = try imageRead(u8, machine, image, info);
        const version = header & 7;
        const flags = header >> 3;
        if ((version != 1 and version != 2) or flags & ~@as(u8, 7) != 0 or (flags & 4 != 0 and flags & 3 != 0)) return error.Capability;
        const prolog = try imageRead(u8, machine, image, info + 1);
        const count = try imageRead(u8, machine, image, info + 2);
        const frame = try imageRead(u8, machine, image, info + 3);
        const in_prolog = pc >= image.base + function.begin and pc - image.base - function.begin < prolog;
        const prolog_offset = if (in_prolog) pc - image.base - function.begin else std.math.maxInt(u64);
        var frame_base = context.stack();
        if (frame & 15 != 0) {
            var established = !in_prolog;
            var scan: u64 = 0;
            while (!established and scan < count) : (scan += 1) {
                const offset = try imageRead(u8, machine, image, info + 4 + scan * 2);
                const opcode = try imageRead(u8, machine, image, info + 5 + scan * 2);
                const operation = opcode & 15;
                if (operation == 3 and offset <= prolog_offset) established = true;
                scan += switch (operation) {
                    1 => if (opcode >> 4 == 0) @as(u64, 1) else 2,
                    4, 6, 8 => 1,
                    5, 9 => 2,
                    else => 0,
                };
            }
            if (established) frame_base = std.math.sub(u64, context.reg(frame & 15), (frame >> 4) * @as(u64, 16)) catch return error.Capability;
        }
        if (!chained and !in_prolog and count != 0) {
            if (try epilog(machine, function, pc, context, &result)) return result;
        }
        var index: u64 = 0;
        while (index < count) {
            const offset = try imageRead(u8, machine, image, info + 4 + index * 2);
            const opcode = try imageRead(u8, machine, image, info + 5 + index * 2);
            const operation = opcode & 15;
            const register = opcode >> 4;
            const slots: u64 = switch (operation) {
                0, 2, 3, 10 => 1,
                1 => if (register == 0) 2 else if (register == 1) 3 else return error.Capability,
                4, 8 => 2,
                5, 9 => 3,
                6 => if (version == 2) 2 else return error.Capability,
                else => return error.Capability,
            };
            if (index + slots > count) return error.Capability;
            const operand: u64 = if (slots == 3) try imageRead(u32, machine, image, info + 6 + index * 2) else if (slots == 2) try imageRead(u16, machine, image, info + 6 + index * 2) else 0;
            index += slots;
            if (offset > prolog_offset) continue;
            switch (operation) {
                0 => {
                    result.integer_slots[register] = context.stack();
                    context.setReg(register, try read(u64, machine, context.stack()));
                    context.setStack(try add(context.stack(), 8));
                },
                1 => context.setStack(try add(context.stack(), operand * if (register == 0) @as(u64, 8) else 1)),
                2 => context.setStack(try add(context.stack(), (@as(u64, register) + 1) * 8)),
                3 => {
                    context.setStack(frame_base);
                    result.frame = frame_base;
                },
                4, 5 => {
                    const location = try add(frame_base, operand * if (operation == 4) @as(u64, 8) else 1);
                    context.setReg(register, try read(u64, machine, location));
                    result.integer_slots[register] = location;
                },
                8, 9 => {
                    const location = try add(frame_base, operand * if (operation == 8) @as(u64, 16) else 1);
                    context.put(u128, 416 + @as(usize, register) * 16, try read(u128, machine, location));
                    result.vector_slots[register] = location;
                },
                6 => {},
                10 => {
                    if (register > 1 or flags & 4 != 0 or index != count) return error.Capability;
                    const stack = try add(context.stack(), @as(u64, register) * 8);
                    context.setPc(try read(u64, machine, stack));
                    context.setStack(try read(u64, machine, try add(stack, 24)));
                    machine_frame = true;
                },
                else => unreachable,
            }
        }
        const tail = info + 4 + ((@as(u64, count) + 1) & ~@as(u64, 1)) * 2;
        if (flags & 4 != 0) {
            function = try functionAt(machine, image, tail);
            chained = true;
            continue;
        }
        if (!machine_frame) try pop(machine, context);
        if (!in_prolog and flags & kind != 0) {
            const handler = try imageRead(u32, machine, image, tail);
            _ = try imageRead(u8, machine, image, handler);
            result.handler = image.base + handler;
            result.data = image.base + tail + 4;
        }
        return result;
    }
    return error.Limit;
}

fn epilog(machine: *vm.Context, function: Function, pc: u64, context: *Context, result: *Result) v.Error!bool {
    // Speculative recognition must not publish a failed instruction fetch.
    const saved_fault = machine.memory.fault;
    defer machine.memory.fault = saved_fault;
    var trial = context.*;
    var positions = result.*;
    var cursor = pc;
    var adjusting = true;
    for (0..64) |_| {
        if (cursor < function.image.base + function.begin or cursor >= function.image.base + function.end) return false;
        const opcode = read(u8, machine, cursor) catch return false;
        if ((opcode == 0x48 or opcode == 0x49) and adjusting) {
            const second = read(u8, machine, cursor + 1) catch return false;
            const third = read(u8, machine, cursor + 2) catch return false;
            if ((second == 0x83 or second == 0x81) and third == 0xc4) {
                const adjustment: i64 = if (second == 0x83) try read(i8, machine, cursor + 3) else try read(i32, machine, cursor + 3);
                if (adjustment < 0) return false;
                trial.setStack(try add(trial.stack(), @intCast(adjustment)));
                cursor += if (second == 0x83) @as(u64, 4) else 7;
                adjusting = false;
                continue;
            }
            if (second == 0x8d and third & 0x38 == 0x20 and third & 7 != 4) {
                const mode = third >> 6;
                if (mode != 1 and mode != 2) return false;
                const register: usize = (third & 7) + if (opcode == 0x49) @as(usize, 8) else 0;
                const displacement: i64 = if (mode == 1) try read(i8, machine, cursor + 3) else try read(i32, machine, cursor + 3);
                trial.setStack(trial.reg(register) +% @as(u64, @bitCast(displacement)));
                cursor += if (mode == 1) @as(u64, 4) else 7;
                adjusting = false;
                continue;
            }
        }
        const prefix = opcode == 0x41;
        const pop_opcode = if (prefix) read(u8, machine, cursor + 1) catch return false else opcode;
        if (pop_opcode >= 0x58 and pop_opcode <= 0x5f) {
            const register: usize = (pop_opcode - 0x58) + if (prefix) @as(usize, 8) else 0;
            positions.integer_slots[register] = trial.stack();
            trial.setReg(register, try read(u64, machine, trial.stack()));
            trial.setStack(try add(trial.stack(), 8));
            cursor += if (prefix) @as(u64, 2) else 1;
            adjusting = false;
            continue;
        }
        if (opcode == 0xc3 or opcode == 0xc2 or (opcode == 0xf3 and (read(u8, machine, cursor + 1) catch return false) == 0xc3)) {
            try pop(machine, &trial);
            if (opcode == 0xc2) trial.setStack(try add(trial.stack(), try read(u16, machine, cursor + 1)));
            context.* = trial;
            result.* = positions;
            return true;
        }
        if (opcode == 0xe9 or opcode == 0xeb) {
            const displacement: i64 = if (opcode == 0xeb) try read(i8, machine, cursor + 1) else try read(i32, machine, cursor + 1);
            const target = (cursor + if (opcode == 0xeb) @as(u64, 2) else 5) +% @as(u64, @bitCast(displacement));
            if (target >= function.image.base + function.begin and target < function.image.base + function.end) return false;
            try pop(machine, &trial);
            context.* = trial;
            result.* = positions;
            return true;
        }
        if (opcode == 0xff and (try read(u8, machine, cursor + 1)) & 0xf8 == 0x20) {
            try pop(machine, &trial);
            context.* = trial;
            result.* = positions;
            return true;
        }
        return false;
    }
    return false;
}
