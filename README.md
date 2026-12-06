# Win32Wasmify

Win32Wasmify translates PE32 and PE32+ Windows programs through a Sail formal
model into Zig, then compiles them to freestanding WebAssembly for WANI.

Sail is a build-time semantic source. Model functions become typed Zig functions.
Known instruction bytes and CPU configuration are inputs to partial evaluation.
Zig and LLVM optimize the remaining code. Unknown or stale instruction entries
request compilation from a shared host service. The host loads the new Wasm code
into the application memory and function table. CFG recovery improves structure
without restricting valid execution.

The backend now emits compiled typed functions and guarded continuations. The earlier
prototype is checkpointed at `eb7b085`. Its Sail IR interpreter, model archive
and runtime stage restoration have been removed from the production path.
Application modules also exclude the general x86 decoder and executor.
The current validation status is recorded in [implementation.md](docs/implementation.md).

- [Design](docs/design.md)
- [Shared host translation](docs/host-translation.md)
- [Execution contract](docs/execution-profile.md)
- [Environment and build commands](docs/development.md)
- [Model and toolchain audit](docs/feasibility.md)
- [Current validation](docs/validation.md)

```sh
git submodule update --init --recursive
zig build check-toolchain
zig build model-ir
zig build model-c
zig build fixtures
zig build check-compiled
cargo test --locked -p win32wasmify
```

Generate a typed model or a PE project:

```sh
cargo run --locked -- emit-runtime build/model/x86.ir build/compiled-model
cargo run --locked -- emit-pe build/model/x86.ir build/fixtures/image64.exe build/example
zig build --build-file build/example/build.zig
```

`emit-pe` defaults to `wani-native64`. Use the WANI wasm64 SDK when the image
needs SDK APIs. PE32 retains 32-bit guest pointers with that output profile. Standard
memory64 and WANI native64 have different memory contracts; matching address
width alone does not establish equivalent behavior.
