# Implementation

The current execution architecture is defined in [host-translation.md](host-translation.md).
Both build-time entries and runtime misses use the same Sail partial evaluator.

## Compiler

`src/stage.rs` evaluates decode paths until a dynamic input or effect.
`src/replay.rs` partially evaluates repeated staging paths. Each reuse
checks folded bytes and branch outcomes and recomputes PC-dependent values.
`src/template.rs` separates the suspended continuation from its operands and
looks up a reusable body before specialization. `src/compact.rs` indexes the
operations and operands that `src/translate.rs` uses for constant propagation.
The compiler propagates constants through branches, function parameters, return
values and architectural state. Equal facts survive joins. Unknown effects remove
facts. Folded instruction bytes require execute permission and byte guards.
The runtime reads the remaining bytes and ordinary memory.
The AOT budget stops discovery at an entry boundary. A required host entry
that exceeds a compiler capability limit reports an error.

`src/direct.rs` maps the specialized typed IR to a structured Zig AST.
`src/zig.rs` prints that AST. Fixed bitvectors use unsigned integers; mathematical
integers retain arbitrary precision. Records, tagged unions, enumerations and
vectors have concrete Zig types. Model control flow becomes labelled switches.
Residual helper and model-group calls use normal Zig calls so LLVM can inline
and simplify them. Common residual CFGs retain their locals in one function;
the large-CFG path requires more than 256 reachable blocks and 256 locals.
Application and host code-module compilation use `ReleaseFast` with LLVM,
followed by Binaryen `wasm-opt -Oz`. Dynamic modules retain `dylink.0` and
their imported memory/table contracts. Cache identities include the optimizer
version. Packages include the optimizer executable.
See [optimization.md](optimization.md) for the optimization contract.
The application dispatcher checks the architectural PC at each instruction
boundary. A sorted index supplies the unit number and the data offset. A
region predicts the next record. A wrong prediction falls back to exact
lookup. The loop calls one unit through a function table and checks the
result before continuing. Unknown and stale entries use the host service.
This keeps the dispatch stack bounded without tail calls.

`src/abstract_domain.rs` shares concrete primitive evaluation, constant-effect
policy, constant facts and integer bounds between compiler passes. Translation
still uses context-sensitive specialization; range analysis uses a symbolic DAG.
These passes have different transfer operations.

Application initialization uses host-evaluated user-mode state. Application
modules contain specialized instructions, architectural state, memory services,
PE loading, dispatch and API adapters. The general decoder, model IR and staging
frames remain compiler inputs. `emit-pe` uses `aot::compile` to stage one
entry at a time and write bounded units. The root object contains the runtime
and dispatch tables. Each unit provides guards and templates first used
in that unit. `src/unit.rs` assigns recurring handlers to their first unit
and defines calls between objects. LLD links
all objects before Wasm optimization. Reference tests can compile typed model
IR through the library API.

## Host service

`src/service.rs` validates the model identity and typed architectural request,
stages the requested instruction and checks the code cache. On a miss it
stages up to 15 nearby suggestions, shares templates and residual helpers
within the batch, and invokes Zig and LLVM. Code-cache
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

WANI is the source of mapping state for the native backend. `vm_query` supplies
commit state and guest permissions for reads, writes, byte guards and fetch.
The application's allocation list records ownership for cleanup. The WANI VM
also places PE32 SDK allocations within the 32-bit address range and retains
logical execute permission without executable host pages for x86 bytes.

## SDK and application packages

`build.rs` embeds the SDK's `pe-exports.json`. `src/api.rs` uses it to bind
imports and build guest thunks. `runtime/imports.zig` handles loader services,
guest ABI arguments, LastError storage and synchronous callback reentry.
Ordinary APIs pass through one `wani_pe_invoke` interface. WANI's
`sdk/pe/discover.py` combines public declarations, Wine module exports and
linkable SDK symbols. `sdk/pe/bridge.zig` instantiates ordinary calls from
compiler-translated types. Explicit adapters remain in `guest/pe.c` and
`sdk/pe/exports.inc`; execution and layout restrictions are metadata.
The translator consumes the catalog, including DLL aliases, ordinals,
guest architectures and cdecl/stdcall conventions. Synthetic images grow with
the export data. Static import targets and their execution dependencies
receive AOT priority within the budget. The host compiler handles all
remaining targets. The import hook searches addresses
with a binary search.
The catalog and PE callback contexts use their required current layout directly.
SDK module lookup has one generated native export table. Explicit PE adapters
must resolve a public declaration and DLL binding during SDK construction.

`runtime/callback.zig` constructs Win64 register, shadow-space and stack
arguments, or x86 stdcall stack arguments. Callback entry suspends the current
machine and resumes dispatch with the same instruction budget. Callback return
restores the suspended state while retaining guest memory effects. SDK calls
inside a callback can enter another callback.

`src/bundle.rs` writes a Windows package with the application, model, native
translator, catalog and compiler tools. WANI checks its component hashes and
passes the required SDK ABI to the application. The translator selects tools
beside its executable and retains its versioned code cache. See
[sdk-integration.md](sdk-integration.md) for commands and scope.

See [validation.md](validation.md) for current evidence and
[execution-profile.md](execution-profile.md) for limits.
