//! MSVC EH3 metadata and object lifetime stay in the guest address space.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const ex = @import("exceptions.zig");
const uw = @import("unwind.zig");
const seh = @import("seh.zig");
const Context = @import("context.zig").Context;
const lookup = @import("lookup.zig");

pub const Catch = struct { record: u64, context: u64, frame: u64, state: i32, object: u64, info: u64, base: u64, parent_context: Context, saved_stack: u64, rethrown: bool = false };
pub const Target = struct { frame: u64, state: i32 };

fn relative(machine: *vm.Context, field: u64, base: u64) v.Error!u64 {
    const value = try uw.read(u32, machine, field);
    return if (value == 0) 0 else std.math.add(u64, base, value) catch error.Capability;
}
fn imageBase(bridge: anytype, address: u64) v.Error!u64 {
    for (bridge.currentRegistry().modules) |image| if (!image.sdk and address >= image.base and address - image.base < image.bytes) return image.base;
    return error.Capability;
}

pub fn raise(bridge: anytype, machine: *vm.Context, object: u64, info: u64) v.Error!u64 {
    var values: [4]u64 = .{ 0x19930520, object, info, 0 };
    if (info == 0 and object == 0) {
        if (bridge.cpp_depth == 0) {
            bridge.exit_code = 3;
            return error.ProcessExit;
        }
        const current = &bridge.cpp_catches[bridge.cpp_depth - 1];
        current.rethrown = true;
        values[1] = current.object;
        values[2] = current.info;
        values[3] = current.base;
    } else if (bridge.guest64) values[3] = try imageBase(bridge, info);
    const caller = try ex.captureCaller(machine, bridge.guest64, 8);
    return ex.dispatch(bridge, machine, .{ .code = 0xe06d7363, .flags = 1, .address = caller.pc(), .arguments = values[0..if (bridge.guest64) @as(usize, 4) else 3] }, caller);
}

fn stateAt(machine: *vm.Context, descriptor: u64, base: u64, pc: u64) v.Error!i32 {
    const count = try uw.read(u32, machine, descriptor + 20);
    const map = try relative(machine, descriptor + 24, base);
    if (count > 1_000_000) return error.Limit;
    var state: i32 = -1;
    for (0..count) |index| {
        const point = try uw.read(u32, machine, map + index * 8);
        if (base + point > pc) break;
        state = try uw.read(i32, machine, map + index * 8 + 4);
    }
    return state;
}

fn local(bridge: anytype, machine: *vm.Context, frame: u64, descriptor: u64, base: u64, start: i32, target: i32) v.Error!void {
    const count = try uw.read(u32, machine, descriptor + 4);
    const table = try relative(machine, descriptor + 8, base);
    if (count > 65536) return error.Limit;
    var state = start;
    for (0..65536) |_| {
        if (state <= target) return;
        if (state < 0 or state >= count) return error.Capability;
        const item = table + @as(u64, @intCast(state)) * 8;
        const next = try uw.read(i32, machine, item);
        const funclet = try relative(machine, item + 4, base);
        if (next >= state) return error.Capability;
        if (bridge.guest64) {
            const help = try uw.read(i32, machine, descriptor + 28);
            try uw.write(i32, machine, signedAddress(frame, help), next);
        } else try uw.write(i32, machine, frame + 8, next);
        if (funclet != 0) {
            if (bridge.guest64) _ = try bridge.runCallbackConvention(funclet, &.{ funclet, frame }, &.{ 0, 0 }, true, null) else _ = try bridge.runCallbackConvention(funclet, &.{}, &.{}, false, frame + 12);
        }
        state = next;
    }
    return error.Limit;
}

fn signedAddress(base: u64, displacement: i32) u64 {
    return base +% @as(u64, @bitCast(@as(i64, displacement)));
}

fn adjusted(machine: *vm.Context, guest64: bool, object: u64, offsets: u64) v.Error!u64 {
    const member = try uw.read(i32, machine, offsets);
    const vbptr = try uw.read(i32, machine, offsets + 4);
    const vbindex = try uw.read(i32, machine, offsets + 8);
    var pointer = object;
    if (vbptr >= 0) {
        pointer = signedAddress(pointer, vbptr);
        const table = try ex.pointer(machine, guest64, pointer);
        pointer = signedAddress(pointer, try uw.read(i32, machine, signedAddress(table, vbindex)));
    }
    return signedAddress(pointer, member);
}

fn matchType(bridge: anytype, machine: *vm.Context, info: u64, base: u64, caught: u64, flags: u32) v.Error!?u64 {
    const table = try relative(machine, info + 12, base);
    const count = try uw.read(u32, machine, table);
    if (count > 65536) return error.Limit;
    const qualification = try uw.read(u32, machine, info);
    if ((qualification & 1 != 0 and flags & 1 == 0) or (qualification & 2 != 0 and flags & 2 == 0)) return null;
    for (0..count) |index| {
        const item = try relative(machine, table + 4 + index * 4, base);
        const typeinfo = try relative(machine, item + 4, base);
        if (caught != 0 and typeinfo != caught) {
            const offset: u64 = if (bridge.guest64) 16 else 8;
            const left = try lookup.string(&machine.memory, bridge.allocator, typeinfo + offset, 65536);
            defer bridge.allocator.free(left);
            const right = try lookup.string(&machine.memory, bridge.allocator, caught + offset, 65536);
            defer bridge.allocator.free(right);
            if (!std.mem.eql(u8, left, right)) continue;
        }
        return item;
    }
    return null;
}

