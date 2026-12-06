# Module and export query validation, 2026-12-06

This change adds GetModuleHandleA/W and GetProcAddress to the PE execution
runtime. The module registry retains the executable basename, loaded dependency
identities and virtual SDK module identities. Addresses remain guest virtual
addresses at both ISA widths. Query imports expose the supported SDK catalog
through two PE images: kernel32.dll and kernelbase.dll. Kernelbase exports
forward to kernel32 thunks.

The runtime reads the guest's current export directory, name-pointer table,
ordinal table and EAT. Names use case-sensitive binary search. Ordinal aliases,
data exports and loaded forwarder targets share that resolver. Module basename
matching supports ASCII case folding and the default DLL extension. Successful
queries preserve the guest TEB's LastError field. Portable operations use that
field directly; native SDK operations share it through WANI's existing
caller-selected LastError storage.

## Independent Windows reference

The same C fixtures run directly on Windows before translation. Each width has
an executable and an exports DLL. A second executable variant calls SDK APIs
that it obtains only through GetProcAddress. Each executable runs twice.

The fixtures check:

- Null module-name arguments return the executable image base.
- Executable-name matching, mixed ASCII case, wide names and omitted `.dll`.
- Kernel32 and kernelbase procedure lookup, followed by indirect ABI calls.
- A DLL function reached by name, ordinal alias and forwarded export.
- An export name with a period and a forwarder with an explicit `.dll` suffix.
- A DWORD data export and a relocated pointer export that refers to it.
- A main-executable export queried with a null GetProcAddress module.
- Preserved LastError on successful calls, and module/name/ordinal failures.
- Runtime-resolved GetTickCount64 and CloseHandle, with SDK error 6 observed
  through the portable GetLastError entry.

A separate native probe established the failure distinctions:

| Query | Return | LastError |
| --- | --- | --- |
| Existing module or procedure | Guest address | Preserved |
| Missing module basename | Null | 126 |
| Missing procedure name | Null | 127 |
| Export ordinal in an EAT hole | Null | 182 |
| Export ordinal outside the table | Null | 182 |
| Named export whose EAT entry was changed to zero | Null | 127 |

The resolver carries a typed failure through forwarded lookups. The final API
adapter writes its code to LastError. The last period separates the forwarder's
module from its procedure name. A native probe distinguishes the working
`exports.dll.named` from `exports.dotted.name`, which fails with error 127.
Both host and runtime forwarder parsing use the last separator.

## Translator checks

The SDK catalog is parsed again by the independent PE loader at both guest
widths, including bases above 4 GiB. Every supported catalog name round-trips to
its API identity. Kernel32 entries point to canonical guest thunks; kernelbase
forwarders name the same services.

Native Zig integration checks use loaded bytes from real compiled PE32 and
PE32+ DLLs. They check live EAT replacement, zero entries, ordinal failures,
forwarders to names and ordinals, a forwarded ordinal failure, cycle limits,
data targets without execute permission, and exact fault addresses. A name
terminator is readable at a mapping boundary, then the same byte is protected
to distinguish success from a memory fault. Additional checks cover high guest
addresses, narrow and wide names, unsupported path identities and the reduced
SDK catalog's capability boundaries.

Generated portable PE fixtures build with `build.zig`, pass wasm-tools
validation and execute twice per instance with no Wasm imports. PE32 runs with
both labelled-switch regions and mandatory tail entries. PE32+ runs with
regions. The checks require exit 13, zero translator failure and active model
specialization counters.

## Windows WANI results

The final native PE fixtures all returned 13 twice: PE32 and PE32+, each with
the portable and SDK query variants. The same SDK variants then compiled for
WANI native64 and passed wasm-tools validation. Both used labelled-switch
regions and the existing WANI runtime with SDK revision `5c48a88`. No WANI source
change was required for this slice; caller-selected LastError storage already
provides the shared TEB field.

Each translated module ran twice on Windows with a 256 MiB quota, a 360-second
timeout, 50 billion gas units and disabled AOT caching. All four runs returned
13. Both output modules use the native64 address contract; guest pointer width
remains separate.

| Guest | Module bytes | Accepted / residual static entries | Worker ms, run 0 / run 1 |
| --- | ---: | ---: | ---: |
| PE32 | 13858768 | 257 / 0 | 161461.3076 / 147139.7716 |
| PE32+ | 14103169 | 260 / 0 | 146170.6218 / 139452.921 |

