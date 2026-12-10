param(
    [Parameter(Mandatory)][string]$ConsoleLauncher,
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
$ErrorActionPreference='Stop'
$PSNativeCommandArgumentPassing='Standard'
$PSNativeCommandUseErrorActionPreference=$true
foreach($path in @($ConsoleLauncher,$Runtime,$Translator,$Model,$ApplicationsDirectory,$WorkDirectory)) {
    if(![IO.Path]::IsPathFullyQualified($path) -or $path.StartsWith('\')) {
        throw 'Test paths must be Windows-local absolute paths.'
    }
}
foreach($directory in @($ZigDirectory,$OptimizerDirectory)) {
    if($directory) { $env:PATH="$directory;$env:PATH" }
}
New-Item -ItemType Directory -Force $WorkDirectory | Out-Null
Set-Location -LiteralPath $WorkDirectory
[Environment]::CurrentDirectory=$WorkDirectory
foreach($width in $Widths) {
    foreach($iteration in @(0,1)) {
        $application=Join-Path $ApplicationsDirectory "crt-signal-control$width.wasm"
        $cache=Join-Path $WorkDirectory "code-cache$width"
        & $ConsoleLauncher --translated-events $Runtime $application signal $Translator $Model $cache
        "CRT_SIGNAL_CONTROL`t$width`t$iteration"
    }
}
