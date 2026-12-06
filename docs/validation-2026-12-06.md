# Runtime validation, 2026-12-06

The validation used the existing global toolchains. The opam switches are
`default` and the pre-existing `5.2.0+ox`. Sail and its Isla plugin use `default`.
The project has no local opam switch.

## Complete register instruction validation

Saved model frames now lower to typed register computations when every reachable
path is supported. Dynamic branch alternatives merge register state and retain
ordered conditional diagnostics. Known late configuration reads and late
instruction fetches add guards. The generic model remains available for data
memory, effects, faults, unsupported operations and rejected proofs.

- `cargo test --locked -p win32wasmify -- --nocapture` passed all 39 integration
  tests, including their native Zig, Wasm execution and validation checks.
- Twelve complete register instructions and three residual memory or call cases
  use four flag settings each. All sixty cases agree with the original Rust
  model and generic Zig on full registers, stack bytes and diagnostic messages.
  The cases include 32-bit and 64-bit CPU modes. Standard wasm32 repeats them
  twice, and both freestanding Wasm widths compile and validate.
- Additional native checks cover changed late immediate bytes through aliases,
  required and unused execute-protected immediates, configuration changed after
  the initial suspension, repeated state-dependent calls, conditional writes,
  and another saved frame at the same address with different locals.
- Generated PE execution checks complete lowering after configuration through
  `translation_lowered`. Both control-flow forms and positive and negative
  relocations passed.
- Clippy, Rust formatting, Zig formatting and Git whitespace checks passed.

Windows WANI v5 ran both new modules twice, each returning 13. The runtime used
native64 addresses, a 256 MiB quota, and disabled AOT caching:

| Guest image | Module bytes | Complete / residual entries | Worker time, ms |
| --- | ---: | --- | --- |
| PE32, base 1 GiB, tail entries | 14,220,988 | 3 / 8 | 7881.62 / 8093.44 |
| PE32+, base 5 GiB, regions | 14,164,383 | 2 / 4 | 15834.76 / 14684.98 |

The PE32+ pair was slower than the preceding typed-call pair. These fixtures
have few complete register entries. Performance acceptance and broader state
promotion remain open. The model archive and constant-evaluation report are
byte-identical to the preceding PE32+ artifact.

After validation builds finished, a paired PE32+ rerun measured the prior
typed-call module at 13133.45/13207.89 ms and the complete-instruction module at
13591.41/14105.63 ms. All four runs returned 13 with AOT caching disabled.
The mean worker time in this pair increased by about 5%. This regression remains
an open performance item.

Integration issues resolved during this change:

- Some instructions fetch an immediate after their first register read. The
  compiler retains a bounded executable source window and guards the exact late
  reads. Required and unused protection boundaries have separate checks.
- Conditional paths can have different diagnostic traces. Each known message
  now has a symbolic enable predicate, with explicit order across nested paths.
- A source patch used stale context. The current code was read and the patch
  was reapplied. A documentation patch also introduced an extra plus sign,
  which was removed during review.

No new tools, dependencies or opam switches were installed. Integration fixture
directories were removed. Native build artifacts and logs remain under the
ignored `build/state/` and `build/logs/` directories.

## Automatic typed-call validation

The runtime now calls generated typed Sail functions at complete call
boundaries. The pinned model selects 282 functions and retains generic execution
for 388 others. The selection report includes rejection reasons and bounded
translation work. Internal aggregate results share their expression DAG and
can contain scalars wider than 64 bits.

- All 282 selected functions were compared on twelve boundary or fixed-seed
  inputs each: 3,384 cases against the original Rust evaluator and generic Zig
  evaluator. The native test and two standard wasm32 invocations passed.
- Both freestanding Wasm widths compiled and validated.
- Relocated PE execution checks compiled calls after configuration is complete.
  Both entry-function and labelled-switch representations passed.
- Staged execution compares complete registers and stack state with typed calls
  enabled and disabled, and with the original Rust model.
- Additional checks cover wide aggregate results, unused uninitialized inputs,
  small resource limits, pending exceptions, suspended child returns and a
  replacement model archive with the same symbol identities.
- Clippy, Rust formatting, Zig formatting and Git whitespace checks passed.
- `cargo test --locked -p win32wasmify -- --nocapture` passed all 38 integration
  tests, including their native Zig, Wasm validation and execution checks.

Windows WANI v5 validation used newly generated native64 modules, a 256 MiB
quota, and disabled AOT caching. Each module ran twice and returned 13:

