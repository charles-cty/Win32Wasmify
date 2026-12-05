const std = @import("std");
const profile = @import("profile.zig");
pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{ .default_target = .{ .cpu_arch = if (profile.native64) .wasm64 else .wasm32, .os_tag = .freestanding, .cpu_features_add = std.Target.wasm.featureSet(&.{.tail_call}) } });
    const optimize = b.option(std.builtin.OptimizeMode, "optimize", "Optimization mode") orelse .ReleaseSafe;
    const options = b.addOptions();
    options.addOption(bool, "regions", b.option(bool, "regions", "Use labelled-switch regions") orelse true);
    const executable = b.addExecutable(.{
        .name = "program",
        .root_module = b.createModule(.{ .root_source_file = b.path("main.zig"), .target = target, .optimize = optimize }),
    });
    executable.root_module.addOptions("execution_options", options);
    executable.entry = .disabled;
    executable.rdynamic = true;
    b.installArtifact(executable);
}
