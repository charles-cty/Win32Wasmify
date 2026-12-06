# Runtime PE image loading, 2026-12-06

The runtime can now construct a PE image from file bytes, relocate it, enumerate
imports, read static TLS metadata, apply page permissions and release its
mapping. This is the file and memory layer for dynamic DLL loading. Connecting
it to LoadLibrary/FreeLibrary, import binding, reference counts and callback
transactions remains in progress. The full project objective remains open.

## Runtime behavior

`runtime/pe.zig` reads PE32 and PE32+ headers with explicit guest widths. File
offsets, RVAs and guest virtual addresses remain separate. The parser checks
header and directory bounds, section alignment, section overlap and image
extents before copying data. It preserves virtual zero-fill and merges section
permissions by page. HIGHLOW and DIR64 relocations use guest-width modular
arithmetic. The complete relocation stream is validated before mutation.
Unsupported relocation types report a separate capability error. TLS metadata
uses relocated virtual addresses. Nonzero TLS SizeOfZeroFill retains the
existing profile's capability boundary.

`runtime/library.zig` provides borrowed supplied-file bytes or owned bytes read
from the WANI application directory. The native provider uses the existing WANI
SDK file APIs and UTF-16 paths. It reads in bounded chunks, retains I/O failures
and closes each source handle. Its default directory is `input/`. Supplied-file
lookup checks payload bounds and applies ASCII name matching. The standard
profile needs no native imports. File acquisition does not call the Windows
host's LoadLibrary or execute a DLL entry point.

Both memory profiles can release the complete mapping of an image. The
software profile retains data while an outside alias still refers to it, and
reuses free backing slots. The native profile releases the underlying WANI VM
allocation and removes its mapping and protection records. A later access
reports the original guest address as a memory fault. A later install can reuse
the same virtual address. Native private mappings retain their existing alias
capability boundary.

## Checks

The host test compares runtime mapping against the independent Rust PE loader
for ten real compiled images: both widths of an executable, an exports DLL,
two dependency DLLs and a TLS executable. For each file it checks positive and
negative relocations. Complete mapped bytes, import names and ordinals, IAT
RVAs and merged page protections must agree.

A seeded structured test relocates exported pointers through 64 new bases per
guest width, then checks the exact PE32 4 GiB extent boundary and the first
invalid address. Additional checks cover truncated headers, architecture
mismatch, resource limits, malformed relocation blocks without partial writes,
TLS metadata, alias retention and repeated release/remap cycles. Supplied-byte
lookup checks borrowing, ASCII case, missing files and malformed payload ranges.
The Rust integration case runs five native Zig tests.

The standard wasm32 component fixture uses supplied file bytes. It maps PE32
at `0x50000000` and PE32+ at `0x250000000`, reads relocated exported data and
pointers, and releases/reinstalls each image. Each instance runs twice and must
return 13. WebAssembly imports must be empty. The test checks the output with
wasm-tools before execution.

The native64 component fixture obtains DLL bytes from runtime input files.
Those DLLs are copied into the Windows-local input directory after Wasm
compilation. It performs the same address, pointer and release/remap checks,
then checks missing-file status 126. Windows WANI ran the final native module
twice with a 256 MiB quota, disabled AOT caching and a 120-second timeout. Both
runs returned 13. Worker times were 9.9729 and 8.2387 ms; compilation times were
145.7291 and 142.7162 ms. The module is 99225 bytes. These times describe file
and mapping operations; the fixture executes no x86 guest instructions.

The existing ABI and export-query checks and the full-model native/standard
runtime check cover regressions in shared memory and emitted runtime files.
Project-only Clippy with warnings denied and formatting checks are also run.

## Reproduction

Build Windows input fixtures and run portable integration:

```sh
zig build fixtures
cargo test --locked -p win32wasmify --test dynamic_loader_integration
```

Build the native component fixture with the installed WANI SDK:

```sh
zig build --build-file tests/runtime/pe-loader-build.zig \
    --cache-dir "$PWD/build/runtime-loader/cache" \
    --prefix "$PWD/build/runtime-loader" \
    -Dwani-sdk="$HOME/.local/share/wani/sdk64"
wasm-tools validate build/runtime-loader/bin/program.wasm
```

Use the Windows-local runner with `-InputSourceDirectory` pointing to a directory
that contains exports32.dll and exports64.dll. A WSL source is used only for
boundary copies. Runtime execution and the runner's working directory remain
Windows-local. The generated module is `build/runtime-loader/bin/program.wasm`.

## Resolved issues

The first native test returned 1 because its input directory was empty.
PowerShell treats names without case distinctions: a new `$InputDirectory`
parameter and the existing `$inputDirectory` local denoted the same variable.
The local path replaced the source argument before copying. The parameter is
now `$InputSourceDirectory`. The affected invocation was:

```powershell
& 'C:\Temp\Win32Wasmify\integration\test-wani.ps1' -Runtime 'C:\Temp\Win32Wasmify\wani-v5\build\wani.exe' -SourceModule $args[1] -InputDirectory $args[2] -ExpectedExitCode 13 -TimeoutMs 120000
```

Zig rejected a runtime `continue` inside an `inline for` test loop. The loop is
now an ordinary `for`. A concatenated embedded byte array also needed an
address to become a slice. Its payload is now an explicit comptime constant.
These failures came from `zig build --build-file
build/runtime-loader/build.zig -Dwani-sdk=/home/ubuntu/.local/share/wani/sdk64`
and the portable integration build. The initial direct test build placed a
cache under tests/runtime; subsequent commands set `--cache-dir` under build.
That source-tree cache and failed test projects are removed before commit.
Two source patches used stale formatted context and were reapplied to the
current lines. No tool installation or opam switch was needed. The pinned Isla
style warnings remain unchanged.
