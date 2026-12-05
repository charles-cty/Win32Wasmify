pub const Context = struct {
    remaining: u32,
    value: u32,
    pc: u64 = 0,
    known: u32 = 0,
    unknown: u32 = 0,
};

pub fn ready(context: *Context) bool {
    return context.remaining != 0;
}

fn step(context: *Context, amount: u32) void {
    context.remaining -= 1;
    context.value +%= amount;
    context.pc = context.remaining % 3;
}

pub fn staged(context: *Context, address: u64) void {
    if (context.pc != address) @panic("incorrect static entry");
    context.known += 1;
    step(context, if (address == 0) 7 else 11);
}

pub fn generic(context: *Context) void {
    if (context.pc != 1) @panic("incorrect generic entry");
    context.unknown += 1;
    step(context, 5);
}