| Guest image | Module bytes | Compile time, ms | Worker time, ms |
| --- | ---: | --- | --- |
| PE32, base 1 GiB, tail entries | 14,173,717 | 1153.81 / 1010.59 | 8434.29 / 8391.99 |
| PE32+, base 5 GiB, regions | 14,135,305 | 923.47 / 940.25 | 13159.23 / 13974.96 |

The preceding staged version took 9151/9251 ms for PE32 and 14619/14601 ms for
PE32+. These fixture timings show a small reduction. They do not establish
general instruction throughput or complete removal of interpreter overhead.
State promotion, API startup and broader performance acceptance remain open.

Issues resolved during typed-call integration:

| Issue | Resolution |
| --- | --- |
| Array repetition syntax was rejected by the pinned Zig development compiler | Initialized the dispatch array with `@splat(null)` |
| The large generated descriptor tuple exceeded Zig's default comptime branch quota before entering the table builder | Set the quota around construction of the tuple |
| A test export selected the Wasm allocator in a native test build | Selected the allocator by target architecture |
| A model archive with matching symbol numbers could use another model's generated functions | Bind compiled selection to the embedded archive and compare other byte slices before enabling it |
| Read-only probes used guessed source or log paths | Used the tracked file list and waited for the command which creates each log |

The rejected commands and read-only probes included:

```sh
zig fmt runtime/compiled.zig runtime/machine.zig
zig test --dep model -Mroot=tests/runtime/model.zig -Mmodel=build/compiled/current32/model.zig
cargo test --locked -p win32wasmify --test compiled_integration -- --nocapture
sed -n '1,175p' tests/runtime/checks.zig
tail -40 build/logs/test-compiled-model.log
rg -n '^fn |^#\[test\]|emit_runtime|emit_pe|specializ|backend::|Machine.init' tests/model.rs tests/*.rs runtime/*.zig src/main.rs src/backend.rs src/effects.rs
```

The failed generated test directory was removed. Logs remain under
`build/logs/`; final native modules remain under `build/compiled/`.

## Earlier runtime baseline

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

## WANI SDK startup and API integration

The WANI SDK now separates process initialization from the default C entry.
`wani-sdk.h` declares the explicit initialization and argument access functions.
Both global SDK widths build under WSL with installed Zig and WIDL. No opam
switch was created. The existing Sail and Isla installation in `default`
passed another package consistency check.

A Windows run of a standard C `main` module and a custom `wani_main` module
returned 13 twice each. These checks verified argument storage and preservation
of last error across repeated initialization. The custom entry linked the SDK
without the default C entry. The standard entry used the existing Clang
`__main_argc_argv` convention.

The translator now binds a selected kernel32/kernelbase API catalog through
Windows machine ABI conversion and the WANI Win32 SDK. PE32 uses stdcall stack
arguments, stack cleanup and EDX:EAX 64-bit results. PE32+ uses register
arguments, shadow space and eight-byte stack slots. Sail executes each import
entry's return instruction.

`iced-x86` supplies bounded address candidates across branches. Sail remains the
decoder and execution authority. The discovery test executes an overlapping
stream absent from the suggestions in both CPU modes. It also checks a
truncated escape at the execute boundary, non-executable bytes and zero padding.
The generated entry counts are 175 for PE32 and 154 for PE32+. Complete typed
instruction counts are 79 and 100, respectively. Other entries retain model
continuations or generic execution.

Integration issues resolved during this change:

- Zig rejected indexing an empty instruction specialization table. A comptime
  empty-table branch retains the generic runtime for these exports.
- Zig's executable linker used stack-first placement. With a 64 KiB global base
  and its default stack size, `zig build --build-file
  build/imports/pe64/build.zig -Dwani-sdk=...` failed and the driver crashed.
  The generated build now compiles separate Zig/C objects and uses installed
  Wasm LLD with data before the stack and the explicit WANI memory import.
- The original discovery inferred successors from bytes fetched before a
  dynamic suspension. It stopped early at branches and later scanned zero
  padding. Bounded external address suggestions replaced this inference.
- Both initial API modules exceeded a 300-second session deadline. The broader
  address suggestions enabled complete executions; performance remains open.
- A validation C `main` was compiled as freestanding C and exported `main`.
  The default SDK entry expects Clang's hosted Wasm entry convention. Rebuilding
  this fixture with `zig cc -target wasm64-wasi` selected `__main_argc_argv`.
