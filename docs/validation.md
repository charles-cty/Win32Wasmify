# Compiled backend validation

The acceptance contract comes from [design.md](design.md). The final program
must contain compiled model and specialized code. A runtime Sail IR interpreter,
serialized model instructions and runtime stage-restoration data are excluded.

## Evidence

The corrected backend passed 41 Cargo integration cases, project Clippy with
warnings denied, Rust and Zig formatting, and Git whitespace checks. Checks
include native Zig execution of mathematical integers above 128 bits, tagged
branches, guarded continuations, cross-group loops and precise error exits.
The full 256-entry prefix table agrees with model execution for every byte.
An unproved table bound retains generic execution.

The standard Wasm pipeline ran both PE widths with labelled-switch regions and
block tail transfers. Each module returned 13 twice. The compiled decoder also
passed checks for register width, flags, overlapping instruction streams, code
mutation and altered guest return targets. The toolchain fixture passed its
72 assertions, including more than one million transfers; both Wasm widths
passed binary validation.

Windows WANI native64 ran the corrected PE32 and PE32+ image modules twice with
caching disabled. All four runs returned 13. PE32 retained its 32-bit layout in
the wasm64 output. Standard Wasm results alone are not native-address evidence.
Full SDK API, TLS and DLL validation is being rerun with the corrected backend.

Use `zig build check-compiled` for the PE and decoder pipeline. The first build
compiles the general model objects. Subsequent fixture builds reuse them.
Generated Wasm modules, source, logs and object caches remain under `build/`.
Earlier runtime-interpreter results are excluded from this evidence.

## Intermediate issues

The initial emitter added labels to single-block functions. Zig rejected unused
switch labels. Single terminal blocks now emit directly. A primitive helper
named `index` conflicted with a local capture; the helper is `offsetIndex`.
An early temporary scalar check used the wrong generated record field and was
corrected using the emitted type declaration. The affected command was:
`zig test build/direct-model/check.zig -O ReleaseSafe`.

Full decoder compilation found missing coercions for enum literals and decimal
strings, plus an immutable vector-update temporary. The typed helpers now handle
those cases. Fixed vector updates copy an array; slice updates allocate a mutable
copy. The original command was:
`zig test build/direct-model/check.zig -O ReleaseSafe`.

The first full compilation exhausted LLVM memory. Splitting functions into
objects exposed a second source: dynamic labelled-switch exits duplicated the
group dispatch edges. A shared loop dispatch removed that expansion. The
affected command was:
`zig build --build-file build/direct-units-pe64/build.zig -Doptimize=ReleaseSmall -j1`.
Runs that exceeded the diagnostic memory budget were stopped.

The first standard PE execution exceeded the default 1 MiB Wasm stack. One
generated prefix-table function had a 1.09 MiB frame. An explicit stack
reservation restored execution. Finite-vector specialization now folds that
table into a bounded lookup. The affected command was:
`node tests/runtime/run-pe.mjs build/direct-current-pe64/zig-out/bin/program.wasm 13`.

The finite-table test exposed missing destination-type information for Sail's
internal vector initializer. It also exposed a Zig export restriction on the
inferred `u3` return. The evaluator now uses the declared vector element type;
exported integer types use valid ABI widths. Internal computations keep their
proved widths. The affected command was:
`cargo test --locked -p win32wasmify --test specialization_integration finite_model_tables`.

An initial Windows runtime lookup used a nonexistent `C:\My\Projects\WANI`
directory. Inspection found the existing runtime at
`C:\Temp\Win32Wasmify\wani-v5\build`. All Windows tests use local copies and a
local current directory. Initial source lookups also used obsolete root-level
WANI worker filenames; the current Rust worker is under `engine/worker/src`.

Validation of the superseded interpreter path was stopped after the checkpoint
when the backend correction began. No complete result is claimed for those jobs.
The pinned Isla dependency emits existing parentheses and lifetime-style warnings.
