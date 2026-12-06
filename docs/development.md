# Development environment

Build the translator and model tools on Ubuntu under WSL2. Use Windows-local
sources and build directories for the Windows WANI runtime. Transfer Wasm
artifacts by copying them across the workspace boundary.

## Source dependencies

Git submodules fix the model, Sail compiler, and Isla exporter revisions:

```sh
git submodule update --init --recursive
git submodule status
```

| Submodule | Purpose |
| --- | --- |
| `third_party/sail-x86-from-acl2` | x86 model snapshot and upstream validation sources |
| `third_party/sail` | Compiler libraries, C backend, and reference runtime |
| `third_party/isla` | Sail-to-Isla exporter and symbolic execution tools |

Install development tools in the existing user environment. Use an existing
opam switch for OCaml packages. The commands below use `default`. A separate
project switch is not required.

WANI remains a separate development checkout. Its module ABI can change during
joint development. The toolchain checks below do not need a WANI checkout.
Native API modules require an SDK built with caller-owned LastError storage,
including the WINE internal-access patch (WANI commit `5c48a88` or later).
Modules above 16 MiB also need the larger runtime input limit from WANI commit
`44a33f6` or later. This includes the callback fixture with debug information.
WANI commit `72bcc2b` removes repeated Windows page queries for bulk operations
inside its known read/write linear prefix. Use it for generic model execution.

## Tools

| Tool | Version used | Purpose |
| --- | --- | --- |
| Zig | `0.17.0-dev.261+3d1fb4fac` | Zig compilation, C compilation, Wasm linking, and build graph |
| opam | `2.5.2` | OCaml package installation |
| OCaml | `5.3.0` in the existing `default` switch | Sail and its exporter |
| Dune | `3.23.1` in `default` | OCaml builds |
| Sail | Commit `aa9caae7572aae1c6b2961e70415335bff894d24` | Model compilation and export |
| Z3 CLI | `4.12.2`, from `z3-solver==4.12.2.0` | Sail type constraints |
| Z3 shared library | `4.8.12` from Ubuntu | Isla's native solver interface |
| wasm-tools | `1.264.0` | Wasm validation and inspection |
| Rust | `1.97.1` | Isla host tools |
| Wasm LLD | `21.0.0` | Native SDK module layout and linking |
| Node.js | `22.21.1` | Standard wasm32 integration checks |

The Zig version is recorded in `.zigversion`. The required system development
packages are `build-essential`, `pkg-config`, `libgmp-dev`, `zlib1g-dev`,
`libz3-dev`, and `binutils`. Check their availability before installing them.

Install the Z3 command with uv. Install wasm-tools from its Linux release
archive or with Cargo:

```sh
uv tool install z3-solver==4.12.2.0
cargo install wasm-tools --version 1.264.0 --locked
```

The CLI and shared library versions are separate dependencies. A Z3 CLI install
does not replace the shared library that Isla links against. Keep that link
explicit when changing either version.

## Sail and Isla

Pin Sail to the compiler submodule's exact commit, then install it in the
existing switch:

```sh
sail_revision=$(git -C third_party/sail rev-parse HEAD)
opam pin add --switch=default --no-action --yes \
    "git+file://$(pwd)/third_party/sail#$sail_revision"
opam install --switch=default --yes --jobs=8 sail
```

Build and install the Isla plugin with the same OCaml environment:

```sh
(
    cd third_party/isla/isla-sail
    opam exec --switch=default -- dune build --release
    opam exec --switch=default -- dune install \
        --prefix="$(opam var prefix --switch=default)" sail_isla_backend
)
```

Use `sail -isla` to select the installed plugin. This avoids the upstream
`isla-sail` launcher script. To select the existing switch in the current shell:

```sh
eval "$(opam env --switch=default --set-switch)"
sail -version
sail -help
```

For direct access from other shells, expose the installed native executable in
the user PATH. If no other `sail` command is installed there:

```sh
ln -s "$(opam var bin --switch=default)/sail" "$HOME/.local/bin/sail"
```

This compiler commit reports `Sail 0.20.3`, while its opam package version is
`0.20.2`. Use the Git commit to identify the compiler build.

Install the Isla commands used for function execution, instruction traces, and
properties:

```sh
cargo install --path third_party/isla --locked --jobs=8 \
    --bin isla-execute-function --bin isla-footprint --bin isla-property
```

Sail's plugin API can change between commits. Rebuild the plugin after a Sail
update, then run both model export paths before accepting the new version pair.

## Build and checks

Compile a Zig/C fixture for both freestanding Wasm widths and validate both
binaries. Run the wasm32 binary in Node.js:

```sh
zig build check-toolchain
```

This check covers wrapping arithmetic, Zig labelled switches, forced direct
and indirect tail transfers, and C object linkage. It uses boundary inputs and
a transfer chain longer than one million steps. The fixture contains no x86
instruction implementation. The wasm64 check establishes binary validity;
WANI native-address execution needs separate Windows runtime tests.

Build the x86 model's C reference and Isla IR:

