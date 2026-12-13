# Optimization in the translation pipeline

Binary lifting, partial evaluation, typed Zig generation, Zig compile-time
evaluation, LLVM optimization and Wasm optimization form one translation
pipeline. Instruction bytes, CPU configuration and the instruction-set model
are static inputs. The output retains dynamic architectural effects and
removes model execution machinery where the compiler can prove equivalence.

## Process-wide AOT budget

`emit-pe` applies one set of limits to the executable, supplied DLLs, TLS
callbacks, hints and import thunks. The first limit reached stops admission.
Set any `--aot-*` limit to zero for host-only instruction compilation.

| Option | Default | Work charged |
|---|---:|---|
| `--aot-entries` | 128 | Distinct addresses attempted, including failed staging |
| `--aot-functions` | 4096 | Residual function instances before sharing |
| `--aot-slots` | 131072 | Reached IR instructions across those instances |
| `--aot-steps` | 2000000 | Specialization worklist visits, including revisits |

The compiler checks each new instance, slot and worklist visit during
specialization. A limit discards the incomplete entry. Its symbols and
functions cannot enter the shared index. The host can compile the address
on demand. The limits constrain work. Peak memory also depends on image
data, values, backend optimization and the host cache.

Discovery starts with executable and DLL entry points, TLS callbacks and
explicit hint RVAs. It then selects static IAT targets and their execution
dependencies. Dynamic lookup retains the full registry. A breadth-first
walk suggests direct targets and valid fallthroughs in executable memory.
The Sail model determines instruction semantics. The host can still receive
overlapping addresses, indirect targets and other undiscovered PCs.

One staging environment owns the initial state, mapped images, resolved
thread accessors and capture plans. Isolated runs share memory until a
write. A second pass discovers instruction bytes only if dynamic thread
state stopped the first pass before fetch. Release staging skips unit calls
with diagnostic-only effects after evaluation of their arguments.

Suspended frames keep a value only if a path can read it before a full
assignment. A partial write keeps the base value. The compiler remaps
branches in the reachable continuation and resumes each child once.
Backedges call the original function. Each entry uses the shared model
analysis and a local set of static facts. The compiler compares typed IR
for equality before it shares functions with the same hash. The Zig writer
streams the typed module to disk.

### Compact operations and template reuse

The partial evaluator lowers each source function on first use. The indexed
operation takes at most 12 bytes. Separate tables hold types, branch targets,
call arguments and references to shared expressions and locations. The source
model supplies source positions, staging and reference execution. The worklist
emits instructions for reachable slots and renumbers branch targets.

Before specialization, the compiler looks up the suspended stack by function,
resume position, local layout and remaining static values. Configuration facts
and known architectural values that affect specialization also enter the key.
The PC stays dynamic. Defined fixed bitvector locals of 16 through 64 bits
become parameters. These can include the next PC, immediates and displacements.
When a suspended register copy jumps to a common continuation, the entry
supplies the selected register value. Narrow decode selectors stay static.

Each address has its own guards, staged writes and trace events. The guard
checks contiguous runs of staged bytes, including execute permission at each
address. Residual fetches read guest memory at execution time. A template
hit skips specialization and emission of the body. The AOT index spans all
units of the process. A host request shares templates within its batch.

### Compilation units

Two positive limits determine when the compiler writes a unit.

| Option | Default | Limit per unit |
|---|---:|---|
| `--unit-entries` | 32 | Accepted addresses, including template hits |
| `--unit-slots` | 65536 | Reached residual slots before function sharing |

If an entry exceeds the remaining unit space, the compiler discards the
partial result, writes the current unit and retries in an empty unit. Both
attempts consume dataflow steps. An entry too large for an empty unit stops
AOT admission. The host can supply it at execution time.

Each `unit_N.zig` owns the templates first used there. The compiler releases
the unit's residual functions, local sharing index and Zig AST after writing
it. Later units import the owner symbol. The interface passes a context
pointer and unsigned payload words. Explicit status codes preserve faults
across objects with different Zig error numbers. The root object contains
the runtime and dispatch tables. A region can call entries in several units.

The Zig build compiles objects in sequence, including under `-j`. LLD links
them once and Binaryen optimizes the linked module. The unit limits bound
residual work for each object. The input model, loaded images, address table,
template index, final link and Wasm optimization still contribute to total
peak memory.

### Measurements