fn copy(bridge: anytype, machine: *vm.Context, object: u64, destination: u64, flags: u32, type_: u64, base: u64) v.Error!void {
    const type_flags = try uw.read(u32, machine, type_);
    const source = try adjusted(machine, bridge.guest64, object, type_ + 8);
    if (flags & 8 != 0) return ex.putPointer(machine, bridge.guest64, destination, source);
    const size = try uw.read(u32, machine, type_ + 20);
    if (size > 64 * 1024 * 1024) return error.Limit;
    const constructor = try relative(machine, type_ + 24, base);
    if (type_flags & 1 == 0 and constructor != 0) {
        if (bridge.guest64) {
            _ = try bridge.runCallback(constructor, &.{ destination, source, 1 }, &.{ 0, 0, 0 });
        } else {
            const previous = try machine.scalarRegister("rcx");
            try machine.setScalarRegister("rcx", destination);
            defer machine.setScalarRegister("rcx", previous) catch @panic("Cannot restore this pointer");
            _ = try bridge.runCallbackConvention(constructor, if (type_flags & 4 != 0) &.{ source, 1 } else &.{source}, if (type_flags & 4 != 0) &.{ 0, 0 } else &.{0}, true, null);
        }
    } else {
        const bytes = try machine.memory.read(bridge.allocator, if (type_flags & 1 != 0) object else source, size, false);
        defer bridge.allocator.free(bytes);
        try machine.memory.write(destination, bytes);
        if (type_flags & 1 != 0 and size == (if (bridge.guest64) @as(u32, 8) else 4)) {
            const value = try ex.pointer(machine, bridge.guest64, destination);
            if (value != 0) try ex.putPointer(machine, bridge.guest64, destination, try adjusted(machine, bridge.guest64, value, type_ + 8));
        }
    }
}

fn destroy(bridge: anytype, machine: *vm.Context, object: u64, info: u64, base: u64) v.Error!void {
    const destructor = try relative(machine, info + 4, base);
    if (destructor == 0) return;
    if (bridge.guest64) _ = try bridge.runCallback(destructor, &.{object}, &.{0}) else {
        const previous = try machine.scalarRegister("rcx");
        try machine.setScalarRegister("rcx", object);
        defer machine.setScalarRegister("rcx", previous) catch @panic("Cannot restore destructor this pointer");
        _ = try bridge.runCallbackConvention(destructor, &.{}, &.{}, true, null);
    }
}

