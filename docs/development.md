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
inside its known read/write linear prefix. The host-translation extension requires WANI commit `99af472` or later, with
the broker and worker built from the same revision.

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
| Binaryen | `134` | Wasm post-optimization for applications and code modules |
| Rust | `1.97.1` | Isla host tools |
| Wasm LLD | `21.0.0` (WSL), `21.1.8` (Windows) | Native SDK module layout and linking |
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
zig build check-compiled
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
[model patches](../model/patches/README.md) to both staged copies.
The upstream submodule stays unchanged. The build does not apply the upstream
`test-generation-patches`.

To check Isla's solver interface with the system shared library:

```sh
cargo test --manifest-path third_party/isla/Cargo.toml \
    -p isla-lib --release --locked smt:: -- --test-threads=1
```

Generated files and local build caches are excluded from Git. Keep changes to
upstream sources as explicit, reviewable patches or upstream commits.

## Host tools and generated code

Build the WANI wasm64 SDK before Cargo. The translator embeds the SDK's PE
catalog at build time. `WANI_SDK` selects a directory that contains
`pe-exports.json`; the WSL default is `$HOME/.local/share/wani/sdk64`.
The SDK build requires uv, Python, Clang, LLVM nm, Wasm LLD, Zig, Git, cc and
widl. Its discovery step checks link closure and publishes the catalog.
Wait for the SDK build to finish before building the translator. Windows
discovery uses the LLVM tools in the WASI SDK.
Translated applications and the native translation service use upstream Wasm
LLD. The WASI SDK linker has different stack-placement defaults. Select the
upstream executable with `-Dwasm-ld` when it is not first on PATH.

```sh
bash ../WANI/scripts/build-sdk.sh 64
export WANI_SDK="$HOME/.local/share/wani/sdk64"
```

The Rust host uses the pinned Isla parser and exact mathematical integers.
`iced-x86` supplies bounded address suggestions. Sail semantics and runtime
code guards determine execution. Discovery does not restrict valid addresses.

```sh
cargo build --locked -p win32wasmify
cargo run --locked -- inspect-model build/model/x86.ir
cargo fmt --package win32wasmify -- --check
cargo clippy --locked -p win32wasmify --all-targets --no-deps -- -D warnings
cargo test --locked -p win32wasmify
```

Generate a standalone PE project:

```sh
cargo run --locked -- emit-pe build/model/x86.ir build/fixtures/image64.exe build/generated
zig build --build-file build/generated/build.zig
```

The PE output contains specialized typed instruction functions, PE bytes
and the process environment. Keep `dispatch.bin` and `sites.bin` with the
generated sources. Zig embeds both files in the application. By default,
the dispatcher checks the predicted next PC in a region before a binary
search. Build with `-Dregions=false` to use binary search on every lookup.
`emit-pe` defaults to `wani-native64`. Select `standard32` explicitly for
standard Wasm execution checks.
`--trace` retains model diagnostic events during translation. It is disabled by
default and applies to both application entries and runtime code modules.
Release linking strips function names. Use `-Dstrip=false` to retain application
function names. Wasm post-optimization removes DWARF before its optimization
passes; Binaryen 134 cannot retain all Zig DWARF line records.
`-Dstack-bytes` sets the generated Wasm stack reservation. The default is
16 MiB. This stack is separate from the architectural x86 stack.
The default pipeline is `ReleaseFast` with LLVM, followed by Binaryen
`wasm-opt -Oz`. Install Binaryen 134 and put `wasm-opt` on PATH. Generated builds
accept `-Dwasm-opt=/path/to/wasm-opt` to select the executable. Host translation
uses the same post-optimization stage and includes its version in cache keys.
Application compilation and host-compiled instruction modules use this mode.
Use `-Doptimize=ReleaseSafe` for extra generator diagnostics. The execution
contract retains explicit guest faults and validity guards in every mode.
See [optimization.md](optimization.md) for the specialization and optimization
boundary and scalar-lowering requirements.
`zig build check-loader` checks static DLL lifecycle, embedded dynamic DLLs,
and nested guest callbacks with the compiled backend.

