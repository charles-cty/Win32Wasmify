//! Native loader integration uses the WANI SDK and memory contract directly.
const std = @import("std");
pub fn build(b: *std.Build) void {
    const native = b.option(bool, "native", "Build for the WANI native64 profile") orelse true;
    const target = b.resolveTargetQuery(.{ .cpu_arch = if (native) .wasm64 else .wasm32, .os_tag = .freestanding, .cpu_features_add = if (native) std.Target.wasm.featureSet(&.{ .atomics, .bulk_memory }) else .empty });
    const files = b.addWriteFiles();
    for ([_][]const u8{ "pe.zig", "lookup.zig", "library.zig", "value.zig", "data.zig" }) |name| {
        _ = files.addCopyFile(b.path(b.pathJoin(&.{ "../../runtime", name })), name);
    }
    _ = files.addCopyFile(b.path(if (native) "../../runtime/native_memory.zig" else "../../runtime/memory.zig"), "memory.zig");
    _ = files.addCopyFile(b.path(if (native) "native-sdk-profile.zig" else "portable-sdk-profile.zig"), "profile.zig");
    if (!native) {
        for ([_][]const u8{ "exports32.dll", "exports64.dll" }) |name| _ = files.addCopyFile(b.path(b.pathJoin(&.{ "../../build/fixtures", name })), name);
    }
    const main = files.addCopyFile(b.path("pe-loader-main.zig"), "main.zig");
    const module = b.createModule(.{ .root_source_file = main, .target = target, .optimize = .ReleaseSafe, .strip = true, .single_threaded = true });
    if (!native) {
        const executable = b.addExecutable(.{ .name = "program", .root_module = module });
        executable.entry = .disabled;
        executable.rdynamic = true;
        b.installArtifact(executable);
        return;
    }
    const sdk = b.option([]const u8, "wani-sdk", "WANI wasm64 SDK directory") orelse @panic("Set -Dwani-sdk");
    const object = b.addObject(.{ .name = "loader", .root_module = module });
    object.bundle_compiler_rt = true;
    const bridge = b.addSystemCommand(&.{ b.graph.zig_exe, "cc", "-target", "wasm64-freestanding", "-O2", "-nostdlibinc", "-D_WIN32", "-D_WIN64", "-DWIN32_LEAN_AND_MEAN", "-D_NO_CRT_STDIO_INLINE", "-fshort-wchar", "-ffreestanding", "-matomics", "-mbulk-memory", "-I" });
    bridge.addArg(b.pathJoin(&.{ sdk, "include" }));
    bridge.addArg("-isystem");
    bridge.addArg(b.pathJoin(&.{ sdk, "include", "msvcrt" }));
    bridge.addArg("-c");
    bridge.addFileArg(b.path("../../runtime/wani_bridge.c"));
    bridge.addArg("-o");
    const bridge_object = bridge.addOutputFileArg("bridge.o");
    const link = b.addSystemCommand(&.{ "wasm-ld", "-m", "wasm64", "--no-entry", "--global-base=65536", "-z", "stack-size=65536", "--shared-memory", "--import-memory=wani_v5,memory", "--export-memory", "--max-memory=268500992", "--export=wani_main", "--export=__wasm_init_tls", "--export=__tls_size", "--export=__tls_align", "--export=__stack_pointer", "--strip-debug" });
    link.addFileArg(object.getEmittedBin());
    link.addFileArg(bridge_object);
    link.addArg(b.pathJoin(&.{ sdk, "lib", "wani-win32.a" }));
    link.addArg("-o");
    const output = link.addOutputFileArg("program.wasm");
    b.getInstallStep().dependOn(&b.addInstallFileWithDir(output, .bin, "program.wasm").step);
}
