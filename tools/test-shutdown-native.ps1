param(
    [Parameter(Mandatory)][string]$FixtureSourceDirectory,
    [string]$WorkDirectory = (Join-Path $env:TEMP 'Win32Wasmify-shutdown-reference')
)
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
if (![IO.Path]::IsPathFullyQualified($WorkDirectory) -or $WorkDirectory.StartsWith('\\')) {
    throw 'The work directory must be Windows-local.'
}
$root = Join-Path $WorkDirectory ([guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $root | Out-Null
try {
    foreach ($width in @(32, 64)) {
        $directory = Join-Path $root "$width"
        New-Item -ItemType Directory -Path $directory | Out-Null
        foreach ($name in @('leaf', 'plugin')) {
            Copy-Item -LiteralPath (Join-Path $FixtureSourceDirectory "shutdown-$name$width.dll") -Destination (Join-Path $directory "shutdown-$name.dll")
        }
        foreach ($mode in @('return', 'exit')) {
            $executable = Join-Path $directory 'reference.exe'
            Copy-Item -LiteralPath (Join-Path $FixtureSourceDirectory "shutdown-$mode-log$width.exe") -Destination $executable
            $expected = if ($mode -eq 'return') {
                @(1110, 1210, 2110, 2210, 2130, 2230, 1130, 1230, 2201, 1201)
            } else {
                @(1110, 1210, 2110, 2210, 2100, 2201, 1100, 1201)
            }
            foreach ($iteration in @(0, 1)) {
                $start = [Diagnostics.ProcessStartInfo]::new($executable)
                $start.WorkingDirectory = $directory
                $start.UseShellExecute = $false
                $start.RedirectStandardOutput = $true
                $start.RedirectStandardError = $true
                $process = [Diagnostics.Process]::Start($start)
                try {
                    $output = $process.StandardOutput.ReadToEndAsync()
                    $diagnostic = $process.StandardError.ReadToEndAsync()
                    if (!$process.WaitForExit(30000)) { $process.Kill($true); throw 'Native shutdown reference timed out.' }
                    $events = @($output.GetAwaiter().GetResult() -split '\r?\n' | Where-Object { $_ -ne '' })
                    "NATIVE`t$width`t$mode`t$iteration`t$($process.ExitCode)`t$($events -join ',')"
                    $diagnostic.GetAwaiter().GetResult()
                    if ($process.ExitCode -ne 13) { throw "Native shutdown reference returned $($process.ExitCode)." }
                    if (($events -join ',') -cne ($expected -join ',')) { throw 'Native shutdown event order differs.' }
                } finally { $process.Dispose() }
            }
        }
    }
} finally { Remove-Item -LiteralPath $root -Recurse }