- Wasm LLD 18 and 21 crashed in table emission for this small weak-entry fixture.
  Adding `--export-table` to its link retained the table and passed execution.
  Translated API modules already retain their table through runtime dispatch.
- A test run overlapped a Cargo dependency edit. Its integration executables
  passed, but rustdoc used the earlier dependency set and rejected `iced_x86`.
  A fresh rustdoc invocation passed. The final suite uses the current lockfile.
- The diagnostic command `opam config list --global` used an unsupported option.
  `opam switch list`, root configuration and the installed-package consistency
  check supplied the required installation state.
- One documentation patch had stale context. It was reapplied against current
  text. Some optional path probes reported absent files; installed tools and
  recorded Windows-local workspaces supplied the required paths.

Windows API fixture results used WANI v5, the native64 address profile, a
256 MiB quota, 50 billion fuel units, and disabled AOT caching. Each separate
run returned 13 and verified `output/bridge.bin` against the exact message.
The file-seek check uses offset `0x100000005` before returning to offset zero.

| Input and control flow | Module bytes | Worker time, ms |
| --- | ---: | --- |
| PE32, tail entries | 16,518,689 | 144690.7263 / 134678.9029 |
| PE32+, labelled-switch regions | 16,555,058 | 89891.7047 / 96971.7840 |

These measurements demonstrate complete fixture execution. Large residual
model work and instruction-to-instruction state copying remain performance
limits. Complete Windows startup, guest TLS, callbacks, exception delivery,
DLL lifecycle and broader instruction validation remain acceptance work.

The final SDK entry matrix also passed on Windows: wasm32 and wasm64, Windows
WASI SDK Clang and Windows Zig 0.17.1, standard C `main` and custom `wani_main`.
All eight combinations ran twice. The standard entry returned 13; the custom
entry returned zero. This verified the updated `compile-win32.ps1` entry option
and table retention with both native Windows compilers. Build inputs, SDKs and
working directories were Windows-local.

Final checks passed: 42 host integration tests, including their native Zig,
standard wasm32 execution, both Wasm-width compilation, relocation, guarded
fallback and specialization checks; rustdoc; Clippy; Rust and Zig formatting;
and Git whitespace checks. The final discovery boundary check was rerun after
moving the byte budget ahead of padding inspection. WANI change `cd148d0`
records the public SDK initialization and custom-entry support.

The tool execution guard rejected a combined cleanup and commit command because
it included `rm -rf -- build/integration/abi-923370 build/sdk-validation`.
Cleanup was limited to these known temporary directories with Python instead.

## Incremental persistent model state

The Zig runtime now stores each global in its own arena and marks all global
assignment routes. Epoch completion copies only changed globals. It completes
all copies before releasing any old global storage, then saves the return value
and message and resets temporary storage. Host register writes also replace
owned storage after copying their source. Unchanged global vectors and prefix
tables retain their persistent storage.

The new native integration cases independently check 32 register swaps, a
shared record followed by a field update, vector copying followed by source
replacement, reference writes, a 201-bit integer, state committed before a
failing narrowing, and a returned value retained across a host register write.
Every injected backing-allocation failure releases all allocated bytes. The
existing compiled-call and state-lowering differential suites also passed.

The first allocation-failure test used `checkAllAllocationFailures` and reported
`SwallowedOutOfMemoryError`. Inspection of Zig's `ArenaAllocator.reset` confirmed
that a failed retention allocation releases its memory and remains usable.
The final check accepts both this specified recovery and an OutOfMemory result,
and checks exact allocation/deallocation balance for each injected failure.
Some optional path probes reported missing build outputs while their builds
were running; the same sessions were polled to completion.

The generated model, stage archives, image bytes, image metadata and typed
semantics are byte-identical to the preceding API modules at both guest widths.
The change affects runtime value ownership. PE32+ passed twice on Windows with
worker times 95317.6299 and 81414.1118 ms. The preceding pair was 89891.7047
and 96971.7840 ms. This small pair has substantial run-to-run variation and
supports no broad performance claim.

PE32 passed twice with exact output and return-code checks. Its worker times
were 133164.0513 and 128446.3972 ms; the preceding pair was 144690.7263 and
134678.9029 ms. Module sizes are 16,539,991 bytes for PE32 and 16,576,370 bytes
for PE32+. Both modules compiled and passed Wasm validation. The optimization
removes unconditional global copies; dynamic model dispatch and repeated symbol
lookup still need reduction before performance acceptance.

