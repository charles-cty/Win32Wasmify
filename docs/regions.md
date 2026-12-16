# Recoverable AOT regions and analysis

## Reproduce

Run from the project root. The first test needs Sail exports and no WANI SDK.
The other commands use the product SDK and the fixtures in the development
guide. Pass extra files to baseline.sh to include their hashes.

```sh
bash tools/build-model.sh ir
bash tools/build-model.sh c
cargo test --release --locked --no-default-features --test model_integration
zig build fixtures
bash tools/baseline.sh build/fixtures/image{32,64}.exe > build/baseline.txt
cargo test --release --locked --all-features
bash tools/test-regions.sh
bash tools/test-batch-retry.sh
node tools/measure-regions.mjs > build/integration/regions/measurements.jsonl
python3 tools/guest-map.py build/integration/regions/*/guest-map.jsonl
```

Use `--fuse-regions` with emit-pe for private AOT sites in one page and
one compilation unit. `--fuse-memory` also admits memory operands. Hints
with nonempty regions restrict private sites to the supplied RVAs. The
decoder selects candidates only. Each step still executes generated Sail
semantics. A private site checks the complete candidate bytes, even when
the model leaves an immediate fetch dynamic. The template path remains
available for other sites. The Zig option `-Dregions` controls next-record
prediction independently.

Regions contain two to eight steps, optionally ending in a conditional
branch. Entry via an interior PC uses that site's own implementation.
The dispatcher charges the first attempt. Subsequent attempts check the
actual PC, stop and remaining budget before running the next guard.
Rejecting the first guard permits host lookup. A later rejection returns
success for the completed prefix with the current PC and state intact.
A fault charges the failing attempt and preserves its PC for delivery.
Private copies share a local frame for GPRs, RIP and RFLAGS. A deferred
writeback runs on every exit, including errors. Flag calculations are still
eager. The temporary arena is committed at exit. Tracing and active import hooks select single steps. The current
budget counts model attempts, including each repeated string iteration.
`translation_model_steps` counts successful steps. `translation_retired`
counts completed instructions. A zero-count REP retires immediately.
An interrupted REP contributes successful steps and retires only on
completion. A self-jump retires on each execution. `translation_fused_steps`
counts successful steps beyond the first in each region.

The optional Cargo feature `known-bits` propagates masks and up to four
possible values in the scalar DAG. `loop-peeling` separates up to eight
iterations of one eligible model SCC per function, retaining a residual
loop. Eligibility requires a single header, contiguous blocks, an explicit
back jump and a conditional exit. The pass caps added slots at 256 and
checks available budget. Both features affect the compiler cache identity.
Neither feature changes the guest address space.

## Reading the index

The schema-1 JSONL header identifies the compiler, model, profile, guest
width and loaded image hashes or dynamic module hash. Image indexes and
RVAs identify image sites. A site records its guard, staged writes, operand
payload, conservative model effects and IR anchor. Resolve the pair
`(unit, function)` across the entire index, including earlier batches.
Dynamic units use null and the module export `w32w_code_enter`. IR records
contain ordered typed instructions. Region records identify canonical
recovery boundaries. The reader validates references and dynamic module
hashes. Pass `--pc 0x401007` and one or more indexes to print matching sites.

The optional `decoded` view uses only contiguous guarded bytes. It is null
if the decoder cannot consume a complete instruction. Its suggested
operands, implicit register accesses, memory sizes, potential fault PCs and
flag names come from iced-x86. A null memory width denotes a variable or
unknown size. This summary cannot establish effect order or fault priority.
Consult the typed body and its callees for those questions.

Decoder successors carry suggested evidence. An independent check for
unprefixed JB rel8 verifies the guarded opcode and signed displacement,
both non-wrapping addresses in the low 4 GiB and agreement with the decoder.
Only these two normal successors have ISA proof records under the flat
profile. This scope excludes faults and says nothing about whether the
generated code implements the ISA correctly. The reader keeps unknown
targets even when direct edges are available. An incomplete guard can
leave the instruction undecodable. Consult the residual operations for
dynamic fetches and calls. The index does not prove closed coverage. The Node session report
(`W32W_EXECUTION`) records the application SHA-256 and an ordered
`publications` array with module paths, hashes, requested PC, all registered
entries and disk cache status. Archive indexes and Wasm together before
eviction. Publication order alone does not establish execution of a site.

## Measurements on 2026-12-14

On a Ryzen 5 5600 under WSL, Node 22.21.1, Zig 0.17.0-dev.261+3d1fb4fac
and Binaryen 134, each sample averages 100 calls to wani_main, including
process setup and teardown. The script alternates order over 21 samples
after warmup. Both widths run five successful model steps with zero host
requests and return 13. The fused builds skip three intermediate dispatches.

| Guest | Mode | Wasm bytes | Median µs | p95 µs |
|---|---|---:|---:|---:|
| PE32 | Single | 226133 | 2089 | 2475 |
| PE32 | Fused | 241264 | 1945 | 2067 |
| PE32+ | Single | 209276 | 1790 | 2138 |
| PE32+ | Fused | 220735 | 1763 | 2075 |

