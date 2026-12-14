# WANI SDK integration

Win32Wasmify and WANI divide execution at the guest CPU and OS boundary.
Win32Wasmify owns PE loading, x86 state, guest calling conventions and Sail
specialization. WANI owns the guest OS implementation, address space and Wasm
module registration.

## API source and call path

The SDK publishes ordinary APIs from the intersection of its defined symbols,
public C declarations and Wine DLL export specifications. `sdk/pe/discover.py`
reads the specifications from the pinned Wine Git commit and checks each
function's link dependencies. A new ordinary implementation enters the catalog
when the SDK is rebuilt. No separate API allowlist is required.

Zig translates `sdk/pe/api.h` and instantiates typed calls in
`sdk/pe/bridge.zig`. Discovery emits JSON and TSV metadata; it emits no source
code. `sdk/pe/exports.inc` contains execution-engine services and explicit
adapters. `sdk/pe/policy.json` records execution-state and PE32 layout limits.
Both paths are linked into `wani-win32.a`.

Build the SDK before the translator:

```sh
bash ../WANI/scripts/build-sdk.sh 64
WANI_SDK="$HOME/.local/share/wani/sdk64" cargo build --locked --release
```

On Windows, set `WANI_SDK` to a Windows-local SDK directory before Cargo.
The build embeds that directory's catalog. Both guest architectures use the
wasm64 SDK for `wani-native64` output.

The checked wasm64 SDK publishes 1,111 targets across kernel32, kernelbase,
ntdll, msvcrt, ucrtbase and bcryptprimitives. Ten targets are local services for
LastError, process exit and the guest module registry. Counts depend on the SDK
revision and linkable implementations; validation coverage is recorded separately.

The catalog records each DLL name, public alias, ordinal, guest
architecture, calling convention and parameter representation. Explicit Wine
ordinals are retained. Unnumbered names receive synthetic per-DLL ordinals;
those values do not establish Windows system DLL ordinals. Architecture-specific
aliases can select different implementations at the two PE widths.
CRT entries also record their state domain: application UCRT, system UCRT
(`_o_` exports), or MSVCRT. The domain is part of the bound API identity and
SDK ABI. Public and private names can share an implementation while selecting
different state. A public UCRT call made inside a system-domain callback keeps
the system domain. Private calls select the system domain for their extent.
Return and nonlocal callback transfer restore the suspended selection.
Scope unwind crosses synthetic callback returns through their saved caller
contexts, then continues through guest unwind metadata.

Errno, thread locale data, allocation mode, invalid-parameter handlers and
signal registrations use domain-selected state. Application type and exit
queues remain shared, as observed on Windows. Array comparison and onexit
callbacks reset to the application domain before executing guest code.
Invalid-parameter callbacks preserve the active domain. Fresh control machines
start in the application domain and use process-owned registrations.
The native memory adapter borrows the SDK thread-data extent before returning
its field pointers. The SDK owns allocation and release; guest accesses still
check the declared extent and current VM protection. `GetCommandLineA/W`
likewise registers the SDK-owned string including its terminator with the
process memory owner, so primary and callback threads can read it.
`GetEnvironmentStringsA/W` registers each returned block through its final
NUL, and successful `FreeEnvironmentStringsA/W` revokes that extent.

Termination and unexpected handlers use domain-selected thread state. UCRT
handler getters return executable guest defaults, including when the image
does not import abort or terminate directly. Public and private UCRT share
abort behavior flags and retain separate SIGABRT registrations. MSVCRT starts
with null handlers and abort exits with code 3. Returning handlers, process
exit and callback longjmp use the existing guest callback transfer path.
Saved jump buffers retain their callback owner depth. Unhandled structured
exceptions inside terminate handlers enter abort before the outer process
filter, while vectored and inner language handlers keep their search order.
Synthetic PE images grow with their code and export data. Name and ordinal
lookup use the same bindings as static imports. Static imports and local
services receive AOT entries; other targets use host translation. Import entry
lookup uses a binary search over guest addresses.
`FlsGetValue2` reads the executor's FLS values and preserves LastError, including
for invalid indices. The SDK critical-section adapter supports the PE32 record
layout and native SDK layout through the same public API contracts.
Heap allocation and reallocation publish the returned byte range to the shared
native mapping owner. Successful free revokes that range. PE32 SDK allocations
retain their 32-bit address constraint.
Startup-info calls expose the SDK's returned strings and reserved data through
declared native mapping extents. PE32 output records retain their 68-byte layout.

