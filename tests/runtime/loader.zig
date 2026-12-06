const std = @import("std");
const model = @import("model.zig");
const Manager = model.loader.Manager;
const Source = @import("library.zig");
const pe = @import("pe.zig");
const Case = struct { guest64: bool, main_base: u64, main_entry: u64, files: []const Source.File };
const cases_data = @embedFile("loader-cases.json");
const files_data = @embedFile("loader-files.bin");
const main_images = [_][]const u8{ @embedFile("loader-main32.mem"), @embedFile("loader-main64.mem") };
const main_files = [_][]const u8{ @embedFile("loader-main32.raw"), @embedFile("loader-main64.raw") };

fn load(manager: *Manager, machine: *model.runtime.Machine, name: []const u8) !model.loader.Completion {
    try manager.load(machine, 0x7fff0000, name);
    const completion = (try manager.advance(machine)) orelse return error.UnexpectedCallback;
    try std.testing.expectEqual(@as(usize, 0), manager.transactions.items.len);
    return completion;
}

fn free(manager: *Manager, machine: *model.runtime.Machine, handle: u64) !void {
    try manager.free(0x7fff0010, handle);
    const completion = (try manager.advance(machine)) orelse return error.UnexpectedCallback;
    try std.testing.expectEqual(@as(u64, 1), completion.value);
    try std.testing.expectEqual(@as(?u32, null), completion.failure);
}

test "runtime module references retain shared dependencies and roll back mapping failures" {
    const allocator = std.testing.allocator;
    const parsed = try std.json.parseFromSlice([]Case, allocator, cases_data, .{});
    defer parsed.deinit();
    for (parsed.value, 0..) |case, index| {
        var cpu = try model.cpu.X86.init(allocator, model.data, case.guest64);
        defer cpu.deinit();
        try cpu.machine.memory.map(case.main_base, main_images[index], .read_write);
        const registered = [_]model.lookup.Module{.{ .name = "main.exe", .base = case.main_base, .bytes = main_images[index].len, .sdk = false }};
        const initial = [_]model.loader.Initial{.{ .base = case.main_base, .entry = case.main_entry, .tls_directory = null }};
        var manager = try Manager.init(allocator, case.guest64, 0, 0x7fff1000, &registered, &initial);
        defer manager.deinit();
        const source: Source.Source = .{ .files = case.files, .bytes = files_data };
        manager.source = source;
        const first = try load(&manager, &cpu.machine, "BRANCH");
        try std.testing.expect(first.value != 0 and first.failure == null);
        const leaf = (try manager.registry().module("leaf")).?.base;
        const acquired = try load(&manager, &cpu.machine, "Leaf.dll");
        try std.testing.expectEqual(leaf, acquired.value);
        try free(&manager, &cpu.machine, first.value);
        try std.testing.expect((try manager.registry().module("branch")) == null);
        try std.testing.expectEqual(leaf, (try manager.registry().module("leaf")).?.base);
        try std.testing.expectError(error.MemoryFault, cpu.machine.memory.checkRange(first.value, 1, .read));
        try free(&manager, &cpu.machine, leaf);
        try std.testing.expect((try manager.registry().module("leaf")) == null);

        const branch = try load(&manager, &cpu.machine, "branch.dll");
        const peer = try load(&manager, &cpu.machine, "peer.dll");
        try std.testing.expect(branch.value != peer.value);
        try free(&manager, &cpu.machine, branch.value);
        try std.testing.expect((try manager.registry().module("leaf")) != null);
        try free(&manager, &cpu.machine, peer.value);
        try std.testing.expectEqual(@as(usize, 1), manager.registry().modules.len);
        try std.testing.expectEqual(@as(usize, 1), cpu.machine.memory.mappings.items.len);

        const cycle = try load(&manager, &cpu.machine, "cycle-a.dll");
        try std.testing.expect(cycle.failure == null);
        try std.testing.expect((try manager.registry().module("cycle-b.dll")) != null);
        try free(&manager, &cpu.machine, cycle.value);
        try std.testing.expect((try manager.registry().module("cycle-a.dll")) == null);
        try std.testing.expect((try manager.registry().module("cycle-b.dll")) == null);
        try std.testing.expectEqual(@as(usize, 1), cpu.machine.memory.mappings.items.len);

        manager.source.files = case.files[0..1];
        const absent = try load(&manager, &cpu.machine, "branch.dll");
        try std.testing.expectEqual(@as(?u32, 126), absent.failure);
        try std.testing.expectEqual(@as(u64, 0), absent.value);
        try std.testing.expectEqual(@as(usize, 1), cpu.machine.memory.mappings.items.len);
        manager.source = .{ .files = parsed.value[1 - index].files, .bytes = files_data };
        const wrong_width = try load(&manager, &cpu.machine, "branch.dll");
        try std.testing.expectEqual(@as(?u32, 193), wrong_width.failure);
        const invalid_files = [_]Source.File{.{ .name = "broken.dll", .offset = 0, .bytes = 2 }};
        manager.source = .{ .files = &invalid_files, .bytes = &.{ 0x4d, 0x5a } };
        const invalid = try load(&manager, &cpu.machine, "broken.dll");
        try std.testing.expectEqual(@as(?u32, 193), invalid.failure);
        const unresolved_files = [_]Source.File{
            case.files[0],
            .{ .name = "leaf.dll", .offset = case.files[2].offset, .bytes = case.files[2].bytes },
        };
        manager.source = .{ .files = &unresolved_files, .bytes = files_data };
        const unresolved = try load(&manager, &cpu.machine, "branch.dll");
        try std.testing.expectEqual(@as(?u32, 127), unresolved.failure);
        try std.testing.expectEqual(@as(usize, 1), manager.registry().modules.len);
        try std.testing.expectEqual(@as(usize, 1), cpu.machine.memory.mappings.items.len);
        try std.testing.expectEqual(@as(u64, 0), manager.callbacks);
        try std.testing.expectEqual(@as(u64, 0), manager.dll_calls);

        const file = case.files[1];
        var pinned_image = try pe.Image.parse(allocator, files_data[file.offset..][0..file.bytes], case.guest64, .{});
        defer pinned_image.deinit();
        try pinned_image.install(&cpu.machine.memory);
        const pinned_registry = [_]model.lookup.Module{
            registered[0],
            .{ .name = "leaf.dll", .base = pinned_image.base, .bytes = pinned_image.bytes.len, .sdk = false },
        };
        var pinned = try Manager.init(allocator, case.guest64, 0, 0x7fff1000, &pinned_registry, &initial);
        defer pinned.deinit();
        try free(&pinned, &cpu.machine, pinned_image.base);
        try free(&pinned, &cpu.machine, pinned_image.base);
        try std.testing.expect((try pinned.registry().module("leaf")) != null);
        try cpu.machine.memory.checkRange(pinned_image.base, 1, .read);
        const executable_file = [_]Source.File{.{ .name = "application.exe", .offset = 0, .bytes = main_files[index].len }};
        manager.source = .{ .files = &executable_file, .bytes = main_files[index] };
        try std.testing.expectError(error.Capability, manager.load(&cpu.machine, 0x7fff0000, "application.exe"));
    }
}