Use `--dll NAME=PATH` for static dependencies. `--runtime-dll NAME=PATH` embeds
DLL file resources without preloading them. Dynamic code requests a new compiled module through the shared host service. The supported loader
profile is stated in the implementation record.

## WANI native execution

Build the SDK in the WANI checkout:

```sh
bash ../WANI/scripts/build-sdk.sh 64
cargo run --locked -- emit-pe build/model/x86.ir build/fixtures/image64.exe build/native wani-native64
zig build --build-file build/native/build.zig -Dwani-sdk="$HOME/.local/share/wani/sdk64"
```

Both PE machine widths use the wasm64 SDK with this profile. PE32 arguments,
return values and nested structures retain their required 32-bit layout.
The source compiler and WANI must preserve the native memory contract together.

Copy `tools/test-wani.ps1` to a Windows-local directory. The script accepts the
Wasm module as `-SourceModule`, the runtime as `-Runtime` and optional DLL files
as `-InputSourceDirectory`. WSL UNC paths are boundary-copy sources only. The
runner executes twice in a Windows-local directory. `-Fuel` sets the execution
budget. Its default is 50000000000. Native validation is recorded separately
from standard Wasm execution.

## Host translation commands

`serve MODEL.ir CACHE_DIRECTORY PROFILE` reads one JSON request per line and
writes one JSON response per line. Model loading persists for that process.
`serve-binary MODEL.ir CACHE_DIRECTORY PROFILE` reads repeated frames, each with a
little-endian u32 JSON byte length followed by the request. Each response has a
little-endian u32 Wasm byte length followed by the module. Request lengths must
be 1 through 32768. Clean EOF ends the service. Diagnostics use stderr; a compile
failure ends the binary service with a nonzero status. WANI retains one binary
service per session. The Node integration host retains one JSON service in a
worker thread. Both retain the parsed model across requests.

Requests include the trace mode and up to 128 available executable bytes.
The compiler independently specializes up to 16 suggested entries and shares
equal residual helpers in one code module. Discovery is bounded and optional;
each entry has its own code and decode-context guards.

Configure a loose Windows module with `--translator`, `--translation-model`
and `--translation-cache`. Use Windows-local absolute paths and a native Windows
translator build. Zig, Wasm LLD and Binaryen must be in the broker environment. A
[package](sdk-integration.md#windows-application-package) supplies its native
translator, model, Zig, Wasm LLD, Binaryen and default cache automatically. Build the
application and runtime code modules with the same Zig version and runtime
sources; ABI mismatches stop before execution.

The standard integration host accepts compiler, model and cache paths:

```sh
node tests/direct/run-host-pe.mjs build/example/zig-out/bin/program.wasm \
    target/debug/win32wasmify build/model/x86.ir build/code-cache
cargo test --locked -p win32wasmify --test host_translation
```

Windows host-translation checks also use global Zig `0.16.0`. Zig `0.17.1`
changed the reflection API used by this backend. Use the same supported Zig
version for an application and its runtime code compiler. Wasm LLD 21 or newer
is required for native64 code modules. Set compiler tool paths after Visual
Studio shell initialization, which can change PATH and the current directory.

Run `cargo test --test host_translation` to prepare the generated instruction
fixture. Copy `tools/test-host-wani.ps1` to a Windows-local path, then run it
with `-ProjectSource`, `-GeneratedSource` (the generated `build/host-translation`
directory), `-Runtime`, `-Translator`, `-TranslationModel` and `-TranslationCache`.
The first two paths are copy sources and can cross the WSL boundary. The tools,
cache and working directory must be Windows-local. The script builds a native64
application with no AOT instruction entries and runs the real broker/compiler/
worker path twice. `-ZigExecutable` and `-LinkerExecutable` select global tools.
