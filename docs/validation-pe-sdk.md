# Automatic PE SDK integration

This change replaces the ordinary API allowlist with SDK export discovery.
The checked wasm64 SDK contains 1,111 callable targets and 2,446 DLL/name
bindings across kernel32, kernelbase, ntdll, msvcrt, ucrtbase and
bcryptprimitives. Ten targets use execution-engine services. Public names and
their guest architecture select a target; the count of names differs from the
count of implementations.

The SDK publishes ordinary integer, pointer, handle and size signatures after
checking their public declaration, DLL identity and link dependencies. The
catalog separately records unavailable signatures and parameter restrictions.
These counts describe available adapters. They do not measure independent
execution coverage for every API or every parameter mode.

## Verification

WSL and Windows SDK builds produce the same wasm64 catalog ABI. The WSL
default SDK directories now contain the generated catalog. Windows builds and
execution use staged Windows-local sources and tools. UNC paths are boundary
copy sources only. No subagents were used.

| Check | Result |
| --- | --- |
| WSL and Windows SDK builds | Both Wasm widths built; compiler and linked SDK compare the generated ABI identity |
| Rust integration | 48 cases passed with the default installed SDK |
| Project checks | Clippy with warnings denied; Rust, Zig and Python formatting; Python lint; Bash syntax; Git whitespace |
| Standard application execution | Eight cases, each executed twice; exit code 13 |
| Standard DLL execution | Six lifecycle, dynamic-loading and callback cases, each executed twice; exit code 13 |
| Windows SDK execution | Both complete SDK suites passed, including direct PE adapters at both guest widths under wasm64 |
| Translated Windows execution | PE32 and PE32+ each ran twice; exit code 13 through RtlExitUserProcess |

The new SDK integration checks cover:

- Stable PE32 opaque-handle identity, repeated encoding, hash collisions and
  values on both sides of 4 GiB. Pseudohandles preserve their signed meaning.
- Directory creation and enumeration, environment variables and their exact
  capacity boundary, path expansion, scalar output slots and sentinels around
  PE32 and PE32+ pointers.
- Process-heap handle arrays with a spare output slot. The spare slot and the
  surrounding bytes retain their original values.
- A 28-byte PE32 VirtualQuery record, rejection at 27 bytes before any write,
  and sentinels around the query result.
- Rejection of a PE32 pointer to an SDK loader record with a different layout,
  leaving the output slot unchanged, and rejection of a returned CRT FILE
  pointer that exposes a different layout. String output slots remain valid.
- File positioning at `0x100000005`, exact asymmetric file bytes `41 80 13`,
  performance-counter output, invalid handles and LastError.
- CopyFileExW callback slot widths, counters, decoded source and destination
  handles, recursive SDK callbacks and exact bytes in both copied files.
- Cdecl imports from msvcrt, NT imports from ntdll, named and ordinal lookup,
  DLL/name case rules, architecture-specific CRT aliases and supplied-DLL
  precedence. RtlExitUserProcess enters translated process teardown.

Reproduce the WSL checks after building both SDK widths:

```sh
bash ../WANI/scripts/build-sdk.sh 64
bash ../WANI/scripts/build-sdk.sh 32
bash tools/build-fixtures.sh
cargo test --release --locked -p win32wasmify
cargo clippy --release --locked -p win32wasmify --all-targets --no-deps -- -D warnings
bash tools/test-compiled.sh
bash tools/test-loader-compiled.sh
```

WANI's `tests/sdk.ps1` includes `tests/pe-auto.c`. Run it at both Wasm widths
with the rebuilt SDK. The PE fixture is `tests/pe/auto-api.c`; build and emit
both widths, link against the wasm64 SDK and run each twice with
`tools/test-wani.ps1`. Use the matching Windows translator and Zig version.

## Resolved implementation and environment issues

The current catalog and PE execution contexts have no format-version field.
The reader consumes the required layout directly. SDK GetProcAddress uses one
generated native export table; the former hand-maintained tables are removed.
Explicit PE adapters require a declared SDK symbol and its actual Wine DLL
bindings. Discovery fails when either is absent.

The cleanup validation covers both SDK widths, all 48 Rust integration cases,
the complete Windows SDK suites and console delivery with PE executors. Native
lookup checks include a cdecl CRT call, variadic and thread-function exports,
and rejection of a symbol under the wrong DLL identity.
Both translated PE widths also ran twice with the simplified C and Zig
execution contexts and returned 13 on every run. The installed WSL SDK and
Windows SDK have the same ABI identity `2056647060767075321` and no catalog
version field.

During cleanup, one build started before its log directory existed. The command
was `bash ../WANI/scripts/build-sdk.sh 32 > build/contract-cleanup/sdk32.log 2>&1`.
Creating the directory first resolved the shell error. Optional reads of
`../WANI/tests/console.ps1` and
`/mnt/c/My/Temp/wani-pe-auto/validation/win32/console-native.exe` found no files;
the actual runner is `tests/control-events.ps1`, with the native console runner
copied into its Windows-local test directory. Stale-context patch requests
were rejected and reapplied. No behavior was changed to accommodate a probe.

