//! Shared translation ABI. Requests contain architectural values and code bytes.
const std = @import("std");
const model = @import("semantics.zig");
const rt = @import("support.zig");
extern "wani_v6" fn try_registered(ctx: *model.Context, pc: u64) u32;
extern "wani_v6" fn translate(ctx: *model.Context, request: [*]const u8, bytes: usize) u32;

pub fn fingerprint() u64 {
    return comptime contract: {
        @setEvalBranchQuota(2_000_000);
        var result: u64 = 0x5733325700000004 ^ @as(u64, @intFromBool(model.trace_enabled));
        const sources = model.model_identity ++ @import("builtin").zig_version_string ++
            @embedFile("support.zig") ++ @embedFile("number.zig") ++ @embedFile("memory.zig") ++
            @embedFile("translation.zig");
        for (sources) |byte| result = (result ^ byte) *% 0x100000001b3;
        for (std.meta.fields(model.Context)) |field| {
            result = (result ^ @offsetOf(model.Context, field.name)) *% 0x100000001b3;
            result = (result ^ @sizeOf(field.type)) *% 0x100000001b3;
        }
        for (std.meta.fields(model.State)) |field| {
            result = (result ^ @offsetOf(model.State, field.name)) *% 0x100000001b3;
            result = (result ^ @sizeOf(field.type)) *% 0x100000001b3;
        }
        break :contract result;
    };
}

pub fn resolve(ctx: *model.Context, address: u64) rt.Error!void {
    if (try rt.entryResult(try_registered(ctx, address))) return;
    var code: [128]u16 = @splat(0);
    var first: [1]u8 = undefined;
    try ctx.memory.readInto(address, &first, true);
    code[0] = first[0];
    var length: usize = 1;
    {
        const saved_fault = ctx.memory.fault;
        defer ctx.memory.fault = saved_fault;
        var window: [128]u8 = undefined;
        while (length < code.len) {
            const current = std.math.add(u64, address, length) catch break;
            const mapping = ctx.memory.mapping(current) orelse break;
            if (!mapping.permissions.execute or mapping.end <= current) break;
            const n: usize = @intCast(@min(code.len - length, mapping.end - current));
            ctx.memory.readInto(current, window[0..n], true) catch break;
            for (window[0..n], code[length..][0..n]) |byte, *slot| slot.* = byte;
            length += n;
        }
    }
    var buffer: [32768]u8 = undefined;
    var writer = std.Io.Writer.fixed(&buffer);
    std.json.Stringify.value(.{ .version = 1, .trace = model.trace_enabled, .model = model.model_identity, .abi = fingerprint(), .address = address, .state = ctx.state, .code = code, .code_length = length }, .{ .emit_nonportable_numbers_as_strings = true }, &writer) catch return error.Limit;
    const status = translate(ctx, buffer[0..writer.end].ptr, writer.end);
    if (status == 0) return;
    if (status == 1) return error.InvalidModel;
    return rt.statusError(status - 2);
}

pub fn applicationAbi() u64 {
    return fingerprint();
}

pub fn reserve(bytes: usize, alignment: usize) usize {
    if (bytes == 0 or !std.math.isPowerOfTwo(alignment)) return 0;
    const allocation = @import("allocation.zig").allocator.rawAlloc(bytes, .fromByteUnits(alignment), @returnAddress()) orelse return 0;
    @memset(allocation[0..bytes], 0);
    return @intFromPtr(allocation);
}
