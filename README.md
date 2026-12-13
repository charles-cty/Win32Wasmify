# Win32Wasmify

Win32Wasmify translates PE32 and PE32+ Windows programs through a Sail formal
model into Zig, then compiles them to freestanding WebAssembly for WANI.

Sail is a build-time semantic source. Model functions become typed Zig functions.
Known instruction bytes and CPU configuration are inputs to partial evaluation.
Zig and LLVM optimize the remaining code in `ReleaseFast`; Binaryen then runs
`wasm-opt -Oz`. Unknown or stale instruction entries
request compilation from a shared host service. The host loads the new Wasm code
into the application memory and function table. CFG recovery improves structure
without restricting valid execution.

The backend shares guarded instruction handlers across compilation units.
A sorted PC index selects the handler and its address-specific data. Region
hints predict the next index. Runtime misses use a persistent host compiler, which
can register up to 16 entries in one Wasm module. Release output removes model
trace operations and function names. Use `emit-pe --trace` for model diagnostics.
The current validation status is recorded in [implementation.md](docs/implementation.md).

- [Design](docs/design.md)
- [Shared host translation](docs/host-translation.md)
- [Residual optimization](docs/optimization.md)
- [WANI SDK integration and packages](docs/sdk-integration.md)
- [Execution contract](docs/execution-profile.md)
- [Guest exceptions and delayed imports](docs/guest-exceptions.md)
- [Environment and build commands](docs/development.md)
- [Model and toolchain audit](docs/feasibility.md)
- [Current validation](docs/validation.md)

```sh
git submodule update --init --recursive
zig build check-toolchain
zig build model-ir
zig build model-c
zig build fixtures
bash ../WANI/scripts/build-sdk.sh 64
zig build check-compiled
cargo test --locked -p win32wasmify
```

Generate and build a PE project:

```sh
cargo run --locked -- emit-pe build/model/x86.ir build/fixtures/image64.exe build/example
zig build --build-file build/example/build.zig
```

`emit-pe` defaults to `wani-native64`. Use the WANI wasm64 SDK when the image
needs SDK APIs. PE32 retains 32-bit guest pointers with that output profile. Standard
memory64 and WANI native64 have different memory contracts; matching address
width alone does not establish equivalent behavior.

The executable, DLLs and import thunks share one [AOT budget](docs/optimization.md#process-wide-aot-budget).
Use `--aot-entries 0` to compile guest instructions on demand. Use
`--unit-entries` and `--unit-slots` to control the size of each Zig object.
When all entries in a batch reuse existing handlers, the compiler writes
only their data. The generated `translation.json` records staging reuse,
template hits, data sizes, object counts, limits and the stop reason.
Keep the host compiler available for all execution profiles.

Build the WANI SDK before building the Rust translator. `WANI_SDK` selects its
directory; the WSL default is `$HOME/.local/share/wani/sdk64`. The SDK supplies
the PE export catalog and typed API adapters. Ordinary exports are
discovered from declarations, Wine DLL definitions and linkable SDK symbols.
The translator supplies PE loading,
guest calling conventions and Sail instruction specialization.

A Windows application package includes the application Wasm, native translator,
model IR, SDK catalog, Zig distribution, Wasm linker and Binaryen. Run it with
`wani.exe run PACKAGE_DIRECTORY --mount C:\ HOST_WORKSPACE --mount-ro C:\app HOST_DLL_DIRECTORY --cwd C:\`. WANI checks
component identities, supplies the translation service and selects the code cache.
See the [package commands and limits](docs/sdk-integration.md).
