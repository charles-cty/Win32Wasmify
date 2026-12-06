# Implementation status

The objective remains the full PE-to-Zig-to-WANI pipeline in [design.md](design.md).
This record separates working components from acceptance work that is still open.

## Model frontend and host execution

The Rust crate uses Isla's parser and normalizes the exported Jib model into
owned, serializable types. Sail mathematical integers remain arbitrary-precision
integers. `%i64` conversions check their declared range. Static and dynamic
bitvectors retain their widths, including zero-width vectors and vectors wider
than 128 bits. No x86 instruction semantics are written in Rust.

The frontend validates explicit model control transfers. Function effect summaries
include state access, memory access, write announcements, undefined-value choice,
events, exceptional state, and unresolved calls. Summaries propagate through
recursive call graphs. The current x86 export has 670 functions, 36 architectural
register declarations, 76 external declarations, and 51,545 basic blocks.
The external catalog is closed for this export; that fact alone does not prove
that every execution path is supported.

The concrete evaluator uses an explicit stack of model call frames. Its instruction
and allocation budgets produce resource errors. It implements Sail primitives,
records, tagged unions, vectors, lists, references, exceptions, and integer and
bitvector operations. Undefined values use the model's concrete zero policy.
Unsupported value families produce capability errors.

The model's memory-write announcement primitive is represented as an ordered
event. Tuple coercions use the export's tuple metadata and check each destination
field. These paths address the primitive gaps found in the standalone Isla tool;
they are implemented in the host evaluator, not patched into upstream Isla.

The software memory implementation tracks mappings, access permissions, shared
backing storage, alias writes, and backing generations. Its byte-progress rules
form the shared memory validation contract. The native64 adapter checks logical
permissions before volatile guest accesses. Precise Windows exception delivery
remains open.

The [platform patch](../model/patches/README.md) retains the model's instruction
fetch indication through its lowest memory interface. Host execution checks
execute permission for instruction bytes and read permission for data bytes.
Read events identify the access kind. The build applies the same patch to staged
sources for both exports and keeps all upstream submodules unchanged.

`X86::user64` establishes model configuration through its `__SetConfig` function.
Every instruction then enters the model's own `x86_fetch_decode_execute` path.
The current dispatcher needs no recovered function or block boundaries. Native
host call nesting is used only for model operations; guest calls and returns
use modeled stack memory.

## Validation

Run `zig build test` to build both model exports and run host tests. With current
exports already present, `cargo test --locked -p win32wasmify` runs the same Rust
checks directly. Run `zig build check-toolchain` for Zig/C Wasm checks.

The host checks currently cover:

- Model IR control flow and transitive state effects.
- Constructor-test polarity with two different union constructors.
- Mathematical integer values beyond 128 bits and 257-bit signed conversion.
- AL, AH, AX, EAX, and REX/SPL writes with nonzero upper register bits.
- Execution from an address inside another valid instruction stream.
- Call/pop and an altered return address through the guest memory stack.
- Distinct handling for a modeled architectural fault and an unimplemented opcode.
- 2,048 structured eight-bit addition inputs checked with an independent integer
  derivation of the result and defined flags.
- Full general-register and flag comparisons against Sail C for selected add,
  subtract, and shift boundaries.
- Aliased storage, split protections, modification generations, and partial writes.
- Separate read and execute permissions, execute-only mappings, instruction bytes
  across a protection boundary, and absence of early faults on the next instruction.

These checks establish the tested behavior of the frontend and host evaluator.
They do not establish complete x86 coverage or equivalence to native Windows.

## PE image loader

The loader parses PE32 and PE32+ headers, maps sections with zero-filled tails,
applies HIGHLOW or DIR64 relocations, and computes page access permissions.
It reads imports by name or ordinal, exports and forwarders, TLS metadata,
and x64 runtime-function records. IAT writes occur after all requested symbols
resolve. The module registry follows forwarders and detects forwarding cycles.
TLS metadata also drives primary-thread initialization and module TLS callbacks.
Supplied dependencies initialize once in dependency order, with distinct TLS
slots. Static DLL lifecycle runs through model-executed DllMain calls.
Dynamic loading and unwind-based exception execution remain open.

