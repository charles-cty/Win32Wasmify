# Dynamic DLL lifecycle, 2026-12-06

The runtime module manager connects PE file mapping to LoadLibraryA/W,
FreeLibrary, current export tables, primary-thread TLS and guest callbacks.
The full project objective remains active. Secondary threads, SEH, broader
loader search policy and additional loader services remain acceptance work.

## Runtime behavior

Files supplied with `--runtime-dll NAME=PATH` are file resources. They are not
preloaded modules and contribute no discovered instruction addresses. Native
execution can also read DLL files from WANI's `input/` directory after Wasm
compilation. The file provider uses WANI file APIs. Guest DLL machine code
continues through Sail execution.

The manager maps the dependency graph before any initializer runs. An explicit
work queue discovers files; an explicit depth-first stack selects initialization
order. Cycles do not recurse through the Wasm call stack. Imports bind against
the current guest export tables. Binding and TLS index writes precede final
page protections. Primary-thread TLS slots use the established TEB vector;
dynamic blocks have separate mappings and are released on unload.

Load and unload transactions keep callback frames on the heap. A callback
returns to a loader-owned continuation, restores its suspended architecture and
continues the transaction. Guest memory writes stay visible. Nested loader
calls use the same executor. They do not require recovered function boundaries
or new handwritten x86 instruction semantics.

Static modules remain pinned. Dynamic modules retain explicit load references
and dependency edges. Reachability from pinned modules, load references and
active load transactions selects retained mappings. Initialization order selects
the reverse notification order. Imports used by an active detach callback remain
live while that callback calls FreeLibrary for a separate reference. A later
collection pass releases dependencies that become unreachable when it returns.
Forwarder queries record the visited loaded modules as dependencies.

File preparation restores LastError before guest initializers run. Subsequent
callback writes to the field remain visible on successful API return. Failed
initialization runs dynamic detach notifications, then returns zero and error
1114. It does not use the static-startup STATUS_DLL_INIT_FAILED outcome.

## Independent Windows reference

The C fixture has a main image, a leaf DLL and a plugin DLL. Both DLLs have
distinct TLS templates. Callbacks check their module base and template contents.
The plugin reads the leaf's initialized TLS. A failing variant returns false
from DllMain. Another variant changes LastError during attach and detach.
The native reference ran twice per width and returned 13 in all four runs.

Each event records a module tag, reason and whether lpReserved is nonzero.
The reference establishes these observable rules:

| Operation | Observed result |
| --- | --- |
| Missing file | Null handle, LastError 126 |
| First plugin load | Leaf TLS, leaf DllMain, plugin TLS, plugin DllMain |
| Second load through LoadLibraryW | Same handle, no new initialization |
| Release one of two references | Same loaded module, no detach |
| Release the final reference | Plugin TLS, plugin DllMain, leaf TLS, leaf DllMain |
| Plugin rejects DllMain attach | The failed plugin and initialized leaf both receive TLS and DllMain detach; LastError 1114 |
| FreeLibrary(null) | False, LastError 126 |
| DLL sets LastError on successful attach/detach | Callback values 0x13572468 and 0x24681357 remain visible |

The reentrant DLL also has TLS and imports the leaf. Its DllMain loads the plugin
and releases that explicit reference during detach. Immediately after that
nested FreeLibrary it calls its imported leaf function. The leaf must remain
initialized until the outer detach returns. Native execution passed twice per
width. Main checks the event sequence and all API results, then returns 13.

## Integration checks

The native Zig component test uses real PE export and import tables with their
optional entry and TLS directories disabled. It checks explicit acquisition,
shared dependency retention, distinct module placement, release and remapping,
pinned static modules, missing dependencies after a parent mapping, architecture
mismatch, truncated input and unresolved imports. A real two-DLL import cycle
checks that release collects an unreachable cycle. A valid executable image
reports Capability for its unsupported load mode. Failed preparation must leave
the original mapping count and registry unchanged. No initializer may run in
those failure cases. The test allocator checks ownership cleanup.

Portable execution uses real PE32 and PE32+ clients with runtime file resources.
The client checks TLS contents, callback order, two acquisitions of one module,
failed initialization cleanup, nested calls and LastError. The runner checks
empty Wasm imports and requires generic instruction execution for runtime DLL
code. Generated native64 projects use runtime input files with the same DLL
bytes.

The final native WANI modules use runtime input files and a 500000000000-unit
fuel budget. Both modules import 64-bit native-address memory, independently
of the PE machine width. Each run returned 13:

