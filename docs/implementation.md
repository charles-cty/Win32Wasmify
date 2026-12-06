# Implementation

The current execution architecture is defined in [host-translation.md](host-translation.md).
Both build-time entries and runtime misses use the same Sail partial evaluator.

## Compiler

`src/stage.rs` evaluates decode paths until a dynamic state read. `src/translate.rs`
compiles the suspended continuation with context-sensitive constant propagation.
The compiler propagates constants through branches, function parameters, return
values and architectural state. Equal facts survive joins. Unknown effects remove
facts. Executable-memory constants add byte guards; ordinary memory stays dynamic.
Explicit budgets report compiler capability errors.

`src/direct.rs` maps the specialized typed IR to a structured Zig AST.
`src/zig.rs` prints that AST. Fixed bitvectors use unsigned integers; mathematical
integers retain arbitrary precision. Records, tagged unions, enumerations and
vectors have concrete Zig types. Model control flow becomes labelled switches.
The application dispatcher uses regions or block tail transfers.

Application initialization uses host-evaluated user-mode state. Application
modules contain specialized instructions, architectural state, memory services,
PE loading, dispatch and API adapters. The general decoder, model IR and staging
frames remain compiler inputs. `emit-runtime` is a model compiler diagnostic;
`emit-pe` uses `compile_application` and does not link that diagnostic runtime.

## Host service

`src/service.rs` validates the model identity and typed architectural request,
stages one instruction, specializes it, and invokes Zig and LLVM. Code-cache
identity includes the model, compiler sources, Zig version, output profile, ABI,
address, guarded state and code snapshot. Runtime code modules import the
application memory, function table and stack pointer.

`runtime/translation.zig` serializes bounded requests. The application and code
module compare an ABI fingerprint covering model identity, Zig version, runtime
sources and state layout. The host loader allocates and relocates code-module
data and table entries before initialization and execution. Stale guards return
before instruction effects. Compiled modules stay alive for the session.

`tools/run-standard.mjs` implements the standard Wasm integration host. WANI
routes translation through its broker, invokes the native Windows translator,
precompiles its Wasm output and transfers the artifact to the worker. The worker
loads the artifact into its existing store. The worker has no model compiler.

## Memory and validation

`standard32` uses software guest mappings in standard wasm32. `wani-native64`
uses WANI native addresses and volatile accesses. PE32 guest layout is retained
under either output width. The memory contract requires joint compiler and
runtime support; wasm64 alone does not supply native addresses.

See [validation.md](validation.md) for current evidence and
[execution-profile.md](execution-profile.md) for limits.