`zig build fixtures` uses `zig cc` and `zig dlltool` to build real Windows
executables, import libraries, and DLLs. Integration tests execute both PE widths
through the Sail decoder at their preferred base and at bases on both sides of
it. They also execute cross-module calls through name and ordinal IAT entries.
PE32 entry configuration uses flat 32-bit user segments. Images with imports
execute against the supplied test DLL. Selected system imports use the WANI SDK
bridge described below.

Use `cargo run --locked -- inspect-pe IMAGE.exe` to inspect the parsed image.
The loader reports malformed input, missing imports, unsupported relocation types,
and resource limits separately.

## Remaining acceptance work

| Component | Required work |
| --- | --- |
| Semantic validation | Type verification, complete external preconditions, execution profile, broader independent comparisons |
| PE runtime | Secondary-thread TLS, nonzero TLS SizeOfZeroFill semantics, full process parameters, delayed imports, loader search policy and load flags |
| Zig backend | Direct lowering of remaining state and memory effects, generic-runtime coverage and optimization |
| Partial evaluation | Unbounded effectful loops, residual external operations, specialization code-size policy |
| Control-flow optimization | Larger block formation, local register allocation within regions, richer annotation validation, fault and callback state materialization |
| WANI integration | Joint module ABI, stack and initialization contract, machine ABI adapters, callbacks and re-entry |
| Width profiles | Native alias lifecycle, PE32 API pointer and layout conversion, broader memory-contract validation |
| Faults and concurrency | Native permission enforcement, precise state, SEH, mutation through aliases, selected atomic and memory-order behavior |
| End-to-end validation | Windows API programs, wider native relocation and fault coverage, independent semantic and performance measurements |

The host evaluator supplies an independent implementation for comparisons with
the generated Zig runtime. Both implementations consume the same model.

## Pure-function specialization and Zig emission

The partial evaluator accepts finite dynamic scalars and records, plus typed
static parameters. It executes known subcalls with the concrete model evaluator.
For dynamic values, it builds an interned expression graph and retains both
sides of each reachable branch. Boolean path conditions resolve repeated tests
inside a function. Function memoization is independent of caller path conditions.
An interval analysis proves finite representations for mathematical integers.
The emitter can use `u65` or `i65` for intermediate arithmetic without narrowing
the model's integer semantics.

The structured Zig syntax representation includes scalar types, expressions,
declarations, and functions. A separate printer writes source tokens. No compiler
pass builds source fragments. Each result leaf has a scalar export for validation.
Its JSON manifest identifies the original model field, static arguments, input
widths, output widths, expression count, and executed model steps.

The current path supports pure integer and bitvector operations needed by the
tested arithmetic functions. It rejects state and memory effects, undefined-value
selection, unproved assertions, unsafe `%i64` narrowing, unsupported residual
operations, and budget exhaustion. Rejection currently ends `emit-function` with
an error. Runtime export automatically selects functions which pass these
checks. Rejected functions keep their model bodies and execute generically.

Integration tests compile generated Zig with runtime safety enabled for both
freestanding Wasm widths and validate both outputs. Standard wasm32 execution
checks 1,672 structured addition/subtraction inputs against the host model and an
independent arithmetic derivation. It also exhausts all 65,536 input pairs for
each eight-bit operation. Static-count shift tests cover both directions,
preserved flags, defined flags, and the model's undefined-flag mask. Additional
checks cover negative integer slices, signed minimum divided by minus one,
negative divisors, oversized arithmetic shifts, and rejected narrowing.

Optimized 64-bit addition result code reduces to a Wasm `i64.add`. The module has
no model runtime imports. These observations establish the tested pure lowering;
native WANI memory semantics and complete instruction execution need separate
acceptance work.

## Generic Zig runtime and generated PE projects

`emit-runtime` exports the executable model as a versioned binary archive and
structured Zig module bindings. The archive includes the model's typed
instructions, globals, records, unions, enumerations, and primitive catalog.
Source locations stay in the host IR; they are omitted from the execution
archive. Mathematical integer literals use decimal strings to preserve their
values across serialization. The binary archive interns strings and repeated
nodes. Zig reads borrowed views directly from the embedded bytes. It constructs
no model object graph at startup. See [model-archive.md](model-archive.md).

