# Host-translation validation

The acceptance contract is [design.md](design.md), with the module ABI in
[host-translation.md](host-translation.md). Application Wasm contains specialized
instructions and process services. Model IR, suspended compiler frames, a Sail
interpreter and a general x86 executor are excluded from that application.

## Current evidence

The final Cargo run passed 43 integration cases. Project Clippy passes with
warnings denied. Rust formatting, Zig formatting and Git whitespace checks pass.
The pinned Isla dependency retains its upstream style warnings.

`tests/host_translation.rs` compares specialized execution with independent
execution of the model. It checks every architectural register for MOV, ADD,
ADC, loads, stores and conditional branches, plus memory effects. Asymmetric
values cover carry, signed overflow and all-ones boundaries. Generated Wasm
checks dynamic register inputs, changed opcodes, overlapping instruction streams,
32-bit result extension, cache reuse and precise memory-fault metadata. Repeated
faults return through cached code without requesting another compilation.
Sixteen alternating ADD/SUB executions reuse the two existing code variants.
A flat 32-bit profile and a 64-bit profile execute the same `0x48` byte at
the same PC with different results, then return to the cached 64-bit variant.

The Windows native64 fixture has no AOT instruction entries. Its execution
requires the native Windows translator, Zig, Wasm LLD, broker AOT compilation,
code-module relocation and worker registration. `tools/test-host-wani.ps1`
builds and runs that fixture twice. Both runs return 13. Guest code is mapped at
`0x40000000`, outside the 256 MiB linear window. Successful data accesses exercise
the WANI native-address contract. This fixture also checks changed opcodes,
overlapping 32-bit instruction results, integer boundaries and fault metadata.
The WANI stack-cookie and worker-dependency checks pass.
The obsolete application generic-decoder fixture and its runner were removed.

Simple PE32 and PE32+ applications run twice in standard Wasm and return 13.
Both also pass twice on Windows WANI native64 with the final application
compiler. The Windows artifacts are approximately 353 KiB for PE32 and 346 KiB
for PE32+. PE32 retains 32-bit guest layout in a wasm64 module.
The final PE32+ module has seven imports, all in `wani_v5`, including memory
and host translation. Its function set excludes the general model decoder.
The PE32+ application was about 302 KiB before helper-body deduplication; the
superseded generic-model application was about 10–12 MiB. Sizes describe this
fixture, not arbitrary PE files. Larger applications can retain more specialized
model code, PE resources and loader services. Standalone code modules also contain
the typed arithmetic and allocation helpers required by that instruction.

The full DLL regression passes at both guest widths in standard Wasm. Static
lifecycle, dynamic loading and nested callbacks each return 13 twice with zero
translation failure and loader status. Lifecycle checks require four TLS
callbacks and six DllMain calls. Dynamic checks execute code absent from AOT,
including unload/reload and rejected DLL initialization. Callback checks retain
asymmetric arguments and nested guest returns.

The final DLL run used independent output directories for the remaining 32-bit
cases. Logs are `build/logs/test-host-loader-release.log`,
`build/logs/test-dynamic32-final.log` and
`build/logs/test-callback32-final.log`. The sequential driver was stopped after
both lifecycle widths and the 64-bit cases passed, because the remaining cases
were already running in those separate directories.

Runtime compilation currently handles one instruction per module. The first
dynamic DLL run compiles hundreds of entries and takes minutes. Cached variants
avoid repeating compilation within an instance. The `serve` protocol supports
persistent model loading, but the integration host and Windows broker currently
invoke a compiler process for each uncached request. Compilation latency remains
a material performance limit.

`emit-runtime` remains a compiler diagnostic for testing typed model lowering.
Production PE emission uses `compile_application`, and runtime misses use
`compile_translation`. The diagnostic model output is excluded from application
linking. Reference interpreter tests validate the host compiler; they do not
establish an application runtime execution path.

Logs and generated outputs remain under `build/`. Reproduction commands are:

```sh
cargo test --locked -p win32wasmify --tests
cargo clippy --locked -p win32wasmify --all-targets --no-deps -- -D warnings
bash tools/test-compiled.sh build/integration/host-compiled
bash tools/test-loader-compiled.sh build/integration/host-loader-final
```

See [development.md](development.md) for Windows-local build and test commands.
Results from the former generic executor are not used as evidence for host
compilation. The execution profile still limits ISA coverage, guest exception
delivery and concurrent mutation.

## Resolved compiler and ABI issues

- Synthesized symbols initially bypassed Isla's name encoder. Model symbol
  decoding then panicked. Continuation and specialization names use the encoder.
- Guard equality used string pointer identity through a generic equality helper.
  It now compares aggregate and slice contents recursively. Dynamic-entry tests
  check that the intended entry executes and is reused.
- JSON numeric transport lost high ABI fingerprint bits in JavaScript. The
  service returns the fingerprint as a decimal string.
- Native compilation initially placed `-mcpu` before Zig's `build-obj` command.
  The command now precedes its options.