```sh
zig build model-c
zig build model-ir
```

Outputs go to `build/model/`. The build exports the pinned Git snapshot into
separate staging directories for C and IR. It applies the reviewed
[platform access-kind patch](../model/patches/README.md) to both staged copies.
The upstream submodule stays unchanged. The build does not apply the upstream
`test-generation-patches`.

To check Isla's solver interface with the system shared library:

```sh
cargo test --manifest-path third_party/isla/Cargo.toml \
    -p isla-lib --release --locked smt:: -- --test-threads=1
```

Generated files and local build caches are excluded from Git. Keep changes to
upstream sources as explicit, reviewable patches or upstream commits.

## Host tools

The host compiler uses Rust. It reuses the pinned Isla parser and uses
`num-bigint` for exact Sail mathematical integers. Cargo.lock fixes the host
dependency versions separately from Isla's standalone tools.
`iced-x86` supplies bounded instruction-address suggestions. Sail decoding,
staging guards and generic dispatch determine execution.

```sh
cargo build --locked -p win32wasmify
cargo run --locked -- inspect-model build/model/x86.ir
zig build test
```

For Rust formatting, select this package explicitly. `cargo fmt --all` also
walks the path dependency's workspace:

```sh
cargo fmt --package win32wasmify -- --check
cargo clippy -p win32wasmify --all-targets --no-deps -- -D warnings
```

The host integration suite builds the generic Zig runtime for both freestanding
Wasm widths. It runs native Zig tests and wasm32 execution tests. It also emits
standalone PE projects and runs their `build.zig` files. These tests need `zig`,
`wasm-tools`, and `node` on the process PATH.

To emit and build a PE with the current `standard32` validation profile:

```sh
cargo run --locked -- emit-pe build/model/x86.ir IMAGE.exe build/generated
zig build --build-file build/generated/build.zig -Doptimize=ReleaseSafe
```

Use `emit-pe MODEL IMAGE DIRECTORY [PROFILE] [LOAD_BASE] [--hints FILE]`. The profile defaults
to `standard32`; `wani-native64` selects the WANI v5 memory64 contract. A load
base can be decimal or hexadecimal. The output is
`build/generated/zig-out/bin/program.wasm`.

Release builds remove debug information by default. Use `-Dstrip=false` to
retain it. Debug builds retain it by default. The final module still contains
the model archive and residual interpreter; stripping removes compiler debug
sections, not model coverage.

The generated project contains `stages.bin` for guarded model continuations,
`stages.json` for their addresses and evaluation work, `blocks.zig` for tail-call
entries, and `regions.zig` for labelled-switch groups. `semantics.zig` contains
automatically selected typed Sail functions. `specialization.json` records
accepted functions and rejection reasons. `instructions.json` records complete
instruction lowering and its rejection reasons. Generic bodies remain available for
other calls and partially resumed frames. Build either control-flow
representation:

```sh
zig build --build-file build/generated/build.zig -Dregions=true
zig build --build-file build/generated/build.zig -Dregions=false
```

The `translation_staged`, `translation_fallback`, `translation_compiled`,
`translation_lowered`, `translation_effects` and `translation_promoted` exports report runtime path
counts. Configuration calls are excluded from the compiled and instruction
counts. Promoted instructions keep finite register values in typed storage
across guest instructions; generic execution and host writes synchronize that
storage with canonical model values.

`translation_tls_callbacks` reports completed executable TLS callbacks, including
thread and process notifications. `translation_dll_calls` counts completed
DllMain calls. `translation_loader_status` is `0xc0000142` for a static attach
failure and zero on normal startup. This failure is a guest loader outcome;
`translation_failure` continues to report translator execution errors.
`image.json` records the initial thread address, LastError field and each
module's TLS directory. `thread.mem` holds the guest-width TEB prefix, PEB
image-base field, static module-slot array and aligned TLS templates.
Generated startup selects FS for PE32 and GS for PE32+ through model state.
It reads callback targets from current guest memory before each call.

Supply dependencies by the names used in import tables. Repeat `--dll` for each
available library. An unused supplied library does not become a loaded module.

```sh
cargo run --locked -- emit-pe build/model/x86.ir app.exe build/app wani-native64 --dll app-core.dll=dependencies/app-core.dll --dll helpers.dll=dependencies/helpers.dll
```

Libraries use their preferred bases when available. A conflicting preferred
range is relocated to a free aligned address. Resolution includes ordinals and
forwarders, and all imports resolve before any IAT changes. Supplied libraries
take precedence over SDK catalog names. Standard wasm32 supports supplied DLLs
whose imports resolve within the supplied graph. LastError, ExitProcess and
module-query APIs also work in standard32. Other SDK services require native64.
The native64 profile reserves addresses below `0x10010000` for WANI's low guard
and maximum Wasm allocation. DLLs whose preferred bases fall there are relocated
from 1 GiB. Explicit native image addresses in that range report a capability
error before generation.
The main executable is first in `image.json`'s module list; subsequent modules
are in dependency initialization order. Their bytes are packed in `image.mem`
with explicit offsets, sizes and protections. Limits are 256 supplied libraries
and 512 MiB of loaded image bytes.
Export forwarding is limited to 256 resolution steps, including the final
address lookup.

