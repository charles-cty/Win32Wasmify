//! Loaded-module queries read the current guest PE export tables.
const std = @import("std");
const v = @import("support.zig");
const Memory = @import("memory.zig").Memory;
pub const Module = struct { name: []const u8, base: u64, bytes: usize, sdk: bool };
pub const Alias = struct { contract: []const u8, host: []const u8 };

pub fn apiSetTarget(aliases: []const Alias, name: []const u8) ?[]const u8 {
    const end = std.mem.indexOfScalar(u8, name, '.') orelse name.len;
    const separator = std.mem.lastIndexOfScalar(u8, name[0..end], '-') orelse return null;
    for (aliases) |alias| if (std.ascii.eqlIgnoreCase(alias.contract, name[0..separator])) return alias.host;
    return null;
}
pub const Symbol = union(enum) { name: []const u8, ordinal: u16 };
pub const Failure = enum(u32) { procedure = 127, ordinal = 182 };
pub const Result = union(enum) { found: u64, missing: Failure };
pub const Observer = struct {
    context: *anyopaque,
    visit: *const fn (*anyopaque, Module, Module) v.Error!void,
};
pub const Registry = struct {
    modules: []const Module = &.{},
    observer: ?Observer = null,
    aliases: []const Alias = &.{},

    pub fn module(self: Registry, name: []const u8) v.Error!?Module {
        // Full-path identities and Windows code-page case folding require loader metadata.
        for (name) |byte| {
            if (byte >= 128 or byte == '/' or byte == '\\' or byte == ':') return error.Capability;
        }
        const extension = std.mem.indexOfScalar(u8, name, '.') == null;
        for (self.modules) |candidate| {
            for (candidate.name) |byte| if (byte >= 128) return error.Capability;
            if (std.ascii.eqlIgnoreCase(candidate.name, name)) return candidate;
            if (extension and candidate.name.len == name.len + 4 and
                std.ascii.eqlIgnoreCase(candidate.name[0..name.len], name) and
                std.ascii.eqlIgnoreCase(candidate.name[name.len..], ".dll")) return candidate;
        }
        if (apiSetTarget(self.aliases, name)) |host| {
            for (self.modules) |candidate| if (std.ascii.eqlIgnoreCase(candidate.name, host)) return candidate;
        }
        return null;
    }

    pub fn handle(self: Registry, memory: *Memory, allocator: v.Allocator, pointer: u64, comptime wide: bool) v.Error!u64 {
        if (self.modules.len == 0) return error.InvalidModel;
        if (pointer == 0) return self.modules[0].base;
        const name = try ascii(memory, allocator, pointer, wide);
        return if (try self.module(name)) |found| found.base else 0;
    }

    pub fn procedure(self: Registry, memory: *Memory, allocator: v.Allocator, handle_: u64, pointer: u64) v.Error!Result {
        if (self.modules.len == 0) return error.InvalidModel;
        // Windows treats a null GetProcAddress module as the executable image.
        const base = if (handle_ == 0) self.modules[0].base else handle_;
        var module_: ?Module = null;
        for (self.modules) |candidate| if (candidate.base == base) {
            module_ = candidate;
            break;
        };
        const loaded = module_ orelse return error.Capability;
        const symbol: Symbol = if (pointer <= 0xffff) .{ .ordinal = @intCast(pointer) } else .{ .name = try string(memory, allocator, pointer, 32768) };
        return self.resolve(memory, allocator, loaded, symbol);
    }

    pub fn resolve(self: Registry, memory: *Memory, allocator: v.Allocator, initial: Module, initial_symbol: Symbol) v.Error!Result {
        var loaded = initial;
        var symbol = initial_symbol;
        var comparisons: usize = 1_000_000;
        for (0..256) |_| {
            if (self.observer) |observer| try observer.visit(observer.context, initial, loaded);
            if (loaded.sdk and symbol == .ordinal) return error.Capability;
            const pe = try read(u32, memory, loaded, 0x3c);
            if (try read(u16, memory, loaded, 0) != 0x5a4d or try read(u32, memory, loaded, pe) != 0x4550) return error.Capability;
            const optional: u64 = @as(u64, pe) + 24;
            const magic = try read(u16, memory, loaded, optional);
            const directories: u64 = optional + switch (magic) {
                0x10b => @as(u64, 96),
                0x20b => @as(u64, 112),
                else => return error.Capability,
            };
            if (try read(u32, memory, loaded, directories - 4) == 0) return missing(loaded, .procedure);
            const rva = try read(u32, memory, loaded, directories);
            const bytes = try read(u32, memory, loaded, directories + 4);
            if (rva == 0 or bytes == 0) return missing(loaded, .procedure);
            const directory: u64 = rva;
            const ordinal_base = try read(u32, memory, loaded, directory + 16);
            const functions = try read(u32, memory, loaded, directory + 20);
            const names = try read(u32, memory, loaded, directory + 24);
            const eat = try read(u32, memory, loaded, directory + 28);
            var index: ?u32 = null;
            switch (symbol) {
                .ordinal => |ordinal| {
                    if (ordinal >= ordinal_base and ordinal - ordinal_base < functions) index = ordinal - ordinal_base;
                },
                .name => |name| {
                    if (names > 1_000_000) return error.Limit;
                    const table = try read(u32, memory, loaded, directory + 32);
                    const ordinals = try read(u32, memory, loaded, directory + 36);
                    // Windows searches the current, sorted name-pointer table.
                    var low: u64 = 0;
                    var high: u64 = names;
                    while (low < high) {
                        const entry = low + (high - low) / 2;
                        const name_rva = try read(u32, memory, loaded, @as(u64, table) + entry * 4);
                        switch (try compare(memory, loaded, name_rva, name, &comparisons)) {
                            .lt => low = entry + 1,
                            .gt => high = entry,
                            .eq => {
                                index = try read(u16, memory, loaded, @as(u64, ordinals) + entry * 2);
                                break;
                            },
                        }
                    }
                },
            }
            const failure: Failure = if (symbol == .ordinal) .ordinal else .procedure;
            const position = index orelse return missing(loaded, failure);
            if (position >= functions) return error.Capability;
            const target = try read(u32, memory, loaded, @as(u64, eat) + @as(u64, position) * 4);
            if (target == 0) return missing(loaded, failure);
            if (target >= rva and @as(u64, target) < @as(u64, rva) + bytes) {
                const limit: usize = @intCast(@min(@as(u64, rva) + bytes - target, 32768));
                const forward = try string(memory, allocator, try address(loaded, target, limit), limit);
                const dot = std.mem.lastIndexOfScalar(u8, forward, '.') orelse return error.Capability;
                const name = forward[dot + 1 ..];
                if (name.len == 0) return error.Capability;
                loaded = try self.module(forward[0..dot]) orelse return error.Capability;
                symbol = if (name[0] == '#') .{ .ordinal = std.fmt.parseInt(u16, name[1..], 10) catch return error.Capability } else .{ .name = name };
            } else {
                return .{ .found = try address(loaded, target, 1) };
            }
        }
        return error.Limit;
    }
};

