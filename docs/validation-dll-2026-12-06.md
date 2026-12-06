# Static DLL loading and lifecycle validation, 2026-12-06

`emit-pe` accepts repeated `--dll NAME=PATH` options. The supplied names are the
names used by PE imports. The loader loads reachable dependencies, resolves
names, ordinals and export forwarders, and writes all IATs after complete
resolution. Supplied images take precedence over the SDK catalog. A missing
symbol reports a domain error without partially changing another module's IAT.

DLLs use preferred addresses when free. A conflicting preferred range receives
an aligned relocation. Mixed ISA widths, explicit overlapping ranges and
duplicate supplied identities report errors. Limits are 256 supplied DLLs and
512 MiB of image bytes. Forwarding chains accept at most 256 lookup steps;
tests distinguish exactly 256 from 257 steps. Loaded images share the model, generated dispatch and
primary-thread environment. Static TLS templates have separate indices and
aligned blocks in the shared slot array. All indices are written before any
callback runs.

## Native Windows evidence

The fixture has an executable, `branch.dll` and `leaf.dll`. Both the executable
and branch import leaf, so the graph has a shared dependency. Both DLLs request
the same preferred range. Their TLS templates contain different asymmetric
values. Branch attach checks that leaf is initialized and that their indices
and TLS values differ. Imported functions keep executing through the Sail
model; the compiler adds no x86 instruction rules.

A logging leaf variant appends one byte for each lifecycle operation. The native
Windows binaries and translated WANI binaries use the same fixture sources.
The operations are:

| Byte | Operation |
| --- | --- |
| 1 | Leaf TLS process attach |
| 2 | Leaf DllMain process attach |
| 3 | Branch TLS process attach |
| 4 | Branch DllMain process attach |
| 6 | Executable entry after checking both dependencies |
| 5 | Branch TLS detach |
| 7 | Branch DllMain detach |
| 8 | Leaf TLS detach |
| 9 | Leaf DllMain detach |

Direct Windows execution established these different outcomes:

| Trigger | Exit value | Event bytes |
| --- | --- | --- |
| PE32 executable entry returns | 13 | `12346578979` |
| PE32+ executable entry returns | 13 | `12346578979` |
| PE32+ entry calls ExitProcess | 13 | `123465789` |
| Branch rejects static process attach | `0xc0000142` | `1234` |

Returning from a raw EXE entry ends its thread. DLL thread-detach TLS callbacks
and DllMain run first, in reverse initialization order. Subsequent process
detach calls DllMain without repeating those DLL TLS callbacks. Explicit
ExitProcess runs process-detach TLS callbacks and DllMain. A static attach
rejection ends process startup with STATUS_DLL_INIT_FAILED. It does not follow
dynamic LoadLibrary failure cleanup.

A separate native executable TLS probe recorded `ABRab` for entry return and
`ABEab` for explicit ExitProcess. `A/B` identify attach callbacks, `R/E` identify
the entry path, and `a/b` identify process-detach callbacks. Executable TLS
process detach therefore remains present on both paths. This differs from the
DLL TLS callback lifetime on main-thread return.

## Translator checks

The loader integration tests check shared initialization order, relocation,
IAT addresses, distinct TLS slots, template bytes and alignment. Error cases
cover missing dependencies, mixed widths, duplicate identities, explicit
overlap, unresolved imports and forwarding cycles. Services that require the SDK
resolve only when enabled. Portable loader services also resolve in standard32.
A supplied library is never silently replaced by a catalog
entry.

The native profile also checks WANI's reserved low allocation range. A PE32 DLL
preferred at `0x10000000` must relocate before mapping. The loader selects a
free range from 1 GiB, checks the 4 GiB guest boundary, and rejects an explicitly
requested overlap. Standard software mappings keep their separate address
contract.

Generated standard wasm32 runs both guest widths with normal thread/process
detach and a PE32+ static attach rejection. Both control-flow forms are checked
for PE32. Every instance runs twice. Success checks the guest result, zero
translator failure, four TLS callbacks and six DllMain calls. Static attach
rejection checks the exact `0xc0000142` result and loader-status export, zero
translator failure, two callbacks and two DllMain calls. It never calls the
executable entry. Existing single-image TLS checks retain four executable TLS
callbacks on normal return.

## Windows WANI checks

Both guest widths compile and validate for WANI native64, with PE32 tail entries
and PE32+ labelled-switch regions. The API fixture calls ExitProcess from the
entry and appends `123465789` to `lifecycle.bin`. Runs use the Windows-local WANI
v5 runtime, a 256 MiB quota, a 360-second timeout and disabled AOT caching.

