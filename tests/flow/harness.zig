const std = @import("std");
const runtime = @import("flow.zig");
const blocks = @import("blocks.zig");

export fn exercise(count: u32, initial: u32) u32 {
    var context: runtime.Context = .{ .remaining = count, .value = initial };
    blocks.run(&context);
    return context.value;
}

test "generated dispatch retains unknown entries and caller-owned context" {
    var context: runtime.Context = .{ .remaining = 1_000_003, .value = 0xfffffff1 };
    blocks.run(&context);
    try std.testing.expectEqual(@as(u32, 0), context.remaining);
    try std.testing.expect(context.known > 500_000);
    try std.testing.expect(context.unknown > 300_000);
    var remaining: u32 = 1_000_003;
    var expected: u32 = 0xfffffff1;
    var pc: u32 = 0;
    while (remaining != 0) {
        expected +%= switch (pc) {
            0 => 7,
            1 => 5,
            2 => 11,
            else => unreachable,
        };
        remaining -= 1;
        pc = remaining % 3;
    }
    try std.testing.expectEqual(expected, context.value);
}
