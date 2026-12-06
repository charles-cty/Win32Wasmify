param(
    [Parameter(Mandatory)][string]$FixtureSourceDirectory,
    [switch]$Reentrant,
    [string]$WorkDirectory = (Join-Path $env:TEMP 'Win32Wasmify-dynamic-reference')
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
        foreach ($name in @('leaf', 'plugin', 'fail', 'error')) {
            Copy-Item -LiteralPath (Join-Path $FixtureSourceDirectory "dynamic-$name$width.dll") -Destination (Join-Path $directory "dynamic-$name.dll")
        }
        if ($Reentrant) {
            Copy-Item -LiteralPath (Join-Path $FixtureSourceDirectory "dynamic-nested$width.dll") -Destination (Join-Path $directory 'dynamic-nested.dll')
        }
        $executable = Join-Path $directory 'reference.exe'
        $name = if ($Reentrant) { "dynamic-reentrant-log$width.exe" } else { "dynamic-log$width.exe" }
        Copy-Item -LiteralPath (Join-Path $FixtureSourceDirectory $name) -Destination $executable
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
                if (!$process.WaitForExit(30000)) { $process.Kill($true); throw 'Native dynamic loader reference timed out.' }
                "NATIVE`t$width`t$iteration`t$($process.ExitCode)"
                $output.GetAwaiter().GetResult()
                $diagnostic.GetAwaiter().GetResult()
                if ($process.ExitCode -ne 13) { throw "Native dynamic loader reference returned $($process.ExitCode)." }
            } finally { $process.Dispose() }
        }
    }
} finally { Remove-Item -LiteralPath $root -Recurse }
