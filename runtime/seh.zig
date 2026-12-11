//! Language scopes and nonlocal transfers use the same guest callback executor.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const Context = @import("context.zig").Context;
const ex = @import("exceptions.zig");
const uw = @import("unwind.zig");

pub fn restoreContext(bridge: anytype, machine: *vm.Context, address: u64, record: u64) v.Error!u64 {
    var context = try Context.read(machine, bridge.guest64, address);
    if (record != 0) {
        const code = try uw.read(u32, machine, record);
        const information: u64 = if (bridge.guest64) 32 else 20;
        const count = try uw.read(u32, machine, record + if (bridge.guest64) @as(u64, 24) else 16);
        if (code == 0x80000026) {
            if (count < 1 or !bridge.guest64) return error.Capability;
            const buffer = try ex.pointer(machine, true, record + information);
            const registers = [_]usize{ 3, 4, 5, 6, 7, 12, 13, 14, 15 };
            for (registers, 0..) |register, index| context.setReg(register, try uw.read(u64, machine, buffer + 8 + index * 8));
            context.setPc(try uw.read(u64, machine, buffer + 80));
            context.put(u32, 52, try uw.read(u32, machine, buffer + 88));
            context.put(u16, 256, try uw.read(u16, machine, buffer + 92));
            for (6..16) |index| context.put(u128, 416 + index * 16, try uw.read(u128, machine, buffer + 96 + (index - 6) * 16));
        } else if (code == 0x80000029) {
            if (count < 1) return error.Capability;
            const callback = try ex.pointer(machine, bridge.guest64, record + information);
            context.setPc(try bridge.runCallback(callback, &.{record}, &.{0}));
        }
    }
    return ex.transfer(bridge, machine, &context, null);
}

pub fn jumpSave(bridge: anytype, machine: *vm.Context, buffer: u64, frame: u64, extended: bool) v.Error!u64 {
    const context = try ex.captureCaller(machine, bridge.guest64, 0);
    if (bridge.guest64) {
        try uw.write(u64, machine, buffer, frame);
        const registers = [_]usize{ 3, 4, 5, 6, 7, 12, 13, 14, 15 };
        for (registers, 0..) |register, index| try uw.write(u64, machine, buffer + 8 + index * 8, context.reg(register));
        try uw.write(u64, machine, buffer + 80, context.pc());
        try uw.write(u32, machine, buffer + 88, context.get(u32, 52));
        try uw.write(u16, machine, buffer + 92, context.get(u16, 256));
        for (6..16) |index| try uw.write(u128, machine, buffer + 96 + (index - 6) * 16, context.get(u128, 416 + index * 16));
    } else {
        const registers = [_]usize{ 5, 3, 7, 6, 4 };
        for (registers, 0..) |register, index| try uw.write(u32, machine, buffer + index * 4, @truncate(context.reg(register)));
        try uw.write(u32, machine, buffer + 20, @truncate(context.pc()));
        const registration = try ex.pointer(machine, false, bridge.thread_base);
        try uw.write(u32, machine, buffer + 24, @intCast(registration));
        const level: u32 = if (registration == 0xffffffff) 0xffffffff else try uw.read(u32, machine, registration + 12);
        try uw.write(u32, machine, buffer + 28, level);
        if (extended) {
            // _setjmp3's variadic unwind data is counted by its second argument.
            try uw.write(u32, machine, buffer + 32, 0x56433230);
            const stack = try machine.scalarRegister("rsp");
            const count = @min(frame, 8);
            try uw.write(u32, machine, buffer + 36, if (count > 0) try uw.read(u32, machine, stack + 12) else 0);
            if (count > 1) try uw.write(u32, machine, buffer + 28, try uw.read(u32, machine, stack + 16));
            for (0..6) |index| try uw.write(u32, machine, buffer + 40 + index * 4, if (index + 2 < count) try uw.read(u32, machine, stack + 20 + index * 4) else 0);
        }
    }
    try bridge.saveJump(buffer);
    return 0;
}

