//! Dispatch one guest instruction at a time through a checked address index.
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

const std = @import("std");
const model = @import("semantics.zig");

// Keep the binary index as data, including in debug builds. Only the unit
// table contains function references. Each unit selects a handler by its local tag.
const Index = struct {
    bytes: []const u8,
    const stride = 20;

    fn address(self: Index, i: usize) u64 {
        return std.mem.readInt(u64, self.bytes[i * stride ..][0..8], .little);
    }

    fn lookup(self: Index, pc: u64, predicted: u32) ?usize {
        if (predicted != 0 and self.address(predicted - 1) == pc) return predicted - 1;
        var lo: usize = 0;
        var hi = self.bytes.len / stride;
        while (lo < hi) {
            const mid = lo + (hi - lo) / 2;
            const candidate = self.address(mid);
            if (candidate == pc) return mid;
            if (candidate < pc) lo = mid + 1 else hi = mid;
        }
        return null;
    }
};

pub fn run(context: *Context) void {
    dispatch(context, @embedFile("dispatch.bin"), @import("execution_options").regions);
}

pub fn dispatch(context: *Context, bytes: []const u8, comptime regions: bool) void {
    const index: Index = .{ .bytes = bytes };
    var predicted: u32 = 0;
    while (ready(context)) {
        if (model.units.len == 0) {
            generic(context);
            continue;
        }
        const i = index.lookup(context.pc, predicted) orelse {
            predicted = 0;
            generic(context);
            continue;
        };
        const record = bytes[i * Index.stride ..][0..Index.stride];
        const unit = std.mem.readInt(u32, record[8..12], .little);
        if (regions) predicted = std.mem.readInt(u32, record[12..16], .little);
        const offset = std.mem.readInt(u32, record[16..20], .little);
        context.remaining -= 1;
        const result = if (@hasDecl(X86, "stepRegion"))
            context.cpu.stepRegion(&context.pc, model.units[unit], offset, context.stop, &context.remaining)
        else
            context.cpu.stepKnown(context.pc, model.units[unit], offset);
        result catch |failure| {
            context.cpu.dispatchFailure(failure, context.pc) catch |unhandled| {
                context.failure = unhandled;
                return;
            };
        };
    }
}
