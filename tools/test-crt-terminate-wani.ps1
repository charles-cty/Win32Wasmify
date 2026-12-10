param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$Model,
    [Parameter(Mandatory)][string]$ApplicationsDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [string]$ZigDirectory,
    [string]$OptimizerDirectory,
    [int[]]$Widths = @(32,64),
    [switch]$Msvcrt,
    [switch]$Fault,
    [int[]]$Modes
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
foreach ($directory in @($ZigDirectory, $OptimizerDirectory)) {
    if ($directory) { $env:PATH = "$directory;$env:PATH" }
}
New-Item -ItemType Directory -Force $WorkDirectory | Out-Null
Set-Location -LiteralPath $WorkDirectory
[Environment]::CurrentDirectory = $WorkDirectory
foreach ($width in $Widths) {
    if ($Msvcrt -and $Fault) { throw 'Select one termination fixture.' }
    $prefix = if ($Fault) { 'crt-terminate-fault' } elseif ($Msvcrt) { 'crt-msvcrt-terminate' } else { 'crt-terminate' }
    $modeLimit = if ($Fault) { 1 } elseif ($Msvcrt) { 6 } else { 21 }
    $modeVariable = if ($Fault) { 'CRT_TERMINATE_FAULT' } elseif ($Msvcrt) { 'CRT_MSVCRT_TERMINATE_MODE' } else { 'CRT_TERMINATE_MODE' }
    $selectedModes = if ($Modes) { $Modes } else { 0..$modeLimit }
    foreach ($mode in $selectedModes) {
        if ($mode -lt 0 -or $mode -gt $modeLimit) { throw 'Invalid termination fixture mode.' }
        $work = Join-Path $WorkDirectory "$prefix-$width-$mode"
        New-Item -ItemType Directory -Force $work | Out-Null
        $expected = switch ($mode) { 0 {13}; 3 {17}; 7 {3}; 8 {3}; 9 {17}; 10 {17}; 12 {13}; 13 {13}; 14 {13}; 15 {3}; 16 {3}; 17 {17}; 18 {13}; 19 {17}; 20 {3}; 21 {13}; default {-1073740791} }
        $expectedText = switch ($mode) { 2 {'H'}; 3 {'E'}; 6 {'S'}; 8 {'S'}; 9 {'HE'}; 10 {'E'}; 15 {'S'}; 17 {'E'}; 19 {'E'}; 20 {'H'}; default {''} }
        if ($Msvcrt) {
            $expected = switch ($mode) { 0 {13}; 3 {17}; 4 {17}; 6 {13}; default {3} }
            $expectedText = switch ($mode) { 2 {'H'}; 3 {'E'}; 4 {'HE'}; default {''} }
        }
        if ($Fault) { $expected = 3; $expectedText = '' }
        foreach ($iteration in @(0,1)) {
            $start = [Diagnostics.ProcessStartInfo]::new($Runtime)
            $start.UseShellExecute = $false
            $start.WorkingDirectory = $work
            $start.RedirectStandardOutput = $true
            $start.RedirectStandardError = $true
            $arguments = @('run', (Join-Path $ApplicationsDirectory "$prefix$width.wasm"),
                '--mount','C:\',$work,'--cwd','C:\','--memory-mib','256','--gas','50000000000',
                '--timeout-ms','300000','--cache','off','--translator',$Translator,
                '--translation-model',$Model,'--translation-cache',(Join-Path $work 'code-cache'),
                '--env',"$modeVariable=$mode")
            foreach ($argument in $arguments) { $start.ArgumentList.Add($argument) }
            $process = [Diagnostics.Process]::Start($start)
            try {
                $output = $process.StandardOutput.ReadToEndAsync()
                $errors = $process.StandardError.ReadToEndAsync()
                if (!$process.WaitForExit(320000)) { $process.Kill($true); throw 'Termination fixture timed out.' }
                $text = $output.GetAwaiter().GetResult()
                $errorText = $errors.GetAwaiter().GetResult()
                if ($process.ExitCode -ne $expected -or $text -cne $expectedText -or $errorText) {
                    throw "Termination $width mode $mode returned $($process.ExitCode), stdout '$text', stderr '$errorText'."
                }
                "CRT_TERMINATE`t$width`t$mode`t$iteration`t$($process.ExitCode)"
            } finally { $process.Dispose() }
        }
    }
}
