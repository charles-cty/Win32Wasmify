const std = @import("std");
const model = @import("model");
const fixture = @import("fixture");
const vm = model.runtime;
const v = vm.values;

fn check(allocator: std.mem.Allocator) !u32 {
    var generated = try vm.Machine.init(allocator, model.data);
    defer generated.deinit();
    var generic = try vm.Machine.init(allocator, model.data);
    defer generic.deinit();
    generic.compiled_enabled = false;
    const cases = try v.items(try vm.model_data.root(fixture.data));
    for (0..cases.len) |index| {
        var arena = std.heap.ArenaAllocator.init(allocator);
        defer arena.deinit();
        const case = try cases.at(index);
        const name = try v.text(try v.object(case, "name"));
        const inputs = try v.items(try v.object(case, "arguments"));
        const arguments = try arena.allocator().alloc(v.Value, inputs.len);
        for (arguments, 0..) |*argument, offset| argument.* = try v.literal(arena.allocator(), try inputs.at(offset));
        const expected = try v.literal(arena.allocator(), try v.object(case, "expected"));
        const before = generated.compiled_calls;
        const typed_result = try generated.call(name, arguments);
        const generic_result = try generic.call(name, arguments);
        if (generated.compiled_calls != before + 1 or !v.equal(typed_result, expected) or !v.equal(generic_result, expected)) {
            if (comptime @import("builtin").cpu.arch != .wasm32 and @import("builtin").cpu.arch != .wasm64)
                std.debug.print("compiled result mismatch in case {d}, {s}\n", .{ index, name });
            return error.TestUnexpectedResult;
        }
    }
    return @intCast(cases.len);
}

test "all selected pure calls agree with host model and generic Zig execution" {
    try std.testing.expect(try check(std.testing.allocator) > 0);
}

export fn check_compiled() u32 {
    const builtin = @import("builtin");
    const allocator = if (builtin.cpu.arch == .wasm32 or builtin.cpu.arch == .wasm64)
        std.heap.wasm_allocator
    else
        std.heap.page_allocator;
    return check(allocator) catch 0;
}