PE32+ passed twice with exact output and exit-code checks. Worker times were
132391.4762 and 123514.4893 ms. These measurements describe this file-logging
lifecycle workload, which performs repeated create, append and close calls.

The corrected native PE32 module also passed twice with exactly `123465789`
and exit value 13. Worker times were 207102.7994 and 189387.1028 ms. Its three
image bases are `0x40000000`, `0x40020000` and `0x40010000`; the guest stack is
at `0x20000000`. All image ranges avoid WANI's low allocation window.

The PE32+ static attach-rejection module also passed twice, returning
`3221225794` (`0xc0000142`) and writing exactly `1234`. Worker times were
59327.587 and 60400.7312 ms. Its output agrees with direct Windows process
startup failure, including the absence of later detach records.

| Module | Bytes | Accepted / residual instruction entries |
| --- | ---: | --- |
| PE32 native64 | 14775868 | 331 / 134 |
| PE32+ native64 | 15192435 | 325 / 91 |
| PE32+ static attach failure | 15174684 | 324 / 91 |

Residual entries keep the generic Sail executor. Function discovery and complete
instruction lowering remain optimizations; the new loader does not require all
instruction entries to specialize.

## Final checks

All 54 currently registered host integration tests have passing execution
evidence. The final full-suite run passed the runtime, relocated PE, DLL and
model checks, then stopped on the old low-base TLS rejection fixture described
below. After correcting that fixture, the complete startup test binary and the
remaining state-lowering binary passed. The final forwarding-depth and loader
tests also passed. Test names were checked against Cargo's current test list;
none remain unverified. Rustdoc passed separately.

Clippy with warnings denied, project Rust formatting, changed Zig formatting
and Git whitespace checks passed. The two upstream Isla warnings remain
unchanged. Temporary diagnostic sources, binaries and failed integration
directories were removed. Validated modules remain under ignored `build/dll/`,
and test logs remain under `build/logs/`. Existing global toolchains were used;
no dependency or opam switch was installed.

## Intermediate issues and corrections

- The first initialization code borrowed a temporary empty hint set across a
  conditional expression. A named hint set now has the required lifetime.
- Clippy rejected `drop` on a closure used to write startup pointers. Normal
  lexical borrowing suffices; the explicit drop was removed.
  It also rejected an unnecessary lazy fallback for a preferred address; that
  choice now uses `unwrap_or`.
- A Zig local called `process` shadowed the lifecycle function. It now uses
  `process_identity`. Two already-running emitters retained the earlier source;
  their failed integration directories were removed after termination.
- Initial relocation tests tried to relocate executables with no relocation
  directory. The final test relocates the two colliding TLS DLLs. A separate
  forwarded-export test also uses a relocatable TLS DLL for its second mapping.
- The first native lifecycle fixture assumed only process detach. It reached
  its deliberate `ud2` assertion on DLL thread detach after a raw entry return.
  A diagnostic build recorded the complete sequence without those assumptions.
  The final fixture checks thread and process notifications separately.
- The initial static attach rejection used WINE's rollback behavior as a
  reference. Native Windows recorded only `1234` and exited with `0xc0000142`.
  The translator now preserves that static-startup outcome.
- A later standalone executable probe confirmed that executable TLS callbacks
  still receive process detach after a raw entry return. The runtime keeps
  those callbacks while avoiding repeated DLL TLS detach notifications.
- Reading the live output with `[IO.File]::ReadAllText($path)` failed while the
  guest held a write handle. The read-only progress probe uses `FileShare.ReadWrite`.
  This did not affect the guest run or final output checks.
- The first native PE32 module kept a DLL at its default `0x10000000` base,
  inside WANI's reserved Wasm allocation range. The runtime rejected the mapping.
  Native module placement now excludes that range; a separate loader regression
  covers both automatic relocation and explicit-address rejection.
  A diagnostic build returned the saved native allocation status on failure.
  Two Windows runs returned `0xc0000018` (conflicting addresses), confirming the
  boundary failure before guest lifecycle execution.
- The existing nonzero-TLS-zero-fill rejection test passed a PE32 image at its
  low preferred base to native64. The new address contract rejected that base
  first. The test now uses the CLI's 1 GiB native PE32 placement and reaches the
  intended TLS capability check.

The original PowerShell expression for the sharing error was:

```powershell
[IO.File]::ReadAllText($path)
```

Dynamic LoadLibrary/FreeLibrary, secondary PE threads, loader-lock re-entry,
complete loader records in the PEB, exception delivery and nonzero TLS
SizeOfZeroFill remain acceptance work. WANI's existing SDK and native-address
runtime were sufficient for this change; its repository was not modified.
