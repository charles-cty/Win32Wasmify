//! Shared execution state for the dispatcher loop and its returning regions.
const X86 = @import("x86.zig").X86;
const Error = @import("support.zig").Error;
pub const Context = struct {
    cpu: *X86,
    stop: u64,
    remaining: u64,
    pc: u64 = 0,
    failure: ?Error = null,
};

pub fn ready(context: *Context) bool {
    if (context.failure != null) return false;
    context.pc = context.cpu.pc() catch |failure| {
        context.failure = failure;
        return false;
    };
    if (context.pc == context.stop) return false;
    if (context.remaining == 0) {
        context.failure = error.Limit;
        return false;
    }
    return true;
}

pub fn generic(context: *Context) void {
    context.remaining -= 1;
    context.cpu.step() catch |failure| {
        context.cpu.dispatchFailure(failure, context.pc) catch |unhandled| {
            context.failure = unhandled;
        };
    };
}

pub fn staged(context: *Context, comptime address: u64, comptime instruction: anytype) void {
    context.remaining -= 1;
    context.cpu.stepKnown(address, instruction) catch |failure| {
        context.cpu.dispatchFailure(failure, address) catch |unhandled| {
            context.failure = unhandled;
        };
    };
}