Floating control/status belongs to the machine's thread and is shared across
CRT domains. SDK calls select the same raw record that Windows CONTEXT capture
and restore use. Callback register checkpoints retain floating-state effects.
See [the execution profile](execution-profile.md) for arithmetic capabilities.

The SDK's common stream formatters decode the Windows va_list through checked
read/write callbacks in the PE context. The formatter retains guest pointer
width, Windows long width, eight-byte Windows double/long-double arguments,
positional arguments, narrow/wide strings and count-output policy. FILE pointers
identify SDK streams in PE32-addressable VM storage. They remain opaque to guest
code. Explicit locale objects currently return Capability.
Guest memory failures propagate through the existing callback-status channel.
The common formatter's secure and positional variants always reject `%n`.
Standard-rounding floating conversions require the default rounding mode;
directed rounding remains an explicit SDK capability limit.

An ordinary API call follows this path:

```text
PE call -> guest thunk -> Win32Wasmify argument decoding
        -> wani_pe_invoke(context, export_id, arguments, result)
        -> typed SDK adapter -> Wine C compiled to Wasm
        -> guest NT adapter -> WANI worker or broker -> Windows NT
```

The SDK handles pointer widths, pseudohandles, PE32 `SECURITY_ATTRIBUTES` and
`OVERLAPPED` layouts, and 64-bit output values. `src/api.rs` contains import
binding and thunk construction. `runtime/imports.zig` contains application
services and the common SDK entry. Ordinary APIs use compiler-checked calls.
PE32 adaptation includes shared-layout records, SECURITY_ATTRIBUTES, OVERLAPPED,
pointer-sized output slots and the supported handle arrays. Opaque handles use
stable process-lifetime tokens. The same codec applies to scalar arguments,
returned handles, handle slots and synchronous callback arguments. Pseudohandles
retain their signed meaning. Pointer handles such as HMODULE, HLOCAL and HGLOBAL
retain address semantics. Const input slots
are not copied back. Cdecl thunks leave x86 stack cleanup to the caller.
Pointer-sized integer results retain guest width; 64-bit integer results use
EDX:EAX in PE32.

The catalog records unavailable signatures and missing link dependencies.
Static binding reports those reasons. Non-null structures with unresolved PE32
layouts stop at the ABI boundary; nullable arguments can use the ordinary path
when no conversion is needed. Floating-point machine arguments, arbitrary
variadic calls, callback signatures and execution-state services require their
own ABI support. Adding a declaration alone does not add that support.
CRT forwarding exports use the target declaration. The `_set_app_type` and
`_o__set_app_type` bindings share Wine's `__set_app_type` implementation.
Application type and new-allocation mode stay in SDK CRT state. Including
`new.h` exposes `_set_new_mode` and `_query_new_mode`; new-handler pointer
signatures still require guest callback adapters.
Pointer-to-pointer parameters also check the pointee's layout. Returned pointers
to SDK structures with a different PE32 layout require an adapter; copying the
outer pointer slot does not convert that structure.
The SDK ABI identity includes bindings, type layouts and adapter sources.
The catalog and callback contexts have one current layout. They contain no
format version or negotiation. Required declarations and bindings must exist.
Invalid inputs fail at their contract boundary.

`VirtualQuery` converts the PE32 28-byte result explicitly and checks the output
capacity before writing. `VirtualAllocEx` uses the PE32 address constraint after
process-access checks. `RtlExitUserProcess` uses the same execution service as
`ExitProcess`, so translated process teardown remains active.

## Address space and executable bytes

The native memory backend queries WANI's authoritative VM records. Reads,
writes, fetch and code guards observe SDK allocation, decommit, release and
protection changes immediately. The translator's local allocation list records
cleanup ownership. It does not authorize access.

WANI records guest `PAGE_EXECUTE*` permissions separately from physical Windows
page permissions. An RX guest page has read-only host storage; an RWX guest page
has read-write host storage. The compiler executes translated Wasm. x86 bytes
remain data. Guard queries reflect Windows clearing a consumed `PAGE_GUARD`.

The SDK passes the `WANI_VM_ADDRESS32` placement flag for automatic PE32
reservations, including a null-address `MEM_COMMIT` request. WANI uses the
Windows allocation address requirement and rejects ranges above or across
4 GiB. Both PE32 and PE32+ still use a wasm64 application.

