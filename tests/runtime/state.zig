const std = @import("std");
const model = @import("model");
const vm = model.runtime;
const v = vm.values;

fn set(machine: *vm.Machine, condition: bool) !void {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    try machine.setRegister("left", try v.bitvector(arena.allocator(), 64, try v.scalar(arena.allocator(), 17)));
    try machine.setRegister("right", try v.bitvector(arena.allocator(), 64, try v.scalar(arena.allocator(), 29)));
    try machine.setRegister("condition", .{ .boolean = condition });
}

test "symbolic branches preserve state and ordered diagnostics across repeated calls" {
    const entries = try v.object(try vm.model_data.root(model.stages), "entries");
    for ([_]bool{ false, true }) |condition| {
        for ([_][]const u8{ "0", "1" }, [_][]const u8{ "execute", "twice" }) |key, name| {
            var lowered = try vm.Machine.init(std.testing.allocator, model.data);
            defer lowered.deinit();
            var generic = try vm.Machine.init(std.testing.allocator, model.data);
            defer generic.deinit();
            generic.compiled_enabled = false;
            try set(&lowered, condition);
            try set(&generic, condition);
            try std.testing.expect(try lowered.resumeStage(try v.object(entries, key)));
            _ = try generic.call(name, &.{.unit});
            try std.testing.expectEqual(@as(u64, 1), lowered.lowered_instructions);
            const expected: u64 = if (condition) 17 else 29;
            for ([_][]const u8{ "left", "right" }) |register| {
                try std.testing.expect(v.equal(try generic.register(register), try lowered.register(register)));
                try std.testing.expectEqual(expected, try (try lowered.register(register)).bits.data.toInt(u64));
            }
            try std.testing.expect(v.equal(try generic.register("condition"), try lowered.register("condition")));
            try std.testing.expectEqual(generic.events.items.len, lowered.events.items.len);
            for (generic.events.items, lowered.events.items) |a, b| try std.testing.expectEqualStrings(a.log, b.log);
        }
    }
}

test "configuration read after the suspended PC is guarded" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    try set(&machine, false);
    try machine.setRegister("configuration", .{ .boolean = true });
    const entries = try v.object(try vm.model_data.root(model.stages), "entries");
    try std.testing.expect(!try machine.resumeStage(try v.object(entries, "2")));
    try std.testing.expectEqual(@as(u64, 0), machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 17), try (try machine.register("left")).bits.data.toInt(u64));
    try std.testing.expectEqual(@as(u64, 29), try (try machine.register("right")).bits.data.toInt(u64));
    _ = try machine.call("guarded", &.{.unit});
    try std.testing.expectEqual(@as(u64, 17), try (try machine.register("right")).bits.data.toInt(u64));
}

test "another suspended frame at the same address retains its own locals" {
    var machine = try vm.Machine.init(std.testing.allocator, model.data);
    defer machine.deinit();
    try set(&machine, false);
    const original = try v.object(try vm.model_data.root(model.stages), "entries");
    try std.testing.expect(try machine.resumeStage(try v.object(original, "3")));
    try std.testing.expectEqual(@as(u64, 1), machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 17), try (try machine.register("left")).bits.data.toInt(u64));
    const alternative = try v.object(try vm.model_data.root(@import("fixture").data), "entries");
    try std.testing.expect(try machine.resumeStage(try v.object(alternative, "3")));
    try std.testing.expectEqual(@as(u64, 1), machine.lowered_instructions);
    try std.testing.expectEqual(@as(u64, 29), try (try machine.register("left")).bits.data.toInt(u64));
}
