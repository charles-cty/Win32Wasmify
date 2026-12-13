# Translation validation

The acceptance contract is [design.md](design.md), with the module ABI in
[host-translation.md](host-translation.md). Application Wasm contains specialized
instructions and process services. Model IR and the host compiler remain
outside the application.

## Compiler checks

The Cargo suite covers the compiler and runtime. Project Clippy passes with
warnings denied. Rust formatting, Zig formatting and Git whitespace checks
pass. The pinned Isla dependency retains its upstream style warnings.

`tests/host_translation.rs` compares specialized effects with independent
execution of the model. It checks architectural registers, flags, branches
and ordered memory effects. Generated Wasm checks dynamic register inputs,
changed opcodes, overlapping instruction streams, decode-context changes,
32-bit result extension, cache reuse and precise memory-fault metadata.
The four-instruction ADD/ADD/SUB/ADD case requires one compiled module. Its
incomplete trailing instruction must not fault speculative discovery.
The continuation tests compare both x86 modes against independent Sail steps
with different source registers, signed displacements, immediate operands
and both outcomes of a conditional branch.

`tests/aot_integration.rs` measures the work to compile the first two
instructions. It repeats the translation with the exact cost and with one
unit less for functions, slots and dataflow steps. It verifies unit rollover,
an oversized first entry and invalid unit limits. It also checks one budget
across three images and verifies that the loader keeps its import registry
when AOT stops. `tests/discovery_integration.rs` checks direct targets,
fallthrough, loops, dead bytes, overlapping starts and protection boundaries.

Run `bash tools/test-aot.sh` with the model IR and SDK available. This builds
a 64 KiB PE32 image with 128 consecutive register moves. The instruction
that sets the return value is the first instruction outside the default
entry budget. The test requires one specialization and 127 template hits
across multiple objects. It validates the optimized Wasm and executes it
twice with one host module. A separate eight-instruction program computes
the return value with different register operands. The test runs it with
one and eight entries per object and requires zero host compilations.

`tests/specialization_integration.rs` checks arithmetic boundaries, signed
division, negative slices, constant parameters and finite lookup tables.
The standalone scalar interface rejects state effects, unproved preconditions
and exhausted budgets. Reference typed-model checks retain mathematical integers
wider than machine registers and test trace-enabled and trace-disabled code.
Large-CFG checks cover branches, backward group transfers, failure exits and
state committed before failure under both Safe and Fast optimization.

`tests/flow_integration.rs` compiles the generated block, region and generic-only
dispatchers with the production execution-boundary code. A million-instruction
cycle crosses regions and unknown entries. Exact values, instruction budgets,
stop addresses, stale-entry fallback, fault propagation, handler redirects and
nested callback reentry are checked in native Debug and Wasm without enabling
tail calls. The Wasm run
uses a 256 KiB host stack.

`tests/fixed_state.rs` compares 271 boundary and structured pseudorandom cases
with the original model, plus mixed scalar/BigInt comparisons. Cases cover
wrapping, signed boundaries, zero-width values, width mismatch, resource
limits, partial state updates and little-endian memory. Memory cases cross
writable and read-only mappings and check partial writes, fault addresses and
completed byte counts. Generated Wasm runs with a zero-capacity work allocator
under both Safe and Fast modes, before and after Binaryen `-Oz`.

## Application and DLL execution

The standard application regression covers PE width, dispatch representation,
TLS, export lookup, host-only execution and mixed execution. Each application
runs twice.
The DLL regression covers six cases: static lifecycle, dynamic loading and
nested callbacks at both PE widths. Each runs twice with zero translation
failure and loader status. Lifecycle checks require four TLS callbacks and
six DllMain calls. Dynamic checks execute code absent from AOT, unload/reload
modules and reject failed DLL initialization.

The standard host retains one compiler process for the session. Missing
compiler executables and compiler exits must reach its synchronous caller
without waiting for the compilation deadline. Runtime modules retain
`dylink.0`, share application memory/table state and execute only after ABI
validation and relocation.

## Windows WANI execution

The [automatic SDK integration record](validation-pe-sdk.md) describes catalog
ordinary API discovery, opaque PE32 handles, DLL identities and the
new direct-adapter and translated-PE checks.