## Synchronous callbacks

The `wani-pe.h` context contains the guest pointer width,
execution context, callback entry and callback status. Callback arguments are
64-bit slots with explicit widths: 0 means guest pointer width, 4 means a
32-bit scalar, and 8 means a 64-bit scalar.

The SDK's `CopyFileExW` trampoline passes its nine progress arguments through
this interface. Win32Wasmify builds the guest callback frame, runs dispatch and
restores the suspended registers on return. It preserves guest memory effects,
shares the instruction budget and redirects LastError to the guest TEB. A guest
callback can call the SDK and trigger another guest callback synchronously.

CRT `qsort`, `qsort_s`, `bsearch` and `bsearch_s` use engine-owned array
operations and cdecl guest comparisons. Secure comparisons receive their
context pointer first. Sorting uses bounded in-place heapsort; equal elements
have no stable order. Search can return any matching element. Both operations
propagate callback exceptions and nonlocal transfers before further array
work. The generic fixtures compare complete records, duplicate keys, nested
comparisons and invalid-parameter results with native Windows.

## Asynchronous console upcalls

The native profile registers a WANI control executor before application startup.
`runtime/control.zig` creates a separate machine, native stack, TEB, TLS storage,
LastError location and import bridge on each control thread. Memory and the PEB
are shared. The executor invokes the registered x86 handler with its machine
calling convention and restores its frame after each call. Handler code can run
while the primary machine computes without OS calls.

The SDK allocator is shared across Stores. Each Store owns its translated code
bindings. FS/GS bases remain dynamic, so AOT entries can serve threads with
different TEB addresses. Missing instructions use the host compiler. The
compiler cache retains guarded variants; each receiving Store binds its own instances.
Configure the matching native translator, model and Zig version for this path.

Loader transactions and thread attach/detach notifications hold the guest loader
lock. New threads copy each live module's TLS template. Mapped images register
their range and guest path with WANI for manifest and message resources. Process
exit stops other guest execution before process detach notifications.
Module queries use those image ranges. `GetModuleHandleEx` supports address
lookup, reference retention and process-lifetime pins; pinned dynamic DLLs still
receive thread and process notifications. Module file names use `C:\app` for
application images and `C:\Windows\System32` for SDK catalog images. Queries
accept those full paths or base names with ASCII case folding. Wide file-name
output uses UTF-16; ANSI file-name output currently requires ASCII.
`LoadLibraryEx` reuses loaded images and applies application/system search flags
to the available providers. New resource-only mappings, signature checks and
extended search modes stop with a model capability error.
Primary, control, and application worker machines share application memory;
application code must synchronize shared data. `CreateThread` enters the same
machine setup path as console callbacks. `ExitThread` unwinds guest execution
before FLS and DLL thread cleanup. `FreeLibraryAndExitThread` completes the
loader transaction before exit and never resumes the unloaded caller.
The process owns loader, image, CRT, and exception state independently of the
primary launcher's stack. Process-exit preparation stops other machines while
the caller performs final callbacks and SDK calls. Locked instruction semantics
and floating-point callback signatures require separate implementation.

## Windows application package

Build the application and runtime translator with matching runtime sources and
the same Zig version. Pass the wasm64 SDK when linking the application. Then
run this command in a Windows-local workspace:

```powershell
.\win32wasmify.exe bundle .\program.wasm .\x86.ir .\win32wasmify.exe .\application-package --zig-directory C:\Tools\zig --linker C:\Tools\llvm\bin\wasm-ld.exe --wasm-opt C:\Tools\binaryen\bin\wasm-opt.exe
.\wani.exe run .\application-package --mount 'C:\' $PWD --mount-ro 'C:\app' .\input --cwd 'C:\'
```

The output directory must not exist. The package contains:

| Path | Purpose |
| --- | --- |
| `program.wasm` | Application instructions, state, loader and linked SDK |
| `model.ir` | Sail semantics for the host compiler |
| `translator.exe` | Native Windows compiler service |
| `pe-exports.json` | Embedded SDK catalog |
| `tools/zig/` | Complete Zig distribution, including support files |
| `tools/wasm-ld.exe` | Wasm linker |
| `tools/wasm-opt.exe` | Binaryen optimizer for runtime code modules |
| `package.txt` | Package format, component hashes and SDK ABI |