Each generated project contains `translation.json`. Counts for frames and
model steps include staged candidates. Dataflow steps include an interrupted
attempt. Counts before sharing include all instances constructed for accepted
entries, including variants superseded at joins. Final counts include only
reachable shared functions. `exit_slots` counts real model exits. The
`stop` field is null when the candidate stream runs out before a limit.
`template_hits` counts entries that reuse a prior specialization.
`effect_dag_functions` counts scalar DAG functions with ordered effects.
`units` lists entry counts, slots before and after sharing, final function
counts and source bytes per object. The top-level `zig_bytes` includes
`semantics.zig` and all current `unit_N.zig` files.

Durations in microseconds cover environment setup and analysis, discovery,
staging, specialization, sharing, Zig AST lowering and printing of the
generated semantics. Linux RSS fields give cumulative process high-water marks
in KiB, or null when unavailable. Model parsing, PE loading and the external
toolchain need separate process measurements. Use a fresh directory for
each cold build.

```sh
out=$(mktemp -d build/measurement.XXXXXX)
/usr/bin/time -v target/release/win32wasmify emit-pe build/model/x86.ir \
    build/fixtures/dynamic-reentrant32.exe "$out" standard32
cat "$out/translation.json"
/usr/bin/time -v zig build --build-file "$out/build.zig" -j2 --summary all
wasm-tools validate "$out/zig-out/bin/program.wasm"
wasm-tools objdump "$out/zig-out/bin/program.wasm"
```

The Zig summary separates object compilation, linking and optimization.
Measure cold execution with an empty code cache. Include the sizes of
unique cached `code.wasm` files when comparing total generated code.

### Reference measurements

These single WSL runs used the release translator, Zig 0.17.0-dev.261,
LLVM, LLD 21 and Binaryen 134. Some jobs ran concurrently. RSS is the
maximum reported by GNU time for each command. The first three rows use
the same 6144-byte `dynamic-reentrant32.exe` and the `standard32` profile.
The intermediate measurement keeps all 638 original addresses to isolate
the cost of compiling each entry. The last row uses `wani-native64`.

| Input and revision | Entries | Emit RSS (KiB) | semantics.zig (bytes) | Zig build RSS (KiB) | Optimized Wasm (bytes) |
|---|---:|---:|---:|---:|---:|
| PE32 baseline, 27f4075 | 638 | 2057904 | 87079900 | 8526592 | 8351177 |
| PE32 compact IR, 63e19a6 | 638 | 444860 | 26955175 | Unmeasured | Unmeasured |
| PE32 default budget, 09cbed4 | 95 | 112072 | 5068101 | 1329844 | 1281787 |
| 64 KiB PE32, 32511 register moves and a return | 128 | 101060 | 4205708 | 1633100 | 542759 |
| 207872-byte crt-main64.exe | 107 | 88264 | 3288121 | 1147600 | 2001118 |

All reported Wasm files passed structural validation. The 09cbed4 PE32 run
kept seven static thunks and all 180 registry addresses. Its residual program
contained 55201 slots in 936 functions. The code section occupied 1206463
bytes. The budget saved compilation work by moving cold paths to the host.

Runtime costs depend on the paths taken. In an earlier `lifecycle32.exe`
run with `branch.dll` and `leaf.dll`, the main module was 922970 bytes.
Starting with an empty cache, two runs in the same host took 235 seconds
and produced 20 code modules totaling 5442118 bytes. Both returned 13
with four TLS callbacks and six DLL calls per run.

### Unit and template measurements

The following runs used revision 9cc5087 with the same tool versions. The
Zig byte count covers the root semantics and every generated instruction
unit. The first two rows use the same 6144-byte input as the baseline.
The second row sets `--aot-entries 1024`, `--aot-slots 1048576` and
`--aot-functions 32768`. Discovery ended after 420 entries. The 64 KiB
input is the boundary test in `tools/test-aot.sh`. The last row uses
`wani-native64`.

| Input | Entries | Hits | Units | Emit RSS (KiB) | Zig bytes | Zig build RSS (KiB) | Optimized Wasm (bytes) |
|---|---:|---:|---:|---:|---:|---:|---:|
| PE32 default | 128 | 97 | 4 | 68748 | 2124128 | 365508 | 881508 |
| PE32 extended budget | 420 | 377 | 14 | 68584 | 3544234 | 423756 | 1431225 |
| 64 KiB boundary | 128 | 127 | 4 | 68628 | 221571 | 300580 | 258599 |
| crt-main64.exe | 128 | 87 | 4 | 68800 | 2106395 | 362804 | 1992076 |