pub fn jumpRestore(bridge: anytype, machine: *vm.Context, buffer: u64, value: u32) v.Error!u64 {
    var context = try Context.capture(machine, bridge.guest64);
    // An x86 jump buffer has no floating state. Preserve effects of cleanup
    // callbacks instead of restoring the pre-unwind floating snapshot.
    if (!bridge.guest64) context.setFlags(context.flags() & ~@as(u32, 0x28));
    if (bridge.guest64) {
        const registers = [_]usize{ 3, 4, 5, 6, 7, 12, 13, 14, 15 };
        for (registers, 0..) |register, index| context.setReg(register, try uw.read(u64, machine, buffer + 8 + index * 8));
        context.setPc(try uw.read(u64, machine, buffer + 80));
        context.put(u32, 52, try uw.read(u32, machine, buffer + 88));
        context.put(u16, 256, try uw.read(u16, machine, buffer + 92));
        for (6..16) |index| context.put(u128, 416 + index * 16, try uw.read(u128, machine, buffer + 96 + (index - 6) * 16));
        // A nonzero Frame requests language cleanup before restoring the buffer.
        const frame = try uw.read(u64, machine, buffer);
        if (frame != 0) _ = try unwindFrames(bridge, machine, frame, context.pc(), .{ .code = 0x80000026 }, value);
    } else {
        const registers = [_]usize{ 5, 3, 7, 6, 4 };
        for (registers, 0..) |register, index| context.setReg(register, try uw.read(u32, machine, buffer + index * 4));
        context.setPc(try uw.read(u32, machine, buffer + 20));
        const registration = try uw.read(u32, machine, buffer + 24);
        _ = try unwindFrames(bridge, machine, registration, context.pc(), .{ .code = 0x80000026 }, value);
        if (registration != 0xffffffff) {
            const cookie = try uw.read(u32, machine, buffer + 32);
            const unwind_function = try uw.read(u32, machine, buffer + 36);
            if (cookie == 0x56433230 and unwind_function != 0) {
                _ = try bridge.runCallbackConvention(unwind_function, &.{buffer}, &.{0}, true, null);
            } else {
                try localUnwind(bridge, machine, registration, try uw.read(u32, machine, buffer + 28), null);
            }
        }
        try ex.putPointer(machine, false, bridge.thread_base, registration);
    }
    context.setReg(0, if (value == 0) 1 else value);
    return ex.transfer(bridge, machine, &context, bridge.jumpDepth(buffer));
}

pub fn recordAt(machine: *vm.Context, guest64: bool, address: u64) v.Error!ex.Record {
    if (address == 0) return .{ .code = 0xc0000027 };
    return .{ .code = try uw.read(u32, machine, address), .flags = try uw.read(u32, machine, address + 4), .address = try ex.pointer(machine, guest64, address + 8 + if (guest64) @as(u64, 8) else 4) };
}

pub fn unwindTo(bridge: anytype, machine: *vm.Context, target: u64, ip: u64, record_address: u64, value: u64) v.Error!u64 {
    var context = try unwindFrames(bridge, machine, target, ip, try recordAt(machine, bridge.guest64, record_address), value);
    if (ip != 0) context.setPc(ip);
    context.setReg(0, value);
    return ex.transfer(bridge, machine, &context, bridge.dispatch_owner);
}

pub fn unwindApi(bridge: anytype, machine: *vm.Context, args: []const u64, extended: bool) v.Error!u64 {
    const origin = try ex.captureCaller(machine, bridge.guest64, 16);
    const previous = bridge.dispatch_origin;
    bridge.dispatch_origin = &origin;
    defer bridge.dispatch_origin = previous;
    var context = try unwindFrames(bridge, machine, args[0], args[1], try recordAt(machine, bridge.guest64, args[2]), args[3]);
    if (args[1] != 0) context.setPc(args[1]);
    context.setReg(0, args[3]);
    if (extended and args[4] != 0) try context.write(machine, args[4]);
    return ex.transfer(bridge, machine, &context, null);
}

