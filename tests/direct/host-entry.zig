const std = @import("std");
const model = @import("semantics.zig");
var last_status: u32 = 0;
export fn status() u32 {
    return last_status;
}

export fn exceptions() u32 {
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    model.initialize(&ctx) catch return 0;
    const messages = [_][]const u8{ "Model error: unavailable", "Fault: divide", "requested exit" };
    const expected = [_]model.rt.Error{ error.Capability, error.ArchitecturalFault, error.ModelExit };
    @field(ctx.state, "g4") = true;
    const Exception = @TypeOf(@field(ctx.state, "g3"));
    inline for (std.meta.fields(Exception)) |field| {
        if (field.type == []const u8) {
            for (messages, expected) |message, failure| {
                @field(ctx.state, "g3") = @unionInit(Exception, field.name, message);
                ctx.checkException() catch |actual| {
                    if (actual != failure or !std.mem.eql(u8, ctx.last_message, message)) return 0;
                    continue;
                };
                return 0;
            }
            return 1;
        }
    }
    return 0;
}

export fn run(initial: u64) u64 {
    last_status = 0;
    var ctx = model.Context.init(std.heap.wasm_allocator);
    defer ctx.deinit();
    model.initialize(&ctx) catch return 0;
    @field(ctx.state, model.registers.rax) = initial;
    const flags = &@field(ctx.state, model.registers.rflags);
    @field(flags, std.meta.fields(@TypeOf(flags.*))[0].name) = 2;
    ctx.memory.map(0x10000, &.{ 0x48, 0x83, 0xc0, 7 }, .read_execute) catch return 0;
    const executed = model.execute(&ctx, 0x10000) catch |failure| {
        last_status = @intFromError(failure);
        return 0;
    };
    if (!executed) {
        last_status = 0xffffffff;
        return 0;
    }
    model.rt.commit(&ctx, false) catch return 0;
    return @field(ctx.state, model.registers.rax);
}
