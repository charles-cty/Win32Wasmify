const std = @import("std");
const model = @import("model");
const vm = model.runtime;
const v = vm.values;
var cpu: ?vm.Machine = null;

export fn initialize() u32 {
    cpu = vm.Machine.init(std.heap.wasm_allocator, model.data) catch return 1;
    return 0;
}

export fn configure(name: u32, value: i64) u32 {
    const names = [_][]const u8{ "set64bit", "app_view", "rip", "rax", "rsp", "rflags" };
    if (name >= names.len or cpu == null) return 1;
    var arena = std.heap.ArenaAllocator.init(std.heap.wasm_allocator);
    defer arena.deinit();
    const integer = v.scalar(arena.allocator(), value) catch return 2;
    _ = cpu.?.call("__SetConfig", &.{ .{ .string = names[name] }, .{ .integer = integer } }) catch return 3;
    return 0;
}

export fn map_code(which: u32) u32 {
    const code = switch (which) {
        0 => &[_]u8{ 0xeb, 0x01, 0xb8, 0xb0, 0x5a, 0x90, 0x90 },
        1 => &[_]u8{ 0xe8, 0, 0, 0, 0, 0x58, 0x48, 0x83, 0xc0, 7, 0x50, 0xc3, 0xb0, 0x5a },
        2 => &[_]u8{ 0x48, 0x83, 0xc0, 1 },
        3 => &[_]u8{ 0x0f, 0x0b },
        4 => &[_]u8{0xcc},
        else => return 1,
    };
    cpu.?.memory.map(0x10000, code, .read_execute) catch return 2;
    cpu.?.memory.map(0x20000, &@as([256]u8, @splat(0)), .read_write) catch return 3;
    return 0;
}

export fn step() u32 {
    _ = cpu.?.call("x86_fetch_decode_execute", &.{.unit}) catch |err| return switch (err) {
        error.ArchitecturalFault => 2,
        error.Capability => 3,
        error.MemoryFault => 4,
        else => 1,
    };
    return 0;
}

export fn register(which: u32) u64 {
    const names = [_][]const u8{ "rip", "rax", "rsp" };
    const value = cpu.?.register(names[which]) catch unreachable;
    return value.bits.data.toInt(u64) catch unreachable;
}

export fn flags() u32 {
    const value = cpu.?.register("rflags") catch unreachable;
    return value.record.fields[0].value.bits.data.toInt(u32) catch unreachable;
}

export fn destroy() void {
    cpu.?.deinit();
    cpu = null;
}
