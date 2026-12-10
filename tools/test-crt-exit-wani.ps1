param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$Model,
    [Parameter(Mandatory)][string]$ApplicationsDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [string]$ZigDirectory,
    [string]$LinkerDirectory,
    [string]$OptimizerDirectory,
    [int[]]$Widths = @(32,64),
    [string[]]$Modes = @('return','exit','quick','immediate','duplicate')
)
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandArgumentPassing = 'Standard'
$PSNativeCommandUseErrorActionPreference = $true
foreach ($path in @($Runtime, $Translator, $Model, $ApplicationsDirectory, $WorkDirectory)) {
    if (![IO.Path]::IsPathFullyQualified($path) -or $path.StartsWith('\')) {
        throw 'Test inputs and working directories must be Windows-local absolute paths.'
    }
}
foreach ($directory in @($ZigDirectory, $LinkerDirectory, $OptimizerDirectory)) {
    if ($directory) { $env:PATH = "$directory;$env:PATH" }
}
New-Item -ItemType Directory -Force $WorkDirectory | Out-Null
Set-Location -LiteralPath $WorkDirectory
[Environment]::CurrentDirectory = $WorkDirectory
foreach ($width in $Widths) {
    foreach ($mode in $Modes) {
        $name = "crt-$mode$width"
        $application = Join-Path $ApplicationsDirectory "$name.wasm"
        $work = Join-Path $WorkDirectory $name
        New-Item -ItemType Directory -Force $work | Out-Null
        $expected = switch ($mode) { 'return' { '' } 'exit' { '1TBLA' } 'quick' { '1QLP' } default { '1' } }
        if ($width -eq 64) {
            $expected = switch ($mode) { 'return' { '' } 'exit' { '1TBLATZY' } 'quick' { '1QLPZ' } 'immediate' { '1Z' } default { '1' } }
        }
        $expectedCode = if ($mode -eq 'duplicate') { -1073740791 } else { 13 }
        foreach ($iteration in @(0,1)) {
            $start = [Diagnostics.ProcessStartInfo]::new($Runtime)
            $start.UseShellExecute = $false
            $start.WorkingDirectory = $work
            $start.RedirectStandardOutput = $true
            $start.RedirectStandardError = $true
            $arguments = @('run', $application, '--mount', 'C:\', $work, '--cwd', 'C:\',
                '--memory-mib', '256', '--gas', '50000000000', '--timeout-ms', '300000', '--cache', 'off',
                '--translator', $Translator, '--translation-model', $Model,
                '--translation-cache', (Join-Path $work 'code-cache'))
            foreach ($argument in $arguments) { $start.ArgumentList.Add($argument) }
            $process = [Diagnostics.Process]::Start($start)
            try {
                $output = $process.StandardOutput.ReadToEndAsync()
                $errors = $process.StandardError.ReadToEndAsync()
                if (!$process.WaitForExit(320000)) { $process.Kill($true); throw "$name timed out." }
                $text = $output.GetAwaiter().GetResult()
                $errorText = $errors.GetAwaiter().GetResult()
                if ($process.ExitCode -ne $expectedCode -or $text -cne $expected -or $errorText) {
                    throw "$name returned $($process.ExitCode), stdout '$text', stderr '$errorText'."
                }
                "CRT_EXIT`t$name`t$iteration`t$($process.ExitCode)`t$text"
            } finally { $process.Dispose() }
        }
    }
}