| PE width | Run | Compile ms | Worker ms |
| --- | --- | --- | --- |
| 32 | 0 | 2948.2225 | 6208.3312 |
| 32 | 1 | 2935.5893 | 6494.9582 |
| 64 | 0 | 3415.7966 | 6177.0223 |
| 64 | 1 | 3429.8319 | 6151.4629 |

Logs are `build/logs/wani-dynamic-final32.log` and
`build/logs/wani-dynamic-final64.log`. Clippy with `-D warnings`, Rust formatting,
Zig formatting and `git diff --check` passed. The pinned Isla dependency still
emits its existing parentheses and lifetime-style warnings.

## Reproduction

```sh
zig build fixtures
cargo test --locked -p win32wasmify --test loader_runtime_integration
```

For native reference execution, copy `tools/test-dynamic-native.ps1` into a
Windows-local work directory and pass `-FixtureSourceDirectory` for the boundary
copy. `-Reentrant` selects the shared-dependency reentrant case. Each width has
its own Windows-local directory, and each case runs twice.

## Current capability boundaries

Module names use ASCII basenames with case-insensitive lookup and the default
`.dll` extension. Full paths, Windows code-page conversion, LoadLibraryEx flags,
EXE loading, delayed imports, CLR initialization and nonzero TLS SizeOfZeroFill
need more implementation. These valid unsupported features report capability
errors. A forwarder to a module that is not loaded also needs an asynchronous
loader transaction. Reloading a module while its detach callback is active and
complex failed reentrant initialization dependencies remain outside the tested
profile. The current thread has 512 TLS slots for PE32+ or 1024 for PE32.
Native placement avoids the Wasm linear window and known CPU mappings. A
collision with another SDK allocation currently reports Capability instead of
retrying another base. Shutdown notifications for DLLs left loaded at entry
return are implemented but need a separate native reference and acceptance test.

## Intermediate issues

The first tiny reentrant reference DLL was rejected by Windows LoadLibrary with
error 225 before DllMain ran. The client then reached its intentional UD2 check
and exited with STATUS_ILLEGAL_INSTRUCTION. The earliest logging placed the
check before the result print; logging the failed operation and adding an
unhandled-exception diagnostic exposed the loader error. One 32-bit DLL file
was also later absent and was rebuilt. The cause of that deletion was not
established. The affected command was:

```sh
pwsh.exe -WorkingDirectory 'C:\Temp' -File 'C:\Temp\Win32Wasmify\integration\test-dynamic-native.ps1' -FixtureSourceDirectory "$fixture_source"
```

The final reentrant test reuses the ordinary TLS plugin and adds the shared-leaf
retention check. Windows accepted that DLL and all four native runs passed.
The earlier tiny DLL source was removed. No Windows security settings changed.

The first Zig build rejected a local `dependency` that shadowed the manager
method of the same name. The local is now `target_id`. The failing command was
`zig build --build-file build/dynamic/portable32/build.zig`. An initial source
patch also used an outdated test initializer and was reapplied to its actual
fields. Inspection first named absent `tests/runtime/pe-loader.zig`; the actual
entry source is `tests/runtime/pe-loader-main.zig`.

The default native runner budget of 50000000000 fuel units ended the first
dynamic PE32 run with `all fuel consumed by WebAssembly`. An explicit
500000000000-unit budget passed the same workload twice. The runner now accepts
`-Fuel`; its default is unchanged. The original failing invocation was:

```sh
pwsh.exe -WorkingDirectory 'C:\Temp' -File 'C:\Temp\Win32Wasmify\integration\test-wani.ps1' -Runtime 'C:\Temp\Win32Wasmify\wani-v5\build\wani.exe' -SourceModule "$module_source" -InputSourceDirectory "$input_source" -ExpectedExitCode 13 -TimeoutMs 120000
```

Inspection also used the absent `runtime/memory-native64.zig` and
`WANI/wit/wani-v5.wit` paths. The native memory source is
`runtime/native_memory.zig`; the WANI import declarations are in
`WANI/src/common/guest_abi.h`. Documentation patches with stale line context
failed atomically and were reapplied against the current text.
Further inspection used absent `tests/runtime/run-startup.mjs` and
`WANI/src/host/guest_vm.cpp/.h`; the existing lifecycle runner is
`tests/runtime/run-dll.mjs`, and the Windows VM implementation is
`WANI/src/host/windows/vm.cpp/.hpp`.
The generated `profile.zig` also lives in each output directory, not under
`runtime/`. No release translator executable was present in `target/release`;
the checks use the existing debug build.