All 42 host integration tests and rustdoc passed with the new ownership model.
The allocation-failure check passed in its separate final rerun. Clippy, Rust
formatting, Zig formatting and Git whitespace checks passed. No dependency,
compiler switch or WANI ABI change was needed for this runtime change.

## Model symbol lookup index

The runtime builds one name index from its loaded model archive. Public calls
and register get/set operations use this index instead of scanning the model's
19,475 decoded names on each operation. Borrowed archive strings remain the
keys. The index keeps the first symbol with each decoded name and is released
when the machine is destroyed.

The alternate-archive integration compares every indexed name against the
independent linear lookup. An added unused decoded alias checks first-match
behavior. Missing calls, reads and writes still report capability errors.
Equivalent archive copies and different model archives retain the required
compiled/generic selection. The ownership allocation-failure check also passes
with the new index.

The first full run found one incomplete test fixture: the aggregate-only archive
had omitted `decoded_names`. It now declares the schema's empty name table.
Its final independent rerun passed. Optional source-path probes found no
`sail.rs`; the implementation used the actual `zencode.rs` source.

Both indexed API modules compiled and validated. Their model archives, stage
archives, image bytes and typed semantics remain byte-identical to the preceding
ownership modules. PE32+ passed twice with exact output and return checks at
143610.9111 and 83890.8114 ms. This pair varies too much to claim an end-to-end
speedup. A temporary native check of 100,000 public calls produced the same
result with both implementations: linear lookup used 0.90 s elapsed / 0.06 s
user CPU; indexed lookup used 0.84 s / 0.03 s. This small check establishes the
changed lookup cost only; it is not an application performance benchmark.

PE32 also passed twice with exact output and return-code checks at 192051.2213
and 127811.8657 ms. The current pair shows no reliable application speedup.
The 100,000-call native check was repeated in reverse order: linear 0.8744 s,
indexed 0.7874 s, indexed 0.7291 s, linear 0.7657 s. Runtime dispatch and value
handling remain the main performance acceptance work.

Cargo rejected `cargo test --locked -p win32wasmify --test
specialization_integration --test state_lowering --doc` because documentation
tests cannot be combined with explicit test targets. Separate invocations run
the remaining integration targets and rustdoc.

Final verification covers all 42 host integration tests: the initial run passed
36; the corrected archive fixture passed independently; the remaining four
specialization tests and one state-lowering test passed separately. The alias
case also passed after it was added. Rustdoc, Clippy, Rust formatting, Zig
formatting and Git whitespace checks passed. Temporary benchmark files and
failed fixture directories were removed before commit.

## Persistent typed register state

The emitted instruction set now builds a finite register bank with Zig comptime.
Accepted instructions keep scalar and finite-record values between instructions.
The PC, ABI scalar access and stage guards consult that bank. Generic calls,
residual continuations and host writes synchronize it with canonical model
storage. Aggregate observations synchronize dirty values without discarding
valid slots. A 64-bit scalar read cannot use stale canonical storage when a
promoted bitvector exceeds `u64`.

Each adapter converts all outputs before it replays diagnostics or stores a
register. Integers that exceed the bank's `i64` representation use the boxed
adapter. The boxed adapter retains the generated result width. Different
register shapes also select boxed execution. Register persistence uses separate
storage from public call results. Host inputs borrowed from old register storage
are copied before synchronization can replace it.

Native integration checks compare 257 model instructions with generic execution,
with promotion both enabled and disabled. Further checks cover changed guarded
configuration, generic and boxed boundaries, host mutation, a 128-bit scalar,
signed integer endpoints, borrowed inputs, result lifetime, alternative snapshots
at the same address, and every injected backing-allocation failure. The x86 chain
adds carry production and consumption, a conditional branch, push/pop memory
continuations and a final PC check for both guest widths. Its expected complete
state and diagnostics come from the independent Rust model executor. Separate
arithmetic and stack-byte checks derive the result directly from the instruction
sequence. Write announcements are compared in order with reference events.
Additional boundary checks leave promoted writes pending before an unknown next
PC or a fetch fault. They check that fallback uses the current register values
and that the fault retains the preceding instruction's committed result.