The shared Zig runtime interprets those model instructions with an explicit
stack of model frames. Guest calls and returns continue to use guest memory.
Immutable values include arbitrary-precision integers, fixed-width dynamic
bitvectors, records, tagged unions, vectors, lists, strings, and register
references. Defined coercions preserve widths and check machine-integer bounds.
Unsupported value families produce capability errors.

The machine builds a name-to-symbol index once from the loaded archive. Public
calls and register access use that index. It keeps the first symbol for repeated
decoded names, matching the archive's original linear lookup. Each machine uses
its own archive's names, including when it runs a model different from the
compiled specialization archive.

Each global owns its persistent value storage. A public model call marks writes
and copies only changed globals before resetting temporary storage. All changed
values are copied before any old global storage is released. This preserves
swaps and aggregate payloads borrowed across registers. The call result and
diagnostic text have a separate epoch arena. A returned value is borrowed until
the next call. This also retains committed state when a call fails. Software memory
uses independent mappings and shared backing bytes for aliases, checks read and
execute permission separately, and records write progress at a protection fault.

`emit-pe` produces a standalone Zig project with a relocated image, protection
metadata, model archive, shared runtime, and generated entry functions. The
current entry profile supports supplied static DLLs in both memory profiles and
selected Win32 SDK imports in native64. It creates pointer-width-specific thread memory, installs
static TLS templates and runs executable TLS callbacks around the entry call.
Nonzero TLS `SizeOfZeroFill`, delayed imports and CLR startup report capability
errors. Its loader call boundaries are synthetic. Full Windows process startup
remains required work.

The generated build defaults to the `standard32` software-address profile. It can
execute either guest width, including PE32+ addresses above 4 GiB. The launcher
rejects another output architecture at compile time. `wani-native64` selects
wasm64 and WANI v5 native-address mappings. It uses `vm_allocate`, `vm_protect`,
and `vm_free`, retains logical guest permissions, and performs volatile byte
accesses through integer guest addresses. PE32 defaults to a relocated 1 GiB
base. PE32+ retains its preferred base. Native aliases still require section
views and currently report a capability error.

A Windows-local WANI v5 build runs basic memory64, Zig allocator, high native
address mapping, and single Sail decoder-step checks. With model constant
evaluation, generated import-free PE32 and PE32+ fixtures each return 13 on two
separate Windows runs. Each run uses the native64 profile and a 256 MiB quota.
The PE32 image is relocated to 1 GiB and the PE32+ image uses its preferred
5 GiB base. The recorded PE32 pair took about 106 seconds with AOT caching
disabled. Full process startup, API imports, relocation coverage under WANI,
and performance acceptance remain open.

The runtime passes readonly machine, model and frame state through pointers.
This avoids copies of large interpreter objects. The recorded PE64 worker time
fell from about 56 seconds to about 23 seconds per run after this change.

Integration tests execute the Zig runtime natively and in standard wasm32. They
cover wide integers, model resource limits, aliases and partial writes,
overlapping instruction streams, guest stack transfers, arithmetic flags, and
distinct architectural faults and model capability errors. Six generated PE
projects cover both input widths at preferred, lower, and higher load bases;
each built Wasm module returns the expected result on two invocations and has
no imports.

The generic module still contains the model interpreter. Its current binary
archive is about 8.8 MiB after constant evaluation. Before binary encoding,
JSON parsing used about 272 MiB
of wasm32 memory at startup. The binary format reduced measured startup memory
to about 10.6 MiB. Execution scratch storage grows after initialization, so this
startup measurement is not an execution peak. Immutable aggregate coercions
reuse existing storage unless a tuple field conversion is required.
Instruction prefix staging connects known bytes to guarded entries and generic
model continuations. Whole pure calls inside those continuations use generated
typed functions. Complete register instructions can also lower through the
saved continuation. Remaining dynamic operations use the model interpreter.

## Complete register instruction lowering

The compiler symbolically executes saved frames before archive PC remapping.
Architectural inputs become finite typed parameters. Register writes stay in
the expression graph until the instruction completes. At a dynamic branch,
the compiler restores the common input state, executes each alternative, and
merges the resulting values. A branch which does not write a register retains
its input value. State-dependent calls do not use the pure-function memo cache.

