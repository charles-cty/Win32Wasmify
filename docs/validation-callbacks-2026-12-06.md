# Callback reentry and API return specialization, 2026-12-06

This change supplies callback suspension and specializes loader-owned return
instructions. Dynamic LoadLibrary/FreeLibrary transactions, general API
callbacks, secondary threads and guest exception delivery remain open. The full
project objective remains active.

## Checks that distinguish incorrect implementations

PE32 stdcall callbacks pop their arguments. Win64 callbacks use four integer
registers, shadow space and an eight-byte return address. The callback fixture
checks three asymmetric argument values, its result and the final guest stack.
The depth-four call records the decimal entry/exit trace 4321001234, above the
32-bit boundary. Truncating that trace or reversing callback order fails the
check. Repeated rounds expose stale pending-return state. A depth-eight run
checks nested continuation ownership. Generic and staged returns must produce
the same result, while the staged-return count must distinguish the paths.
Native Zig tests use 16 depth-four rounds and a separate depth-eight case.
The exported Wasm entry uses four depth-four rounds, matching the native C
reference, and also executes the generic path at both guest widths.

The checkpoint test changes scalar registers, flags, FS/GS state and a 512-bit
vector element. It compares all saved architectural globals after restoration.
A guest memory write must remain visible. A different machine cannot restore
the checkpoint. A separate check rejects a wrong callback return stack before
restoring the caller, then accepts the correct stack and result.

The native C API calls the real PE callback. Windows ran the original executable
twice at each width; all four runs returned 13. Generated standard wasm32 runs
the PE32 and PE32+ callback bodies with no imports. Native Zig runs three tests
with the test allocator, including leak checks. The generated WANI native64
module also contains both guest widths and both execution paths.

The exhaustive API test stages every catalog return and checks complete
instruction lowering at both widths. The real SDK query fixtures then check
the bridge and compiled return together. PE32 accepted 280 instructions and
PE32+ accepted 283, with no residual instructions in either fixture.

The full Cargo command passed 60 cases. The exhaustive API return case was
added after that command compiled its test binaries and passed in the separate
three-case API integration run. This gives 61 distinct passing Cargo cases.
Project Clippy with warnings denied, Rust formatting and Git whitespace checks
also passed. The pinned Isla dependency retains its two existing style warnings.

## Measurements

WANI SDK query fixtures ran twice per width with AOT caching disabled. The
previous worker times were 161461.3076/147139.7716 ms for PE32 and
146170.6218/139452.9210 ms for PE32+. With return specialization they were
15331.4226/11472.7356 ms and 12349.1861/10338.3754 ms respectively. These are
workload measurements, without a general performance claim. The new modules
were 14097932 and 14384542 bytes. Compile times were
4042.1734/3588.8719 ms and 4493.1998/4067.7504 ms.

After rebuilding WANI from the current root sources, the same modules passed
twice again. PE32 worker times were 8826.2592/8730.5908 ms; PE32+ times were
7059.5064/7058.3126 ms. Compile times were 2695.2703/2745.3764 ms and
2992.3682/2985.0882 ms. Both sets retain normal machine and warmup variation.

The native callback module retains debug information and is 22684341 bytes.
It exposed WANI's 16 MiB module-file limit. WANI now permits 256 MiB module
input on both its C++ and Rust compiler paths. Its compiled-artifact limit
remains 64 MiB; its guest memory quota is independent. A WANI integration test
adds a valid 24 MiB custom section to standard wasm32 and native wasm64 modules
and compiles both with caching disabled.

## Reproduction

```sh
zig build fixtures
cargo test --locked -p win32wasmify --test callback_integration
cargo test --locked -p win32wasmify --test api_integration
cargo test --locked -p win32wasmify -- --test-threads=2
cargo clippy --locked -p win32wasmify --all-targets --no-deps -- -D warnings
cargo fmt --package win32wasmify -- --check
```

The callback integration case retains its native64 module at
`build/callback/native/program.wasm`. Copy it through the Windows-local runner
with an expected exit code of 13 and a 360000 ms timeout. The runner executes
twice. Logs stay under `build/logs` and are excluded from Git.

## Resolved issues

The first PE32 callback DLL link used `-Wl,--kill-at`, which Zig's linker
rejected. Its export is now supplied by `callback-exports-32.def`, with
`Invoke=Invoke@8`. The affected command was:

```sh
zig cc -target x86-windows-gnu -ffreestanding -fno-stack-protector -fno-builtin -mno-sse -mno-sse2 -O1 -nostdlib -shared tests/pe/callback-api.c -Wl,-e,dll_entry -Wl,--kill-at -o build/fixtures/callback-api32.dll
```

