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
x64 low XMM values. Capture and restore use the current guest thread's x87
control and status words and MXCSR as specified in the execution profile.
Fault dispatch also runs for images with no imported services. Debug registers,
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

CRT cleanup owns process-wide normal and quick-exit callback queues. The guest
engine executes callbacks in reverse registration order. A callback registered
during cleanup is included in that cleanup pass. The TLS exit callback runs
before the normal queue on each `_cexit` call; `_c_exit` returns without running
callbacks. `exit` runs normal cleanup before terminating, `quick_exit` runs the
quick queue, and `_exit` / `_Exit` terminate immediately. SDK cleanup retains
ownership of its own Wasm callbacks and stream state. Returning `_cexit` and
`_c_exit` calls leave streams buffered. SDK process detach flushes streams after
normal, quick and immediate exit, as dynamic UCRT does.

`_register_thread_local_exe_atexit_callback` accepts an initial null registration.
Once a non-null callback is registered, registering again terminates the guest
with the UCRT fail-fast code `0xc0000409` and bypasses SDK process cleanup.
Registration and cleanup share process state across control executors and use
the existing reentrant loader
lock. A fixed callback budget bounds recursive registration during cleanup.
The SDK and engine each use one process CRT state across CRT library aliases.
Separate lifetimes for multiple CRT instances need a separate execution contract.

`_initialize_onexit_table`, `_register_onexit_function` and
`_execute_onexit_table` operate on guest-width CRT tables. Table storage belongs
to the process guest memory and contains guest callback addresses. Tables can
be copied by value before transferring ownership; initialization preserves an
existing nonempty allocation. Execution consumes callbacks in reverse order,
including registrations and allocation growth during a callback. It resets and
releases the table when complete. Null table arguments return -1.

A callback can execute a different table. Executing the same active table
returns a capability failure; native recursive execution can invalidate its
outer traversal. A transfer out of a callback retains the unconsumed entries
and releases the execution lock. Table fields and empty sentinels are opaque;
they are not native UCRT's process-cookie encoded pointers. Application code
must use the table services for registration and execution.

Invalid-parameter handlers use process-wide registration with an optional
per-thread override. Getters read the selected registration; setters return its
previous handler address. Clearing the thread override restores process-handler
selection. Guest handlers receive five arguments through the guest cdecl
convention and run after the
registration lock is released. They can call the SDK again or transfer control
through the existing exception path.

The SDK selects a borrowed thread context around each PE call. Wine's implicit
CRT checks use this context to reach the registered guest handler, including
nested SDK calls. Release checks supply null diagnostic strings. A check with
SDK-owned diagnostic strings returns a capability failure until string copying
is available. Direct `_invalid_parameter` calls pass guest string pointers.
The invalid-descriptor `_read` adapter sets EBADF before the callback and also
checks zero-length reads. Other implicit checks follow the pinned Wine paths.
Missing handlers and a returning `_invalid_parameter_noinfo_noreturn` handler
terminate with `0xc0000409` and bypass stream cleanup.

`_purecall` snapshots the process-wide purecall handler and invokes it through
the guest cdecl convention after releasing the registration lock. No handler,
or a handler that returns, terminates with `0xc0000409` without stream cleanup.
Explicit process exit or a nonlocal transfer from the handler keeps its control
result. Getters and setters share registration across guest control executors;
the setter returns the previous handler address. CRT library aliases use the
same process registration.

`_seh_filter_exe` / `_XcptFilter` map access violations, illegal/privileged
instructions and the seven CRT floating-point exception codes to signal
callbacks. The supplied code selects the signal even when the record contains
a different code. `_seh_filter_dll` / `__CppXcptFilter` continue search. SIG_DFL
continues search and SIG_IGN continues execution without consuming registration.
An installed callback is reset before invocation. FPE callbacks receive the
mapped subtype as a second integer argument.
`__fpecode` exposes that subtype during FPE callbacks and restores the previous
thread value afterward, including explicit raises and nested callbacks.

SIGSEGV, SIGILL and SIGFPE handlers belong to each guest thread. The remaining
CRT signal handlers belong to the process. `__pxcptinfoptrs` returns a stable,
guest-width pointer slot in thread memory. Filters bind their supplied exception
pointers during the callback; explicit fault-signal raises bind null. Nested
calls and transfers restore the previous slot. `raise` resets installed
callbacks and exits with code 3 for default disposition. Invalid registration
sets EINVAL and returns SIG_ERR; an invalid raise also invokes the registered
invalid-parameter handler.

SDK console signals use the existing control executor to enter a fresh guest
thread and call the process signal registration with cdecl. These threads share
ordinary signal state and start with default exception-signal registrations.
Signal state is shared across CRT aliases under the existing single-CRT model.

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
`tools/test-crt-exit-wani.ps1` checks returning cleanup, normal/quick/immediate
exit and duplicate TLS registration at both PE widths, including exact output
order and exit status. PE32+ also checks buffered output; the SDK rejects PE32
FILE pointers when the SDK pointer width is 64 bits. Its application names are
`crt-return`, `crt-exit`, `crt-quick`, `crt-immediate` and `crt-duplicate`, each
followed by `32.wasm` or `64.wasm`.
The generic `crt-table32` and `crt-table64` fixtures also check empty tables,
null callbacks, preserved initialization, independent tables, 70 registrations,
copying a table before execution and callback registration during execution.
`cargo test --test crt_table_runtime` checks structured randomized LIFO sequences
at growth boundaries, guest allocation cleanup and interrupted callback state.
The `crt-invalid-direct32` and `crt-invalid-direct64` standard fixtures check
handler registration, precedence and clearing. `tools/test-crt-invalid-wani.ps1`
runs `crt-invalid32.wasm` and `crt-invalid64.wasm` twice in four modes. These
check nested implicit SDK failures, errno, untouched output bytes, missing
handlers and the noreturn entry point against native Windows exit codes.
`tools/test-crt-purecall-wani.ps1` checks registration, no handler, a returning
handler with an output marker and a handler that exits explicitly. It runs
`crt-purecall32.wasm` and `crt-purecall64.wasm` twice in each mode. The standard
`crt-purecall-direct` fixtures check registration at both PE widths.
`tools/test-crt-seh-wani.ps1` checks nested filters, ignored and reset handlers,
FPE subtypes, errno, invalid-parameter callbacks and default termination in
`crt-seh32.wasm` / `crt-seh64.wasm`, twice in each mode. The standard
`crt-seh-direct` fixtures cover synchronous filters and callbacks.
`crt-signal-control` checks two asynchronous console signals, independent
thread identity, shared signal registration and isolated exception-signal state.
`tools/test-crt-signal-control-wani.ps1` runs its two native-address Wasm images
twice through the Windows console launcher and compiler service.