Known configuration read after the initial suspension adds an equality guard.
Snapshot construction also retains a compile-time window of executable source
bytes. This window has a 64-byte budget. A static instruction fetch reached
after a register read can use those bytes and adds the exact fetched range to
runtime guards. The unused source window is omitted from the archive. Guard
checks do not set fault state. A mismatch returns to model execution, which
decides whether a byte is actually fetched and where a fault occurs.

Static diagnostic messages use the original evaluator's formatting. The
compiler retains an enable predicate for each message and preserves event order
across branches and nested calls. Prefix diagnostics and selected continuation
diagnostics are replayed once. A dynamic message which cannot be represented
keeps residual execution.

The generated internal function returns register result leaves and diagnostic
predicates in a single tuple. Comptime adapters reconstruct canonical values.
The runtime validates the model, snapshot, configuration and code before using
that function. Another snapshot at the same guest address retains its own
frames. Data memory access, writes and announcements, reachable model errors,
unproved operations, and translation limits retain the generic continuation.

Integration checks cover twelve complete register instructions across 32-bit
and 64-bit CPU modes, plus three residual memory or call cases. Four flag
settings give sixty complete-state and diagnostic comparisons with the original
Rust evaluator and generic Zig execution. Standard wasm32 repeats all cases;
both Wasm widths compile and validate. Boundary checks modify a late immediate
through an alias, remove execute permission from required and unused immediates,
change a late configuration input, and replace saved locals at the same address.
The PE runner checks `translation_lowered` after configuration has completed.

## Persistent typed architectural registers

The generated instruction set supplies a typed register bank. Zig `comptime`
collects register symbols and finite shapes from accepted instruction parameters
and results. Booleans, fixed-width bitvectors, bounded integers and finite records
use scalar tuples. Each slot records whether it has a value and whether that
value differs from canonical boxed storage. The bank is machine-owned, so its
lifetime covers both labelled-switch regions and mandatory tail transfers.

A specialized instruction loads each uncached input once and keeps its results
in typed slots across subsequent instructions. PC dispatch, machine ABI scalar
reads and configuration guards consult these slots directly. They do not require
boxing the register state. All output conversions complete before diagnostics
or architectural writes. An integer result outside the bank's `i64` range selects
the boxed adapter, which preserves the generated function's wider integer result.
Unsupported shapes also keep boxed execution. Model-derived functions retain
their existing budget, code, configuration and archive-identity conditions.

Generic model calls, residual continuations and host register writes materialize
pending values and invalidate typed slots. Public aggregate register reads
materialize pending writes and retain valid slots. Materialization preserves the
previous public call's return storage. Inputs borrowed from canonical register
storage are copied before a boundary can replace that storage. A failed guard
leaves promoted writes intact; generic execution starts at the current guest PC.

The `translation_promoted` export counts instructions that use this path after
guest configuration. Native integration checks compare a 257-instruction
sequence with generic execution. Boundary cases cover configuration changed in
the bank, host mutation, unsupported output shapes, integer overflow, a 128-bit
scalar, different snapshots at one address, borrowed inputs and allocation
failures. Continuous x86 sequences exercise carry between instructions,
conditional branches, both guest widths and residual stack-memory operations.
Unknown following addresses and fetch faults also preserve preceding promoted
effects.

This removes per-instruction register boxing for the accepted finite shapes.
The bank still resides in memory across runtime dispatch calls. Local SSA values
across a whole generated region, larger effectful loops and allocation-free
archive guards remain optimization work.

## Ordered instruction effects

Complete instruction lowering also supports finite sequences of model memory
reads, memory writes, write announcements, register writes and diagnostics. Each
operation carries its model path condition. The emitter keeps their order and
places pure scalar expressions before the first effect that needs them. Each
memory read has a distinct expression identity, including overwritten reads and
reads of an address used earlier in the instruction.

Dynamic branches explore each alternative from the common register state. Both
effect streams remain in the generated function with separate predicates.
Inactive reads receive a defined local value for later SSA selections and perform
no access. Register writes commit where the model performs them. A memory fault
therefore retains earlier register writes, messages, announcements and completed
byte writes. The canonical value store persists committed state when the typed
function returns an error. It never restarts an instruction after a committed
effect.