Ordered effect functions execute model loads, stores, register writes and
diagnostics in sequence. Their entry preconditions run before any effect.
`instructions.json` records their operation counts. These functions commit
individual writes in model order and have no aggregate result ports. The
`translation_effects` counter includes a completed typed body that raises a
modeled exception at the public call boundary. A memory fault that interrupts
the body does not increment that counter. A rejected specialization retains
its generic continuation.

Hints use image-relative RVAs in decimal JSON integers. For example:

```json
{"entries": [4096, 4100], "regions": [[4096, 4100, 4112]]}
```

An RVA can suggest another decoding entry, including an overlapping instruction
stream. Region membership selects generated grouping. The runtime still uses
the canonical guest PC, byte and configuration guards, and generic fallback.
Empty, oversized or ambiguous regions report a hint error. Automatic discovery
scans at most 1 MiB of executable bytes and stages at most 4096 entries. It omits
trailing zero padding. Supplied entries beyond that budget retain generic
execution. Hints can improve the output without becoming a correctness input.

## Win32 API programs

Build the WANI guest SDK in its existing checkout. The script installs it in
the user environment:

```sh
bash ../WANI/scripts/build-sdk.sh 64
```

Generate either PE width with `wani-native64`, then link the generated project
to the WANI wasm64 SDK:

```sh
cargo run --locked -- emit-pe build/model/x86.ir \
    build/fixtures/win32-api64.exe build/api wani-native64
zig build --build-file build/api/build.zig \
    -Dwani-sdk="$HOME/.local/share/wani/sdk64"
```

The build uses Zig for the generated object and `zig cc` for the typed C bridge.
Wasm LLD links shared memory as `wani_v5.memory`, puts data above the guarded
low page, and places a 64 KiB stack after data. Set `-Dwasm-ld=PATH` to select
the linker. All translated guest widths use the wasm64 SDK for this profile.
PE32 arguments, return values and pointer widths remain 32-bit where required.
The bridge calls WANI's public `wani_initialize_guest` SDK entry.

The current adapter catalog covers selected kernel32/kernelbase integer, file,
stream, clock and process APIs. Unknown imports report an unresolved import.
GetModuleHandleA/W and GetProcAddress query loaded PE modules. They support
ASCII basenames, named exports, ordinals, data exports and loaded forwarder
targets. Query imports also expose the supported SDK API catalog through virtual
kernel32/kernelbase PE images. Unknown SDK procedures and SDK ordinals report
capability errors. Full paths and non-ASCII module identities remain open.

LoadLibraryA/W and FreeLibrary support runtime dependency loading, primary-thread
TLS, guest initializers, shared references, failed-attach rollback and nested
loader calls. `--dll NAME=PATH` supplies a dependency for static startup;
`--runtime-dll NAME=PATH` embeds file bytes for later LoadLibrary calls. Runtime
resources do not add preloaded modules or staged instruction addresses. Native
execution can also read DLL files supplied through WANI's input directory after
the generated Wasm has compiled. Supply that directory with the test runner's
`-InputSourceDirectory` option. Basename lookup is ASCII and case insensitive.
See [dynamic loader validation](validation-dynamic-2026-12-06.md) for limits.

Build and run the portable module-query fixture:

```sh
cargo run --locked -- emit-pe build/model/x86.ir build/fixtures/lookup64.exe \
    build/lookup-standard --dll exports=build/fixtures/exports64.dll
zig build --build-file build/lookup-standard/build.zig
node tests/runtime/run-pe.mjs build/lookup-standard/zig-out/bin/program.wasm 13
```

The `lookup-sdk32.exe` and `lookup-sdk64.exe` variants also resolve and call
GetTickCount64 and CloseHandle at runtime. Generate those with `wani-native64`
and supply the matching exports DLL. Use the wasm64 SDK for both guest widths.
Asynchronous I/O, security attributes, callbacks and general structure conversion
still need adapters. See the implementation record for the supported profile.

The native profile compiles with the same `zig build` command. Run Windows
checks from a Windows-local directory with PowerShell 7.4 or later. Copy
`tools/test-wani.ps1` to that directory, then use:

```powershell
.\test-wani.ps1 -Runtime 'C:\Projects\WANI\build\wani.exe' `
    -SourceModule 'C:\Artifacts\program.wasm' -ExpectedExitCode 13
```

The runner copies its input to a unique Windows-local directory and executes
it twice. A WSL UNC source is permitted only for that boundary copy. Runtime
and working-directory paths must be Windows-local. `-Fuel` sets the execution
budget; its default is 50000000000. The dynamic DLL integration uses
`-Fuel 500000000000` because newly loaded code runs through generic execution.
Full generic PE execution
is still subject to the performance limitation in the implementation record.

The [environment validation record](feasibility.md#environment-preparation)
lists the checks performed and the remaining external primitive gaps.
