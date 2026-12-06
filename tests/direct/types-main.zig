const std = @import("std");
const model = @import("semantics.zig");

fn evaluate(flag: bool) !u32 {
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    try model.initialize(&ctx);
    const wide = try model.rt.integer(&ctx, "1606938044258990275541962092341162602522202993782792835301376");
    const result = try model.functions.sum(&ctx, wide, try model.rt.integer(&ctx, "7"));
    const expected = try model.rt.integer(&ctx, "1606938044258990275541962092341162602522202993782792835301383");
    if (result.order(expected) != .eq) return error.WrongResult;
    return (try model.functions.choose(&ctx, flag)).toInt(u32);
}

export fn run(flag: u32) u32 {
    return evaluate(flag != 0) catch 0;
}
