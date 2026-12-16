# Shared host translation service

This design replaces the application-resident generic x86 executor described
in the initial proposal. It is the current execution architecture.

The translator provides the same operation for ahead-of-time translation and
runtime misses: specialize the Sail semantics for instruction bytes, address,
decode context and an explicit validity condition, then compile the resulting
Zig to Wasm. Registers and ordinary memory remain dynamic. Decoder execution
and model IR stay in the host compiler.

An application module contains specialized instructions, dispatch, architectural
state, guest memory services, the PE loader and API adapters. It contains no
general x86 decoder or generic instruction executor. A missing or invalid entry
requests translation from the host. The [AOT budget](optimization.md#process-wide-aot-budget)
limits speculative work. The host can compile any omitted address. A limit
on a required host instruction causes an explicit compiler capability failure.

Runtime compilation creates additional Wasm instances. The host registers their
entries and caches compilation by code bytes, decode context, model revision,
execution profile and module ABI. Incorrect CFG suggestions cannot suppress a
request. Overlapping streams and dynamically loaded DLLs use the same operation.

The shared ABI must cover architectural state, temporary storage, guest memory
effects, function tables, data placement and stack ownership. Code modules must
not assume that private Wasm table indices identify application functions.
The loader must relocate module data and table entries before initialization.
ABI mismatches fail before execution.

Guest control transfers use a bounded dispatch loop. Loading a new code module
does not introduce native call nesting corresponding to guest calls. Code guards
run before effects and before stale instructions can execute. A failed guard
returns the exact current state to host translation. Changes to code bytes or
decode context reject that variant. Retain guarded variants for the same address
so code which returns to an earlier byte sequence can reuse its compiled entry.

Instruction fetch retains execute permissions and architectural fault order.
Compiler discovery must not fault the guest by reading unexecuted paths. Missing
input bytes can request another fetch or retain an explicit runtime fetch check.
Ordinary guest memory never becomes a translation-time constant without a
separate validity argument.

The first compiler backend remains Zig and LLVM. Compilation latency is managed
with persistent model loading, bounded translation requests and a code cache.
The standard host owns one JSON compiler service in a worker thread. The WANI
broker owns one binary compiler service per session. Binary frames use a
little-endian u32 length, followed by JSON request bytes or Wasm response bytes.
An image request sets the length's high bit. Its body contains a little-endian
u32 UTF-8 basename length, the basename, and counted PE bytes. The body limit is
256 MiB. The broker reads these bytes through the guest's mount grants. Image
compilation uses the native64 profile, embedded matching SDK, model and explicit
compiler tools. The resulting child uses an independent sandbox worker. Cache
identity covers the image, basename, SDK, model, runtime and compiler sources,
and tool versions. A complete image directory is published by atomic rename.
An error response sets the length's high bit and carries at most 32768 UTF-8
diagnostic bytes. The broker reports that error to the session. Compiler startup
errors and unexpected exits include captured stderr and the compiler exit code.
Requests have a 32768-byte limit, include trace mode and contain up to 128
available executable bytes. A module can provide up to 16 entries. The compiler
uses nearby decode suggestions to select candidates, then independently stages
and guards each entry with Sail. It shares equal residual helpers across entries.
The loader obtains addresses from `w32w_code_count()` and
`w32w_code_address(index)` and registers each guarded variant. Discovery across
an unavailable trailing instruction must preserve architectural fault metadata.

WANI owns runtime module registration; Win32Wasmify owns PE semantics and model
specialization. Windows runtime validation uses Windows-local workspaces.

FS/GS thread bases remain dynamic in instruction specializations. Discovery can
use the configured instruction-fetch context. Staging suspends before model
calls read a thread segment or its FS/GS MSR. Guards retain known elements of
the remaining configuration vectors. One specialization can therefore serve
control threads with different TEB addresses while retaining decode checks.

The WANI SDK owns the PE API catalog and typed Wine invocation adapters.
The application calls `wani_pe_invoke` for ordinary APIs and uses the SDK
execution context for synchronous callbacks. The native memory backend queries
WANI VM state for SDK allocations and protection changes. Runtime code modules
bind the same WANI services as the application and share its memory and table.

An [application package](sdk-integration.md#windows-application-package) includes
the application, native compiler, model, SDK catalog and compiler tools. WANI
checks package component identities, passes the SDK ABI and selects a persistent
code cache. The compiler selects package-local tools before the environment.

## Registered entry probe

Current applications import `wani_v6.try_registered(context, pc)` before
constructing a translation request. The PC is an i64 for both guest modes.
The context pointer uses the module address width. The worker and Node try
guarded variants from the current session. Status 0 means that execution
already completed. Only status 1 permits another variant or a fresh request.
Higher values propagate the accepted entry's failure. An import hook runs
once per attempt, including a miss followed by compilation.

A miss reads the first byte with execute permission. Speculative reads stop
at inaccessible mappings and preserve the original fault record. A required
fetch beyond that prefix remains a model operation in the generated code.
The service prioritizes the current decoder mode. A failed batch with optional
neighbors gets one clean primary-only build, including link and optimization.
A successful retry retains the original diagnostic in `batch-failure.txt`.

Set `W32W_EXECUTION` to a unique JSON output path before launching a standard
host session. Closing the session writes aggregate probe, hit, request,
snapshot-byte, cache, compile and load counts, loaded module paths, and the
last application run's step counters where available. A hit includes an
accepted entry that reports a guest fault. The probe still crosses the host
boundary. The service cache and in-session registered modules have different
lifetimes. See [region experiments](regions.md) for checks and limitations.

### In-instance entry cache

After relocation and ABI validation, each module can occupy one append-only
function table slot. The host publishes the slot for all its PCs through
`w32w_register_slot`. A four-way cache retains up to 256 PC/slot pairs.
Each call still checks the entry's static assumptions. Rejection tries the
next candidate, while success or a fault completes the attempt. A local hit
bypasses both translation imports and does not increment host probe counters.
Slot exhaustion leaves the host registry usable. Set `W32W_DISABLE_SLOTS=1`
on Node to exercise that fallback. Native64 keeps indices in the executing
context because distinct workers have distinct Wasm tables.

### Failure boundaries

A required entry reports the original staging failure with the PC and
up to 15 request bytes. Optional candidates can skip model capability
errors and model exits. Invalid IR and failed assertions propagate.
Reaching an unavailable instruction byte during staging retains a typed
continuation that fetches the byte from the running guest.

A batch that exceeds specialization limits or encounters a failed compiler,
linker or optimizer invocation retries the required PC in a fresh directory.
A successful retry retains the original diagnostic as `batch-failure.txt`.
Filesystem errors, missing executables and invalid compiler IR propagate
directly. A failed registration never counts as successful guest execution.

The native linear reservation starts at 64 KiB. WANI can divide the family
budget between a process and potential children. Its linear reservation can
therefore end below the maximum in the module. The runtime checks the VM's
allocation base when deciding whether executor ownership is required. Other
guest allocations follow the committed range and logical page permissions.
