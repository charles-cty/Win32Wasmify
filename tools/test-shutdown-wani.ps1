param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$ArtifactSourceDirectory
)
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
foreach ($width in @(32, 64)) {
    foreach ($mode in @('return', 'exit')) {
        $directory = Join-Path $ArtifactSourceDirectory "native-$mode$width"
        $events = if ($mode -eq 'return') {
            @(1110, 1210, 2110, 2210, 2130, 2230, 1130, 1230, 2201, 1201)
        } else {
            @(1110, 1210, 2110, 2210, 2100, 2201, 1100, 1201)
        }
        $expected = ($events -join "`n") + "`n"
        "CASE`t$width`t$mode"
        & (Join-Path $PSScriptRoot 'test-wani.ps1') -Runtime $Runtime `
            -SourceModule (Join-Path $directory 'zig-out/bin/program.wasm') `
            -InputSourceDirectory (Join-Path $directory 'input') `
            -ExpectedExitCode 13 -ExpectedFile 'shutdown.bin' -ExpectedText $expected `
            -Fuel 500000000000 -TimeoutMs 120000
    }
}
