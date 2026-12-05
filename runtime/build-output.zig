const std = @import("std");
const profile = @import("profile.zig");
pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{ .default_target = .{ .cpu_arch = if (profile.native64) .wasm64 else .wasm32, .os_tag = .freestanding } });
    const optimize = b.option(std.builtin.OptimizeMode, "optimize", "Optimization mode") orelse .ReleaseSafe;
    const executable = b.addExecutable(.{
        .name = "program",
        .root_module = b.createModule(.{ .root_source_file = b.path("main.zig"), .target = target, .optimize = optimize }),
    });
    executable.entry = .disabled;
    executable.rdynamic = true;
    b.installArtifact(executable);
}
