param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$ConsoleRunner,
    [Parameter(Mandatory)][string]$Module,
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$Model,
    [Parameter(Mandatory)][string]$WorkDirectory
)
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
foreach ($path in @($Runtime, $ConsoleRunner, $Module, $Translator, $Model, $WorkDirectory)) {
    if (![IO.Path]::IsPathFullyQualified($path) -or $path.StartsWith('\')) {
        throw 'Test inputs and working directories must use Windows-local absolute paths.'
    }
}
New-Item -ItemType Directory -Force -Path $WorkDirectory | Out-Null
Set-Location -LiteralPath $WorkDirectory
foreach ($iteration in 0, 1) {
    & $ConsoleRunner --translated-events $Runtime $Module handlers $Translator $Model (Join-Path $WorkDirectory 'code-cache')
    "Translated console handlers passed, iteration $iteration."
}
