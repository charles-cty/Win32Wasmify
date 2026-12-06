# Runtime DLL shutdown, 2026-12-06

This check leaves a plugin and its imported leaf loaded when the executable
ends. Both DLLs have static TLS templates, TLS callbacks and DllMain entries.
The plugin reads the leaf's initialized TLS during active-thread callbacks.
An exported recorder in the executable checks every event in order.

## Distinguishing cases

Returning from the executable entry ends the main thread. An explicit
ExitProcess call terminates the process with that thread still active. The
checks distinguish the paths by their callback reasons, callback count and
DllMain reserved argument. Reusing one path for both gives different results.

The original native Windows binaries establish these sequences. Each width and
mode ran twice, with exit code 13 in all eight cases. The recorder writes the
events before checking them; the PowerShell runner independently compares the
complete output sequence.

| Mode | Events after the common attach sequence |
| --- | --- |
| Entry returns | Plugin TLS thread-detach, plugin DllMain thread-detach, leaf TLS thread-detach, leaf DllMain thread-detach, plugin DllMain process-detach, leaf DllMain process-detach |
| ExitProcess | Plugin TLS process-detach, plugin DllMain process-detach, leaf TLS process-detach, leaf DllMain process-detach |

TLS callbacks receive a null reserved argument. DllMain process-detach receives
a nonnull reserved argument. Entry-return process detach does not repeat TLS
callbacks after thread detach. Each DLL has a distinct template and the plugin
checks that the dependency remains usable during its active-thread callbacks.

Event encoding is `tag * 100 + reason * 10 + (reserved != 0)`:

```text
Attach: 1110,1210,2110,2210
Return: 2130,2230,1130,1230,2201,1201
Exit:   2100,2201,1100,1201
```

Native reference output is in `build/logs/shutdown-native-reference.log`.

Portable Wasm checks use the same C fixtures without file APIs. They require
four TLS callback calls for each path, plus six DllMain calls for entry return
or four for ExitProcess, including attach. Native WANI fixtures write each
event to `output/shutdown.bin`. The Windows runner checks the complete file
after execution and removes it before the second run. This detects missing
final notifications even when the executable has already produced exit code 13.

## Reproduction

```sh
zig build fixtures
cargo test --locked -p win32wasmify --test loader_shutdown_integration
```

Copy `tools/test-shutdown-native.ps1` into a Windows-local directory. Pass the
fixture directory with `-FixtureSourceDirectory` for the boundary copy. The
runner uses separate Windows-local cases for both widths and modes.

After the integration test builds native projects, copy
`tools/test-shutdown-wani.ps1` and `tools/test-wani.ps1` into the same
Windows-local directory. Run the former with `-Runtime` and
`-ArtifactSourceDirectory` pointing to `build/shutdown` for the boundary copies.
It runs all four generated modules twice and checks their complete event files.

## Intermediate issue

The first fixture read its TLS block unconditionally in DllMain. On native
Windows, entry-return execution completed thread detach and then faulted with
STATUS_ACCESS_VIOLATION before recording process detach. The ended thread's TLS
was no longer available. The fixture now checks TLS only while the thread is
active. No production behavior was inferred from that invalid read. After this
correction, all eight native runs passed. The original failing command was:

```sh
pwsh.exe -WorkingDirectory 'C:\Temp' -CommandWithArgs 'Copy-Item -LiteralPath $args[0] -Destination "C:\Temp\Win32Wasmify\integration\test-shutdown-native.ps1"; & "C:\Temp\Win32Wasmify\integration\test-shutdown-native.ps1" -FixtureSourceDirectory $args[1]' "$script_source" "$fixture_source"
```