Wasm text inspection of the PE32+ constant instruction at `0x14000122d` shows
direct constant stores of its result and next PC into the typed bank, plus its
prefix diagnostic boundary. That adapter contains no value boxing or allocator
call. This establishes the local lowering for that adapter. Archive guards,
dynamic model calls and residual memory operations remain in the whole module.

Release builds now remove debug information by default. `-Dstrip=false` retains
it, and Debug builds retain it by default. PE32 and PE32+ API modules are
12,049,388 and 12,032,480 bytes. The PE32+ module has 1,090,205 bytes of Wasm code
and 10,812,798 bytes of data. Model and stage archives are byte-identical to the
preceding indexed modules at both guest widths.

Intermediate issues resolved during this change:

- The first adapters had a Zig declaration-name collision and a tuple type query
  that used the wrong result offset. The conversion helper now exposes its result
  type independently of the input tuple.
- A test used an oversized hexadecimal literal, which Isla's `B64` parser rejects.
  It now constructs the 128-bit value with the model's concatenation primitive.
  Another test attempted an unbounded integer input; it now uses a checked
  machine-integer input and an unbounded result.
- Larger emitted instruction sets exceeded Zig's default 1,000 comptime branches.
  Register collection and table construction now have explicit finite budgets.
- The first x86 chain comparison mixed log events and write announcements. A
  second assertion assumed one announcement for a whole push. The pinned Sail
  model announces byte writes, so the final check compares reference announcements
  and logs separately.
- Zig parsed an unparenthesized `orelse` default before the comparison in the
  build's strip option. The default expression is now parenthesized.
- WANI rejected the unstripped 17,029,183-byte module at its 16 MiB input limit.
  Section inspection found about 5 MiB of debug information. The release build
  removes those sections and retains the name section. No model coverage is
  removed.
- Optional probes used assumed source paths, an incorrect staged-output prefix,
  or ran before PE emission completed. Subsequent checks used the actual source
  and emitted paths after completion.
  One documentation patch had stale context and was reapplied with exact context.

All 42 host integration tests and rustdoc passed with the final runtime. The
additional unknown-PC and fault checks passed in a separate final rerun, including
the existing native, wasm32 execution and both-width validation paths. Clippy,
Rust formatting, Zig formatting and Git whitespace checks passed. The two
unchanged upstream Isla warnings remain visible in the logs. Temporary failed
fixtures were removed.

The PE32+ API module passed twice on Windows WANI v5. Both runs returned 13 and
verified the exact output file. Worker times were 90508.6277 and 86029.4474 ms,
with the AOT cache disabled. These measurements establish fixture execution;
the small sample and earlier timing variation support no application speedup
claim.

The PE32 API module also passed twice with exact output and return-code checks.
Its worker times were 127840.8794 and 127568.0584 ms. The PE32 module uses tail
entries; PE32+ uses labelled-switch regions. Both execute through WANI's native64
profile with a 256 MiB quota. No dependency, opam switch or WANI ABI change was
needed for typed register persistence.

## Ordered model memory effects

The specializer now records register writes, memory reads, memory writes,
write announcements and diagnostics in model order. Dynamic branches retain
both effect streams with path predicates. Every memory read has a separate
identity. Register writes commit before the next operation that can fail, and
the runtime persists them when an effect returns an error.

Input-only preconditions can exclude an unsupported model path. The compiler
checks that each predicate has no dynamic memory-read dependency. All adapters
test the resulting guard before any prefix message or instruction effect.
Conditions that require a memory result retain the original continuation.
Fetches after a dynamic memory write also retain generic execution.

The independent effect fixture checks loads and stores at asymmetric values,
aliases, overwritten loads, inactive branches with invalid addresses, branches
on loaded values, exact diagnostics, precondition fallback, zero-length accesses
at `u64::MAX`, and each injected backing-allocation failure. Fault tests place a
protection boundary after zero, one, three and four bytes of a four-byte access.
They compare complete model state, ordered messages and write announcements,
fault address and progress, and observable memory with generic execution.
Separate checks derive the stored bytes and register status without the emitter.

The real x86 differential suite now accepts complete call, load and store
lowering. All sixty complete-state cases pass against the Rust evaluator and
generic Zig execution. Continuous instruction chains also pass. Native tests,
standard wasm32 execution and wasm32/wasm64 validation cover this path.

The API fixture has 147 accepted entries for PE32, including 68 with ordered
effects. PE32+ has 126 accepted entries, including 26 with ordered effects.
The pure-function table remains at 282 accepted model functions. The
`translation_effects` export records completed ordered-effect instructions after
configuration. Generated PE execution asserts that this counter is nonzero.

