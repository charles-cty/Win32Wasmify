const Error = @import("support.zig").Error;

pub const Context = struct {
    pc: u64 = 16,
    value: u32 = 0xfffffff9,
    steps: u32 = 0,
    fault_at: ?u32 = null,
    fault: Error = error.MemoryFault,
    invalid_entry: bool = false,
    handled_faults: u32 = 0,
    callback: ?*const fn () Error!void = null,
};

pub fn advance(context: *Context) Error!bool {
    if (context.fault_at == context.steps) return context.fault;
    switch (context.pc) {
        16 => {
            context.value +%= 7;
            context.pc = 17;
        },
        17 => {
            if (context.callback) |callback| try callback();
            context.value ^= 0x5a;
            context.pc = 32;
        },
        32 => {
            context.value +%= 17;
            context.pc = 33;
        },
        33 => {
            context.value ^= 0x8137;
            context.pc = 99;
        },
        else => {
            context.value +%= 31;
            context.pc = 16;
        },
    }
    context.steps += 1;
    return true;
}

pub const Unit = *const fn (*Context) Error!bool;
pub const units = [_]Unit{ even, odd };

fn even(context: *Context) Error!bool {
    if (context.pc != 16 and context.pc != 32) return error.Capability;
    if (context.pc == 16 and context.invalid_entry) return false;
    return advance(context);
}

fn odd(context: *Context) Error!bool {
    if (context.pc != 17 and context.pc != 33) return error.Capability;
    return advance(context);
}
