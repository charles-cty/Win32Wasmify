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
    return 13;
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

// Observe the same effects through the host-compiled module as in the IR tests.
var results: [10]u64 = undefined;

export fn probe(k: u32, pe32: bool, executable: bool) usize {
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    model.initialize(&ctx) catch return 0;
    if (pe32) {
        @field(ctx.state, model.registers.ctrs)[0] = 0;
        @field(ctx.state, model.registers.seg_hidden_attrs) = @splat(0xcf3);
        @field(ctx.state, model.registers.seg_hidden_attrs)[1] = 0xcfb;
        @field(ctx.state, model.registers.seg_visibles) = @splat(0x23);
        @field(ctx.state, model.registers.seg_hidden_limits) = @splat(0xffffffff);
    }
    const code: []const u8 = switch (k) {
        0 => &.{0xb0},
        1 => &.{0x90},
        2, 3 => &.{ 0xf3, 0xa4 },
        4 => &.{ 0xf3, 0xaa },
        5 => &.{ 0x89, 0x07 },
        6, 7 => &.{ 0xf7, 0xf1 },
        else => unreachable,
    };
    const pc: u64 = 0x10000 + @as(u64, k) * 0x2000 + 0xfff;
    @field(ctx.state, model.registers.rip) = pc;
    @field(ctx.state, model.registers.rax) = if (k == 5) 0x12345678 else 0x7d;
    @field(ctx.state, model.registers.rcx) = if (k == 2 or k == 6) 0 else 2;
    @field(ctx.state, model.registers.rdx) = if (k == 7) 2 else 0;
    @field(ctx.state, model.registers.rsi) = 0x30000;
    @field(ctx.state, model.registers.rdi) = 0x40ffe;
    const flags = &@field(ctx.state, model.registers.rflags);
    @field(flags, std.meta.fields(@TypeOf(flags.*))[0].name) = if (k == 3) 0x42 else 2;
    ctx.memory.map(pc, code, .read_execute) catch return 0;
    if (k <= 1) ctx.memory.map(pc + 1, &.{0x5a}, if (executable) .read_execute else .read_write) catch return 0;
    ctx.memory.map(0x30000, &.{ 0x31, 0x72 }, .read_write) catch return 0;
    ctx.memory.map(0x40ffe, &.{ 0xa5, 0xa5 }, .read_write) catch return 0;
    ctx.memory.map(0x41000, &.{ 0xa5, 0xa5 }, .{ .read = true }) catch return 0;
    var failure: []const u8 = "ok";
    translation.resolve(&ctx, pc) catch |err| {
        failure = @errorName(err);
    };
    ctx.checkException() catch |err| {
        failure = @errorName(err);
    };
    const fault = ctx.memory.fault;
    var data: [2]u8 = undefined;
    ctx.memory.readInto(0x40ffe, &data, false) catch return 0;
    results = .{
        @field(ctx.state, model.registers.rip) -% pc,                                                                                                                                                                     @field(ctx.state, model.registers.rax),
        @field(ctx.state, model.registers.rcx),                                                                                                                                                                           @field(ctx.state, model.registers.rsi),
        @field(ctx.state, model.registers.rdi),                                                                                                                                                                           data[0],
        data[1],                                                                                                                                                                                                          if (fault) |f| f.address else 0,
        if (std.mem.eql(u8, failure, "ok")) 0 else if (std.mem.eql(u8, failure, "MemoryFault")) 1 else if (std.mem.eql(u8, failure, "ArchitecturalFault") and (ctx.fault_reason orelse return 0).vector() == 0) 2 else 3, @intFromBool(if (fault) |f| f.access == .execute else false),
    };
    return @intFromPtr(&results);
}
