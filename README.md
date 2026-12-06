# Win32Wasmify

Win32Wasmify translates 32-bit and 64-bit Windows PE code through a Sail model
to Zig source, then to freestanding WebAssembly for WANI on Windows.

The central technique is partial evaluation: specialize an executable ISA model
for known program bytes, then let Zig and its compiler backend remove static
interpreter work.

## Status

The Rust host tools load the pinned Sail model IR, build its control-flow and
effect information, and execute instructions through the model's decoder.
The reference checks cover register slices, overlapping instruction streams,
guest stack transfers, and selected arithmetic and shift boundaries.
The PE loader maps and relocates PE32/PE32+ images and binds name or ordinal
imports, including exported forwarders. Real PE fixtures execute through the
host model, including calls into a loaded DLL. The partial evaluator emits pure
Sail functions as structured Zig syntax. Generated addition, subtraction, and
static-count shifts run as freestanding wasm32 and compile for wasm64.
The generic Zig runtime also executes the model's decoder. Import-free PE32 and
PE32+ fixtures compile to standalone Zig projects and run in the `standard32`
Wasm profile, including positive and negative relocations. The `wani-native64`
profile also runs both import-free PE widths on Windows through WANI v5 and its
Wasmtime fork. Model constant evaluation removes repeated table construction.
Guarded instruction staging removes static decoder prefixes and resumes the
model at dynamic inputs. Generated Zig supports mandatory tail-call entries and
labelled-switch regions, with optional RVA hints and a generic escape.
Pure dynamic calls now select automatically generated typed Zig functions.
Comptime adapters flatten arguments and reconstruct model records; rejected
functions retain generic execution. Selected suspended instructions also lower
to typed register computations, with merged branch state and conditional
diagnostics. Selected kernel32/kernelbase APIs now bind to the WANI Win32 SDK
through explicit initialization and Windows machine ABI adapters. Address
queries use live guest PE export tables. GetModuleHandleA/W and GetProcAddress
resolve loaded PE images, data exports and supported SDK entries. Portable
queries also execute in the standard wasm32 profile. Address
discovery supplies bounded suggestions across branches; Sail guards and generic
execution retain correctness when suggestions are incomplete. Promotion across
instructions, complete Windows process startup, and broader API adapters remain
in development. See the
[implementation status](docs/implementation.md).

Explicit callback frames now preserve the model's architectural state across
nested PE callbacks. All 26 catalog API return instructions lower through Sail
to guarded compiled operations. LoadLibraryA/W and FreeLibrary now use runtime
DLL transactions with primary-thread TLS, dependency retention, failed-attach
rollback and reentrant guest callbacks. DLL bytes can be embedded as file
resources or supplied after compilation through WANI's input directory.

- [Design proposal](docs/design.md)
- [Source audit and compiler checks](docs/feasibility.md)
- [Development environment and build commands](docs/development.md)

Initialize source dependencies and check the guest compiler toolchain:

```sh
git submodule update --init --recursive
zig build check-toolchain
```

After installing Sail and its Isla plugin as described in the development guide:

```sh
zig build model-c
zig build model-ir
```

Inspect the model and evaluate one of its instruction-semantic functions:

```sh
cargo run --locked -- inspect-model build/model/x86.ir
cargo run --locked -- eval-model build/model/x86.ir gpr_add_spec_8 \
    0xffffffffffffffff 0x0000000000000001 flags:0x00000002
zig build test
```

Generate a pure model function. `?` keeps a parameter dynamic; a value fixes it
during translation. With no parameter list, all parameters are dynamic:

```sh
cargo run --locked -- emit-function build/model/x86.ir gpr_add_spec_8 build/add.zig
cargo run --locked -- emit-function build/model/x86.ir sal_shl_spec_64 \
    build/shift.zig '?' 0x01 '?'
zig build-exe build/shift.zig -target wasm32-freestanding \
    -O ReleaseSmall -fno-entry -rdynamic -femit-bin=build/shift.wasm
```

Each output scalar has a `result_N` export. A JSON manifest records the flattened
parameter and result paths, static values, and specialization work. This command
is the semantic-function validation interface.

Generate and build an import-free PE for the `standard32` validation profile:

```sh
zig build fixtures
cargo run --locked -- emit-pe build/model/x86.ir build/fixtures/image64.exe build/example
zig build --build-file build/example/build.zig -Doptimize=ReleaseSafe
node tests/runtime/run-pe.mjs build/example/zig-out/bin/program.wasm 13
```

The output directory contains the generated entry source, model archive, Zig
runtime, relocated image bytes, image metadata, and `build.zig`. The build uses
Zig directly and needs no host translator at runtime. `emit-runtime MODEL.ir DIR`
exports the generic semantic runtime without a PE entry. The pure specializer
is also used by the runtime's automatic call selection. `semantics.zig` contains
the typed functions and `specialization.json` records accepted functions and
rejection reasons.
`instructions.json` records complete instruction lowering and its rejection
reasons. Guarded failures retain the saved model continuation or full decoding.

Select WANI native addresses with the same toolchain:

```sh
cargo run --locked -- emit-pe build/model/x86.ir build/fixtures/image64.exe \
    build/native wani-native64
zig build --build-file build/native/build.zig -Doptimize=ReleaseSafe
```

Run the resulting module with WANI on Windows. The generated project uses the
WANI v5 imports and the wasm64 target. PE32 defaults to a relocated 1 GiB image
base so its guest pointers stay below 4 GiB and outside the runtime's linear
window. The runtime keeps guest width separate from output pointer width.

Use `--dll NAME=PATH` for a dependency mapped before startup. Use
`--runtime-dll NAME=PATH` to embed a file for LoadLibrary without preloading or
staging its instructions. For native execution, DLL files can instead be copied
to WANI's input directory after compilation. Module names currently use ASCII
basenames. See the [dynamic loader validation](docs/validation-dynamic-2026-12-06.md)
for supported behavior and remaining capability boundaries.

## Requirements

- Derive instruction semantics from a Sail formal model. Isla can assist with
  symbolic specialization and validation.
- Emit Zig source and compile it for a freestanding Wasm target.
- Use WANI for the Windows API environment and its Wasmtime fork for native
  address execution.
- Preserve execution when automatic control-flow recovery is incomplete.
  Analysis and optional annotations improve the generated structure.
- Keep an executor derived from the same model for supported instructions that
  cannot be specialized ahead of time.
- State the supported CPU and environment profile. Report model gaps separately
  from architectural faults.

The output must preserve behavior within that profile. A formal ISA source alone
does not prove the correctness of the translator, optimizer, or API bridge.

The translator and model tools must build and run within WSL without Windows
interop. WANI integration builds and runs use a separate Windows-local checkout
and Windows executables. Transfer artifacts across the boundary by copying them.
