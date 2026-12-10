const std = @import("std");

pub fn build(b: *std.Build) void {
    const host_test = b.addSystemCommand(&.{ "cargo", "test", "--locked", "-p", "win32wasmify" });
    host_test.setCwd(b.path("."));
    const test_step = b.step("test", "Export the model and run host integration tests");
    test_step.dependOn(&host_test.step);
    const fixtures = b.addSystemCommand(&.{ "bash", "tools/build-fixtures.sh" });
    fixtures.setCwd(b.path("."));
    host_test.step.dependOn(&fixtures.step);
    b.step("fixtures", "Build Windows PE integration fixtures with zig cc").dependOn(&fixtures.step);
    const compiled = b.addSystemCommand(&.{ "bash", "tools/test-compiled.sh" });
    compiled.setCwd(b.path("."));
    compiled.step.dependOn(&fixtures.step);
    b.step("check-compiled", "Execute generated PE and model modules in standard Wasm").dependOn(&compiled.step);
    const compiled_loader = b.addSystemCommand(&.{ "bash", "tools/test-loader-compiled.sh" });
    compiled_loader.setCwd(b.path("."));
    compiled_loader.step.dependOn(&fixtures.step);
    b.step("check-loader", "Execute compiled DLL lifecycle, dynamic loading and callbacks").dependOn(&compiled_loader.step);
    const compiled_exceptions = b.addSystemCommand(&.{ "bash", "tools/test-exceptions-compiled.sh" });
    compiled_exceptions.setCwd(b.path("."));
    compiled_exceptions.step.dependOn(&fixtures.step);
    b.step("check-exceptions", "Execute delayed imports, SEH and C++ exception fixtures").dependOn(&compiled_exceptions.step);
    const check = b.step("check-toolchain", "Compile and validate Zig/C modules at both Wasm widths");
    inline for (.{ .wasm32, .wasm64 }) |arch| {
        const target = b.resolveTargetQuery(.{
            .cpu_arch = arch,
            .os_tag = .freestanding,
            .cpu_features_add = std.Target.wasm.featureSet(&.{.tail_call}),
        });

        const c_object = b.addSystemCommand(&.{
            b.graph.zig_exe, "cc", "-target", @tagName(arch) ++ "-freestanding", "-Oz", "-c",
        });
        c_object.addFileArg(b.path("tests/toolchain/bridge.c"));
        c_object.addArg("-o");
        const bridge = c_object.addOutputFileArg("bridge.o");

        const module = b.createModule(.{
            .root_source_file = b.path("tests/toolchain/control_flow.zig"),
            .target = target,
            .optimize = .ReleaseSmall,
        });
        module.addObjectFile(bridge);
        const executable = b.addExecutable(.{
            .name = "toolchain-" ++ @tagName(arch),
            .root_module = module,
            .use_llvm = true,
        });
        executable.entry = .disabled;
        executable.rdynamic = true;

        const validate = b.addSystemCommand(&.{ "wasm-tools", "validate" });
        validate.addArtifactArg(executable);
        check.dependOn(&validate.step);

        if (arch == .wasm32) {
            const run = b.addSystemCommand(&.{"node"});
            run.addFileArg(b.path("tests/toolchain/run.mjs"));
            run.addArtifactArg(executable);
            run.step.dependOn(&validate.step);
            check.dependOn(&run.step);
        }
        b.installArtifact(executable);
    }

    inline for (.{ "c", "ir" }) |format| {
        const command = b.addSystemCommand(&.{ "bash", "tools/build-model.sh", format });
        command.setCwd(b.path("."));
        const step = b.step("model-" ++ format, "Build the pinned x86 model as " ++ format);
        step.dependOn(&command.step);
        host_test.step.dependOn(&command.step);
        compiled.step.dependOn(&command.step);
        compiled_loader.step.dependOn(&command.step);
        compiled_exceptions.step.dependOn(&command.step);
    }
}
