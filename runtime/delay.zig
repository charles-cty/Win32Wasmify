//! Delay-load records refer to guest image bytes and retain their original IAT.
const std = @import("std");
const v = @import("support.zig");
const Memory = @import("memory.zig").Memory;
const lookup = @import("lookup.zig");

pub const Request = struct {
    image: lookup.Module,
    descriptor: u64,
    slot: u64,
    module_slot: u64,
    name: u64,
    procedure: u64,
    by_name: bool,
    guest64: bool,

    pub fn read(memory: *Memory, image: lookup.Module, descriptor: u64, slot: u64, guest64: bool) v.Error!Request {
        const pe = try integer(u32, memory, image, image.base + 0x3c);
        if (try integer(u16, memory, image, image.base) != 0x5a4d or
            try integer(u32, memory, image, image.base + pe) != 0x4550) return error.Capability;
        const optional = image.base + pe + 24;
        const magic = try integer(u16, memory, image, optional);
        if (magic != @as(u16, if (guest64) 0x20b else 0x10b)) return error.Capability;
        const directories: u64 = if (guest64) 112 else 96;
        if (try integer(u32, memory, image, optional + directories - 4) <= 13) return error.Capability;
        const first = image.base + try integer(u32, memory, image, optional + directories + 13 * 8);
        const size = try integer(u32, memory, image, optional + directories + 13 * 8 + 4);
        if (descriptor < first or descriptor - first >= size or (descriptor - first) % 32 != 0 or size - (descriptor - first) < 32) return error.Capability;
        const attributes = try integer(u32, memory, image, descriptor);
        if (attributes > 1) return error.Capability;
        const name = try field(memory, image, descriptor + 4, attributes);
        const module_slot = try field(memory, image, descriptor + 8, attributes);
        const iat = try field(memory, image, descriptor + 12, attributes);
        const names = try field(memory, image, descriptor + 16, attributes);
        const width: u64 = if (guest64) 8 else 4;
        try within(image, module_slot, width);
        if (slot < iat or (slot - iat) % width != 0 or (slot - iat) / width >= 1_000_000) return error.Capability;
        const index = (slot - iat) / width;
        var selected: u64 = 0;
        for (0..@intCast(index + 1)) |offset| {
            selected = try pointer(memory, image, names + offset * width, guest64);
            if (selected == 0) return error.Capability;
        }
        try within(image, slot, width);
        const mask: u64 = if (guest64) @as(u64, 1) << 63 else @as(u64, 1) << 31;
        const by_name = selected & mask == 0;
        if (!by_name and selected & ~(mask | 0xffff) != 0) return error.Capability;
        const procedure = if (by_name) (try address(image, selected, attributes)) + 2 else selected & 0xffff;
        if (by_name) try within(image, procedure, 1);
        return .{ .image = image, .descriptor = descriptor, .slot = slot, .module_slot = module_slot, .name = name, .procedure = procedure, .by_name = by_name, .guest64 = guest64 };
    }

    pub fn module(self: Request, memory: *Memory) v.Error!u64 {
        return pointer(memory, self.image, self.module_slot, self.guest64);
    }

    pub fn write(self: Request, memory: *Memory, target: u64, value: u64) v.Error!void {
        const width: usize = if (self.guest64) 8 else 4;
        if (!self.guest64 and value > std.math.maxInt(u32)) return error.Capability;
        try within(self.image, target, width);
        var bytes: [8]u8 = undefined;
        std.mem.writeInt(u64, &bytes, value, .little);
        try memory.write(target, bytes[0..width]);
    }
};

fn address(image: lookup.Module, value: u64, attributes: u32) v.Error!u64 {
    if (value == 0) return error.Capability;
    const result = if (attributes == 1) std.math.add(u64, image.base, value) catch return error.Capability else value;
    try within(image, result, 1);
    return result;
}

fn field(memory: *Memory, image: lookup.Module, location: u64, attributes: u32) v.Error!u64 {
    return address(image, try integer(u32, memory, image, location), attributes);
}

fn within(image: lookup.Module, location: u64, bytes: u64) v.Error!void {
    if (location < image.base or location - image.base > image.bytes or bytes > image.bytes - (location - image.base)) return error.Capability;
}

fn integer(comptime T: type, memory: *Memory, image: lookup.Module, location: u64) v.Error!T {
    try within(image, location, @sizeOf(T));
    var bytes: [@sizeOf(T)]u8 = undefined;
    try memory.readInto(location, &bytes, false);
    return std.mem.readInt(T, &bytes, .little);
}

fn pointer(memory: *Memory, image: lookup.Module, location: u64, guest64: bool) v.Error!u64 {
    return if (guest64) try integer(u64, memory, image, location) else try integer(u32, memory, image, location);
}
