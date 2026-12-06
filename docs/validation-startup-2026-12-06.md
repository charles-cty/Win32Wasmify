# PE primary-thread and TLS validation, 2026-12-06

The generated loader now prepares a guest-width TEB prefix, the PEB image-base
field, static TLS storage, its module index and its module-slot array. PE32 uses
FS and PE32+ uses GS. Model state supplies these segment bases; no instruction
semantics were added outside Sail. The thread memory layout stays independent
of the Wasm address width.

TLS callbacks execute through guest machine code before entry and during normal
process detach. Callback targets come from current guest memory before each
call. An earlier callback can replace a later one. Guest arguments, shadow
space, stack cleanup and returns use the Windows machine calling convention.
One execution budget covers all loader calls. Entry `ExitProcess` is captured
so the loader can run detach and preserve the requested 32-bit result.

## Independent checks

The `tests/pe/tls.c` fixture builds with `zig cc` as PE32 and PE32+, with and
without system imports. All four executables ran directly on Windows and
returned 13. They check the TLS template, zero-initialized template tail, declared
alignment, index initialization, callback arguments and order, live callback
replacement, TEB self pointer and stack bounds, and the PEB image-base field.
The API variants also check process and thread identity, direct and API
LastError access, error reporting after an invalid handle close, and process
exit. All tests use Windows-local copies and current directories.

The Rust/Sail execution test runs both guest widths at lower and higher load
bases. PE32+ uses thread memory above 4 GiB. It compares the callback target
actually read after replacement, the result, stack cleanup and modified TLS
bytes. Native layout and argument checks therefore have a separate Windows
baseline. Boundary tests cover maximum TLS alignment, an unaligned thread base,
reserved alignment, address overflow, the PE32 4 GiB edge and resource limits.

The generated standard wasm32 fixture runs twice per instance, checks exactly
four completed callbacks, and exercises both labelled-switch regions and tail
entries. Additional stack-reserve inputs of `0x10001` and `0x1ffff` both round
up to `0x20000`; the complete callback sequence passes with those stacks.

The full host suite passed all 47 integration tests and rustdoc. This includes
native Zig, standard wasm32 execution, both freestanding Wasm widths and the
six relocated PE projects. The stack-rounding test and added alignment case
also passed their later targeted runs. Clippy with warnings denied, project
Rust formatting, changed Zig formatting and Git whitespace checks passed.
The two upstream Isla lifetime warnings remain unchanged.

## Joint WANI changes

WANI commits `4fcef96` and `5c48a88` expose thread-local selection of caller-owned
LastError storage and route WINE internal error accesses through that selection.
The launcher binds the PE TEB's DWORD field and restores the prior selection
before releasing guest memory. WANI's SDK TEB and Wasm TLS retain their own
storage.

Both global SDK widths were rebuilt. The extended WANI `tests/sdk-entry.c`
ran twice for each width on the Windows WANI v5 runtime. All four runs returned
zero. Checks cover nested selection, direct field writes, SDK writes, default
TEB preservation, invalid-handle API errors and child-thread independence.
The WINE source submodule remains unchanged; the SDK build applies its patch
to staged headers.

Both translated API fixtures compile and validate for WANI native64. PE32 uses
tail entries and PE32+ uses labelled-switch regions. The generated module sizes
are 13,074,783 bytes and 13,326,026 bytes respectively. Both include the full
generic model archive. Runtime runs disable AOT caching and use a 256 MiB quota.

| Guest | Worker time, ms | Result |
| --- | --- | --- |
| PE32 | 18370.2823 / 18340.7208 | Both returned 13 |
| PE32+ | 16450.8635 / 16384.3596 | Both returned 13 |

These measurements establish execution of the new TLS/API fixture. Its workload
differs from the earlier file-I/O fixture and requires separate performance
comparisons.

## Limits retained explicitly

The initial fixture used an eight-byte TLS template and nonzero
`SizeOfZeroFill=19`. The pinned WINE loader zeroes that added range, but direct
Windows execution did not satisfy the same checks. Diagnostic variants isolated
the failure to the added bytes. The final Windows comparison fixture places its
nineteen zero bytes inside the TLS template. The translator rejects nonzero
`SizeOfZeroFill` before generating a project, with a specific capability error.
The metadata parser and bounded storage constructor retain the field. Matching
native Windows behavior for this field remains required work.

This record covers one executable and one PE execution thread. Multiple-module
TLS, secondary PE threads, DLL attach and detach, full process parameters,
general API callbacks, exception dispatch and exit initiated inside loader
callbacks remain open. The initial TEB/PEB fields establish the tested profile;
they do not establish complete Windows process startup.

## Intermediate issues resolved

- Initial probes named absent `guest/internal.h` and `tests/fixtures`; the actual
  interfaces are under WANI `guest/` and this project's `tests/pe/`.
- Several patches used pre-formatting context. They were reapplied against the
  current source. Failed patch attempts changed no files.
- A Zig `defer if (...) _ = ...` expression was invalid. A defer block now
  restores the previous LastError selection. The failed generated fixture was
  removed after its process stopped.
- The first Windows fixture assumed that its TLS index must be zero. Native
  Windows can assign another slot. It now checks that the sentinel was replaced
  and indexes the supplied slot array. The generated single-module profile
  still uses slot zero.
- The nonzero `SizeOfZeroFill` mismatch above was found by direct Windows
  execution. It remains an explicit capability limit instead of an unverified
  startup rule.
- The native-profile import assertion expected three VM imports. Process and
  thread ID initialization adds two imports; the test checks all five names.
- The first WANI runs reached the fixture's architectural `ud2` check after
  `CloseHandle`. Temporary diagnostic modules identified the guest PC and
  isolated WINE's inline LastError accesses. The SDK header patch and dedicated
  invalid-handle regression address that path.
- The first diagnostic module was copied while its rebuild still ran. A later
  run waited for the build handle and used a distinct artifact name.
- A documentation commit initially retained an extra EOF blank line because a
  shell command continued after `git diff --check`. The commit was amended;
  later mutation command sequences use `set -e` so a failed check stops them.

The original shell command for that sequencing error was:

```sh
git diff --check; git add guest/error.c guest/wani-sdk.h tests/sdk-entry.c docs/win32-sdk.md docs/verification.md; git commit -m 'feat(sdk): support caller-owned last-error storage'
```

No tool, dependency or opam switch was installed. Generated artifacts and logs
remain under ignored `build/startup/` and `build/logs/`. Temporary diagnostic
sources and failed integration directories were removed before commit.