These instruction counts describe discovered static entries. Unknown targets
retain generic execution. The timings describe this query and indirect-call
fixture and include execution startup. They do not establish general
application performance.

PE32 uses image bases `0x40000000` and `0x40010000`. PE32+ uses `0x140000000`
and `0x180000000`. The virtual SDK images use `0x21010000` and `0x21013000` in
both cases. Runtime catalog entries therefore remain ordinary representable
guest pointers for PE32.

## Final checks

The final full run passed 57 Rust test cases, including the native Zig checks
and generated Wasm integration programs invoked by those cases. No test was
ignored. Project-only Clippy with warnings denied, Rust formatting, Zig
formatting and Git whitespace checks passed. The pinned Isla warnings listed
below remain confined to that dependency.

```sh
cargo test --locked -p win32wasmify -- --test-threads=2
cargo clippy --locked -p win32wasmify --all-targets --no-deps -- -D warnings
cargo fmt --package win32wasmify --check
zig fmt --check runtime/lookup.zig runtime/imports.zig runtime/launcher.zig runtime/build-output.zig tests/runtime/lookup.zig
git diff --check
```

Temporary probe sources, executables, import libraries and failed lookup test
directories were removed. The retained native modules are under
`build/lookup/native32` and `build/lookup/native64`. Validation logs are under
`build/logs`; generated artifacts remain outside Git.

## Supported bounds

Each resolution has at most 256 forwarding steps and one million compared name
bytes. Export name tables have at most one million entries. Input and forwarder
strings have a 32768-unit scan bound, including the terminator. Bounds report a
resource error. They do not turn an unresolved query into a fabricated address.

Full-path module identities, non-ASCII module-name folding, arbitrary module
handles, loading a new forwarder target and dynamic LoadLibrary/FreeLibrary
remain open. Unknown system procedures and system ordinal queries report
capability errors because the SDK catalog is partial. Its internal export
ordinals have no Windows system-ordinal contract. A supplied kernel32 or
kernelbase image combined with the virtual catalog reports a capability error
before project output is emitted.

Direct export RVAs currently stay within the recorded module extent. EAT hooks
that target addresses outside that image report a capability error. General
address-width-aware export redirection remains open.

## Resolved implementation and environment issues

The first native probe used `zig cc -target x86_64-windows-gnu -O1 -nostdlib
build/lookup-probe.c -lkernel32 -Wl,-e,entry -o build/lookup-probe.exe`. The installed
Zig distribution had no `windows.h`. Explicit API declarations and a dlltool
import library removed that dependency. The following copy consequently had no
input file: `Copy-Item -LiteralPath $args[0] -Destination (Join-Path $work
'probe.exe')`. Compilation now completes before the boundary copy.

The old exports fixture had no relocation entries. A real exported data pointer
now supplies and tests a relocation. Its PE32 DllMain also needed the stdcall
convention for native Windows loader calls. Native ordinal-hole checks rejected
an initial expectation of error 127; independent Windows probes established
182. A named zero EAT entry retained error 127.

A probe import library originally shared the output executable's automatic
import-library path. The next build lost VirtualProtect from that archive.
`zig dlltool -m i386:x86-64 -d build/lookup-probe.def -l
build/lookup-probe-api.lib` now uses a separate path. The failed link command
was `zig cc -target x86_64-windows-gnu -O1 -nostdlib build/lookup-probe.c
build/fixtures/kernel32-64.lib build/lookup-probe.lib
build/fixtures/lookup-exports64.lib -Wl,-e,entry -o build/lookup-probe.exe`.
An attempted first-period forwarder split failed native comparison; the final
resolver retains the last-period rule and adds an explicit-extension fixture.

During implementation, Rust test assertions first assumed ExportTarget had
PartialEq. Pattern matching now checks the target values. Zig compilation
caught a local name that shadowed the address helper, a missing failure argument
in the query-result refactor, and an incomplete parenthesis edit in the test
helper. These were corrected before final checks. The failed formatter command
was `zig fmt runtime/lookup.zig runtime/imports.zig tests/runtime/lookup.zig`.

Early inspection used paths that were absent: `cat tools/test.sh`, `cat
tests/run-wasm.mjs`, `cat .cargo/config.toml`, and `tail -8
build/logs/build-lookup-native32.log` / `tail -8
build/logs/build-lookup-native64.log` before those logs existed. Inspection then
used the existing build targets, `tests/runtime/run-pe.mjs`, and guarded log
reads. The pinned Isla dependency still emits its existing parentheses and
lifetime-style warnings. No global package installation or opam switch change
was needed.
