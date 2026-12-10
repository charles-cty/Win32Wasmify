# Design

Status: host compilation architecture, 2026-12-06.
[Shared host translation](host-translation.md) specifies code-module loading.
This document describes intended behavior.
The [feasibility record](feasibility.md) distinguishes observed results from work
that remains untested.

## Correctness contract

Use a versioned execution profile that specifies the ISA model revision, CPU
mode, address rules, instruction coverage, memory behavior, and WANI ABI.
For inputs and environments within that profile, translation must preserve
observable execution: architectural state, ordered memory effects, API events,
termination, and supported faults. Ignore internal dispatch steps in this
comparison. Specify refinement rules for model nondeterminism and undefined
architectural values.

Keep three outcomes separate:

- An architectural event, such as a modeled divide exception.
- A model or environment feature outside the supported profile.
- An implementation defect or an invalid compiler invariant.

An unimplemented model instruction is a capability error. It must never become
a guest illegal-instruction exception merely because the translator lacks it.
Stopping with a capability error also does not constitute successful emulation.
The initial implementation will provide validation evidence, not a proof for
arbitrary Win32 binaries.

Missing CFG edges and missing function boundaries are different from missing
semantics. Within the supported profile, missing analysis information must
select a correct execution path automatically.

## Pipeline

```mermaid
flowchart TD
    Sail[Sail x86 model] --> Export[Typed model export]
    Export --> IR[Effect-aware semantic IR]
    PE[PE image and loader metadata] --> Specialize[Partial evaluation]
    IR --> Specialize
    Hints[Analysis and optional annotations] --> Regions[Region formation]
    Specialize --> Regions
    Regions --> Zig[Structured Zig emission]
    Zig --> Module[Freestanding Wasm application]
    Module --> Miss[Missing or stale entry]
    Miss --> Host[Shared host compiler]
    IR --> Host
    Host --> Code[Specialized Wasm code module]
    Code --> Module
    Bridge[PE runtime and ABI bridge] --> Module
    Module --> WANI[WANI on Windows]
```

The model export is a host compiler dependency. Applications contain specialized
code and use WANI for additional code registration. The model compiler and model
IR remain outside application modules.

| Component | Responsibility |
| --- | --- |
| Model adapter | Export typed Sail operations, state, and effects; record provenance and coverage |
| Semantic IR | Represent exact bit widths, control flow, state access, memory effects, and exceptional exits |
| PE loader | Map sections, apply relocations, bind imports, and establish the guest environment |
| Analysis | Suggest executable addresses, blocks, regions, and callable entries |
| Specializer | Evaluate static model work and retain dynamic operations |
| Zig emitter | Serialize structured declarations and expressions |
| Execution runtime | Dispatch guest PCs, manage canonical state, and execute residual model code |
| ABI bridge | Translate machine calling conventions and guest representations to WANI guest services |

## One source of instruction semantics

Use a Sail compiler plugin or a matched Isla export path to obtain typed IR.
Avoid parsing generated C as the primary interface. Generated Sail C is useful
as a separate reference execution path.

The exporter must account for bitvectors, mathematical integers, records,
unions, loops, exceptions, register access, and external primitives. Lower an
unbounded integer to a fixed width only with a justified range. The backend may
implement generic bitvector and effect primitives; it must not add a second
handwritten table of x86 instruction behavior.

Generate specialized code for both AOT entries and runtime requests from this IR. A
third-party decoder may provide discovery hints, but it cannot be an unchecked
authority for instruction lengths, prefixes, or operands. Validate its results
against model decoding, or use model decoding directly.

Isla is useful for concrete-opcode summaries, path conditions, and validation.
It is optional in the first implementation. A summary is usable only when all
applicable paths, effects, and preconditions are represented. Solver timeouts and
incomplete path exploration retain typed dynamic operations or report a compiler capability limit. A summary of one observed
path is insufficient.

Keep model patches in Sail and preserve their origin. Audit external primitives
and any patches used for test generation before using them for execution.
Bind environment operations to the selected Windows profile. A reference
emulator's host syscall layer cannot stand in for the WANI environment.

## Canonical state and total dispatch

Keep the architectural PC, registers, flags, segment state, and relevant CPU
configuration in a canonical state representation. Add floating-point and vector
state when the profile supports those instructions. Store guest stack contents
in guest memory. Keep translator state separate from architectural memory.

The execution path is:

1. Read the current guest PC and decode context.
2. Check whether it identifies a registered import entry or a valid translated
   entry for the current code version.
3. Enter that implementation when its conditions hold.
4. Otherwise, request host specialization and compilation, load the resulting
   Wasm code module, validate its guard, and execute it.
5. Continue from the resulting architectural state.

Host compilation must accept any valid instruction start in the supported memory
domain. This includes an address inside a previously decoded instruction. x86
instruction streams can overlap. Address discovery does not define execution
validity; the guest memory and ISA rules do.