fn missing(module: Module, failure: Failure) v.Error!Result {
    // A reduced system catalog cannot establish that an arbitrary Windows API is absent.
    if (module.sdk) return error.Capability;
    return .{ .missing = failure };
}
fn address(module: Module, offset: u64, length: usize) v.Error!u64 {
    if (offset > module.bytes or length > module.bytes - offset) return error.Capability;
    return std.math.add(u64, module.base, offset) catch error.Capability;
}
fn read(comptime T: type, memory: *Memory, module: Module, offset: u64) v.Error!T {
    var bytes: [@sizeOf(T)]u8 = undefined;
    try memory.readInto(try address(module, offset, bytes.len), &bytes, false);
    return std.mem.readInt(T, &bytes, .little);
}
fn compare(memory: *Memory, module: Module, offset: u32, expected: []const u8, remaining: *usize) v.Error!std.math.Order {
    for (0..expected.len + 1) |index| {
        if (remaining.* == 0) return error.Limit;
        remaining.* -= 1;
        const byte = try read(u8, memory, module, @as(u64, offset) + index);
        const other = if (index == expected.len) 0 else expected[index];
        if (byte != other) return std.math.order(byte, other);
        if (byte == 0) return .eq;
    }
    unreachable;
}
pub fn string(memory: *Memory, allocator: v.Allocator, pointer: u64, limit: usize) v.Error![]const u8 {
    var result: std.ArrayList(u8) = .empty;
    for (0..limit) |index| {
        var byte: [1]u8 = undefined;
        const current = std.math.add(u64, pointer, index) catch return error.MemoryFault;
        try memory.readInto(current, &byte, false);
        if (byte[0] == 0) return result.toOwnedSlice(allocator);
        try result.append(allocator, byte[0]);
    }
    return error.Limit;
}
pub fn ascii(memory: *Memory, allocator: v.Allocator, pointer: u64, comptime wide: bool) v.Error![]const u8 {
    var result: std.ArrayList(u8) = .empty;
    for (0..32768) |index| {
        var bytes: [if (wide) 2 else 1]u8 = undefined;
        const current = std.math.add(u64, pointer, index * bytes.len) catch return error.MemoryFault;
        try memory.readInto(current, &bytes, false);
        const unit = if (wide) std.mem.readInt(u16, &bytes, .little) else bytes[0];
        if (unit == 0) return result.toOwnedSlice(allocator);
        if (unit >= 128) return error.Capability;
        try result.append(allocator, @intCast(unit));
    }
    return error.Limit;
}