pub fn unwindFrames(bridge: anytype, machine: *vm.Context, target: u64, ip: u64, record_: ex.Record, value: u64) v.Error!Context {
    var context = if (bridge.dispatch_origin) |origin| origin.* else try ex.captureCaller(machine, bridge.guest64, if (bridge.guest64) @as(u64, 0) else 16);
    context.setReg(0, value);
    const scratch = (std.math.sub(u64, try machine.scalarRegister("rsp"), 3072) catch return error.MemoryFault) & ~@as(u64, 15);
    const record = scratch + 1232;
    const dispatcher = scratch + 1408;
    const previous_stack = try machine.scalarRegister("rsp");
    try machine.setScalarRegister("rsp", scratch - 128);
    defer if (bridge.transfer_depth == null) {
        machine.setScalarRegister("rsp", previous_stack) catch @panic("Cannot restore unwind stack");
    };
    var descriptor = record_;
    descriptor.flags |= if (target == 0) @as(u32, 6) else 2;
    if (!bridge.guest64) {
        var frame = try ex.pointer(machine, false, bridge.thread_base);
        for (0..65536) |_| {
            if (frame == target or frame == 0xffffffff) return context;
            if (target != 0 and frame > target) return error.Capability;
            try descriptor.write(machine, false, record);
            try context.write(machine, scratch);
            const next = try ex.pointer(machine, false, frame);
            const handler = try ex.pointer(machine, false, frame + 4);
            const disposition = try bridge.runCallbackConvention(handler, &.{ record, frame, scratch, dispatcher }, &.{ 0, 0, 0, 0 }, false, null);
            if (disposition != 1) return error.Capability;
            if (next != 0xffffffff and next <= frame) return error.Capability;
            frame = next;
            try ex.putPointer(machine, false, bridge.thread_base, frame);
        }
    } else {
        for (0..65536) |_| {
            // A synthetic callback return has no guest unwind record. Resume
            // the suspended API caller before walking its language scopes.
            for (0..bridge.callback_depth) |index| {
                if (context.pc() == bridge.callback_continuations[index]) {
                    context = bridge.callback_origins[index];
                    context.setReg(0, value);
                    break;
                }
            }
            const pc = context.pc();
            const stack = context.stack();
            const function = try uw.find(machine, bridge.currentRegistry(), pc);
            var next = context;
            const recovered = try uw.virtual(machine, function, pc, &next, 2);
            if (target != 0 and recovered.frame > target) return error.Capability;
            if (recovered.handler != 0) {
                descriptor.flags = (descriptor.flags & ~@as(u32, 0x20)) | if (recovered.frame == target) @as(u32, 0x20) else 0;
                try descriptor.write(machine, true, record);
                try context.write(machine, scratch);
                const entry = function orelse return error.InvalidModel;
                const fields = [_]u64{ pc, entry.image.base, entry.address, recovered.frame, ip, scratch, recovered.handler, recovered.data, 0, 0 };
                for (fields, 0..) |field, index| try uw.write(u64, machine, dispatcher + index * 8, field);
                const disposition = try bridge.runCallback(recovered.handler, &.{ record, recovered.frame, scratch, dispatcher }, &.{ 0, 0, 0, 0 });
                if (disposition != 1) return error.Capability;
            }
            if (recovered.frame == target) return context;
            if (next.stack() <= stack) return error.Capability;
            context = next;
            if (context.pc() == 0) {
                if (target != 0) return error.Capability;
                return context;
            }
        }
    }
    return error.Limit;
}

pub fn specific(bridge: anytype, machine: *vm.Context, args: []const u64) v.Error!u64 {
    if (!bridge.guest64) return error.Capability;
    const flags = try uw.read(u32, machine, args[0] + 4);
    const pc = try uw.read(u64, machine, args[3]);
    const base = try uw.read(u64, machine, args[3] + 8);
    const target = try uw.read(u64, machine, args[3] + 32);
    const table = try uw.read(u64, machine, args[3] + 56);
    const count = try uw.read(u32, machine, table);
    if (count > 1_000_000 or pc < base) return error.Capability;
    const first = try uw.read(u32, machine, args[3] + 72);
    var index = first;
    while (index < count) : (index += 1) {
        const entry = table + 4 + @as(u64, index) * 16;
        const begin = try uw.read(u32, machine, entry);
        const end = try uw.read(u32, machine, entry + 4);
        const handler = try uw.read(u32, machine, entry + 8);
        const jump = try uw.read(u32, machine, entry + 12);
        if (pc - base < begin or pc - base >= end) continue;
        if (flags & 6 != 0) {
            if (jump != 0) continue;
            if (flags & 0x20 != 0 and target >= base + begin and target < base + end) return 1;
            try uw.write(u32, machine, args[3] + 72, index + 1);
            _ = try bridge.runCallback(base + handler, &.{ 1, args[1] }, &.{ 0, 0 });
        } else if (jump != 0) {
            var filter: i32 = 1;
            if (handler != 1) {
                const pointers = (try machine.scalarRegister("rsp") - 64) & ~@as(u64, 15);
                try uw.write(u64, machine, pointers, args[0]);
                try uw.write(u64, machine, pointers + 8, args[2]);
                const previous_stack = try machine.scalarRegister("rsp");
                try machine.setScalarRegister("rsp", pointers);
                const result = try bridge.runCallback(base + handler, &.{ pointers, args[1] }, &.{ 0, 0 });
                try machine.setScalarRegister("rsp", previous_stack);
                filter = @bitCast(@as(u32, @truncate(result)));
            }
            if (filter < 0) return 0;
            if (filter > 0) return unwindTo(bridge, machine, args[1], base + jump, args[0], try uw.read(u32, machine, args[0]));
        }
    }
    return 1;
}