Guest calls and returns retain their architectural stack effects and target
calculation. A guest `ret` may target an unexpected address. Native Zig call
nesting must not define the guest call stack. Keep guest code addresses distinct
from Wasm table indices and Wasm function references.

Dispatch can use an address map and cached entries. It must have a generated
execution path for a cache miss. A default `unreachable` case is invalid for an
unproven target set.

## Control-flow representation

Use three representations that share canonical state and semantics:

| Representation | Use |
| --- | --- |
| Host-compiled code module | Missing or stale instruction entries; compile limits report a capability error |
| One Zig function per block | Known blocks with incomplete surrounding structure |
| A Zig function with a labelled switch | A region whose entries and exits can be represented correctly |

Carry the next guest PC and dispatch metadata in a caller-owned context. An
outer dispatch loop calls one block or region and waits for it to return.
Leaving a region returns to that loop; it never recursively calls dispatch.
Generic execution also returns after one instruction. This keeps the dispatch
stack bounded without relying on backend tail-call support. Stop, failure and
instruction-budget checks run before the loop selects the next instruction.

A region need not be a recovered source function. It can have multiple entries
and explicit exits to global dispatch. Inside it, static targets use
`continue :flow target`. A dynamic edge can use a local switch with an escape to
global dispatch. Use a size budget to avoid one enormous compiler function.

Correct function boundaries can guide grouping, but they do not prove a standard
calling convention, balanced returns, or the absence of cross-function jumps.
Optimizations based on those extra properties need independent evidence.

Region code may keep registers in local values to improve optimization. It must
materialize required architectural state at each escape, API boundary, supported
fault, and other observable boundary. Incorrect liveness analysis must not drop
state that a host-compiled entry, callback, or exception handler can observe.

## Analysis and manual annotations

Treat PE unwind data, symbols, PDBs, jump-table discovery, and heuristic CFGs as
inputs to optimization. Keep the distinction between a suggestion and an
established semantic fact.

Annotations can describe region membership, additional entries, indirect target
sets, jump tables, or API signatures. Validate them where possible. Otherwise,
retain a runtime condition and a correct escape path. An incorrect annotation
must not silently remove executable behavior in the sound mode.

Unknown structure can remain as labelled dispatch or returning blocks. Better
annotations can restore the known structure without becoming mandatory. Fully
recovering source-level functions is not always well-defined for arbitrary
binaries; faithfully representing their control transfers is the requirement.

## Partial evaluation and Zig

Static inputs include instruction bytes with a validity argument, fixed decode
mode, immediate operands, and selected CPU configuration. Register values,
ordinary guest memory, API results, and unknown targets remain dynamic.

Perform model normalization and block specialization in the translator. Use Zig
`comptime` for fixed types, widths, instruction descriptors, and local generic
specialization. Keep large model traversal and expensive symbolic exploration
outside Zig compilation so their resource use can be controlled.

Residualize work that exceeds a specialization budget. For example, an unbounded
runtime repeat count must remain a loop. A larger `comptime` branch quota is not
a termination or code-size strategy.

Represent output with a typed Zig syntax tree or another structured emission
representation and a printer. Avoid ad hoc source templates and concatenated
instruction snippets. This follows the workspace rule against source generation
through string operations while still producing the requested Zig artifact.

Do not map architectural wrapping, oversized shift counts, or undefined flags
onto Zig undefined behavior. Do not assume native floating-point behavior
matches x87 or MXCSR. Preserve the selected model rules explicitly.

## Code validity, memory, and faults

A specialized entry needs a validity condition for its code bytes and mode.
Immutable code is the simplest initial profile. It must be enforced, including
writes through imports and mappings, rather than inferred from PE section flags.
Unsupported mutation must be reported as a profile limitation.

General code mutation requires invalidation or revalidation before stale code
can execute. Track backing storage across aliases and account for writes from
guest instructions, APIs, mappings, and other threads. Self-modification inside a
running region can invalidate later instructions in that same region.

Guards must not introduce guest-visible memory faults by reading an unexecuted
instruction path in advance. On guard failure, resume from the exact current
state. Never replay already committed effects from an earlier region entry.

Use memory operations in the IR with explicit width, alignment, ordering, and
fault behavior. WANI native addresses allow aliases and protection faults.
Preserve those effects through both Zig/LLVM and Wasmtime. In particular:

- Compute x86 effective addresses using model arithmetic before a Wasm memory
  operation. Wasm static-offset overflow checks differ from x86 address wrapping.
- Do not give guest accesses unsupported alignment or `noalias` assumptions.
- Make native aliases visible to the source compiler. Volatile access can be
  part of this implementation; it does not by itself implement x86 atomics or TSO.