- A speculative fetch cleanup initially restored old fault metadata after code
  execution. Restoration now ends before the host call. The mandatory first
  instruction byte uses the architectural memory access check.
- Code-module data allocations initially retained bytes from earlier allocator
  use. A nonzero shared-data initialization flag could skip module data setup.
  Allocations are now zeroed before instantiation. The native mutation and
  overlap fixture exposed this issue.
- Changing runtime sources while a long integration job was running produced
  an ABI mismatch. Rebuilt applications and the matching host pass. The mismatch
  was rejected before instruction effects.
- Cache publication now renames a completed staging directory. Interrupted or
  concurrent compiler processes cannot publish partially written modules.
  Cache identity covers the model, compiler sources, runtime sources, Zig and
  linker versions, profile, guarded state, address and code snapshot.

## Resolved environment and command issues

Windows builds use local sources and working directories. An initial Visual
Studio shell initialization also inherited a stale .NET current directory and
printed a UNC warning. Setting both PowerShell's location and
`[Environment]::CurrentDirectory` prevents it. Visual Studio initialization can
also replace PATH; compiler paths are selected after initialization.

Windows Zig 0.17.1 removed reflection APIs used by this backend. The exact old
Windows development archive was no longer available (HTTP 404). Global Zig
0.16.0 builds this backend. Applications and runtime code use the same compiler.
An unquoted PowerShell argument split the output option. The affected command
was `zig.exe build-obj main.zig -target wasm64-freestanding -mcpu baseline+atomics+bulk_memory+tail_call -O ReleaseSmall -fsingle-threaded -fcompiler-rt -femit-bin=application.o`.
The output option is now quoted.

The old Windows LLD 18 emitted an invalid high half in a wasm64 element offset.
LLD 21.1.8 is installed globally; native host compilation requires LLD 21 or
newer. Another installed Clang package did not include `wasm-ld.exe`.
`zig cc` could not accept `--growable-table`, so the supported external LLD
path remains in use. The affected probes were:

```powershell
& $zig cc -target wasm64-freestanding -nostdlib '-Wl,--no-entry,--global-base=65536,-z,stack-size=16777216,--shared-memory,--import-memory=wani_v5,memory,--export-memory,--max-memory=268500992,--export=wani_main,--export=w32w_application_abi,--export=w32w_reserve,--export=w32w_current_pc,--export=__stack_pointer,--export-table,--growable-table' application.o -o application.wasm
& 'E:\Programs\Zig\zig-x86_64-windows-0.16.0\zig.exe' cc -target wasm64-freestanding -nostdlib '-Wl,--no-entry,--global-base=65536,-z,stack-size=16777216,--shared-memory,--export-memory,--max-memory=268500992,--export=wani_main,--export=w32w_application_abi,--export=w32w_reserve,--export=w32w_current_pc,--export=__stack_pointer,--export-table,--growable-table' -Xlinker '--import-memory=wani_v5,memory' application.o -o application.wasm
```

Direct downloads were slow. The documented host proxy completed the tool
archive transfer. A mirror probe returned HTTP 404. Windows tar refused to
extract through the `C:/Programs` directory junction. Extraction to its real
`E:/Programs` target succeeded. The affected command was
`tar.exe -xf 'C:\Temp\Win32Wasmify\zig-windows.zip' -C 'C:\Programs\Zig'`.

The first native fixture exceeded WANI's default 16 MiB linear budget because
its Wasm stack reservation was 16 MiB before data. Passing `--memory-mib 256`
uses the intended integration budget. Native request reads initially called
Wasmtime's shared-memory slice API, which explicitly panics for WANI native
addresses. The worker now uses `WaniAddressSpace::read`.

The translator job initially allowed only one process, which blocked its Zig
child with Windows error 1816. It now permits a bounded process tree with an
aggregate memory limit. Native worker linkage also exposed an unavailable
`malloc` entry; the transfer buffer uses the existing `calloc`/`free` interface.
MSVC's warning-as-error check found a local name hiding the module parameter;
the local is now `code_module`.

A Cargo command incorrectly combined package selection with `--exclude`:
`cargo test --locked -p win32wasmify --tests --exclude isla-lib`.
The corrected command omits `--exclude`. Some source probes used obsolete WANI
paths; the current protocol is `src/common/protocol.hpp` and the worker is under
`engine/worker/src`.

The initial design text still required an application generic executor. The
user-approved host-compilation architecture supersedes that requirement. The
design, execution profile and implementation record now use the same contract.

The large DLL regression was restarted with the Release translator after the
Debug host spent several minutes generating each application. The stopped
command was `bash tools/test-loader-compiled.sh build/integration/host-loader-final`.
The committed integration scripts now build and invoke the Release translator.
Application Zig compilation remains explicitly optimized with `ReleaseSmall`.

Completed installation archives and temporary Wasm inspection dumps were removed
from `build/windows-stage`. The cleanup list is
`build/logs/removed-host-translation-probes.txt`. Test modules and logs remain
under `build/` for inspection.
