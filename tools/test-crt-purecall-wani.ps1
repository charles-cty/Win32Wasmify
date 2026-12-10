param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$Model,
    [Parameter(Mandatory)][string]$ApplicationsDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [string]$ZigDirectory,
    [string]$OptimizerDirectory,
    [int[]]$Widths = @(32,64)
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
    foreach ($mode in @(0,1,2,3)) {
        $work = Join-Path $WorkDirectory "$width-$mode"
        New-Item -ItemType Directory -Force $work | Out-Null
        $expected = switch ($mode) { 0 {13}; 3 {17}; default {-1073740791} }
        $expectedText = if ($mode -eq 2) { 'H' } else { '' }
        foreach ($iteration in @(0,1)) {
            $start = [Diagnostics.ProcessStartInfo]::new($Runtime)
            $start.UseShellExecute = $false
            $start.WorkingDirectory = $work
            $start.RedirectStandardOutput = $true
            $start.RedirectStandardError = $true
            $arguments = @('run', (Join-Path $ApplicationsDirectory "crt-purecall$width.wasm"),
                '--mount','C:\',$work,'--cwd','C:\','--memory-mib','256','--gas','50000000000',
                '--timeout-ms','300000','--cache','off','--translator',$Translator,
                '--translation-model',$Model,'--translation-cache',(Join-Path $work 'code-cache'),
                '--env',"CRT_PURECALL_MODE=$mode")
            foreach ($argument in $arguments) { $start.ArgumentList.Add($argument) }
            $process = [Diagnostics.Process]::Start($start)
            try {
                $output = $process.StandardOutput.ReadToEndAsync()
                $errors = $process.StandardError.ReadToEndAsync()
                if (!$process.WaitForExit(320000)) { $process.Kill($true); throw 'Purecall fixture timed out.' }
                $text = $output.GetAwaiter().GetResult()
                $errorText = $errors.GetAwaiter().GetResult()
                if ($process.ExitCode -ne $expected -or $text -cne $expectedText -or $errorText) {
                    throw "Purecall $width mode $mode returned $($process.ExitCode), stdout '$text', stderr '$errorText'."
                }
                "CRT_PURECALL`t$width`t$mode`t$iteration`t$($process.ExitCode)"
            } finally { $process.Dispose() }
        }
    }
}
