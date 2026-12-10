//! CRT initialization tables contain guest function addresses at the guest width.
const std = @import("std");
const vm = @import("semantics.zig");
const v = vm.rt;
const exceptions = @import("exceptions.zig");

pub fn initialize(bridge: anytype, machine: *vm.Context, first: u64, last: u64, checked: bool) v.Error!u64 {
    if (first >= last) return 0;
    const width: u64 = if (bridge.guest64) 8 else 4;
    if ((last - first) % width != 0) return error.Capability;
    if ((last - first) / width > 1_000_000) return error.Limit;
    var cursor = first;
    while (cursor != last) : (cursor = std.math.add(u64, cursor, width) catch return error.Capability) {
        // Read each entry after its predecessor returns: constructors can change
        // later entries or run another initialization table recursively.
        const address = try exceptions.pointer(machine, bridge.guest64, cursor);
        if (address == 0) continue;
        const result: u32 = @truncate(try bridge.runCallbackConvention(address, &.{}, &.{}, false, null));
        if (checked and result != 0) return result;
    }
    return 0;
}
