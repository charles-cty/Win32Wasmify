param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$SourceModule,
    [uint32]$ExpectedExitCode = 13,
    [ValidateSet(32, 64)][uint32]$ExpectedAddressBits = 64,
    [ValidateRange(16, 256)][uint32]$MemoryMiB = 256,
    [ValidateRange(1000, 3600000)][uint32]$TimeoutMs = 120000,
    [ValidateRange(1, [long]::MaxValue)][ulong]$Fuel = 50000000000,
    [string]$ExpectedFile,
    [string]$ExpectedText,
    [string]$InputSourceDirectory,
    [string]$Translator,
    [string]$TranslationModel,
    [string]$TranslationCache,
    [string]$WorkDirectory = (Join-Path $env:TEMP 'Win32Wasmify-wani-tests')
)
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandArgumentPassing = 'Standard'
$PSNativeCommandUseErrorActionPreference = $true
$translationArguments = @()
if ($Translator -or $TranslationModel -or $TranslationCache) {
    foreach ($path in @($Translator, $TranslationModel, $TranslationCache)) {
        if (![IO.Path]::IsPathFullyQualified($path) -or $path.StartsWith('\\')) {
            throw 'Host translation requires three Windows-local absolute paths.'
        }
    }
    $translationArguments = @('--translator', $Translator, '--translation-model', $TranslationModel, '--translation-cache', $TranslationCache)
}
foreach ($path in @($Runtime, $WorkDirectory)) {
    if (![IO.Path]::IsPathFullyQualified($path) -or $path.StartsWith('\\')) {
        throw 'Runtime and work paths must be Windows-local absolute paths.'
    }
}
$runDirectory = Join-Path $WorkDirectory ([guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $runDirectory | Out-Null
$module = Join-Path $runDirectory 'program.wasm'
$inputDirectory = Join-Path $runDirectory 'input'
$outputDirectory = Join-Path $runDirectory 'output'
New-Item -ItemType Directory -Path $inputDirectory, $outputDirectory, (Join-Path $runDirectory 'app') | Out-Null
if ($InputSourceDirectory) {
    foreach ($entry in Get-ChildItem -LiteralPath $InputSourceDirectory) {
        Copy-Item -LiteralPath $entry.FullName -Destination $inputDirectory -Recurse
    }
}
# A WSL source path is used only for this boundary copy.
Copy-Item -LiteralPath $SourceModule -Destination $module
$previousLocation = Get-Location
$previousDirectory = [Environment]::CurrentDirectory
Set-Location -LiteralPath $runDirectory
[Environment]::CurrentDirectory = $runDirectory
try {
    for ($iteration = 0; $iteration -lt 2; $iteration++) {
        if ($ExpectedFile) {
            $expectedPath = Join-Path $outputDirectory $ExpectedFile
            if (Test-Path -LiteralPath $expectedPath) { Remove-Item -LiteralPath $expectedPath }
        }
        $metricsPath = Join-Path $runDirectory "metrics-$iteration.json"
        $PSNativeCommandUseErrorActionPreference = $false
        & $Runtime run $module --mount 'C:\' $runDirectory --mount-ro 'C:\input' $inputDirectory --mount-ro 'C:\app' $inputDirectory --cwd 'C:\' --memory-mib $MemoryMiB --gas $Fuel --timeout-ms $TimeoutMs --cache off --metrics $metricsPath @translationArguments
        $actualExit = [long]$LASTEXITCODE
        $PSNativeCommandUseErrorActionPreference = $true
        if ($actualExit -lt 0) { $actualExit += 4294967296 }
        if ($actualExit -ne $ExpectedExitCode) {
            throw "WANI returned $actualExit; expected $ExpectedExitCode."
        }
        if ($ExpectedFile -and [IO.File]::ReadAllText($expectedPath) -cne $ExpectedText) {
            throw "Output file $ExpectedFile has unexpected contents."
        }
        $metrics = Get-Content -LiteralPath $metricsPath -Raw | ConvertFrom-Json
        if ($metrics.address_bits -ne $ExpectedAddressBits) {
            throw "WANI used $($metrics.address_bits)-bit addresses; expected $ExpectedAddressBits."
        }
        "Run $iteration`: address_bits=$($metrics.address_bits) compile_ms=$($metrics.compile_ms) worker_ms=$($metrics.worker_ms)"
    }
    "WANI integration: two runs returned $ExpectedExitCode."
} finally {
    Set-Location -LiteralPath $WorkDirectory
    [Environment]::CurrentDirectory = $WorkDirectory
    Remove-Item -LiteralPath $runDirectory -Recurse -Force
    Set-Location -LiteralPath $previousLocation.Path
    [Environment]::CurrentDirectory = $previousDirectory
}