- Do not fold guest memory into constants without an immutability argument.
- Preserve access granularity and partial progress. A faulting string operation
  can have completed earlier iterations.
- Keep translator data outside the guest architectural memory view. Audit
  address collisions and guest mapping checks before using identity mapping.

Track guest execute permission for instruction fetches. The translated engine
reads PE instruction bytes as data; native data-page permissions alone do not
enforce the original instruction-fetch rules. PE code bytes do not need native
host execute permission to run through this translator.

Guest exceptions require both precise architectural state and a delivery path.
The translator supplies the guest SEH path described by
[execution profile 2](execution-profile.md) and its
[exception contract](guest-exceptions.md).
Similarly, initial single-thread support cannot establish correctness for data
races, locked operations, or x86 memory ordering.

## WANI integration

Use `wasm64-freestanding` as the proposed primary output. Current WANI selects
native-address execution with the module's memory width. Its wasm32 path uses
ordinary linear memory and has a different VM contract.

Treat `standard32` and `wani_native64` as distinct output contracts. A successful
memory64 build establishes binary encoding and compilation only. Standard
memory64 execution cannot validate WANI native addresses, protection faults,
mapping aliases, or its bulk-memory behavior.

There are two optimization boundaries. Generated Zig or C must preserve the
required memory effects through LLVM; the WANI Wasmtime fork must then preserve
them while producing host code. The fork cannot restore accesses that the source
compiler has removed. Keep guest addresses as fixed-width integers until an
access primitive. Audit wrapping address calculations, null-address handling,
alignment, alias assumptions, and fault ordering. Use volatile access where the
profile requires an observable access, without treating volatile as a complete
implementation of atomics, fault-state recovery, or memory ordering.

Keep ordinary local register computation available for optimization. Route bulk
operations through semantics appropriate to the model: zero-length validation,
physical aliases, overlap, and partial progress can differ from a compiler's
`memcpy` or standard Wasm assumptions. `memory.size` is the linear-window size in
native64, not a bound on all valid guest addresses.

### Joint WANI ABI design

WANI is part of this project's design space. Existing import names, startup
rules, and linker settings are implementation facts, not fixed requirements.
Choose the producer and runtime contract together and update both sides when a
change reduces complexity. Keep native address behavior and standard wasm32
semantics explicit throughout such changes.

Candidate changes for the first implementation are:

- Select a toolchain-friendly canonical memory import, such as `env.memory`.
  Function imports can retain a versioned WANI namespace. Validate memory kind,
  address width, sharing, and limits independently of function-import lookup.
  Update the SDK and worker together rather than adding import-name aliases.
- Let WANI allocate and initialize the primary execution stack as well as
  secondary execution stacks. Keep the native64 low-address guard. Install the
  stack pointer before any guest instruction that can use it, including module
  start functions and constructors. Setting it after normal Wasmtime
  instantiation can be too late.
- Define initialization stages for mappings, globals, stack state, shared data,
  per-thread TLS, and program entry. Use an explicit initialization entry or a
  controlled instantiation hook where the selected linker emits automatic start
  code. Audit static data, heap-base conventions, and TLS placement as part of
  this contract; changing the stack pointer does not relocate arbitrary data.
- When an essential native-memory operation cannot be safely expressed through
  the selected source compiler, define a narrow effectful intrinsic interface.
  The WANI fork can lower a recognized intrinsic to a direct native operation
  while preserving its fault and ordering contract. This offers an alternative
  to maintaining a Zig or LLVM fork. Introduce such operations only for a
  demonstrated need.

The current external-linker experiment is a feasibility reference. It does not
establish an architectural dependency on that linker. A shared ABI revision and
focused end-to-end tests must establish any replacement contract.

Guest ISA width and output memory width are independent:

| Guest | Proposed output | Required work |
| --- | --- | --- |
| PE32+, x86-64 | wasm64 | Audit native mapping, Windows x64 ABI, and 64-bit structures |
| PE32, x86-32 | wasm64, pending validation | Preserve 32-bit addresses and layouts; add an explicit representation bridge |

For PE32, choose either a managed low-address guest space or software address
translation with explicit pointer conversion. Native automatic allocation does
not guarantee an address below 4 GiB. WANI's wasm64 SDK structures cannot be
reused as 32-bit guest structures without conversion. Handle values,
pseudohandles, nested pointers, and callbacks also need typed treatment.

Current WANI exposes the versioned NT-level `wani_v6` imports. Its guest SDK
supplies supported Win32 functions through WINE. Reuse that implementation and
keep machine-ABI adaptation in this project:

```text
guest x86 call
  -> guest-address import entry
  -> calling-convention and representation adapter
  -> WANI guest SDK function
  -> wani_v6 imports
```

