//! Wine owns errno policy. Guest handlers see a Windows _exception record.
const std = @import("std");
const callback = @import("callback.zig");
const v = @import("support.zig");

// SDK layout. Copy double fields as bits to preserve NaNs and signed zero.
pub const Exception = extern struct {
    kind: c_int,
    name: [*:0]const u8,
    arg1: u64,
    arg2: u64,
    retval: u64,
};

pub fn register(bridge: anytype, address: u64) v.Error!void {
    try bridge.lockLoader();
    defer bridge.unlockLoader();
    bridge.crt.?.states[bridge.crt_domain].matherr_handler = address;
}

pub fn dispatch(bridge: anytype, record: *Exception) v.Error!c_int {
    const handler = lookup: {
        try bridge.lockLoader();
        defer bridge.unlockLoader();
        break :lookup bridge.crt.?.states[bridge.crt_domain].matherr_handler;
    };
    if (handler == 0) return 0;
    const machine = bridge.active_machine.?;
    const address = try callback.scratch(machine);
    const fields: usize = if (bridge.guest64) 16 else 8;
    const size = fields + 24;
    const name = std.mem.span(record.name);
    if (name.len + 1 > callback.scratch_bytes - size) return error.Limit;
    var bytes: [callback.scratch_bytes]u8 = @splat(0);
    std.mem.writeInt(i32, bytes[0..4], record.kind, .little);
    if (bridge.guest64) {
        std.mem.writeInt(u64, bytes[8..16], address + size, .little);
    } else {
        std.mem.writeInt(u32, bytes[4..8], @intCast(address + size), .little);
    }
    std.mem.writeInt(u64, bytes[fields..][0..8], record.arg1, .little);
    std.mem.writeInt(u64, bytes[fields + 8 ..][0..8], record.arg2, .little);
    std.mem.writeInt(u64, bytes[fields + 16 ..][0..8], record.retval, .little);
    @memcpy(bytes[size..][0..name.len], name);
    try machine.memory.write(address, bytes[0 .. size + name.len + 1]);
    const result = try bridge.runCallbackConvention(handler, &.{address}, &.{0}, false, null);
    var retval: [8]u8 = undefined;
    try machine.memory.readInto(address + fields + 16, &retval, false);
    record.retval = std.mem.readInt(u64, &retval, .little);
    return @bitCast(@as(u32, @truncate(result)));
}
