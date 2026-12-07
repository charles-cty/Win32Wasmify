const std = @import("std");
const model = @import("semantics.zig");

var outputs: [13]u64 = undefined;
var memory_bytes: [32]u8 = undefined;
var fault_address: u64 = 0;
var fault_completed: u32 = 0;

export fn mixedComparisons() u32 {
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    var empty: [0]u8 = .{};
    var unavailable = std.heap.FixedBufferAllocator.init(&empty);
    ctx.work.deinit();
    ctx.work = .init(unavailable.allocator());
    const negative = model.rt.literal(false, .{3});
    const huge = model.rt.literal(true, .{ 0, 0, 0, 0, 1 });
    if (!(model.functions.mixed_integer(&ctx, -3, negative) catch return 0)) return 0;
    if (model.functions.mixed_integer(&ctx, 3, negative) catch return 0) return 0;
    if (!(model.functions.mixed_less(&ctx, std.math.maxInt(i64), huge) catch return 0)) return 0;
    if (model.functions.mixed_less(&ctx, std.math.minInt(i64), huge.negate()) catch return 0) return 0;
    const bits: model.rt.Bits = .{ .width = 8, .data = model.rt.literal(true, .{0x81}) };
    if (!(model.functions.mixed_bits(&ctx, 0x81, bits) catch return 0)) return 0;
    if (model.functions.mixed_bits(&ctx, 0x80, bits) catch return 0) return 0;
    _ = model.functions.mixed_bits(&ctx, 0x81, .{ .width = 9, .data = bits.data }) catch |failure| {
        return @intFromBool(failure == error.InvalidModel);
    };
    return 0;
}

export fn result(index: u32) u64 {
    return outputs[index];
}

export fn memoryResult(index: u32) u32 {
    return memory_bytes[index];
}

export fn faultAddress() u64 {
    return fault_address;
}

export fn faultCompleted() u32 {
    return fault_completed;
}

export fn run(which: u32, left: u64, right: u64, offset: i64) u32 {
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    model.initialize(&ctx) catch unreachable;
    if (which == 4) {
        ctx.memory.map(0x1000, &.{ 0x41, 0x80, 0x13, 0x92, 0x25, 0xd6, 0x07, 0xf8, 0x19, 0xaa, 0x3b, 0xcc, 0x5d, 0xee, 0x7f, 0x10 }, .read_write) catch unreachable;
        ctx.memory.map(0x1010, &.{ 0xa1, 0x02, 0xb3, 0x14, 0xc5, 0x26, 0xd7, 0x38, 0xe9, 0x4a, 0xfb, 0x5c, 0x0d, 0x6e, 0x1f, 0x70 }, .{ .read = true }) catch unreachable;
    }
    // Fixed operations must also succeed when the work arena cannot allocate.
    var empty: [0]u8 = .{};
    var unavailable = std.heap.FixedBufferAllocator.init(&empty);
    ctx.work.deinit();
    ctx.work = .init(unavailable.allocator());
    const outcome = switch (which) {
        0 => model.functions.fixed(&ctx, left, right, offset),
        1 => model.functions.mismatch(&ctx, left),
        2 => model.functions.empty(&ctx, left, offset),
        3 => model.functions.mathematical(&ctx, @bitCast(left), @bitCast(right)),
        4 => model.functions.memory(&ctx, left, right),
        else => unreachable,
    };
    const status: u32 = if (outcome) |_| 0 else |failure| switch (failure) {
        error.InvalidModel => 1,
        error.Limit => 2,
        error.OutOfMemory => 3,
        error.MemoryFault => 4,
        else => 5,
    };
    model.rt.commit(&ctx, false) catch unreachable;
    fault_address = if (ctx.memory.fault) |fault| fault.address else 0;
    fault_completed = if (ctx.memory.fault) |fault| @intCast(fault.completed) else 0;
    if (which == 4) ctx.memory.readInto(0x1000, &memory_bytes, false) catch unreachable;
    const names = .{ "sum", "difference", "inverted", "combined", "masked", "exclusive", "part", "extended", "interpreted", "joined", "bit", "math", "unsigned_value" };
    inline for (names, 0..) |name, index| {
        const value = @field(ctx.state, @field(model.registers, name));
        outputs[index] = if (@typeInfo(@TypeOf(value)).int.signedness == .signed) @bitCast(value) else value;
    }
    return status;
}