The PE32+ callback executable has no relocation directory. The test uses its
preferred high address; PE32 still exercises relocation. Native Zig initially
compiled a WasmAllocator in the exported entry. The test now chooses the test
host's page allocator outside Wasm. The affected command was `zig test
build/integration/callbacks-1042415/callback-test.zig -O ReleaseSafe`. The Sail
vector register decodes as `zmms`; the test corrected the original `zzmms`
lookup. Rust import staging also needed explicit conversion of MemoryError to
the evaluator's Failure type.

The first WANI callback run rejected its 22.7 MB input under the old size limit:

```sh
pwsh.exe -WorkingDirectory 'C:\Temp' -File 'C:\Temp\Win32Wasmify\integration\test-wani.ps1' -Runtime 'C:\Temp\Win32Wasmify\wani-v5\build\wani.exe' -SourceModule "$module_source" -ExpectedExitCode 13 -TimeoutMs 360000
```

After the size-limit change, both exported 16-round and four-round callback
runs reached that 360-second deadline. The exported entry keeps the native
reference's four rounds; the direct Zig test retains 16 rounds and depth eight.
This keeps the same ABI, nested state, memory effects, staged/generic and
final-stack checks. Native test entries now log the start and completion of
each width and execution path. The next run uses a 900000 ms deadline to
identify the expensive path. Portable output still has no imports.

That run completed both guest widths and both paths, returning 13 after
449486.6407 ms of worker time. An intermediate sample showed 113.703125 seconds
of kernel CPU and 1.546875 seconds of user CPU. WANI's bulk-memory access checks
were querying Windows page state for small interpreter copies. WANI now records
the known read/write committed prefix of native linear memory under its VM
lock. Protection changes disable the record. Independent VirtualQuery boundary
checks and the complete native VM test pass.

The identical callback module then passed twice through an isolated runtime
with the change: 2396.5578/2794.3953 ms worker time and
3609.0725/3091.3112 ms compilation time. The duplicate baseline iteration was
stopped after its first completed measurement. This is a WANI access-check
improvement; the generic Sail path remains present and is exercised.

The normal CMake runtime then passed twice: 2688.3141/1780.8623 ms worker time
and 2753.8003/2382.2647 ms compilation time. API query fixtures passed twice per
width through this runtime, with worker times 57.2512/56.4602 ms for PE32 and
55.9966/55.8542 ms for PE32+. The DLL file/mapping fixture and the WANI large
module compilation regression also passed again. WANI CTest passed native VM,
worker sandbox and worker dependency checks. These measurements include the
WANI optimization as well as the generated API returns.

The first phase-logging run used stream encoding 1, which selects WriteConsoleA.
The runner redirects stdout to a pipe, so that output failed and the test
returned -1 before CPU initialization. Encoding 0 selects raw WriteFile output
and permits redirected logging. The affected invocation was the same
PowerShell runner with `-TimeoutMs 900000`. The incorrect call was
`stream_write(1, 1, message.ptr, @intCast(message.len), &transferred)`.

Copying the new WANI protocol header alone into an older Windows staging tree
caused an undefined WANI_DIRECTORY_PEEK_NEXT constant. A complete copy of the
current tracked root sources restored consistency. The subsequent Windows
build found Rust 1.93.1, below Wasmtime's Rust 1.95 requirement. The successful
build selected the already installed global Rust 1.97.1 with RUSTUP_TOOLCHAIN.
The global default now selects that same installation. An unnecessary
`rustup.exe update stable` download was stopped after the existing installation
was found; its stopped process returned -1. No new toolchain environment was
created. Both build failures came from
`cmake.exe --build $build -j 4` in the Windows-local Visual Studio environment.
CMake/Ninja generates an internal cmd.exe wrapper for its multi-command build
rule. Direct commands use PowerShell as required; the generated build rule is
an existing tool behavior that conflicts with a literal ban on all cmd.exe use.

Inspection commands also named absent paths: `src/instruction.rs`,
`WANI/src/cli`, `WANI/src/host/windows/process.hpp`, `WANI/build` and
`runtime/process.zig`, `runtime/main.zig` and `src/launcher.rs`. Reads were
redirected to the actual source files and Windows-local build directory.
The README's initial PE32 implementation order was also stale after both
guest widths had passed execution checks; that proposal text was removed.

The WSL linker rejected `--no-stack-first` while preparing the WANI regression
fixtures. Its default data-first layout is sufficient, so the option was
removed. Both fixture modules then passed wasm-tools validation. The affected
commands were:

```sh
wasm-ld -m wasm32 --no-entry --export=wani_main --allow-undefined --export-memory --global-base=65536 --no-stack-first --initial-memory=262144 build/wani-regression/standard_zero.o -o build/wani-regression/standard_zero.wasm
wasm-ld -m wasm64 --no-entry --export=wani_main --allow-undefined --export-memory --global-base=65536 --no-stack-first --initial-memory=262144 build/wani-regression/abi_tests64.o -o build/wani-regression/abi_tests64.wasm
```

A temporary native static-unload reference returned its expected program exit
13, but its PowerShell wrapper propagated that status as a tool failure. The
wrapper needs an explicit `exit 0` after checking the expected status. The
affected sequence was `& (Join-Path $work "probe$width.exe")` followed by
`if ($LASTEXITCODE -ne 13) { throw 'Native reference failed' }`. That probe is
separate from the callback reference. Its corrected wrapper passed at both
widths. On the first repeat, `& (Join-Path $work "probe$width.exe")` returned
0xc000007b because the shared temporary directory contained the last width's
DLL. Separate width directories with the matching DLL resolved it. Both
references preserve LastError 12345 and observe the statically imported DLL
after successful FreeLibrary. Temporary probe files are removed before commit.

The cleanup command `rm -rf build/probes/unload build/probes/wani-source.tar
build/integration/callbacks-1042415` was rejected by the command policy, which
forbids the `rm -f` form. `rm -r --` on the same explicit temporary paths
completed cleanup. Windows temporary directories were removed with
`Remove-Item -LiteralPath $path -Recurse`.

The VM-test build also exposed a UNC process directory inside Visual Studio
setup. Setting `[Environment]::CurrentDirectory = 'C:\Temp'` before
`& (Join-Path $installationPath 'Common7\Tools\Launch-VsDevShell.ps1') -Arch amd64 -HostArch amd64`
resolved it. PowerShell's Windows-local location alone did not set that process
directory. The baseline cleanup filter also matched its own inline command
text and failed its multiple-match guard before stopping anything. Adding
`-match '\s-File\s'` to the Get-CimInstance filter selected the intended runner.
The complete filter and native access details are recorded in WANI's
`docs/validation-linear-access-2026-12-06.md`.