On the boundary test, specialization work fell from 107264 to 837 worklist
visits. The earlier build used 1595080 KiB and produced 542759 bytes of Wasm.
The new build executed twice with one 83628-byte host module. All four
outputs passed `wasm-tools validate`. The table measures application modules
and excludes code compiled at runtime.

To isolate the effect of splitting, two builds of the 6144-byte PE32 input
set `--aot-entries 95`. Both had 66 template hits. With `--unit-entries 95`,
one unit produced 604853 bytes of Wasm at 360404 KiB build RSS. With
`--unit-entries 32`, three units produced 778911 bytes at 361932 KiB.
The runtime object set the peak in both builds. Smaller units can duplicate
local helpers and reduce opportunities for LLVM optimization. Use the
per-object RSS in the Zig build summary to select unit limits.

The new `lifecycle32.exe` run used the same two DLLs and an empty cache.
The application was 788599 bytes. The host generated 18 modules totaling
3020611 bytes. Both runs returned 13 with four TLS callbacks and six DLL
calls per run. Include the cost of host compilation in cold-start tests.

## Compiler configuration

Applications and runtime code modules use `ReleaseFast` with LLVM, followed
by Binaryen `wasm-opt -Oz`. Binaryen 134 is a required compiler tool. Generated
builds accept `-Dwasm-opt=PATH`; the host compiler selects package-local tools
before PATH and includes the optimizer version in its cache identity.

`ReleaseFast` optimizes runtime performance. `ReleaseSmall` uses a size-oriented
cost policy. Both disable Zig language safety checks. `ReleaseSafe` retains
those checks and is useful for generator diagnostics. Applications can select
the Zig mode with `-Doptimize=MODE`. Guest memory checks, validity guards,
wrapping operations and model failures remain explicit in every mode.

Wasm optimization preserves imported memory, table growth, entry exports,
tail calls and the `dylink.0` allocation header of runtime code modules. It
uses the target's supported Wasm features. Shared memory and later code-module
registration remain part of the execution contract.

The application build removes DWARF before running optimization passes.
Binaryen 134 cannot retain all Zig DWARF line records. `-Dstrip=false` retains
function names in the optimized application.

## Residual control flow

Residual model helpers use normal Zig calls. LLVM can inline them, propagate
constant arguments and remove dead state. An outer dispatcher loop calls
returning blocks or regions, keeping cross-region execution stack usage bounded
without mandatory tail calls. `comptime` resolves static types, operation
selectors and tables; architectural register values stay dynamic.

Ordinary residual CFGs keep local values in one function. Outlining requires
more than 256 locals and more than 256 reachable basic blocks. Each outlined
group contains at most 256 original IR instruction slots. Large graphs retain
bounded compilation while common functions expose locals to scalar replacement.

## Scalar operations and effects

Primitive calls preserve fixed-bitvector and finite-integer argument types
when conversion to the generic model signature is total. Ordinary model
function signatures retain their typed ABI. Zig compile-time type branches
select scalar bitwise operations, wrapping add/subtract, extraction,
concatenation, signed interpretation and extension/truncation.

Mathematical add/subtract on finite inputs use sufficiently wide signed
intermediates and check the destination range. Mixed scalar/BigInt comparisons
use stack-backed comparisons. Bitvector equality checks widths before values.
Unproved representations retain mathematical integers and dynamic bitvectors.

Byte-aligned fixed memory results and store operands up to 512 bits use stack
byte arrays. The existing memory interface checks mappings and permissions
and reports partial completion. These scalar paths work inside stateful
functions without requiring whole-function finite lowering.

## Representation limits and validation

The DAG pass in `specialize.rs` orders scalar state reads, state writes and
fixed memory operations of one to eight bytes. Each effect records its
position in the node sequence. The emitter keeps its dependencies even when
the result is unused. This preserves committed writes and fault order.
Only state-independent calls can reuse a computed value. Effects under
unresolved branches, unproved narrowing and unsupported shapes use the
general typed path. It can carry `rt.Bits`, BigInts and arena-backed state.

Application and code-module Context layouts must agree. Layout changes must
update their ABI and cache identities together. Cross-instruction propagation
must account for callbacks, translation misses, gas checks and fault state.

`tests/fixed_state.rs` compares boundary and structured pseudorandom cases
against the reference model. It covers wrapping, signed boundaries, zero-width
values, conversion errors, state before failure, little-endian memory,
cross-mapping accesses, partial writes and fault metadata. The generated
Wasm runs with a zero-capacity work allocator under both `ReleaseSafe` and
`ReleaseFast`, before and after Wasm optimization. Compiler, loader and Windows
execution checks are described in [validation.md](validation.md).
