# Execution profile 2

This profile defines the execution contract for [the design](design.md).
Git submodules identify its semantic sources:

| Source | Revision |
| --- | --- |
| Sail x86 model | `0c6c023dccc7c20d8d9dbfc481f01d9bb49d62bf` |
| Sail compiler | `aa9caae7572aae1c6b2961e70415335bff894d24` |
| Isla exporter | `e9b5d945394277656593a0d429466d7fa0a2b4b3` |

Apply the [model patches](../model/patches/README.md) to both exports. The C
reference and Zig backend use the same source revision and patch. The model
audit in [feasibility.md](feasibility.md) records instruction and CPU limits.

## Machine and environment

Run a primary guest thread in the model's user application view. The native
profile also runs independent machines for WANI console control threads. PE32 uses
32-bit guest addresses and FS thread state. PE32+ uses 64-bit guest addresses
and GS thread state. Both use the Windows integer calling convention of their
guest architecture. Guest calls and returns update guest memory and registers.
They do not allocate a matching chain of Wasm call frames.

Ordinary memory must belong to a supported mapping and permit each requested
access. Native control machines share naturally aligned scalar memory accesses
with the primary machine. Low-address native mappings require a recorded mapping
owned by the calling machine or its shared process owner. Unknown low-address
regions stay inaccessible even if committed in the host process.
Naturally aligned LOCK XADD uses a sequentially consistent scalar atomic add
at widths 8/16/32/64. Other locked operations, unaligned locked operands,
device memory and general x86 memory-order observations across threads remain
outside the profile. XADD exchanges the source with the old destination and
sets arithmetic flags; nonlocked register and memory forms also work.
Immediate BTR clears the selected bit modulo operand width, reports its old
value in CF and preserves ZF. Locked BTR remains outside the profile. Supported guest
faults enter the exception dispatcher. See [guest exceptions](guest-exceptions.md)
for context, unwind and language-handler boundaries. Floating-point and vector instruction completeness
is not established by the model's state types.

Each machine owns raw guest x87 control/status and MXCSR values. CRT domains
share these values on the same thread. SDK calls and synchronous callbacks use
the same record; a callback checkpoint preserves its floating-state effects.
New thread machines start with x87 control 0x027f, status zero and MXCSR 0x1f80.
CONTEXT capture and restore carry this state in the Windows architecture layout.
Restores reject reserved MXCSR bits, reserved x87 precision, and nonempty x87
stack state that the model cannot represent. PE32 public RtlCaptureContext
retains its integer/segment capture flags. An x86 jump buffer has no floating
state; the x64 jump buffer restores its control word and MXCSR.

The model executes `FNINIT` (`DB E3`) without waiting for pending x87 exceptions.
It sets the x87 control word to 0x037f and clears the status word. The x87 stack
remains empty. MXCSR and integer flags retain their values. This reset also
persists across a normal return from a guest callback. `FNCLEX` (`DB E2`)
clears status bits 0–7 and 15 without waiting. It preserves the x87 control
word, TOP, condition codes, MXCSR and integer flags.
`FWAIT` (9B) checks pending unmasked x87 status and raises MF. CR0.MP with
CR0.TS raises NM. `FNSTCW` (D9 /7 memory) stores the control word without
waiting; `FLDCW` (D9 /5 memory) checks pending exceptions before loading it.
Operands are 16 bits regardless of operand-size prefixes. Flags and MXCSR
are preserved. MF enters guest exception dispatch with the corresponding
Windows floating-point exception code. Legacy external FPU interrupt delivery
is outside the application profile.

Legacy `XORPS` and `XORPD` perform a bitwise operation on the low 128 vector
bits and preserve higher bits and integer flags. Memory sources require
16-byte linear alignment. CPUID returns the fixed virtual CPU description
in the model patches: vendor `Win32Wasmify`, basic leaves 0 and 1, extended
enumeration leaf 0x80000000, and zero optional feature bits. Other leaves
return zero. CPU enumeration is independent of host hardware.
Legacy `PUNPCKLQDQ` interleaves the two low 64-bit lanes without floating-point
effects. It preserves upper vector bits and requires aligned 128-bit memory.
Legacy `ANDPS`/`ANDPD` perform bitwise AND without floating-point effects,
preserve upper vector bits and flags, and require aligned 128-bit memory.
Legacy `PACKUSWB` clamps signed 16-bit words to unsigned bytes, packs the
destination before the source, and preserves upper vector bits and flags.
Memory inputs require 16-byte alignment.
Legacy `PADDD` adds four 32-bit lanes with independent wraparound and preserves
upper vector bits and flags. Memory operands require 16-byte alignment.
Repeated `MOVS` skips memory at zero count and repeats independently of ZF.
Each completed element updates the selected address-size counter and pointers.
Legacy `PSHUFD` selects each 32-bit output lane from the original source using
its immediate byte. It preserves upper vector bits and integer flags; memory
sources require 16-byte alignment.

The profile excludes x87 arithmetic, other floating control instructions and SSE floating
arithmetic that observes rounding, denormals and exception flags. Those
instructions must report a model capability failure. Wasm-compiled C arithmetic
uses the Wasm numerical contract. CRT control-state APIs record guest settings;
they do not change the host floating environment or Wasm arithmetic behavior.