pub fn localUnwind(bridge: anytype, machine: *vm.Context, frame: u64, target: u32, cookie: ?u64) v.Error!void {
    var table = try uw.read(u32, machine, frame + 8);
    const sentinel: u32 = if (cookie != null) 0xfffffffe else 0xffffffff;
    if (cookie) |value| {
        table ^= try uw.read(u32, machine, value);
        table = std.math.add(u32, table, 16) catch return error.Capability;
    }
    for (0..65536) |_| {
        const level = try uw.read(u32, machine, frame + 12);
        if (level == sentinel or level == target) return;
        if (level > 65535) return error.Capability;
        const scope = @as(u64, table) + level * @as(u64, 12);
        const previous = try uw.read(u32, machine, scope);
        const filter = try uw.read(u32, machine, scope + 4);
        const handler = try uw.read(u32, machine, scope + 8);
        try uw.write(u32, machine, frame + 12, previous);
        if (filter == 0) _ = try bridge.runCallbackConvention(handler, &.{}, &.{}, false, frame + 16);
    }
    return error.Limit;
}

pub fn handler4(bridge: anytype, machine: *vm.Context, args: []const u64) v.Error!u64 {
    if (bridge.guest64) return error.Capability;
    const frame = args[3];
    const cookie = try uw.read(u32, machine, args[0]);
    const table = (try uw.read(u32, machine, frame + 8)) ^ cookie;
    try checkCookies(bridge, machine, frame + 16, table, args[1]);
    const result = scopedHandler(bridge, machine, args[2], frame, args[4], table + 16, 0xfffffffe, args[0]) catch |failure| {
        if (failure == error.ContextTransfer) try checkCookies(bridge, machine, frame + 16, table, args[1]);
        return failure;
    };
    try checkCookies(bridge, machine, frame + 16, table, args[1]);
    return result;
}

pub fn handler3(bridge: anytype, machine: *vm.Context, args: []const u64) v.Error!u64 {
    if (bridge.guest64) return error.Capability;
    return scopedHandler(bridge, machine, args[0], args[1], args[2], try uw.read(u32, machine, args[1] + 8), 0xffffffff, null);
}

fn scopedHandler(bridge: anytype, machine: *vm.Context, record: u64, frame: u64, context_record: u64, table: u64, sentinel: u32, cookie_address: ?u64) v.Error!u64 {
    const flags = try uw.read(u32, machine, record + 4);
    if (flags & 6 != 0) {
        try localUnwind(bridge, machine, frame, sentinel, cookie_address);
        return 1;
    }
    const pointers = try machine.scalarRegister("rsp") - 64;
    try ex.putPointer(machine, false, pointers, record);
    try ex.putPointer(machine, false, pointers + 4, context_record);
    try ex.putPointer(machine, false, frame - 4, pointers);
    var level = try uw.read(u32, machine, frame + 12);
    for (0..65536) |_| {
        if (level == sentinel) return 1;
        if (level > 65535) return error.Capability;
        const scope = table + level * @as(u64, 12);
        const filter = try uw.read(u32, machine, scope + 4);
        if (filter != 0) {
            const result: i32 = @bitCast(@as(u32, @truncate(try bridge.runCallbackConvention(filter, &.{pointers}, &.{0}, false, frame + 16))));
            if (result < 0) return 0;
            if (result > 0) {
                _ = try unwindFrames(bridge, machine, frame, 0, try recordAt(machine, false, record), 0);
                try localUnwind(bridge, machine, frame, level, cookie_address);
                try uw.write(u32, machine, frame + 12, try uw.read(u32, machine, scope));
                var context = try Context.read(machine, false, context_record);
                context.setReg(5, frame + 16);
                context.setStack(try uw.read(u32, machine, frame - 8));
                context.setPc(try uw.read(u32, machine, scope + 8));
                return ex.transfer(bridge, machine, &context, bridge.dispatch_owner);
            }
        }
        level = try uw.read(u32, machine, scope);
    }
    return error.Limit;
}

fn checkCookies(bridge: anytype, machine: *vm.Context, frame: u64, table: u64, check: u64) v.Error!void {
    for (0..2) |index| {
        const offset = try uw.read(u32, machine, table + index * 8);
        if (index == 0 and offset == 0xfffffffe) continue;
        const xor_offset = try uw.read(u32, machine, table + index * 8 + 4);
        const cookie_location = @as(u32, @truncate(frame)) +% offset;
        const xor_location = @as(u32, @truncate(frame)) +% xor_offset;
        const checked = (try uw.read(u32, machine, cookie_location)) ^ xor_location;
        const previous = try machine.scalarRegister("rcx");
        try machine.setScalarRegister("rcx", checked);
        _ = try bridge.runCallbackConvention(check, &.{}, &.{}, false, null);
        try machine.setScalarRegister("rcx", previous);
    }
}
