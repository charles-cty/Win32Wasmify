const runtime = @import("flow.zig");
const X86 = @import("x86.zig").X86;

fn regions(context: *runtime.Context) void {
    runtime.dispatch(context, @embedFile("dispatch.bin"), true);
}
fn blocks(context: *runtime.Context) void {
    runtime.dispatch(context, @embedFile("dispatch.bin"), false);
}
fn empty(context: *runtime.Context) void {
    runtime.dispatch(context, "", true);
}

var callback_count: u32 = 0;

fn reenter() @import("support.zig").Error!void {
    var cpu: X86 = .{};
    var context: runtime.Context = .{ .cpu = &cpu, .stop = 99, .remaining = 4 };
    regions(&context);
    if (context.failure != null or cpu.machine.steps != 4 or
        cpu.machine.value != expected(4, 0xfffffff9)) return error.Capability;
    callback_count += 1;
}

fn require(condition: bool) !void {
    if (!condition) return error.Mismatch;
}

fn expected(steps: u32, initial: u32) u32 {
    var value = initial;
    for (0..steps) |index| switch (index % 5) {
        0 => value +%= 7,
        1 => value ^= 0x5a,
        2 => value +%= 17,
        3 => value ^= 0x8137,
        4 => value +%= 31,
        else => unreachable,
    };
    return value;
}

fn checkDispatch(comptime run: anytype, comptime all_generic: bool) !void {
    for ([_]u32{ 0, 1, 2, 4, 5, 6, 1_000_003 }) |budget| {
        var cpu: X86 = .{};
        var context: runtime.Context = .{ .cpu = &cpu, .stop = 1234, .remaining = budget };
        run(&context);
        try require(context.failure != null and context.failure.? == error.Limit);
        try require(context.remaining == 0 and cpu.machine.steps == budget);
        try require(cpu.machine.value == expected(budget, 0xfffffff9));
        try require(cpu.generic_calls == if (all_generic) budget else budget / 5);
    }
    // Stop is checked before the budget. Neither zero budget nor an extra
    // region-local iteration may turn a normal stop into a limit failure.
    for ([_]u64{ 16, 17, 32, 33, 99 }) |stop| {
        const steps: u32 = switch (stop) {
            16 => 0,
            17 => 1,
            32 => 2,
            33 => 3,
            else => 4,
        };
        var cpu: X86 = .{};
        var context: runtime.Context = .{ .cpu = &cpu, .stop = stop, .remaining = steps };
        run(&context);
        try require(context.failure == null and cpu.machine.steps == steps);
        try require(cpu.machine.value == expected(steps, 0xfffffff9));
        try require(context.pc == stop and cpu.machine.pc == stop);
    }
    for ([_]@import("support.zig").Error{ error.MemoryFault, error.ArchitecturalFault, error.Capability }) |fault| {
        // Fail inside each region and at the generic entry, preserving earlier
        // effects and consuming exactly the attempted instruction's fuel.
        for (0..5) |step| {
            var cpu: X86 = .{ .machine = .{ .fault_at = @intCast(step), .fault = fault } };
            var context: runtime.Context = .{ .cpu = &cpu, .stop = 1234, .remaining = 20 };
            run(&context);
            try require(context.failure != null and context.failure.? == fault and cpu.machine.steps == step);
            try require(cpu.machine.value == expected(@intCast(step), 0xfffffff9));
            try require(context.remaining == 19 - step);
        }
    }
    var cpu: X86 = .{ .machine = .{ .invalid_entry = true } };
    var context: runtime.Context = .{ .cpu = &cpu, .stop = 1234, .remaining = 6 };
    run(&context);
    try require(cpu.machine.value == expected(6, 0xfffffff9));
    try require(cpu.generic_calls == if (all_generic) 6 else 3);

    cpu = .{ .machine = .{ .fault_at = 1 }, .recover_fault = true };
    context = .{ .cpu = &cpu, .stop = 16, .remaining = 2 };
    // Start at the second entry so the initial PC is not already the stop.
    cpu.machine.pc = 17;
    cpu.machine.steps = 1;
    run(&context);
    try require(context.failure == null and context.remaining == 0);
    try require(cpu.machine.pc == 16 and context.pc == 16);
    try require(cpu.machine.steps == 2 and cpu.machine.handled_faults == 1);
    try require(cpu.machine.value == 0x18);

    callback_count = 0;
    cpu = .{ .machine = .{ .callback = reenter } };
    context = .{ .cpu = &cpu, .stop = 1234, .remaining = 6 };
    run(&context);
    try require(callback_count == 1 and cpu.machine.steps == 6);
    try require(cpu.machine.value == expected(6, 0xfffffff9));
    try require(context.failure != null and context.failure.? == error.Limit);

    cpu = .{};
    context = .{ .cpu = &cpu, .stop = 1234, .remaining = 10, .failure = error.Capability };
    run(&context);
    try require(cpu.machine.steps == 0 and context.remaining == 10);
    try require(context.failure != null and context.failure.? == error.Capability);
}

fn checkAll() !void {
    try checkDispatch(blocks, false);
    try checkDispatch(regions, false);
    try checkDispatch(empty, true);
}

test "generated dispatch keeps stack bounded and preserves execution boundaries" {
    try checkAll();
}

export fn verify() u32 {
    checkAll() catch return 1;
    return 0;
}
