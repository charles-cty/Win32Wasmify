# WANI SDK integration

Win32Wasmify and WANI divide execution at the guest CPU and OS boundary.
Win32Wasmify owns PE loading, x86 state, guest calling conventions and Sail
specialization. WANI owns the guest OS implementation, address space and Wasm
module registration.

## API source and call path

The WANI source file `sdk/pe/exports.inc` is the export source. Each declaration
contains a name, result kind, parameter kinds, service class and typed C call.
The SDK build compiles `sdk/pe/catalog.c` to produce `pe-exports.json` and
compiles `guest/pe.c` into `wani-win32.a`. C macros consume the declarations;
the build generates catalog data.

Build the SDK before the translator:

```sh
bash ../WANI/scripts/build-sdk.sh 64
WANI_SDK="$HOME/.local/share/wani/sdk64" cargo build --locked --release
```

On Windows, set `WANI_SDK` to a Windows-local SDK directory before Cargo.
The build embeds that directory's catalog. Both guest architectures use the
wasm64 SDK for `wani-native64` output.

The catalog currently has 45 entries: 36 SDK calls and nine application services.
The application services manage LastError, process exit and the guest module
registry. Their names and signatures also come from the SDK catalog. Supplied
DLL export ordinals follow the DLL's PE export directory. Builtin SDK ordinal
values are indices in its synthetic export table; they are not Windows system
DLL ordinals.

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
services and the common SDK entry. Ordinary per-API C forwarders are removed.
The SDK catalog is a supported subset. Adding an API with new nested layouts
or callbacks requires a reviewed SDK adapter.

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

`wani-pe.h` defines context version 1. It contains the guest pointer width,
execution context, callback entry and callback status. Callback arguments are
64-bit slots with explicit widths: 0 means guest pointer width, 4 means a
32-bit scalar, and 8 means a 64-bit scalar.

The SDK's `CopyFileExW` trampoline passes its nine progress arguments through
this interface. Win32Wasmify builds the guest callback frame, runs dispatch and
restores the suspended registers on return. It preserves guest memory effects,
shares the instruction budget and redirects LastError to the guest TEB. A guest
callback can call the SDK and trigger another guest callback synchronously.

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
their range and guest path with WANI for manifest and message resources. Shutdown
joins control handlers before process detach notifications or image cleanup.
The primary and control machines share application memory; application code must
synchronize shared data. General x86 thread creation, locked instruction semantics,
SEH and floating-point callback signatures require separate implementation.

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

`tests/pe/sdk-execution.c` allocates x86 code through the SDK, changes RW to RX,
executes it, changes 13 to 23, executes it again, restores 13 and releases it.
It then copies asymmetric bytes `41 80 13` with `CopyFileExW`. Its guest progress
callback verifies all nine arguments, reads and writes LastError, and calls a
second `CopyFileExW` with the same callback. Both destination files must match.

`tools/test-sdk-wani.ps1` runs each PE width twice through Windows WANI.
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
