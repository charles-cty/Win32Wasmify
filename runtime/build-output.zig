const std = @import("std");
const profile = @import("profile.zig");

fn installOptimized(b: *std.Build, input: std.Build.LazyPath, debug: bool) void {
    const optimize = b.addSystemCommand(&.{ b.option([]const u8, "wasm-opt", "Binaryen wasm-opt executable") orelse "wasm-opt", "--strip-dwarf", "-Oz", "--enable-mutable-globals", "--enable-nontrapping-float-to-int", "--enable-bulk-memory", "--enable-sign-ext", "--enable-tail-call", "--enable-multivalue", "--enable-extended-const", "--enable-bulk-memory-opt", "--enable-call-indirect-overlong" });
    if (profile.native64) optimize.addArgs(&.{ "--enable-memory64", "--enable-threads" });
    if (debug) optimize.addArg("-g");
    optimize.addFileArg(input);
    optimize.addArg("-o");
    const output = optimize.addOutputFileArg("program.wasm");
    b.getInstallStep().dependOn(&b.addInstallFileWithDir(output, .bin, "program.wasm").step);
}

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{ .default_target = .{ .cpu_arch = if (profile.native64) .wasm64 else .wasm32, .os_tag = .freestanding, .cpu_features_add = if (profile.native64) std.Target.wasm.featureSet(&.{ .tail_call, .atomics, .bulk_memory }) else std.Target.wasm.featureSet(&.{.tail_call}) } });
    const optimize = b.option(std.builtin.OptimizeMode, "optimize", "Optimization mode") orelse .ReleaseFast;
    const strip = b.option(bool, "strip", "Remove debug information") orelse (optimize != .Debug);
    const analysis = b.option(bool, "analysis", "Retain unit entry points for final module indexing") orelse false;
    const stack_bytes = b.option(u64, "stack-bytes", "Generated Wasm execution stack size") orelse 16 * 1024 * 1024;
    const options = b.addOptions();
    options.addOption(bool, "regions", b.option(bool, "regions", "Predict the next entry within a region") orelse true);
    const count_dispatch = b.option(bool, "profile-dispatch", "Count standard32 AOT dispatches and consecutive edges") orelse false;
    if (count_dispatch and profile.native64) @panic("Dispatch profiling requires standard32");
    options.addOption(bool, "count_dispatch", count_dispatch);
    const module = b.createModule(.{ .root_source_file = b.path("main.zig"), .target = target, .optimize = optimize, .strip = strip });
    module.addOptions("execution_options", options);
    module.single_threaded = true;
    const object = b.addObject(.{ .name = "translated", .root_module = module, .use_llvm = true });
    object.bundle_compiler_rt = true;
    var previous = &object.step;
    const units = b.allocator.alloc(std.Build.LazyPath, profile.unit_count) catch @panic("cannot allocate unit paths");
    for (units, 0..) |*path, index| {
        const name = b.fmt("unit_{d}", .{index});
        const source = b.path(b.fmt("{s}.zig", .{name}));
        const part = b.createModule(.{ .root_source_file = source, .target = target, .optimize = optimize, .strip = strip });
        part.single_threaded = true;
        const unit = b.addObject(.{ .name = name, .root_module = part, .use_llvm = true });
        // Keep one LLVM compilation resident even when the build uses -j.
        unit.step.dependOn(previous);
        previous = &unit.step;
        path.* = unit.getEmittedBin();
    }
    if (profile.native64) {
        // LLD places data at 64 KiB and the stack after data. Zig's executable
        // linker forces stack-first, which enters WANI's inaccessible low page.
        const link = b.addSystemCommand(&.{ b.option([]const u8, "wasm-ld", "Wasm LLD executable") orelse "wasm-ld", "-m", "wasm64", "--no-entry", "--global-base=65536", "-z", b.fmt("stack-size={d}", .{stack_bytes}), "--shared-memory", "--import-memory=wani_v6,memory", "--export-memory", "--max-memory=268500992", "--export=wani_main", "--export=translation_failure", "--export=translation_imports", "--export=translation_fused_steps", "--export=translation_model_steps", "--export=translation_retired", "--export=translation_tls_callbacks", "--export=translation_dll_calls", "--export=translation_loader_status", "--export=__stack_pointer" });
        link.addArgs(&.{ "--export=translation_pc", "--export=translation_fault_address", "--export=translation_exception_code", "--export=translation_exception_address", "--export=translation_exception_parameter" });
        if (strip) link.addArg("--strip-all");
        link.addArgs(&.{ "--export-table", "--table-base=2", "--growable-table", "--export=w32w_application_abi", "--export=w32w_register_slot", "--export=w32w_reserve", "--export=w32w_current_pc" });
        link.addFileArg(object.getEmittedBin());
        for (units, 0..) |path, i| {
            link.addFileArg(path);
            if (analysis) link.addArg(b.fmt("--export=w32w_unit_{d}", .{i}));
        }
        if (profile.uses_sdk) {
            const sdk = b.option([]const u8, "wani-sdk", "Path to the WANI wasm64 SDK") orelse @panic("Set -Dwani-sdk to the WANI wasm64 SDK directory");
            link.addFileArg(.{ .cwd_relative = b.pathJoin(&.{ sdk, "lib", "wani-win32.a" }) });
            link.addArgs(&.{ "--export=__wasm_init_tls", "--export=__tls_size", "--export=__tls_align", "--export=wani_thread_start" });
        }
        link.addArg("-o");
        const output = link.addOutputFileArg("program.wasm");
        installOptimized(b, output, !strip);
    } else {
        const link = b.addSystemCommand(&.{ b.option([]const u8, "wasm-ld", "Wasm LLD executable") orelse "wasm-ld", "-m", "wasm32", "--no-entry", "--global-base=65536", "-z", b.fmt("stack-size={d}", .{stack_bytes}), "--export-memory", "--export-table", "--growable-table", "--export=__stack_pointer", "--export=wani_main", "--export=translation_failure", "--export=translation_imports", "--export=translation_fused_steps", "--export=translation_model_steps", "--export=translation_retired", "--export=translation_tls_callbacks", "--export=translation_dll_calls", "--export=translation_loader_status", "--export=w32w_application_abi", "--export=w32w_register_slot", "--export=w32w_reserve", "--export=w32w_current_pc" });
        if (count_dispatch) link.addArg("--export=w32w_dispatch_profile");
        link.addArgs(&.{ "--export=translation_pc", "--export=translation_fault_address", "--export=translation_exception_code", "--export=translation_exception_address", "--export=translation_exception_parameter" });
        if (strip) link.addArg("--strip-all");
        link.addFileArg(object.getEmittedBin());
        for (units, 0..) |path, i| {
            link.addFileArg(path);
            if (analysis) link.addArg(b.fmt("--export=w32w_unit_{d}", .{i}));
        }
        link.addArg("-o");
        const output = link.addOutputFileArg("program.wasm");
        installOptimized(b, output, !strip);
    }
}