The native no-AOT-entry fixture requires the Windows translator, Zig, Wasm
LLD, Binaryen, broker AOT compilation and worker code-module registration.
It runs twice and checks dynamic arithmetic, changed bytes, overlapping starts,
mode changes and precise memory faults outside the linear-memory window.

`tests/pe/sdk-execution.c` runs twice at each PE width through the wasm64 SDK.
It uses `VirtualAlloc`, `VirtualProtect` and `FlushInstructionCache` to create
x86 code, change its result from 13 to 23, restore 13 and release it. It also
checks a null-address `MEM_COMMIT` allocation. SDK-owned allocations must be
visible through WANI's authoritative VM records.

The fixture invokes `CopyFileExW` with a nine-argument guest progress callback.
It checks 64-bit counters, stack arguments, handles, a guest pointer and
LastError. The callback recursively invokes another `CopyFileExW`. Both output
files must contain the asymmetric input bytes `41 80 13`.

The format-2 package runner executes both PE widths twice after removing
external Zig, LLD and Binaryen directories from PATH. Modified model and
optimizer components must be rejected before launch. An SDK ABI mismatch must
be rejected before guest file effects. The package supplies its translator,
model and compiler tools; WANI selects the translation cache.

WANI's `native_virtual_memory`, `stack_cookie` and `worker_dependencies` checks
pass. The VM test compares logical guest execute permission with physical
`VirtualQuery` results, consumes a guard, decommits/recommits memory and checks
PE32 placement below 4 GiB. Linux builds both SDK widths. Linux and MSVC catalog
utilities produce equivalent catalog data. WANI's standard worker also builds
with the shared code-module service binder.

The console fixture runs PE32 and PE32+ handlers while the primary machine
computes without SDK calls. Two event deliveries check reverse handler order,
FALSE propagation, distinct thread IDs and TEBs, TEB process IDs, independent
LastError, and return to primary execution. A model comparison also executes
one FS/GS specialization at three distinct thread bases at each PE width.
The binary service checks malformed JSON and image frames followed by another
request, including UTF-8 error boundaries.

WANI's `tests/pe-child.ps1` runs both parent Wasm widths with both PE widths,
first compiling each image and then reusing its cache. It checks suspended
startup, resume, distinct identities, exit code 37 and exact file bytes.
The parent also supplies an inherited output file and closes its own handle
before resume. Both PE widths must write the asymmetric inherited-output bytes
through `GetStdHandle` and `WriteFile` in the translated child.

## Guest exception and delayed-import checks

Generic PE32 and PE32+ fixtures return 13 twice in both standard Wasm and
WANI native-address execution. The checks cover vectored search and removal,
fault continuation, capture/restore, longjmp, C cleanup scopes, handler4 cookie
callbacks, unwind instruction boundaries, C++ rethrow, inherited references,
catch copies and destructor counts. Delay checks cover named/ordinal imports,
first-use initialization, relocated dependencies, both failure hooks and
repeated failed-slot calls. Native Windows runs supply independent results for
the same generic fixtures.

The host suite has 55 passing tests. The unwind-runtime integration includes
saved-register recovery before frame establishment, chained records, error-code
machine frames and malformed metadata. Both C and IR model exports include
the same aligned SIMD patch. Project Clippy, formatting and whitespace checks
pass. WANI's SDK and CRT checks pass at both Wasm widths.

Native delay runs use matching Zig 0.16.0 application and service compilers.
An initial mixed-version run was rejected by the code-module ABI check.
The runtime and compiler source fingerprints remain enforced. See the
[exception contract](guest-exceptions.md) for unsupported dispositions and
processor-context state.

## Reproduction

Build the SDK, model and PE fixtures as described in
[development.md](development.md), then run:

```sh
cargo test --release --locked -p win32wasmify
cargo clippy --release --locked -p win32wasmify --all-targets -- -D warnings
bash tools/test-compiled.sh
bash tools/test-loader-compiled.sh
bash tools/test-exceptions-compiled.sh
```

Windows tests use Windows-local sources, tools, working directories and outputs.
`tools/test-host-wani.ps1` checks the no-AOT fixture. The SDK and package
commands use `tools/test-sdk-wani.ps1` and `tools/test-bundle-wani.ps1`.
Their required SDK and tool inputs are described in
[sdk-integration.md](sdk-integration.md). Generated outputs and test caches
belong under ignored build directories.