This short fixture cannot establish a throughput gain on applications.
Fusion remains opt-in. Precise scalar stores assume stable mappings.
Concurrent remapping and LOCK remain outside that guarantee.

## December 15 validation

The [raw loop samples](region-loops.jsonl) come from
`python3 tools/measure-loops.py` with other compilation jobs active. Each
call executes 4,096 ADD/DEC/JNZ iterations, two initial moves and a return
(12,291 model steps). Checks require 28,678 as the result and no host
translation. The 21 samples alternate execution order after warmup.
These measurements include startup and are unsuitable for predicting
application speedups.

| Guest | Mode | Wasm bytes | Median ms | p95 ms |
|---|---|---:|---:|---:|
| PE32 | Single | 223486 | 69.24 | 103.82 |
| PE32 | Fused | 301796 | 73.36 | 91.31 |
| PE32+ | Single | 206671 | 51.88 | 94.18 |
| PE32+ | Fused | 268729 | 48.22 | 87.90 |

The five-instruction fixture exercises 64 seeded inputs at all four
recoverable boundaries. It compares PC, accumulator, counter, source index
and flags against individual sites with version guards disabled. Software
memory caches a verified span of at most 15 bytes in one page and mapping.
Writes advance the generation shared by aliases. Unmap and protect invalidate
all slots. The native shared VM always rechecks bytes.

`tools/typed-faults.py` lowers pinned ACL2 forms before both Sail exports.
The exception payload distinguishes division by zero, quotient overflow,
instruction length, alignment, protection and invalid opcode. Generic
protection events lack enough information for a Windows mapping. They
propagate as explicit failures. Memory faults carry the separate access
and address record. Refresh both exports before testing changes.

## Publishing an analysis build

Use a fresh destination. Options before the separator go to emit-pe and
options after it go to Zig.

```sh
python3 tools/build-aot.py build/model/x86.ir build/fixtures/image32.exe build/analysis32 standard32 -- -Danalysis=true
python3 tools/guest-map.py build/analysis32/guest-map.jsonl
bash tools/test-aot-retry.sh
```

The wrapper stages output under the destination parent and renames the
directory after validation. A failed Zig build with optional entries gets
one clean zero-AOT retry unless diagnostics indicate a missing dependency,
ABI mismatch, panic or allocation failure. The host compiler is required
for that fallback. Translation and index validation failures abort publication.
Direct emit-pe continues to generate a project without running Zig.

The analysis option retains unit exports. The range file binds the index
and the optimized module by SHA-256, with half-open byte ranges covering
shared function bodies, including local declarations. These ranges identify
entry dispatchers. They do not attribute every inlined operation to a site.
For a dynamic module, run `python3 tools/final_ranges.py guest-map.jsonl code.wasm`
in the appropriate paths and save stdout as wasm-ranges.json beside the
index. The reader recalculates ranges when the file exists.

## Offline dispatch profiles

Use an unfused standard32 build for the first run. The additional counters
exist only with `-Dprofile-dispatch=true`. The Node collector executes the
program once. Use a fresh file for the hints.

```sh
target/release/win32wasmify emit-pe build/model/x86.ir build/integration/loops/loop32.exe build/profile32 standard32
zig build --build-file build/profile32/build.zig -Dprofile-dispatch=true
node tools/profile-regions.mjs build/profile32 100 build/hot32.json
target/release/win32wasmify emit-pe build/model/x86.ir build/integration/loops/loop32.exe build/guided32 standard32 --fuse-regions --hints build/hot32.json
zig build --build-file build/guided32/build.zig
```

`dispatch-profile.json` records attempted AOT lookups by PC and successful
transitions to the next indexed address. The second count can include
a successful host fallback. The collector uses the minimum transition count
to group adjacent main-image RVAs on one page. A group contains two to
eight sites. The region planner separately checks instruction eligibility.
Cold entries, dynamic targets and interior addresses remain dispatchable.
An empty selection stops the collector before writing hints. Run
`bash tools/test-profile.sh` after `python3 tools/measure-loops.py` for the
two-width round trip. The threshold of 100 is a test input.

## Cross-configuration and session checks

Run `node tools/test-perturbations.mjs` after `bash tools/test-regions.sh`.
The PE32 and PE32+ fixtures execute two successful SCASB iterations. Each
configuration runs twice per instance, then again in a fresh instance with
the same disk cache. The comparison covers process results, stop PC, fault
and exception exports, import and startup counts, completed model steps and
retired instructions. The direct five-instruction tests separately compare
registers and flags at intermediate boundaries.

For a Node execution report, pass `--session path/to/execution.json` to
`tools/guest-map.py` with one index per distinct dynamic Wasm hash. The
reader matches the registered PCs and requested entry against each index,
checks for missing modules and reports zero-based publication positions
on matching PC records. It reads the explicitly supplied files, so
archived modules and their indexes may move together. Use
`bash tools/test-batch-retry.sh` to check the dynamic ranges and rejection
of a mismatched registration after a clean single-entry retry.