pub fn handler(bridge: anytype, machine: *vm.Context, args: []const u64) v.Error!u64 {
    const base = if (bridge.guest64) try uw.read(u64, machine, args[3] + 8) else 0;
    const descriptor = if (bridge.guest64) try relative(machine, try uw.read(u64, machine, args[3] + 56), base) else try machine.scalarRegister("rax");
    const magic = (try uw.read(u32, machine, descriptor)) & 0x1fffffff;
    if (magic < 0x19930520 or magic > 0x19930522) return error.Capability;
    const flags = try uw.read(u32, machine, args[0] + 4);
    const code = try uw.read(u32, machine, args[0]);
    const physical_frame = args[1];
    var frame = physical_frame;
    const pc = if (bridge.guest64) try uw.read(u64, machine, args[3]) else 0;
    var state = if (bridge.guest64) try stateAt(machine, descriptor, base, pc) else try uw.read(i32, machine, frame + 8);
    const tries = try uw.read(u32, machine, descriptor + 12);
    const blocks = try relative(machine, descriptor + 16, base);
    if (tries > 65536) return error.Limit;
    // Catch funclets have their own establisher frame. Their metadata identifies
    // the saved parent frame, which owns catch objects and unwind state.
    if (bridge.guest64) {
        const function = try uw.find(machine, bridge.currentRegistry(), pc);
        if (function) |entry| {
            for (0..tries) |index| {
                const block = blocks + index * 20;
                const last = try uw.read(i32, machine, block + 4);
                const catch_level = try uw.read(i32, machine, block + 8);
                if (state <= last or state > catch_level) continue;
                const count = try uw.read(u32, machine, block + 12);
                const catches = try relative(machine, block + 16, base);
                if (count > 65536) return error.Limit;
                for (0..count) |catch_index| {
                    const item = catches + catch_index * 20;
                    if (try relative(machine, item + 12, base) != entry.image.base + entry.begin) continue;
                    const offset = try uw.read(i32, machine, item + 16);
                    frame = try uw.read(u64, machine, signedAddress(physical_frame, offset));
                }
            }
        }
    } else for (bridge.cpp_catches[0..bridge.cpp_depth]) |caught| if (caught.frame == frame) {
        state = @max(state, caught.state);
    };
    if (flags & 6 != 0) {
        var target: i32 = -1;
        if (bridge.cpp_target) |selected| if (selected.frame == physical_frame) {
            target = selected.state;
        };
        try local(bridge, machine, frame, descriptor, base, state, target);
        return 1;
    }
    const function_flags = if (magic >= 0x19930522) try uw.read(u32, machine, descriptor + if (bridge.guest64) @as(u64, 36) else 32) else 0;
    if (code != 0xe06d7363 and function_flags & 1 != 0) return 1;
    const info_offset: u64 = if (bridge.guest64) 32 else 20;
    const width: u64 = if (bridge.guest64) 8 else 4;
    const object = if (code == 0xe06d7363) try ex.pointer(machine, bridge.guest64, args[0] + info_offset + width) else 0;
    const throw_info = if (code == 0xe06d7363) try ex.pointer(machine, bridge.guest64, args[0] + info_offset + width * 2) else 0;
    const throw_base = if (code == 0xe06d7363 and bridge.guest64) try ex.pointer(machine, true, args[0] + info_offset + width * 3) else 0;
    for (0..tries) |index| {
        const block = blocks + index * 20;
        const first = try uw.read(i32, machine, block);
        const last = try uw.read(i32, machine, block + 4);
        const catch_level = try uw.read(i32, machine, block + 8);
        if (state < first or state > last) continue;
        const count = try uw.read(u32, machine, block + 12);
        const catches = try relative(machine, block + 16, base);
        if (count > 65536) return error.Limit;
        for (0..count) |catch_index| {
            const item = catches + catch_index * if (bridge.guest64) @as(u64, 20) else 16;
            const qualifiers = try uw.read(u32, machine, item);
            const caught_type = try relative(machine, item + 4, base);
            const type_: ?u64 = if (throw_info != 0) try matchType(bridge, machine, throw_info, throw_base, caught_type, qualifiers) else null;
            if (throw_info != 0 and type_ == null) continue;
            if (throw_info == 0 and caught_type != 0) continue;
            const offset = try uw.read(i32, machine, item + 8);
            if (caught_type != 0 and offset != 0) try copy(bridge, machine, object, signedAddress(frame + if (bridge.guest64) @as(u64, 0) else 12, offset), qualifiers, type_.?, throw_base);
            const target = try relative(machine, item + 12, base);
            var saved_stack = if (bridge.guest64) @as(u64, 0) else try uw.read(u32, machine, frame - 4);
            if (!bridge.guest64) for (bridge.cpp_catches[0..bridge.cpp_depth]) |caught| if (caught.frame == frame) {
                saved_stack = caught.saved_stack;
            };
            const selected = bridge.cpp_target;
            bridge.cpp_target = .{ .frame = physical_frame, .state = first };
            defer bridge.cpp_target = selected;
            var context = try seh.unwindFrames(bridge, machine, physical_frame, pc, try seh.recordAt(machine, bridge.guest64, args[0]), 0);
            if (frame != physical_frame) {
                var parent: ?Context = null;
                for (bridge.cpp_catches[0..bridge.cpp_depth]) |caught| if (caught.frame == frame) {
                    parent = caught.parent_context;
                };
                context = parent orelse return error.Capability;
            }
            if (!bridge.guest64) try local(bridge, machine, frame, descriptor, base, state, first);
            if (!bridge.guest64) try uw.write(i32, machine, frame + 8, catch_level);
            if (bridge.cpp_depth == bridge.cpp_catches.len) return error.Limit;
            const active = bridge.cpp_depth;
            bridge.cpp_catches[active] = .{ .record = args[0], .context = args[2], .frame = frame, .state = catch_level, .object = object, .info = throw_info, .base = throw_base, .parent_context = context, .saved_stack = saved_stack };
            bridge.cpp_depth += 1;
            defer bridge.cpp_depth -= 1;
            const continuation = bridge.runCallbackConvention(target, if (bridge.guest64) &.{ target, frame } else &.{}, if (bridge.guest64) &.{ 0, 0 } else &.{}, bridge.guest64, if (bridge.guest64) null else frame + 12) catch |failure| {
                if (throw_info != 0 and !bridge.cpp_catches[active].rethrown) try destroy(bridge, machine, object, throw_info, throw_base);
                return failure;
            };
            if (throw_info != 0 and !bridge.cpp_catches[active].rethrown) try destroy(bridge, machine, object, throw_info, throw_base);
            context.setPc(continuation);
            if (!bridge.guest64) {
                try uw.write(u32, machine, frame - 4, @intCast(saved_stack));
                context.setStack(saved_stack);
                context.setReg(5, frame + 12);
            }
            return ex.transfer(bridge, machine, &context, bridge.dispatch_owner);
        }
    }
    if (function_flags & 4 != 0 and code == 0xe06d7363) {
        bridge.exit_code = 3;
        return error.ProcessExit;
    }
    return 1;
}