- A symbol in an archive can have missing transitive dependencies. Publishing
  all defined symbols initially produced unresolved NT and Wine helper symbols.
  Discovery now checks each function's link closure and records missing names.
- PE32 opaque handles can represent SDK pointers above 4 GiB. Direct forwarding
  failed at FindFirstFileW. One shared codec now covers returned values,
  scalar arguments, handle slots, arrays and synchronous callback handles.
- Type review found that converting an outer pointer slot does not convert the
  record behind it. Discovery now checks nested pointee layouts and returned
  structure pointers. The direct-adapter tests check rejection before writes.
- CRT exports can select different implementations at different guest widths.
  Duplicate names initially bound the first implementation. Bindings now retain
  architecture metadata; synthetic images and static lookup use that metadata.
- Synthetic images initially omitted their preferred image base. The parser
  correctly rejected loading them at another address without relocations.
  Images now contain their base, grow with the catalog and retain sparse
  ordinal tables. Native loader fixtures also select a base outside WANI's
  low linear-memory reservation.
- The Windows Wine checkout uses a reduced working tree. Reading `.spec`
  files as paths failed. Discovery now reads the pinned Git object's contents.
- Windows text output initially changed TSV newlines to CRLF. The Zig metadata
  reader rejected a numeric field. Metadata now uses explicit UTF-8 and LF.
- Zig's C importer cannot evaluate assertions about records that it imports
  as opaque types. The dedicated type-import header omits those assertions;
  the SDK's C build continues to check them. Ordinary calls use compiler types.
- The WASI SDK linker defaults to stack-first layout. The translated module's
  low global base and 16 MiB stack then caused a linker failure and crash.
  Validation selects upstream Wasm LLD. A trial `--no-stack-first` flag was
  removed because upstream LLD does not accept it. The generated application
  build retains its upstream LLD contract.
- A PowerShell profile initially saw a WSL UNC current directory before the
  requested Windows working directory took effect. Starting PowerShell from
  the Windows-local staging directory removed the warning. The PowerShell
  skill permits some UNC script use; the user's stricter copy-only boundary
  rule was applied throughout validation.
- The installed default SDK was older than the existing build artifacts.
  Both default SDK widths were rebuilt. The current reader requires the
  generated fields directly; it has no format-version gate.
- Optional file probes used several absent paths. Patch requests with stale
  context or repeated target operations were rejected and reapplied. Those
  probes and rejected patches changed no project behavior. An obsolete native
  PE64 validation compilation was stopped after its SDK catalog changed;
  final execution uses matching compiler, application and SDK inputs.
- Existing upstream Isla lifetime warnings remain. No new runtime dependency,
  privilege escalation or network proxy was required.
- A temporary result-count probe assumed 20 Cargo result blocks; the run has
  16 blocks and 48 cases. A follow-up Python probe had an extra closing
  parenthesis. An awk sum confirmed the case count. These were log probes,
  and no tests or production files were changed to accommodate them.

The original diagnostic commands included:

```sh
zig build-obj build/pe-auto-probe/reflection.zig -target wasm64-freestanding -O ReleaseFast -fno-emit-bin -lc -fshort-wchar -I ../WANI/out/completion/sdk64/include/msvcrt -I ../WANI/out/completion/sdk64/include -I ../WANI/guest -I ../WANI/src
zig build-obj build/pe-auto-probe/reflection.zig -target wasm64-freestanding -O ReleaseFast -fno-emit-bin -lc -I ../WANI/out/completion/sdk64/include/msvcrt -I ../WANI/out/completion/sdk64/include -I ../WANI/guest -I ../WANI/src
WANI_SDK=$PWD/build/pe-auto-probe/generated cargo check --locked -p win32wasmify --tests
wasm-ld -mwasm64 --no-entry --export=wani_pe_auto_invoke --shared-memory --max-memory=268500992 build/pe-auto-probe/bridge.o ../WANI/out/completion/sdk64/lib/wani-win32.a -o build/pe-auto-probe/all.wasm
bash tools/build-fixtures.sh
bash tools/test-compiled.sh
bash tools/test-loader-compiled.sh
sed -n '1,130p' ../WANI/tests/pe-adapter.c
tail -8 build/pe-auto-probe/windows-execution-final.log
```

The first two commands tested Zig C import options. The development Zig rejected
the direct flag and the `@cImport` builtin; the implementation uses `translate-c`.
The Cargo probe selected an incomplete temporary SDK directory. The first PE
fixture included windows.h, which the freestanding Zig target does not supply;
the fixture now declares its small machine ABI explicitly. The relative log
read ran once from the Windows staging directory and was repeated from the
project directory.

```powershell
& $zig build "-Dwani-sdk=$stage\sdk-build64\sdk"
Get-CimInstance Win32_Process -Filter "Name = ''zig.exe''"
```

The first command exposed the WASI SDK linker selection. The second probe had
incorrect quote handling at the Bash boundary. A literal heredoc and a
PowerShell object filter supplied the process inventory. Multiline scripts
were staged on Windows and run with PowerShell 7; no command directly invoked
CMD.
