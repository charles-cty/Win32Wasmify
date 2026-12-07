param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Module,
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$Model,
    [Parameter(Mandatory)][string]$InputDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [string]$ZigDirectory,
    [string]$LinkerDirectory,
    [string]$OptimizerDirectory
)
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandArgumentPassing = 'Standard'
$PSNativeCommandUseErrorActionPreference = $true
foreach ($path in @($Runtime, $Module, $Translator, $Model, $InputDirectory, $WorkDirectory)) {
    if (![IO.Path]::IsPathFullyQualified($path) -or $path.StartsWith('\')) {
        throw 'Test inputs and working directories must be Windows-local absolute paths.'
    }
}
if ($ZigDirectory) { $env:PATH = "$ZigDirectory;$env:PATH" }
if ($LinkerDirectory) { $env:PATH = "$LinkerDirectory;$env:PATH" }
if ($OptimizerDirectory) { $env:PATH = "$OptimizerDirectory;$env:PATH" }
New-Item -ItemType Directory -Force -Path $WorkDirectory | Out-Null
$outputDirectory = Join-Path $WorkDirectory 'output'
New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $WorkDirectory 'input'), (Join-Path $WorkDirectory 'app') | Out-Null
Set-Location -LiteralPath $WorkDirectory
[Environment]::CurrentDirectory = $WorkDirectory
$runArguments = @('run', $Module, '--mount', 'C:\', $WorkDirectory, '--mount-ro', 'C:\input', $InputDirectory, '--mount-ro', 'C:\app', $InputDirectory, '--cwd', 'C:\',
    '--memory-mib', '256', '--gas', '50000000000', '--timeout-ms', '300000', '--cache', 'off',
    '--translator', $Translator, '--translation-model', $Model,
    '--translation-cache', (Join-Path $WorkDirectory 'code-cache'))
foreach ($iteration in 0, 1) {
    $PSNativeCommandUseErrorActionPreference = $false
    & $Runtime @runArguments
    $exitCode = $LASTEXITCODE
    $PSNativeCommandUseErrorActionPreference = $true
    if ($exitCode -ne 13) { throw "SDK execution returned $exitCode; expected 13." }
    foreach ($name in 'copy.bin', 'nested.bin') {
        if ([Convert]::ToHexString([IO.File]::ReadAllBytes((Join-Path $outputDirectory $name))) -ne '418013') {
            throw "The $name output differs from the input."
        }
    }
    "SDK execution $iteration returned 13 with correct file outputs."
}