The backend can exclude an unsupported model path with an input precondition.
It first proves that the predicate contains no dynamic memory read. Comptime
adapters check every such precondition before prefix events or instruction
effects. A mismatch resumes the original saved continuation. An unsupported
undefined choice that depends on a memory result still keeps generic execution.
Modeled exceptions can lower even when their condition depends on a memory read.
An `arbitrary` return on a proven exception path uses the same concrete zero
value as the generic executor. The generated body continues through subsequent
model operations. The runtime checks the exception at the public call boundary
and persists all committed state and diagnostics.

Branch selections retain distinct aggregate alternatives, including strings,
union constructors and bitvectors of different widths. Path facts refine these
alternatives before guarded operations. Constructor tests retain Jib's mismatch
polarity. Zero extension, sign extension and truncation apply to each selected
bitvector with its own source width. Ordered writes need no aggregate result
ports, so an exception union can retain its exact constructor at each write.

A fetch after a memory write uses an ordered execute read of current memory.
Dynamic fetch addresses and fetches outside the static source window use the
same path. Static fetch folding requires known bytes and no preceding memory
write. Execute checks remain distinct from data-read checks.

The pinned Sail model reports noncanonical data and stack addresses as model
errors. Typed execution preserves that capability result and its complete state.
Noncanonical return targets use the model's architectural fault path instead.
Exact architectural exception generation for data and stack addresses remains
model acceptance work, followed by guest exception delivery in the runtime.

Memory accesses retain the model's fixed byte width and order. The shared memory
interface supplies allocation-free reads into caller storage. The standard
profile checks software mappings. The native64 profile uses the same logical
permission checks and volatile byte accesses through integer guest addresses.
The compiler generates no x86-specific address or register update rules.

Diagnostics can contain finite concatenations of static text, decimal integers
and fixed-width bitvectors. Generated code uses the generic runtime's formatting
rules and emits a message at its original effect position. Diagnostic allocation
and canonical register boxing remain runtime costs on this path.

`instructions.json` reports the number of ordered operations for each accepted
entry. `translation_effects` counts completed typed bodies on this path,
including bodies that raise a modeled exception at the public boundary. The
current API fixtures have 96 such entries for PE32 and 54 for PE32+. Together
with register-only lowering, all 175 and 154 discovered entries are accepted.
This result covers these fixtures; unknown targets retain generic execution.

Native integration checks compare model memory effects, branches, aliases,
diagnostics, input-guard fallback, byte-progress faults and allocation failures
with generic execution. The real x86 differential suite includes complete call,
load, store, `ret` and `ret imm16` lowering in both guest widths. Native checks
cover both sides of the canonical return-address boundaries and partial stack
read faults. Both Wasm widths compile and validate, and standard wasm32 repeats
the 76 complete-state cases.

## Automatic typed model calls

Runtime export shares effect analysis and a concrete evaluator across bounded
specialization attempts. It selects 282 functions in the pinned model, including
arithmetic, flags and record field operations. The other 388 functions retain
generic execution. `specialization.json` records accepted signatures, work and
rejection reasons. Translation attempts have per-function and total budgets.
Failed attempts consume the total budget too.

Each internal function returns a Zig tuple with all scalar result leaves. The
shared expression DAG is emitted once across those leaves. Internal results
can exceed 64 bits. The separate `emit-function` scalar exports retain their
validation ABI. Record adapters use exact model symbol identities and typed
shape descriptors. Zig `comptime` expands the flattening and reconstruction;
runtime field walking through these descriptors is removed.

The generic machine replaces complete call boundaries, including calls reached
from suspended frames. A resumed frame already inside a pure function continues
at its saved model PC. It does not restart that function. An input shape mismatch,
uninitialized input, insufficient frame or instruction budget, or narrower
configured bit limit selects generic execution. Conservative model work is
charged for successful compiled calls. Pending model exceptions are checked at
the same public call boundary. A different model archive disables the generated
dispatch, even when its symbol numbers match.

Differential integration checks exercise every accepted function with twelve
boundary or fixed-seed inputs. They compare the original Rust model evaluator,
the generic Zig evaluator and typed Zig results. All 3,384 cases run natively
and twice in standard wasm32. Both Wasm widths compile and validate. Separate
checks cover results wider than 128 bits, unused uninitialized parameters,
resource limits, archive replacement, pending exceptions and suspended return
continuations. Actual relocated PE execution checks a compiled-call counter
after process setup, so configuration calls cannot satisfy that assertion.