The model resolves its supported undefined architectural values. Keep defined
flag masks when comparing observations. Compiler-internal uninitialized values
are not architectural nondeterminism. Mathematical integer operations retain
arbitrary precision unless specialization proves a finite range.

## Output contracts

| Contract | Memory behavior | Validation environment |
| --- | --- | --- |
| `standard32` | Standard wasm32 linear memory with software guest mappings | Node.js and standard Wasm validation |
| `wani-native64` | WANI native addresses, explicit guest access checks and volatile accesses | Windows WANI v6 and its Wasmtime fork |

Guest ISA width is independent of output memory width. PE32 native allocations
and returned guest pointers must fit 32 bits. Its structures keep their 32-bit
layout. API bridges convert nested representations and pseudohandles explicitly.
Standard memory64 validation cannot establish WANI native-address behavior.
The native launcher writes caught errors, the guest instruction pointer, and
fault address to standard error before returning -1. DLL initialization failure
retains its 0xc0000142 exit status.

The generated Wasm stack has an explicit build reservation. The architectural
guest stack is a separate mapping. Translator state and temporary allocations
remain outside the registered guest mappings.

## Discovery and specialization

Discovery and annotations select optimization entries. They do not restrict
valid instruction starts. A dispatch miss requests specialization and compilation from the host service.
This includes overlapping streams and DLL instructions absent at build time.

Each specialized instruction checks its configuration and fetched bytes before
committing effects. A failed guard requests a new code module from the current
state. A later instruction checks its own bytes, including after a write or an
API call. The supported mutation domain is one guest thread and owned mappings;
concurrent mutation and external mapping aliases require further validation.

Host evaluation has explicit budgets. A suspended host frame becomes a typed
Zig continuation. It does not become serialized runtime execution state.
Unproved finite ranges retain typed operations within the specialized instruction.
Incomplete effect summaries retain dynamic effects. Translation budget exhaustion
and unsupported model operations report a compiler capability failure. They do not become guest illegal-instruction exceptions.

## Loader and APIs

The loader supports section mapping, relocations, named and ordinal imports,
supplied DLL dependencies, export forwarders, primary-thread state and static
TLS. Runtime library services use the same canonical machine state and host compiler.
Ordinary imports come from the WANI SDK's generated `pe-exports.json`
catalog. DLL membership, public aliases and guest architecture constrain each
binding. Cdecl and stdcall integer calls use their machine stack conventions.
`src/api.rs` reads that catalog and builds guest import thunks. Ordinary calls
use `wani_pe_invoke`; WANI's Wasm SDK owns the typed Wine calls and structure
conversions. Loader services retain the application's module registry.
An unresolved import reports a translation error.

Dynamic TLS uses a separate process index set. Each thread keeps its first
64 values in the TEB and up to 1,024 more in a lazily allocated array.
Allocation and release clear the slot in every live TEB under the loader lock.
A successful `TlsGetValue` clears LastError even when the slot contains zero.

FLS uses process indices 1 through 4,079 and values owned by each executor
thread. Freeing an index clears values before running its callbacks on the
calling thread, including values from other live threads. A callback that
restores a value causes another free callback. Thread-exit callbacks can read
their current value; it is cleared after that invocation. Cleanup runs before
DLL thread or process detach notifications. Fiber switching is outside this
execution profile.

`__setusermatherr` installs a cdecl callback in the current CRT domain.
A null pointer removes it. When Wine reports a math error, the bridge copies
the name and a guest-width `_exception` to the callback stack. It copies the
result bits back and returns the handler status to Wine for errno processing.
This requires a matching WANI SDK with the math error hook in `wani_pe_context`.

Delayed imports use the existing loader when their helper requests resolution.
The SDK catalog supplies API-set host aliases from the pinned schema. An
explicitly supplied image takes precedence over a contract alias.
The native profile supports `CreateThread`, `ExitThread`, and
`FreeLibraryAndExitThread` through the shared independent-machine executor.
The SDK owns thread handles, suspended starts, and wait operations. Each guest
machine owns its TEB, stack, CPU, and TLS values. Process state remains live
after primary-thread exit. The last application thread performs process detach.
Process exit stops other guest execution before the calling machine runs its
FLS and DLL cleanup. Arbitrary system DLLs and general asynchronous API
callbacks need separate profile extensions. Synchronous SDK callbacks use an execution
context. `CopyFileExW` progress callbacks support nine integer arguments, nested
SDK calls and recursive guest callbacks for PE32 and PE32+. Each API needs an
SDK adapter for its callback signature and nested structures.
Native console events use the independent machine executor described in
[SDK integration](sdk-integration.md#asynchronous-console-upcalls).

The native memory backend queries WANI's VM records for access and instruction
fetch. SDK allocations and protection changes take effect without registering
a second mapping. WANI records logical guest execute permission while it keeps
the x86 byte storage nonexecutable on the host. PE32 automatic allocations use
WANI's address constraint and stay below 4 GiB.

[validation.md](validation.md) states which paths have execution evidence for
the corrected backend. A supported representation or successful build alone
does not establish runtime coverage.
