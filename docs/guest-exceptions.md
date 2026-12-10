# Guest exceptions and delayed imports

The execution engine owns guest exception state. The host SDK does not interpret
guest CONTEXT records or call a guest handler as a native function. Each guest
thread has its own dispatch depth, nonlocal transfer state and active C++ catches.
Vectored handlers and the unhandled filter belong to the guest process.

An explicit context transfer stops suspended guest callbacks until the executor
that owns the destination stack can resume. Ordinary callback returns restore
the borrowed machine checkpoint. A nonlocal transfer preserves the destination
machine state. The translation ABI fingerprint changes with this contract.

## Dispatch and unwind

Software exception services and supported architectural or memory faults enter
vectored search, frame search and the unhandled filter. Continuation handlers
run before a continuable exception resumes. Continuing a noncontinuable exception
raises `STATUS_NONCONTINUABLE_EXCEPTION`. An unhandled exception terminates the
guest with its exception code. Compiler capability failures keep their runtime
failure status.

PE32 uses the TEB registration chain and validates SafeSEH tables and `NO_SEH`.
PE32+ searches image runtime-function tables and decodes unwind records, chained
entries, prologue positions and supported epilogues. Unwind restores saved
integer and low XMM registers and reports their saved locations. Bounds and
iteration limits apply to guest metadata.

The C adapters implement handler3 scopes, encoded handler4 scopes and cookie
callbacks, `__C_specific_handler`, setjmp/longjmp and explicit unwind services.
The C++ adapter reads EH3 metadata in guest memory, matches type descriptors,
adjusts base references, invokes copy constructors and destructors, and tracks
catch funclet parent frames and rethrows.

CONTEXT carries the model's integer registers, flags, segment selectors and
x64 low XMM values. The current model does not expose mutable x87 or MXCSR
control state; capture uses the Windows initial control values. Debug registers,
extended processor state and restoration of a different segment environment
are outside this contract. Nested dispatch has a fixed depth limit. Unsupported
unwind dispositions, metadata versions and language metadata return a capability
failure. In particular, explicit `ExceptionNestedException` and
`ExceptionCollidedUnwind` dispositions need further dispatch support; recursive
software exceptions and C++ rethrows use the ordinary callback transfer path.
These limits also apply when an exception originates in a callback.

## CRT initialization and descriptor adapters

`_initterm` and `_initterm_e` read guest-width function-pointer tables and call
each non-null entry with the guest cdecl convention. Each entry is read after
the previous callback returns, so a constructor can change a later entry or
run a nested table. `_initterm_e` returns the first nonzero 32-bit callback
result. Empty and reversed ranges call no functions. An exception or nonlocal
jump from an initializer uses the same callback transfer path as other guest
upcalls.

The SDK discovers ordinary CRT aliases from the pinned export specifications
and public headers. `_open_osfhandle` and `_get_osfhandle` use explicit handle
adapters: the former consumes a decoded PE handle, and the latter returns an
encoded handle. Closing the CRT descriptor closes the associated handle;
duplicating a descriptor retains independent ownership. Declaration visibility
does not enable direct native calls through guest callback pointers.

## Delay resolution

PE mapping validates delay descriptors, named and ordinal thunks, optional bound
and unload tables, RVA descriptors and the older VA descriptor form. It retains
the original delay IAT. Optional dependencies are loaded on the first helper
call, using the ordinary loader's initialization and reference transactions.

Resolution checks the live descriptor and requested slot, loads the module,
looks up the current export and patches the successful IAT entry. It does not
trust a bound address or timestamp. Bound and unload tables remain available to
the guest helper; automatic unloading needs a guest helper implementation.
DLL and system failure hooks execute through the guest callback executor.
The DLL hook receives a guest-layout `DELAYLOAD_INFO` with Win32 error codes.
A replacement returned by a failure hook is returned to the caller without
patching the failed slot. The DLL hook takes precedence over the system hook.

## Verification

`zig build check-exceptions` builds and executes generic PE32 and PE32+ fixtures
in standard Wasm. The fixtures check delayed loading and hooks, vectored handler
order and removal, fault continuation, context restoration, longjmp, nested C
cleanup, handler4 cookies, unwind instruction boundaries, C++ rethrow, base
references, catch copies and destructor counts. Each application runs twice to
check per-run state reset. Native-address execution requires a separate WANI
run with its Windows compiler service.
`tools/test-exceptions-wani.ps1` runs the six native-address applications twice.
Its input directory contains `delay32.wasm`, `delay64.wasm`, `exception32.wasm`,
`exception64.wasm`, `cpp-exception32.wasm` and `cpp-exception64.wasm`, built with
`wani-native64`. Use Windows-local paths for the runtime, compiler service,
model, applications and test working directory.
The optional `-Names @('exception','crt-alias')` selection also checks CRT
initialization upcalls and the `crt-alias32.wasm` / `crt-alias64.wasm` fixtures.
The alias fixture output must contain the bytes `41 80 13`.
