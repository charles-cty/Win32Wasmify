# Runtime validation, 2026-12-06

The validation used the existing global toolchains. The opam switches are
`default` and the pre-existing `5.2.0+ox`. Sail and its Isla plugin use `default`.
The project has no local opam switch.

## Results

- `cargo test --locked -p win32wasmify`: 31 integration tests passed.
- After the final borrowed-state change,
  `cargo test --locked --test runtime_integration`: all five tests passed.
- The native Zig tests cover full-model execution and aggregate conversion.
- The residual-model tests cover branch alternatives, loops, register writes,
  failing unused conversions, integers wider than 128 bits, and budget exhaustion.
- Clippy with `-D warnings`, Rust formatting, Zig formatting, and Git whitespace
  checks passed.
- Windows WANI v5 ran PE32 and PE32+ modules twice each, returning 13.
- PE64 worker time fell from 56.0/56.2 seconds to 23.4/24.1 seconds when readonly
  machine, frame and program access used pointers. AOT compilation took less
  than 0.5 seconds per run. The test disabled the AOT cache.

Both guest widths used native64 output, WANI's native address space, logical
guest permissions, and a 256 MiB quota. These tests use synthetic import-free
entry state. Process startup, API calls, native aliases, exception delivery,
threads, and instruction-byte specialization require additional acceptance work.

## Issues resolved during this work

| Issue | Resolution |
| --- | --- |
| A project-specific opam switch conflicted with the requested global installation | Removed it and used the existing `default` switch |
| JSON model parsing used about 272 MiB at startup | Used a borrowed binary archive; measured startup fell to about 10.6 MiB before further optimization |
| The memory budget test counted retained pages after deinitialization as new startup allocation | Checked the startup budget on the first initialization; execution peak remains a separate measurement |
| The existing Windows WANI copy used `wani_v26`, while the authoritative checkout used `wani_v5` | Built an isolated Windows-local snapshot of the committed v5 runtime and pinned fork |
| Windows selected Rust 1.93.1, below the runtime build requirement | Selected the already installed Rust 1.97.1 through `RUSTUP_TOOLCHAIN` for that build |
| Visual Studio initialization observed a UNC native working directory | Set both PowerShell location and .NET current directory to a Windows-local path before native commands |
| Full generic native execution exceeded 120 seconds | Removed repeated static Sail table construction and reduced aggregate copies; both guest widths then completed |
| Node 22 rejected Zig's table64 encoding | Used upstream Wasmtime for the standard memory64 diagnostic and WANI for native-address acceptance |
| Archive compaction inferred a binary-search bound as u32 | Made the search index bound explicitly usize |
| Isla's parser overflowed on an unannotated decimal literal above i64 maximum | Constructed the test boundary with exact model integer arithmetic |
| Several source-path probes referred to directories that do not exist in the checked-out revisions | Used tracked file paths from the current source trees |
| Two documentation patches had stale context | Read the current files and reapplied the changes against their actual contents |

The rejected Node command was:

```sh
node --experimental-wasm-memory64 tests/runtime/run.mjs build/wani/compact/runtime64.wasm
```

The first compact-reader compilation failed with:

```sh
zig build-exe -target wasm64-freestanding -O ReleaseSafe -fno-entry -rdynamic \
    build/wani/pe64-native/probe.zig -femit-bin=build/wani/pe64-native/probe-reuse.wasm
```

Temporary diagnostic sources and failed integration directories were removed.
Build logs remain under the ignored `build/logs` directory. WANI source and all
upstream submodule worktrees remain unchanged.

## Instruction staging and control-flow follow-up

The next implementation evaluates static instruction prefixes through the
original Sail model, then resumes typed model frames at dynamic inputs. Generated
Zig now provides tail-call entry functions and labelled-switch regions. Both
retain generic dispatch. Optional RVA hints change discovery and grouping.

The checks compare complete register state and stack bytes for partial register
writes, arithmetic, conditional branches, and guest calls. Guard checks cover
alias writes, changed decode mode, execute protection, and a shorter replacement
instruction. A nested-call test checks remapped continuation PCs. Generated
entry and region dispatch run one million transfers with unknown-target escapes.

Windows staged PE32 workers returned 13 in 9.10/9.14 seconds. Staged PE32+
workers returned 13 in 14.61/14.51 seconds. AOT compilation remained below
0.5 seconds. The native profile retains the same WANI v5 contract.

The final Windows rerun used PE32 tail-call entries and PE32+ labelled-switch
regions. Both modules returned 13 twice. Worker times were 9.15/9.25 seconds
and 14.62/14.60 seconds, respectively. The full suite passed 36 Rust integration
tests; the CLI hint and nested-return checks were repeated after their final
test changes.

Additional issues resolved:

- Zig reserves `resume`; the runtime interface is `resumeStage`.
- The first snapshot serializer collected values without map keys. It now sorts
  locals explicitly by symbol.
- LLVM merged a mandatory tail-call cycle into a loop. The validation accepts
  that equivalent bounded-stack form and still runs the million-transfer case.
- An exhaustive scalar-type match placed its fallback too early after adding
  pointer and named types. The fallback now follows all scalar cases.
- A test was inserted into an embedded IR literal. It was moved to a separate
  Rust test function.
- An older Wasm artifact lacked a newly added validation export while a live
  test driver had already changed. Verification was repeated with stable source
  and matching artifacts.
- The Windows test runner changed its caller's directory. It now restores both
  PowerShell location and .NET current directory. The failing invocation was:

  ```powershell
  & '.\test-wani.ps1' -Runtime 'C:\Temp\Win32Wasmify\wani-v5\build\wani.exe' -SourceModule $module -TimeoutMs 60000
  ```

- Clippy rejected two redundant `unwrap` calls. Both sites use pattern matching.
- Several patches used stale formatting context. Current files were read and
  the patches were reapplied at the intended locations.
