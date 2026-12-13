const std = @import("std");
const model = @import("semantics.zig");
const rt = model.rt;

comptime {
    _ = @import("unit_0.zig");
}

fn execute(ctx: *model.Context, site: rt.Site) !bool {
    return rt.entryResult(model.units[0](ctx, &site));
}

test "shared entry checks every byte before updating RIP and RAX" {
    var ctx = model.Context.init(std.testing.allocator);
    defer ctx.deinit();
    try model.initialize(&ctx);
    const index = @embedFile("dispatch.bin");
    const first = std.mem.readInt(u64, index[0..8], .little);
    const values = [_]u64{ 0x11, 0x80000012, 0xf0213498 };
    const length = values.len * 5;
    const last = first + length - 1;
    var code: [length]u8 = undefined;
    for (values, 0..) |value, i| {
        code[5 * i] = 0xb8;
        std.mem.writeInt(u32, code[5 * i + 1 ..][0..4], @intCast(value), .little);
    }
    try ctx.memory.map(first, code[0 .. length - 1], .read_execute);
    try ctx.memory.map(last, code[length - 1 ..], .read_execute);
    const pc = &@field(ctx.state, model.registers.rip);
    const result = &@field(ctx.state, model.registers.rax);
    pc.* = first;
    for (values, 0..) |value, i| {
        const record = index[i * 20 ..][0..20];
        const address = std.mem.readInt(u64, record[0..8], .little);
        const offset = std.mem.readInt(u32, record[16..20], .little);
        const site = rt.Site.init(address, @embedFile("sites.bin"), offset);
        try std.testing.expectEqual(pc.*, address);
        if (i == values.len - 1) {
            pc.* = first;
            try std.testing.expect(!try execute(&ctx, site));
            try std.testing.expectEqual(first, pc.*);
            try std.testing.expectEqual(values[i - 1], result.*);
            pc.* = address;
            try ctx.memory.protect(last, 1, .read_write);
            try std.testing.expect(!try execute(&ctx, site));
            try std.testing.expectEqual(address, pc.*);
            try std.testing.expectEqual(values[i - 1], result.*);
            try ctx.memory.write(last, &.{0xf1});
            try ctx.memory.protect(last, 1, .read_execute);
            try std.testing.expect(!try execute(&ctx, site));
            try std.testing.expectEqual(address, pc.*);
            try std.testing.expectEqual(values[i - 1], result.*);
            try ctx.memory.protect(last, 1, .read_write);
            try ctx.memory.write(last, &.{0xf0});
            try ctx.memory.protect(last, 1, .read_execute);
        }
        try std.testing.expect(try execute(&ctx, site));
        try std.testing.expectEqual(address + 5, pc.*);
        try std.testing.expectEqual(value, result.*);
    }
}