An x86 import call is not directly a Wasm function call. Recover arguments from
the guest registers and stack, preserve the required architectural state, and
handle return values and stack cleanup. Reverse adapters must support callbacks
and re-entry. Preserve TEB/TLS and LastError coherence across both directions.
Recognize API boundaries using loader bindings, without guessing syscall numbers.

The PE runtime owns section mapping, base relocations, IAT binding, and guest
entry state. Extend its profile explicitly for import ordinals, forwarded
exports, delay imports, TLS callbacks, additional DLLs, and dynamically resolved
functions. WANI currently has no general PE or native DLL loader.

Export `wani_main() -> i32` and use the current WANI module contract. Later thread
support must implement shared memory, independent CPU state and guest stacks,
thread entry exports, and TLS initialization. Keep the guest x86 stack separate
from the generated Wasm execution stack. Check the final module for unintended
WASI imports; a freestanding target name alone does not validate linked libraries.

## Implementation order

| Stage | Deliverable | Acceptance condition |
| --- | --- | --- |
| 0: model feasibility | Matched Sail/model export, typed Zig lowering, reference runner | Real instruction cases agree across Sail reference and generated Zig; capability gaps are recorded |
| 1: execution baseline | Minimal PE32+ loader, canonical state, host compilation and registration, a narrow import bridge | A small PE reaches WANI and produces the expected exit value without handwritten opcode semantics |
| 2: specialization | Static instruction/block evaluation and bounded dispatch | Same observable results as reference model execution, including an unpredicted indirect target |
| 3: regions | Labelled-switch regions, register promotion, annotations | Host-compiled, block, and region forms agree when hints are incomplete or wrong |
| 4: wider coverage | PE32 bridge and selected additional instruction/API families | Independent layout and execution tests pass for each new profile feature |

Stage 0 must audit the existing x86 model's missing instructions, external
primitives, fault representation, address widths, and toolchain compatibility.
Its output determines the first executable profile. Do not spend the first
implementation cycle on heuristic function recovery.

Keep code mutation, guest exception delivery, floating-point completeness, and
multithread memory semantics under explicit model and runtime acceptance
criteria. The current execution profile records the implemented boundaries.

The translator implementation language is independent of the generated Zig
language and the guest build tools. Select it for PE handling, typed IR,
specialization, and structured emission. A small OCaml Sail plugin may be
necessary. Isla can remain an offline tool.

Use `build.zig` to orchestrate guest compilation. Compile generated Zig with Zig
and C adapters or guest libraries with `zig cc`, then link the objects with the
selected Wasm linker. Host tools can keep their own build systems and supply
artifacts to this graph. Prefer a build that uses the distributed Zig tools;
adjust WANI's module ABI where this gives a simpler supported design. A separately
invoked `wasm-ld` already works for the inspected WANI contract, but its use is an
implementation choice. See the
[toolchain check](feasibility.md#wani-toolchain-boundary) for observed results.
No compiler fork is required by the binary encoding; correctness still requires
a validated source-lowering and runtime contract.

## Validation strategy

Use the Sail C backend as a reference that is separate from the Zig emitter.
Compare with native x86 execution on Windows for selected cases to detect model
limitations shared by both generated paths. Native observations constrain
defined results; they do not define all permitted undefined values.

Before each implementation change, select a case that distinguishes plausible
interpretations of its semantics. Start with these boundaries:

| Risk | Distinguishing cases |
| --- | --- |
| Register slices | Writes to AL, AH, AX, and EAX with nonzero upper bits; REX prefix interactions |
| Flags and shifts | Counts 0, 1, width minus 1, width, and width plus 1; carry and signed-overflow boundaries |
| Division | Zero divisor, largest fitting quotient, first overflowing quotient, signed minimum divided by minus one |
| Control transfers | Altered return address, call/pop, interior instruction entry, irreducible loop, unknown indirect target |
| Hint validation | Missing target, extra target, wrong region boundary, and a stale code assumption |
| Memory effects | Aligned and unaligned operands, end-of-page accesses, aliases, guard faults, repeat-operation partial progress |
| ABI conversion | High pointer bits, 32-bit pseudohandles, signed values, structure padding, stack cleanup, callback re-entry |
| Code invalidation | A write through an alias followed by execution of the changed instruction |

Compare complete supported state and ordered effects at observable boundaries,
with defined-bit masks where required. Add structured random inputs around these
cases, and reduce failures to small instruction sequences. Random invalid bytes
alone mainly exercise decoder rejection.

For high-risk transformations, derive expected results from the reference path
without using the production lowering. Differential agreement between two
consumers of the same buggy IR is insufficient. Keep integration tests for the
complete PE-to-WANI path and long transfer chains with bounded Wasm stack use.

Measure compile time, output size, host-compilation frequency, region sizes, and runtime
against the same workload and profile. Successful `comptime` use or a smaller
interpreter does not establish a performance gain.