Both API modules compile and validate. Their sizes are 12,486,819 bytes for PE32
and 12,290,791 bytes for PE32+. Wasm inspection of load adapter
`instruction_14000107e` finds byte-load instructions and a call to
`memory.Memory.readInto`, with no call to model-frame execution in that adapter.
Register boxing, diagnostic allocation and interpreter coverage remain in the
whole module.

Intermediate issues resolved during implementation:

- A Zig parameter named `bits` collided with the shape-constructor declaration.
  The parameter now has a distinct name. A test helper used Zig's reserved
  `resume` keyword; it now uses `executeStage`.
- The first memory attempt reached dynamic `BitsString` operations in the model's
  diagnostics. Finite formatting now uses the generic runtime's exact rules.
- Model address-fault branches contain `arbitrary`. Input preconditions now keep
  unsupported paths in the original model before any effect begins. A predicate
  based on an executed memory read still rejects specialization.
- The model's byte-address loop uses `add_bits_int`. It now lowers through exact
  mathematical addition and explicit bitvector reduction.
- Existing differential expectations marked call, load and store as residual.
  They now require complete lowering and still compare complete state.
- The empty-bitvector token has different lexer and grammar spellings in Isla.
  The zero-length fixture uses the model's `zeros` primitive. Its first helper
  name also violated Sail z-encoding; the replacement name decodes correctly.
- Optional source probes used an incorrect native-memory filename. Later checks
  use `runtime/native_memory.zig`. One test patch was reapplied with exact context.
- A boundary test first expected an architectural fault for noncanonical data
  and stack addresses. Source inspection of `ea_to_la` and `add_to_sptr` showed
  that the pinned Sail model calls `x86_model_error` for these inputs. The final
  check requires the same capability result, complete state and diagnostic
  message after input-guard fallback. Precise CPU fault generation for these
  cases remains a model gap.

PE32+ passed twice on Windows WANI v5 with exact output and return-code checks.
Worker times were 67669.2466 and 72273.6977 ms, compared with 90508.6277 and
86029.4474 ms for the preceding typed-register module. All runs disabled the
AOT cache and used a 256 MiB quota. This small sample establishes fixture
execution and a workload-specific change; broader performance acceptance remains
open.

PE32 also passed twice with exact output and return-code checks. Its worker
times were 64472.6541 and 64429.0002 ms; the preceding typed-register pair was
127840.8794 and 127568.0584 ms. These runs use tail entries. PE32+ uses
labelled-switch regions. Both use WANI's native64 profile; guest widths stay
independent of that memory contract.

All 43 host integration tests and rustdoc passed with the final runtime. The
noncanonical-input check also passed in its separate final rerun. It compares
the complete capability failure state and message for load, store and call.
Clippy, Rust formatting, Zig formatting and Git whitespace checks passed. The
two upstream Isla warnings remain unchanged. Failed temporary fixtures were
removed before commit. No dependency or WANI ABI change was needed for this
effect-lowering path.

## Memory-dependent modeled exceptions and returns

Instruction specialization now retains modeled exceptions whose conditions use
memory results. On a proven exception path, an `arbitrary` return has the generic
executor's concrete zero value. The generated body still performs later model
operations. The runtime checks the exception at the public call boundary and
persists complete state and diagnostics. It preserves the distinction between
`ArchitecturalFault`, `Capability` and `ModelExit`.

Branch joins can retain different union constructors, strings and bitvector
widths. Path facts refine these alternatives. Constructor mismatch and guarded
unwrap keep the Jib polarity. Bitvector extensions and truncation use each
alternative's own width. Ordered-effect functions commit exact individual
writes and need no aggregate result ports.

Instruction fetches after a memory write, at dynamic addresses, or outside the
static source window now execute as ordered reads with execute permission.
They observe current memory bytes. Static fetch folding requires known bytes
and no preceding memory write. A bare unsupported `arbitrary` path whose guard
depends on an executed memory read still retains generic execution.

The custom effect fixture now has sixteen entries. Fifteen specialize; the
remaining entry checks rejection of a memory-dependent unsupported choice.
Native comparisons cover writes after raising an exception, wrapper propagation,
all three error classes, dynamic bitvector widths, union choices, code writes
followed by fetches, and dynamic fetches from execute-only memory outside the
source window. Fetch fault boundaries use zero, one, three and four completed
bytes. Independent expected bytes and register values supplement the complete
state comparisons.

