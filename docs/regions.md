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
Registers stay in canonical state and the temporary arena is committed at
exit. Tracing and active import hooks select single steps. The current
budget counts model attempts, including each repeated string iteration.
`translation_model_steps` counts successful steps. `translation_fused_steps`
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

Decoder successors carry suggested evidence. The reader keeps unknown
targets even when direct edges are available. An incomplete guard can
leave the instruction undecodable. Consult the residual operations for
dynamic fetches and calls. There is no proof of closed coverage or mapping
to byte ranges in optimized Wasm. Session output currently records module
paths, so archive dynamic indexes and code.wasm together before eviction.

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
Fusion remains opt-in. Additional experiments would be needed to justify
page-version guards, application-side module table caching, cross-step
register promotion or deferred flag reconstruction. Precise scalar stores
assume stable mappings. Concurrent remapping and LOCK remain outside that
guarantee. Fault vector classification still depends on Sail message tags.
