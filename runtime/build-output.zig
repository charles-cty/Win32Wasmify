const std = @import("std");
const profile = @import("profile.zig");
pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{ .default_target = .{ .cpu_arch = if (profile.native64) .wasm64 else .wasm32, .os_tag = .freestanding, .cpu_features_add = if (profile.has_imports) std.Target.wasm.featureSet(&.{ .tail_call, .atomics, .bulk_memory }) else std.Target.wasm.featureSet(&.{.tail_call}) } });
    const optimize = b.option(std.builtin.OptimizeMode, "optimize", "Optimization mode") orelse .ReleaseSafe;
    const strip = b.option(bool, "strip", "Remove debug information") orelse (optimize != .Debug);
    const options = b.addOptions();
    options.addOption(bool, "regions", b.option(bool, "regions", "Use labelled-switch regions") orelse true);
    const module = b.createModule(.{ .root_source_file = b.path("main.zig"), .target = target, .optimize = optimize, .strip = strip });
    module.addOptions("execution_options", options);
    if (profile.has_imports) {
        const sdk = b.option([]const u8, "wani-sdk", "Path to the WANI wasm64 SDK") orelse @panic("Set -Dwani-sdk to the WANI wasm64 SDK directory");
        module.single_threaded = true;
        const object = b.addObject(.{ .name = "translated", .root_module = module });
        object.bundle_compiler_rt = true;
        const bridge = b.addSystemCommand(&.{ b.graph.zig_exe, "cc", "-target", "wasm64-freestanding", "-O2", "-nostdlibinc", "-D_WIN32", "-D_WIN64", "-DWIN32_LEAN_AND_MEAN", "-D_NO_CRT_STDIO_INLINE", "-fshort-wchar", "-ffreestanding", "-matomics", "-mbulk-memory", "-I" });
        bridge.addArg(b.pathJoin(&.{ sdk, "include" }));
        bridge.addArg("-isystem");
        bridge.addArg(b.pathJoin(&.{ sdk, "include", "msvcrt" }));
        bridge.addArg("-c");
        bridge.addFileArg(b.path("wani_bridge.c"));
        bridge.addArg("-o");
        const bridge_object = bridge.addOutputFileArg("wani_bridge.o");
        // LLD places data at 64 KiB and the stack after data. Zig's executable
        // linker forces stack-first, which enters WANI's inaccessible low page.
        const link = b.addSystemCommand(&.{ b.option([]const u8, "wasm-ld", "Wasm LLD executable") orelse "wasm-ld", "-m", "wasm64", "--no-entry", "--global-base=65536", "-z", "stack-size=65536", "--shared-memory", "--import-memory=wani_v5,memory", "--export-memory", "--max-memory=268500992", "--export=wani_main", "--export=translation_failure", "--export=translation_staged", "--export=translation_fallback", "--export=translation_compiled", "--export=translation_lowered", "--export=translation_effects", "--export=translation_promoted", "--export=translation_imports", "--export=translation_tls_callbacks", "--export=translation_dll_calls", "--export=translation_loader_status", "--export=__wasm_init_tls", "--export=__tls_size", "--export=__tls_align", "--export=__stack_pointer" });
        if (strip) link.addArg("--strip-debug");
        link.addFileArg(object.getEmittedBin());
        link.addFileArg(bridge_object);
        link.addFileArg(.{ .cwd_relative = b.pathJoin(&.{ sdk, "lib", "wani-win32.a" }) });
        link.addArg("-o");
        const output = link.addOutputFileArg("program.wasm");
        b.getInstallStep().dependOn(&b.addInstallFileWithDir(output, .bin, "program.wasm").step);
    } else {
        const executable = b.addExecutable(.{ .name = "program", .root_module = module });
        executable.entry = .disabled;
        executable.rdynamic = true;
        b.installArtifact(executable);
    }
}