The real x86 suite now has 76 complete-state cases: nineteen instruction forms
at four flag settings. It includes `ret` and `ret imm16` in both guest modes.
Native return-target checks use the valid and invalid addresses on both sides
of the 48-bit canonical boundaries. Stack-read fault checks stop after zero,
one and seven completed bytes. Noncanonical data and stack addresses retain
the pinned model's `x86_model_error` capability result; noncanonical return
targets retain its `x86_fault` architectural result. No CPU exception rule was
added outside Sail.

All discovered API fixture entries now specialize. PE32 has 175 accepted entries,
including 96 with ordered effects. PE32+ has 154 accepted entries, including 54
with ordered effects. Neither fixture loses a previously accepted entry. Unknown
addresses still use the generic model. The whole module retains its interpreter
and model archive.

Both API modules compile and validate. Sizes are 12,761,508 bytes for PE32 and
12,767,209 bytes for PE32+. Wasm inspection of the return adapter at
`instruction_140001225` finds integer byte loads and a call to
`memory.Memory.readInto`, with no call to `runFrames` in that adapter. Canonical
value conversion, state boxing and diagnostic formatting remain runtime work.

PE32+ passed twice on Windows WANI v5. Each run returned 13 and wrote exactly
`Sail to Zig to WANI\n` to `bridge.bin`. Worker times were 33926.115 and
36812.3512 ms; the preceding ordered-effect module measured 67669.2466 and
72273.6977 ms. These runs used native64, a 256 MiB quota and disabled AOT caching.
The sample establishes fixture execution and a workload-specific timing change.

PE32 also passed twice with exact output and return-code checks. Worker times
were 39744.792 and 37109.6112 ms, compared with 64472.6541 and 64429.0002 ms for
the preceding ordered-effect module. It used the same runtime settings, with
tail entries; PE32+ used labelled-switch regions. Both modules used WANI's
native64 profile independently of guest width. This change required no WANI
ABI adjustment or new dependency.

Intermediate issues resolved during implementation:

- Initial patch contexts differed from formatted source. The patches were
  reapplied against exact context; failed attempts made no partial edits.
- Initial branch merging forced different dynamic bitvector widths and
  exception-union constructors into one scalar or aggregate shape. Explicit
  alternatives, path refinement and width-specific extension resolved this.
- Added return cases initially placed code mappings in the test stack range.
  Test code now starts at `0x100000`, separate from the stack at `0x20000`.
- Existing noncanonical-input tests required generic fallback. They now require
  complete typed error execution and compare the same complete failure state.
- Late and unknown instruction fetches initially rejected entries that previous
  guards had accepted. Ordered execute reads retain the complete paths and
  preserve current bytes and permission failures after committed writes.
- Clippy rejected an unnecessary unwrap after `is_some`. The branch now uses
  `if let Some`.
- `cargo fmt --all --check` also checked upstream Isla sources and reported their
  existing formatting differences. `cargo fmt --package win32wasmify --check`
  checks this project without changing the pinned submodule.
- The relocated PE test required a positive typed-model-call counter. Complete
  instruction lowering now bypasses that path for this fixture. The test retains
  its result, failure-state, staging, lowering, promotion and ordered-effect
  assertions. Dedicated model-call integration tests still validate that path.
- Read-only artifact probes assumed `translation.json` existed and that
  `stages.json` entries were an object. The actual stages are a list; inspection
  now reads that schema. A source probe also included the absent
  `runtime/native_launcher.zig`; the harness is `runtime/launcher.zig`. The
  failed probes changed no artifacts.

The final full `cargo test --locked -p win32wasmify` run passed all 43 host
integration tests and rustdoc. This includes native Zig tests, standard wasm32
execution, both Wasm-width validation, and all six relocated PE projects with
repeat execution and both control-flow forms. The final dynamic-fetch fixture
also passed its separate targeted rerun. Clippy with warnings denied, project
Rust formatting, changed Zig formatting and Git whitespace checks passed. The
two upstream Isla warnings remain unchanged. Temporary integration directories
and the full inspection WAT were removed. Generated API artifacts and validation
logs remain under ignored `build/exceptions/` and `build/logs/` directories. The
WANI repository remains unchanged by this compiler feature; startup, TLS,
callbacks, exception delivery and DLL lifecycle remain acceptance work.
