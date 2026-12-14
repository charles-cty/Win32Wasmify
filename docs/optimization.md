# Optimization in the translation pipeline

Binary lifting, partial evaluation, typed Zig generation, Zig compile-time
evaluation, LLVM optimization and Wasm optimization form one translation
pipeline. Instruction bytes, CPU configuration and the instruction-set model
are static inputs. The output retains dynamic architectural effects and
removes model execution machinery where the compiler can prove equivalence.

## Process-wide AOT budget

`emit-pe` applies one set of limits to the executable, supplied DLLs, TLS
callbacks, hints and import thunks. The first limit reached stops admission.
Set any `--aot-*` limit to zero for host-only instruction compilation.

| Option | Default | Work charged |
|---|---:|---|
| `--aot-entries` | 128 | Distinct addresses attempted, including failed staging |
| `--aot-functions` | 4096 | Residual function instances before sharing |
| `--aot-slots` | 131072 | Reached IR instructions across those instances |
| `--aot-steps` | 2000000 | Specialization worklist visits, including revisits |

The compiler checks each new instance, slot and worklist visit during
specialization. A limit discards the incomplete entry. Its symbols and
functions cannot enter the shared index. The host can compile the address
on demand. The limits constrain work. Peak memory also depends on image
data, values, backend optimization and the host cache.

Discovery starts with executable and DLL entry points, TLS callbacks and
explicit hint RVAs. It then selects static IAT targets and their execution
dependencies. Dynamic lookup retains the full registry. A breadth-first
walk suggests direct targets and valid fallthroughs in executable memory.
The Sail model determines instruction semantics. The host can still receive
overlapping addresses, indirect targets and other undiscovered PCs.

One staging environment owns the initial state, mapped images, resolved
thread accessors and capture plans. Isolated runs share memory until a
write. A second pass discovers instruction bytes only if dynamic thread
state stopped the first pass before fetch. Release staging skips unit calls
with diagnostic-only effects after evaluation of their arguments.

When tracing is off, the environment keeps up to 64 recently used instruction
prefixes. The host decoder suggests a key that excludes immediates and
displacements. On the second occurrence the compiler records the Sail path
up to the suspension point or return. It folds constant computations and
keeps the operations that depend on the PC and fetched bytes.

On reuse, the plan performs the model's fetches with execute checks, verifies
all folded bytes and checks every dynamic branch on the recorded path.
It recomputes live frame values and staged writes. A failed check discards
the tentative result and runs Sail from the original state. Unsupported
effects and trace-enabled translation use ordinary staging. AOT can reuse
plans across batches. Host compilation can reuse them within a request.

Suspended frames keep a value only if a path can read it before a full
assignment. A partial write keeps the base value. The compiler remaps
branches in the reachable continuation and resumes each child once.
Backedges call the original function. Each entry uses the shared model
analysis and a local set of static facts. The compiler compares typed IR
for equality before it shares functions with the same hash. The Zig writer
streams the typed module to disk.

### Compact operations and template reuse

The partial evaluator lowers each source function on first use. The indexed
operation takes at most 12 bytes. Separate tables hold types, branch targets,
call arguments and references to shared expressions and locations. The source
model supplies source positions, staging and reference execution. The worklist
emits instructions for reachable slots and renumbers branch targets.

Before specialization, the compiler looks up the suspended stack by function,
resume position, local layout and remaining static values. Configuration facts
and known architectural values that affect specialization also enter the key.
The PC stays dynamic. Defined fixed bitvector locals of 16 through 64 bits
become parameters. These can include the next PC, immediates and displacements.
When a suspended register copy jumps to a common continuation, the entry
supplies the selected register value. Narrow decode selectors stay static.

Each address has its own guards, staged writes and trace events. The guard
checks contiguous runs of staged bytes, including execute permission at each
address. Residual fetches read guest memory at execution time. A template
hit skips specialization and emission of the body. The AOT index spans all
units of the process. A host request shares templates within its batch.

### Compilation units

Two positive limits determine when the compiler flushes a batch.

| Option | Default | Limit per batch |
|---|---:|---|
| `--unit-entries` | 32 | Accepted addresses, including template hits |
| `--unit-slots` | 65536 | Reached residual slots before function sharing |

If an entry exceeds the remaining unit space, the compiler discards the
partial result, writes the current unit and retries in an empty unit. Both
attempts consume dataflow steps. An entry too large for an empty unit stops
AOT admission. The host can supply it at execution time.

Each `unit_N.zig` owns the templates and entry handlers first used there.
Handlers can share a template when their guards or register layouts differ.
The compiler shares an entire handler when the template, configuration
guards, write destinations, source register and fetch length agree. This
requires a matching PC input, contiguous instruction bytes at that PC,
scalar bitvector writes up to 64 bits and no staged trace events. Other
entries retain individual handlers with their full guards.

The compiler streams records into `sites.bin`. Each record starts with a
unit-local handler tag. Shared handlers also receive the staged writes and
operand words in little-endian order, followed by the exact guard bytes.
When earlier units supply every handler, the batch adds data only.
After writing a new unit, the compiler releases the residual functions,
local sharing index and Zig AST. Later units can import a template through
its owner symbol. Explicit status codes preserve faults across objects
with different Zig error numbers.

The root object embeds the site data and the sorted `dispatch.bin` index.
Each 20-byte record contains a 64-bit guest PC and three 32-bit fields
for the unit, predicted successor and site offset. Zero indicates no
prediction. Other successor values are one-based record indices. Each
unit contributes one function pointer to the root table.