## Constant evaluation of the model

The archive backend evaluates known expressions and state-independent calls
within explicit model basic blocks. It uses the concrete host evaluator and
retains the original operation when evaluation fails or exceeds its budget.
It rejects state references, undefined choices, events, state and memory effects,
and unresolved operations. Values are forgotten at each block entry. Typed
constants retain unbounded integers, bitvector widths, vectors, records, and
tagged unions. The execution schema is version 2.

A backward liveness pass removes constant assignments whose local results are
unused and then removes unused declarations. Remaining branch targets are
remapped to retained instructions. Effectful and failed calls remain in the
archive even when their return values are unused. Functions that take state
references keep their original model instructions.

The pinned export currently folds 12,884 calls and removes 8,599 instructions.
Its Sail prefix and ModR/M tables become constants instead of being rebuilt on
each guest instruction. `optimization.json` records per-function work. Tests
compare branch alternatives, loops, state writes, and an unused overflowing
conversion against original host evaluation. Full generic Zig and relocated
PE tests exercise the optimized archive.

## Guarded instruction staging and generated control flow

`emit-pe` evaluates each discovered instruction through the original Sail model.
It treats the PC and selected CPU configuration as guarded inputs. Ordinary
register values, data-memory reads and memory writes stop constant evaluation.
The model's concrete zero choice for undefined values stays the same as generic
execution. Buffered model log events are saved in order.

Each entry records exactly the instruction bytes fetched before suspension,
configuration inputs, constant global writes, and the complete model call stack
with typed locals. A failed guard leaves guest state and fault metadata intact.
The generic decoder then executes at the current PC. A matching guard restores
the suspended frames and continues at the first dynamic operation. Dead-code
elimination produces a PC mapping and preserves active snapshot instructions,
including the call through which a suspended child must return.

Discovery has a bounded attempt budget. It uses the PE entry, optional RVA
hints and a bounded `iced-x86` scan across executable pages. A separate decoder
supplies addresses only. The Sail decoder determines each accepted entry.
These candidates do not define legal runtime destinations. Missing or interior
addresses continue through the generic model. Each entry validates bytes on
every use, including after writes through software aliases.

The structured Zig backend emits one entry function per known address with
mandatory tail transfers and a generic escape. It also emits bounded groups as
labelled switches, with canonical PC dispatch inside each group. Both forms use
the same caller-owned execution context. `-Dregions=true` selects labelled
switches; `-Dregions=false` selects entry functions. Neither representation
assumes balanced guest calls or recovered source functions. Optional hints
control grouping and add discovery candidates; they never remove the generic
escape.

Integration checks compare complete model register state and stack writes after
staged and original execution. They cover partial register writes, arithmetic
boundaries, both conditional-branch outcomes, calls, code changes through aliases,
decode-mode changes, execute protection and a shorter replacement instruction.
Nested suspended calls have a separate return-continuation test. Generated
entry and region dispatch both execute more than one million transfers with
known and unknown destinations and a bounded stack.

Windows WANI v5 runs of the staged fixtures returned 13 twice per guest width.
PE32 workers took 9.10/9.14 seconds. PE32+ workers took 14.61/14.51 seconds;
the earlier borrowed generic runtime took 23.37/24.09 seconds for PE32+.
All runs disabled the AOT cache. These are baseline fixtures, with API startup
and broader performance acceptance still open.

## WANI SDK startup and selected system imports

Generated startup creates a PE-width TEB prefix with stack bounds, self pointer,
process and thread IDs, static TLS pointer, PEB pointer and LastError. The PEB
contains the image-base field. Other process-parameter and loader records remain
open. The software profile uses deterministic IDs; native64 obtains WANI IDs.
Static TLS templates receive their declared alignment, a module slot and a
DWORD index written before callbacks. The initial stack reservation rounds up
to 64 KiB. FS/GS and the relevant MSR are architectural configuration, using the
pinned Sail model's existing segment rules.

