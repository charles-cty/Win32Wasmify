param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$Model,
    [Parameter(Mandatory)][string]$ApplicationsDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [string]$ZigDirectory,
    [string]$OptimizerDirectory,
    [ValidateRange(1, [long]::MaxValue)][ulong]$Fuel = 500000000000,
    [int[]]$Widths = @(32,64)
)
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandArgumentPassing = 'Standard'
$PSNativeCommandUseErrorActionPreference = $true
foreach ($path in @($Runtime,$Translator,$Model,$ApplicationsDirectory,$WorkDirectory)) {
    if (![IO.Path]::IsPathFullyQualified($path) -or $path.StartsWith('\')) {
        throw 'Test paths must be Windows-local absolute paths.'
    }
}
foreach ($directory in @($ZigDirectory,$OptimizerDirectory)) {
    if ($directory) { $env:PATH = "$directory;$env:PATH" }
}
New-Item -ItemType Directory -Force $WorkDirectory | Out-Null
Set-Location -LiteralPath $WorkDirectory
[Environment]::CurrentDirectory = $WorkDirectory
foreach ($width in $Widths) {
    foreach ($mode in 0..3) {
        $work = Join-Path $WorkDirectory "$width-$mode"
        New-Item -ItemType Directory -Force $work | Out-Null
        $expected = if ($mode -eq 1) { -1073740791 } else { 13 }
        foreach ($iteration in @(0,1)) {
            $start = [Diagnostics.ProcessStartInfo]::new($Runtime)
            $start.UseShellExecute = $false
            $start.WorkingDirectory = $work
            $start.RedirectStandardOutput = $true
            $start.RedirectStandardError = $true
            $arguments = @('run',(Join-Path $ApplicationsDirectory "crt-compare$width.wasm"),
                '--mount','C:\',$work,'--cwd','C:\','--memory-mib','256','--gas',"$Fuel",
                '--timeout-ms','300000','--cache','off','--translator',$Translator,
                '--translation-model',$Model,'--translation-cache',(Join-Path $work 'code-cache'),
                '--env',"CRT_COMPARE_MODE=$mode")
            foreach ($argument in $arguments) { $start.ArgumentList.Add($argument) }
            $process = [Diagnostics.Process]::Start($start)
            try {
                $output = $process.StandardOutput.ReadToEndAsync()
                $errors = $process.StandardError.ReadToEndAsync()
                if (!$process.WaitForExit(320000)) { $process.Kill($true); throw 'CRT comparison fixture timed out.' }
                $text = $output.GetAwaiter().GetResult()
                $errorText = $errors.GetAwaiter().GetResult()
                if ($process.ExitCode -ne $expected -or $text -or $errorText) {
                    throw "CRT comparison $width mode $mode returned $($process.ExitCode), stdout '$text', stderr '$errorText'."
                }
                "CRT_COMPARE`t$width`t$mode`t$iteration`t$($process.ExitCode)"
            } finally { $process.Dispose() }
        }
    }
}