The Zig build compiles objects in sequence, including under `-j`. LLD links
them once and Binaryen optimizes the linked module. The unit limits bound
residual work for each object. The input model, loaded images, address table,
template index, final link and Wasm optimization still contribute to total
peak memory.

### Measurements

Each generated project contains `translation.json`. Counts for frames and
model steps include staged candidates. Dataflow steps include an interrupted
attempt. Counts before sharing include all instances constructed for accepted
entries, including variants superseded at joins. Final counts include only
reachable shared functions. `exit_slots` counts real model exits. The
`stop` field is null when the candidate stream runs out before a limit.
`model_steps` counts executed Sail IR instructions. `replay_hits` counts
successful staging replays. `template_hits` counts entries that reuse
a prior specialization.
`effect_dag_functions` counts scalar DAG functions with ordered effects.
`data_only_batches` counts batches that reuse all their handlers.
`units` lists each emitted object's handler count, slot counts before and
after sharing, final function count and source size. `batch_entries` counts
addresses in the batch that emitted the object. `entries` counts all
addresses routed to that object, including later reuse.
`zig_bytes` covers `semantics.zig` and all current `unit_N.zig` files.
`dispatch_bytes` and `payload_bytes` give the separate sizes of
`dispatch.bin` and `sites.bin`.

Durations in microseconds cover environment setup and analysis, discovery,
staging, specialization, sharing, Zig AST lowering and printing of the
generated semantics. Linux RSS fields give cumulative process high-water marks
in KiB, or null when unavailable. Model parsing, PE loading and the external
toolchain need separate process measurements. Use a fresh directory for
each cold build.

## Compiler configuration

Applications and runtime code modules use `ReleaseFast` with LLVM, followed
by Binaryen `wasm-opt -Oz`. Binaryen 134 is a required compiler tool. Generated
builds accept `-Dwasm-opt=PATH`; the host compiler selects package-local tools
before PATH and includes the optimizer version in its cache identity.

`ReleaseFast` optimizes runtime performance. `ReleaseSmall` uses a size-oriented
cost policy. Both disable Zig language safety checks. `ReleaseSafe` retains
those checks and is useful for generator diagnostics. Applications can select
the Zig mode with `-Doptimize=MODE`. Guest memory checks, validity guards,
wrapping operations and model failures remain explicit in every mode.

Wasm optimization preserves imported memory, table growth, entry exports,
tail calls and the `dylink.0` allocation header of runtime code modules. It
uses the target's supported Wasm features. Shared memory and later code-module
registration remain part of the execution contract.

The application build removes DWARF before running optimization passes.
Binaryen 134 cannot retain all Zig DWARF line records. `-Dstrip=false` retains
function names in the optimized application.

## Residual control flow

Residual model helpers use normal Zig calls. LLVM can inline them, propagate
constant arguments and remove dead state. The dispatcher reads the PC after
each instruction. It verifies the predicted successor from the region order
and uses binary search on a miss. An unknown PC or a failed guard invokes
host translation. Each path returns to the same loop, keeping stack usage
bounded without mandatory tail calls. `comptime` resolves static types,
operation selectors and tables. Architectural register values stay dynamic.

Ordinary residual CFGs keep local values in one function. Outlining requires
more than 256 locals and more than 256 reachable basic blocks. Each outlined
group contains at most 256 original IR instruction slots. Large graphs retain
bounded compilation while common functions expose locals to scalar replacement.

## Scalar operations and effects

Primitive calls preserve fixed-bitvector and finite-integer argument types
when conversion to the generic model signature is total. Ordinary model
function signatures retain their typed ABI. Zig compile-time type branches
select scalar bitwise operations, wrapping add/subtract, extraction,
concatenation, signed interpretation and extension/truncation.

Mathematical add/subtract on finite inputs use sufficiently wide signed
intermediates and check the destination range. Mixed scalar/BigInt comparisons
use stack-backed comparisons. Bitvector equality checks widths before values.
Unproved representations retain mathematical integers and dynamic bitvectors.

Byte-aligned fixed memory results and store operands up to 512 bits use stack
byte arrays. The existing memory interface checks mappings and permissions
and reports partial completion. These scalar paths work inside stateful
functions without requiring whole-function finite lowering.

## Representation limits and validation

The DAG pass in `specialize.rs` orders scalar state reads, state writes and
fixed memory operations of one to eight bytes. Each effect records its
position in the node sequence. The emitter keeps its dependencies even when
the result is unused. This preserves committed writes and fault order.
Only state-independent calls can reuse a computed value. Effects under
unresolved branches, unproved narrowing and unsupported shapes use the
general typed path. It can carry `rt.Bits`, BigInts and arena-backed state.

Application and code-module Context layouts must agree. Layout changes must
update their ABI and cache identities together. Cross-instruction propagation
must account for callbacks, translation misses, gas checks and fault state.

`tests/fixed_state.rs` compares boundary and structured pseudorandom cases
against the reference model. It covers wrapping, signed boundaries, zero-width
values, conversion errors, state before failure, little-endian memory,
cross-mapping accesses, partial writes and fault metadata. The generated
Wasm runs with a zero-capacity work allocator under both `ReleaseSafe` and
`ReleaseFast`, before and after Wasm optimization. Compiler, loader and Windows
execution checks are described in [validation.md](validation.md).

See [recoverable AOT regions and analysis](regions.md) for opt-in direct calls, the semantic index and measured costs.
