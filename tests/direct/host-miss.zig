const std = @import("std");
const model = @import("semantics.zig");
const translation = @import("translation.zig");
comptime {
    _ = @import("translation-exports.zig");
}
var last_status: u32 = 0;
export fn status() u32 {
    return last_status;
}

export fn run(initial: u64, immediate: i32, offset: u32) u64 {
    last_status = 0;
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    model.initialize(&ctx) catch return 0;
    @field(ctx.state, model.registers.rax) = initial;
    @field(ctx.state, model.registers.rip) = 0x40000000 + offset;
    const flags = &@field(ctx.state, model.registers.rflags);
    @field(flags, std.meta.fields(@TypeOf(flags.*))[0].name) = 2;
    const code = [_]u8{ 0x48, 0x83, if (immediate < 0) 0xe8 else 0xc0, @intCast(@abs(immediate)) };
    ctx.memory.map(0x40000000, &code, .read_execute) catch return 0;
    translation.resolve(&ctx, 0x40000000 + offset) catch |failure| {
        last_status = @intFromError(failure);
        return 0;
    };
    model.rt.commit(&ctx, false) catch return 0;
    return @field(ctx.state, model.registers.rax);
}

export fn wani_main() u32 {
    for ([_]u64{ 0, 0x7fffffffffffffff, 0xfffffffffffffff9, 0xffffffffffffffff }) |value| {
        if (run(value, 7, 0) != value +% 7 or last_status != 0) return 101;
        if (run(value, -3, 0) != value -% 3 or last_status != 0) return 102;
        if (run(value, -3, 1) != @as(u32, @truncate(value)) -% 3 or last_status != 0) return 103;
    }
    if (run_fault() != 1) return 104;
    if (run32(0x123400000004) != 3) return 105;
    if (run(4, 7, 0) != 11) return 106;
    if (run_block(0xfffffffffffffff9) != 9) return 107;
    if (run_fninit() != 1) return 108;
    return 13;
}

export fn run_fninit() u32 {
    var cpu = @import("x86.zig").X86.init(std.heap.wasm_allocator) catch return 0;
    defer cpu.deinit();
    const base = 0x50001000;
    cpu.configure("rip", base) catch return 0;
    cpu.machine.memory.map(base, &.{ 0xdb, 0xe3, 0x9b, 0xd9, 0x38, 0xd9, 0x68, 2, 0xd9, 0x78, 4, 0x90 }, .read_execute) catch return 0;
    cpu.machine.memory.map(base + 0x1000, &.{ 0x91, 0x37, 0x7f, 0x06, 0x91, 0x37 }, .read_write) catch return 0;
    cpu.configure("rax", base + 0x1000) catch return 0;
    cpu.machine.floating = .{ .x87_control = 0xa7f, .x87_status = 0x21, .mxcsr = 0x5f91 };
    var saved = cpu.machine.checkpoint() catch return 0;
    defer saved.deinit();
    cpu.step() catch return 0;
    if ((cpu.pc() catch return 0) != base + 2) return 0;
    // Returning from a callback restores integer registers and retains FNINIT.
    cpu.machine.restoreCheckpoint(&saved) catch return 0;
    cpu.configure("rip", base + 2) catch return 0;
    cpu.runUntil(base + 12, 6) catch return 0;
    var words: [6]u8 = undefined;
    cpu.machine.memory.readInto(base + 0x1000, &words, false) catch return 0;
    const state = cpu.machine.floating;
    return @intFromBool(state.x87_control == 0x67f and state.x87_status == 0 and state.mxcsr == 0x5f91 and
        std.mem.eql(u8, &words, &.{ 0x7f, 0x03, 0x7f, 0x06, 0x7f, 0x06 }));
}

export fn run32(initial: u64) u64 {
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    model.initialize(&ctx) catch return 0;
    @field(ctx.state, model.registers.rax) = initial;
    @field(ctx.state, model.registers.rip) = 0x40000000;
    @field(ctx.state, model.registers.ctrs)[0] = 0;
    @field(ctx.state, model.registers.seg_hidden_attrs) = @splat(0xcf3);
    @field(ctx.state, model.registers.seg_hidden_attrs)[1] = 0xcfb;
    @field(ctx.state, model.registers.seg_visibles) = @splat(0x23);
    @field(ctx.state, model.registers.seg_hidden_limits) = @splat(0xffffffff);
    // The same 0x48 byte is an opcode in this flat 32-bit profile.
    ctx.memory.map(0x40000000, &.{ 0x48, 0x83, 0xc0, 7 }, .read_execute) catch return 0;
    translation.resolve(&ctx, 0x40000000) catch return 0;
    model.rt.commit(&ctx, false) catch return 0;
    return @field(ctx.state, model.registers.rax);
}

export fn run_fault() u32 {
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    model.initialize(&ctx) catch return 0;
    @field(ctx.state, model.registers.rax) = 0x8123456789abcdef;
    @field(ctx.state, model.registers.rbx) = 0xdeadbeef;
    @field(ctx.state, model.registers.rip) = 0x40000000;
    ctx.memory.map(0x40000000, &.{ 0x48, 0x8b, 0x03 }, .read_execute) catch return 0;
    translation.resolve(&ctx, 0x40000000) catch |failure| {
        const fault = ctx.memory.fault orelse return 0;
        return @intFromBool(failure == error.MemoryFault and fault.address == 0xdeadbeef and
            fault.access == .read and @field(ctx.state, model.registers.rax) == 0x8123456789abcdef);
    };
    return 0;
}

export fn run_block(initial: u64) u64 {
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    model.initialize(&ctx) catch return 0;
    @field(ctx.state, model.registers.rax) = initial;
    @field(ctx.state, model.registers.rip) = 0x50000000;
    const flags = &@field(ctx.state, model.registers.rflags);
    @field(flags, std.meta.fields(@TypeOf(flags.*))[0].name) = 2;
    // An incomplete instruction after the executed block must not fault discovery.
    ctx.memory.map(0x50000000, &.{ 0x48, 0x83, 0xc0, 7, 0x48, 0x83, 0xc0, 11, 0x48, 0x83, 0xe8, 3, 0x48, 0x83, 0xc0, 1, 0x0f }, .read_execute) catch return 0;
    var count: usize = 0;
    while (@field(ctx.state, model.registers.rip) < 0x50000010 and count < 4) : (count += 1) {
        translation.resolve(&ctx, @field(ctx.state, model.registers.rip)) catch return 0;
        model.rt.commit(&ctx, false) catch return 0;
    }
    if (ctx.memory.fault != null or ctx.events.items.len != 0 or count != 4) return 0;
    return @field(ctx.state, model.registers.rax);
}