The loader maps supplied dependencies and resolves ordinary and forwarded
imports before IAT mutation. Supplied images take precedence over SDK catalog
names. Shared dependencies attach once. A DLL's TLS process-attach callbacks
run before its DllMain. DLLs initialize before the executable's TLS callbacks
and entry. Each call has a guest return boundary. PE32 callback
arguments use stack slots and model-executed stdcall cleanup. Win64 calls use
integer registers and shadow space. Callback arrays are read from current guest
memory, so earlier callbacks can replace later entries. Generated dispatch
retains the generic escape for new targets. One instruction budget covers all
startup calls. Static DllMain attach rejection ends startup with
`STATUS_DLL_INIT_FAILED`, with no user detach notifications. Faults terminate
execution with committed state preserved; guest
exception-handler dispatch remains open.

The WANI SDK's `wani_swap_last_error_storage` selects the PE TEB's DWORD field
for the current execution thread. SDK and machine-code accesses then share the
same storage. The launcher restores the preceding selection before freeing
thread memory. Explicit process exit from the image entry runs TLS and DllMain
process detach in reverse dependency order. An executable entry that returns
ends the main thread: DLL thread-detach notifications run first, followed by
process DllMain detach without reusing the ended thread's TLS callbacks. The
loader preserves the 32-bit exit code. Dynamic DLL shutdown notifications and
general Win32 callback lifecycles need broader acceptance checks. The independent Windows evidence
is in [DLL lifecycle validation](validation-dll-2026-12-06.md).

The WANI guest SDK separates explicit process initialization from the default
C `main` entry. The translator supplies `wani_main` and calls the public
`wani_initialize_guest` function. The default C entry remains a separate archive
member. Installed SDK headers include `wani-sdk.h`.

A typed catalog resolves selected kernel32 and kernelbase imports before any
IAT mutation. Duplicate API entries share a loader-owned address. Each entry
contains a guest return instruction; Sail executes its architectural stack and
PC effects. The bridge converts integer parameters at the Windows machine ABI
boundary: PE32 stdcall uses stack slots and EDX:EAX for 64-bit results; Win64
uses RCX/RDX/R8/R9, shadow space and eight-byte stack slots. Special negative
handle values extend across widths. Unrepresentable PE32 handles report a
capability error before register mutation.

Adapters cover last error, standard handles, synchronous file I/O, file
creation, flush, close, file size, 64-bit seek, process and thread identity,
clocks, sleep and process exit. Output ranges use guest mapping permissions.
File buffers and DWORD counts preserve their original addresses and aliases.
UTF-16 and narrow file names use bounded copies. Security attributes,
asynchronous I/O, callbacks and unsupported imports report capability errors.
The current profile has one guest execution thread. Its PE TEB prefix and static
TLS are separate from the SDK's Wasm TLS and internal TEB. General process
parameters, broader loader services and Win32 structure conversion remain open.

## Runtime module and export queries

GetModuleHandleA/W and GetProcAddress use the loaded PE registry. The command
line retains the executable basename; library identities come from the supplied
dependency names. Null module-name pointers return the executable base. A null
GetProcAddress module selects the executable. ASCII basename matching ignores
case and adds `.dll` when the input has no extension. Export names remain case
sensitive. Full paths and non-ASCII module names require more loader metadata
and currently report a capability error.

Each query reads the current guest PE headers, name-pointer table, ordinal table
and EAT. Name lookup uses binary search. Named exports, ordinal aliases, data
exports and forwarders return guest virtual addresses. Data targets need no
execute permission. Writes to the EAT affect subsequent queries. Missing names
set LastError to 127; invalid export ordinals set it to 182. Missing module names
set it to 126. Successful queries preserve the field. Forwarded failures retain
the target lookup's error kind. Guest memory faults keep their access metadata.
The query budget permits 256 forwarding steps, one million name comparisons
in bytes, and strings shorter than 32768 units.

When an image imports a query API, the SDK catalog receives PE images named
kernel32.dll and kernelbase.dll. Their export tables name the supported API
entries; kernelbase forwards to kernel32. GetProcAddress can therefore select
supported services that have no static import. Each thunk keeps the existing
Windows argument adapter and model-executed return. The catalog's internal
ordinal allocation has no Windows system-ordinal contract. SDK ordinal queries
and unknown SDK procedure names report capability errors. Supplied kernel32 or
kernelbase images combined with these virtual modules also report a capability
error before output emission. Ordinary supplied DLL resolution keeps precedence
over SDK imports.

