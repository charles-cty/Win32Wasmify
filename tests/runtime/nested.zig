const std = @import("std");
const model = @import("model");
const vm = model.runtime;
const v = vm.values;

test "suspended child returns through a retained constant parent call" {
    var cpu = try vm.Machine.init(std.testing.allocator, model.data);
    defer cpu.deinit();
    const entries = try v.object(try vm.model_data.root(model.stages), "entries");
    const before = cpu.compiled_calls;
    try std.testing.expect(try cpu.resumeStage(try v.object(entries, "0")));
    try std.testing.expectEqual(@as(i64, 25), try (try cpu.register("state")).integer.toInt(i64));
    try std.testing.expectEqual(before, cpu.compiled_calls);
}
