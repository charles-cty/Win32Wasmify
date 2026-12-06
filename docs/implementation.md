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
The application dispatcher uses regions or block tail transfers. Each static
entry calls its specialized function directly through a comptime function
parameter. Unknown targets leave the region and request host compilation.
`src/abstract_domain.rs` shares concrete primitive evaluation, constant-effect
policy, constant facts and integer bounds between compiler passes. Translation
still uses context-sensitive specialization; range analysis uses a symbolic DAG.
These passes have different transfer operations.

Application initialization uses host-evaluated user-mode state. Application
modules contain specialized instructions, architectural state, memory services,
PE loading, dispatch and API adapters. The general decoder, model IR and staging
frames remain compiler inputs. `emit-pe` uses `compile_application`, with explicit
compiled entries after specialization. It emits one semantics source unit and
has no split model-object path. Reference tests can compile typed model IR
through the library API.

## Host service

`src/service.rs` validates the model identity and typed architectural request,
stages the requested instruction and up to 15 nearby suggestions, specializes
each entry, shares residual helpers, and invokes Zig and LLVM. Code-cache
identity includes the model, compiler sources, Zig version, output profile, ABI,
address, guarded state and code snapshot. Runtime code modules import the
application memory, function table and stack pointer.

`runtime/translation.zig` serializes bounded requests. The application and code
module compare an ABI fingerprint covering model identity, Zig version, runtime
sources and state layout. The host loader allocates and relocates code-module
data and table entries before initialization and execution. Stale guards return
before instruction effects. Each module lists its guarded entry addresses, and
the host registers the module at every listed address. Compiled modules stay
alive for the session. Available code snapshots extend to 128 bytes. Speculative
reads restore fault metadata and stop at unavailable or nonexecutable memory.
Discovery cannot raise an architectural fault on an unexecuted path.
If optional-entry specialization or lowering fails, the service retries the
requested entry alone. A capability limit at that requested entry remains an
explicit compilation error.

`tools/run-standard.mjs` implements the standard Wasm integration host. A worker
thread owns its persistent JSON compiler process. WANI
routes translation through its broker, invokes the native Windows translator,
precompiles its Wasm output and transfers the artifact to the worker. The worker
loads the artifact into its existing store. The broker retains one framed binary
compiler process per session. The worker has no model compiler.

Model trace is a translation option and is disabled by default. The compiler
removes calls whose effects consist only of diagnostic event emission. Zig
comptime removes event allocation from the remaining logging interface. API
effects, guest faults and architectural state updates remain observable.
Trace mode is part of the ABI fingerprint and cache identity. Release linking
removes names; dynamic code modules retain their required `dylink.0` header.

## Memory and validation

`standard32` uses software guest mappings in standard wasm32. `wani-native64`
uses WANI native addresses and volatile accesses. PE32 guest layout is retained
under either output width. The memory contract requires joint compiler and
runtime support; wasm64 alone does not supply native addresses.

See [validation.md](validation.md) for current evidence and
[execution-profile.md](execution-profile.md) for limits.