LastError operations, process exit and module queries can run in the standard
wasm32 profile. A separate compile-time flag selects WANI C SDK linkage. Portable
queries read and write the guest TEB directly. The native SDK uses the same field
through WANI's caller-selected error storage. Both guest widths run real PE
query fixtures, including indirect calls through resolved PE exports. Full-path
identities and general loader records remain open. See
[module-query validation](validation-lookup-2026-12-06.md).

The runtime PE image layer now reads DLL file bytes independently of the host
translator. It checks headers and sections, applies PE32/PE32+ relocations,
enumerates imports and TLS metadata, and maps merged page permissions. Complete
image mappings can be released and reused. Supplied-byte sources also work in
standard wasm32; native64 can read runtime files through the WANI SDK. Cross
checks compare ten real images with the Rust loader, including both relocation
directions and address boundaries. Windows WANI also reads and maps DLLs supplied
after compilation. See the
[runtime loader checks](validation-runtime-loader-2026-12-06.md).

LoadLibraryA/W and FreeLibrary connect that image layer to a runtime module
manager. It discovers dependencies with an explicit work queue and selects
initialization order with an explicit depth-first stack. Binding and TLS index
writes precede page protection and callbacks. Primary-thread TLS blocks use the
existing PE TEB vector. Static modules stay pinned; explicit load references and
dependency reachability retain dynamic modules, including cycles. Unload runs
notifications in reverse initialization order. Active detach callbacks retain
their imports through nested FreeLibrary calls. Failed DllMain attach receives
detach notifications and rolls back unretained mappings with LastError 1114.
Successful callbacks can change LastError.

`--runtime-dll NAME=PATH` embeds raw file resources without preloading modules or
discovering their instruction addresses. The native file source also reads DLLs
supplied through WANI's input directory after compilation. Both routes execute
new guest code through the same Sail model. ASCII basenames and default `.dll`
extension handling are supported. Full paths, code pages, load flags, EXE load
modes and unloaded forwarder targets remain capability boundaries. Complex
failed reentrant initialization needs further acceptance work. See the
[dynamic loader checks](validation-dynamic-2026-12-06.md).

## Callback suspension and API return specialization

`runtime/callback.zig` supplies explicit callback frames. A frame checkpoints
the architectural globals declared by the Sail model and the Isla exception
state. It prepares a separate guest stack area and integer arguments for PE32
stdcall or Win64. The caller keeps each frame until its continuation is reached.
Completion checks the guest return stack, captures RAX, and restores the saved
architecture. Guest memory writes and execution counters remain committed.
The archive supplies the register list; the bridge has no handwritten x86
register inventory.

The execution hook can redirect the guest PC before either staged or generic
execution. This allows a suspended API to request a callback and resume later
through the same executor. Nested callbacks use an explicit frame array.
Integration checks execute real PE32 and PE32+ callback bodies with both staged
and generic API return instructions. Windows runs the original native binaries
as a separate reference. The dynamic loader uses these frames for nested attach,
rollback and unload transactions. General Win32 API callbacks need their own
lifecycle state.

Generated API return instructions now enter the same partial evaluator as PE
instructions. All 26 catalog APIs lower completely at both guest widths. Each
return retains code and decode-context guards and a generic Sail escape. The
import hook runs before the specialized return, so API effects occur once and
the return still uses the model's architectural stack and PC operations.
See [callback and API return checks](validation-callbacks-2026-12-06.md).

Joint WANI changes raise the input-module limit to 256 MiB and avoid repeated
Windows page queries for bulk operations within the known read/write linear
prefix. Successful protection changes disable that record. The native address
and page-permission contract stays explicit. The identical callback module
passed on Windows in 1.8 to 2.7 seconds after a 449-second baseline. Both guest
widths execute nested staged callbacks and generic decoding in that check.

The generated native64 API project uses `build.zig` for both Zig object
compilation and `zig cc` bridge compilation. Wasm LLD links the shared WANI
memory import, static data above 64 KiB, the following 64 KiB stack, and TLS
exports. The guest CPU width stays independent of the wasm64 SDK width.
