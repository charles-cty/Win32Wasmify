const Context = extern struct {
    remaining: u32,
    value: u32,
};

const Block = *const fn (*Context) callconv(.c) u32;

extern fn bridge(value: u32) u32;

fn add(context: *Context) callconv(.c) u32 {
    if (context.remaining == 0) return context.value;
    context.remaining -= 1;
    context.value +%= 7;
    return @call(.always_tail, dispatch, .{context});
}

fn mix(context: *Context) callconv(.c) u32 {
    if (context.remaining == 0) return context.value;
    context.remaining -= 1;
    context.value = bridge(context.value);
    return @call(.always_tail, dispatch, .{context});
}

fn dispatch(context: *Context) callconv(.c) u32 {
    const next: Block = if (context.remaining & 1 == 0) add else mix;
    return @call(.always_tail, next, .{context});
}

export fn blocks(count: u32, input: u32) u32 {
    var context: Context = .{ .remaining = count, .value = input };
    return dispatch(&context);
}

export fn region(count: u32, input: u32) u32 {
    var remaining = count;
    var value = input;
    flow: switch (remaining & 1) {
        0 => {
            if (remaining == 0) return value;
            remaining -= 1;
            value +%= 7;
            continue :flow 1;
        },
        1 => {
            remaining -= 1;
            value = bridge(value);
            continue :flow 0;
        },
        else => unreachable,
    }
}

export fn pointer_width() u32 {
    return @bitSizeOf(usize);
}