Package format 2 records SHA-256 for the application, model, translator, catalog,
Zig executable, linker executable and optimizer executable. WANI checks these components before
launch. The complete Zig directory is copied; its support files are outside
the seven component hashes. The application also compares its SDK ABI with the
linked SDK and the package requirement. WANI passes that requirement in broker
transport version 17. Native engine artifacts use configuration identity
`wani-native64-3`.

WANI starts the package translator and selects
`%LOCALAPPDATA%\WANI\translation-v1\MODEL_HASH` for code caching. An explicit
`--translation-cache` can select another directory. Cache keys retain compiler,
model, tool version, runtime ABI, code bytes and decode state. The translator
selects package-local tools before PATH tools. Application AOT caching remains
controlled by WANI's `--cache` option.

The package requires an installed matching WANI runtime. Its model and native
compiler stay outside application Wasm. Dynamic DLL instructions, omitted AOT
entries and modified JIT bytes use the same host specialization service. A
model capability limit stops execution. Support for this path does not establish
complete CLR, V8 or arbitrary Windows application support.

The `.mjs` tools host standard Wasm integration tests and its compiler protocol.
Windows package execution uses WANI and its native translator directly.

## Validation

The [automatic integration record](validation-pe-sdk.md) contains the catalog
scope, reproduction commands and resolved environment issues.

`tests/pe/sdk-execution.c` allocates x86 code through the SDK, changes RW to RX,
executes it, changes 13 to 23, executes it again, restores 13 and releases it.
It then copies asymmetric bytes `41 80 13` with `CopyFileExW`. Its guest progress
callback verifies all nine arguments, reads and writes LastError, and calls a
second `CopyFileExW` with the same callback. Both destination files must match.

`tools/test-sdk-wani.ps1` runs each PE width twice through Windows WANI.
`tools/build-crt-domain-fixtures.sh` builds the public/private CRT domain test.
`tools/build-crt-format-fixtures.sh` builds generic common-formatter cases.
Run `tools/test-crt-format-native.ps1` on their native images, then emit both
widths and use `tools/test-crt-format-wani.ps1` for translated execution. Build
applications and code modules with the same Zig version and SDK catalog.
Emit both widths with the native profile and run `tools/test-crt-domain-wani.ps1`.
It checks normal calls and nonlocal transfers from invalid-parameter and
comparison callbacks, twice for each width and mode.
`tools/build-crt-terminate-fixtures.sh` builds UCRT and mixed MSVCRT tests.
After emitting both widths, `tools/test-crt-terminate-wani.ps1` checks UCRT
termination modes. Add `-Msvcrt` for the mixed DLL tests or `-Fault` for
exceptions escaping terminate handlers. `-Modes` selects individual cases.
`tests/pe/control.c` checks real x86 console handlers during a pure computation
loop, repeat delivery, handler order, separate thread identity/TEB and LastError.
Build both PE widths with `tools/build-fixtures.sh`, emit each with the native
profile, and run `tools/test-controls-wani.ps1` with WANI's `console-native.exe`
test runner. The runner uses a Windows pseudoconsole and the configured native
host translator. Each invocation repeats the test with the same code cache.
`tools/build-native-memory.sh OUTPUT SDK` builds and validates the concurrent
native memory test. Run its `program.wasm` with Windows WANI and a 128 MiB
memory budget. It checks 150,000 concurrent scalar reads plus asymmetric
alignment and page-boundary accesses.
`tools/test-bundle-wani.ps1` runs the package twice with external tool directories
removed from PATH. It checks component tampering and SDK ABI mismatch before
guest file effects. WANI's VM integration test checks logical execute permission
against independent `VirtualQuery` results, consumed guards, decommit/recommit
and PE32 allocation boundaries.

## Mount namespace and I/O ABI

The runtime and generated modules use `wani_v6`, including its shared-memory
import. Rebuild generated applications and code modules with the matching SDK.
WANI has no implicit input/output directories or reserved drive letters.

The integration runners explicitly mount their fixture workspace at `C:\`,
source files at `C:\input`, and external DLLs at `C:\app`. The application's
`input/` and `output/` names are ordinary relative directories in that workspace.
The DLL provider's default search directory is `C:/app/`. Embedded DLL files
still take precedence under the application's existing loader policy.

Mount selection belongs to WANI. The translator uses SDK file operations and
has no separate host-path or mount fallback. `--mount-ro` sets source access;
`--mount` permits the supported writes. A more specific mount shadows its
complete subtree and missing files do not fall through to a parent mount.
