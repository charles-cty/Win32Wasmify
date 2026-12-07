param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Module,
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$Model,
    [Parameter(Mandatory)][string]$InputDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [Parameter(Mandatory)][string]$ZigDirectory,
    [Parameter(Mandatory)][string]$LinkerDirectory,
    [Parameter(Mandatory)][string]$OptimizerExecutable
)
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandArgumentPassing = 'Standard'
$PSNativeCommandUseErrorActionPreference = $true
foreach ($path in @($Runtime, $Module, $Translator, $Model, $InputDirectory, $WorkDirectory, $ZigDirectory, $LinkerDirectory, $OptimizerExecutable)) {
    if (![IO.Path]::IsPathFullyQualified($path) -or $path.StartsWith('\')) {
        throw 'Bundle inputs and working directories must be Windows-local absolute paths.'
    }
}
New-Item -ItemType Directory -Force -Path $WorkDirectory | Out-Null
Set-Location -LiteralPath $WorkDirectory
[Environment]::CurrentDirectory = $WorkDirectory
$package = Join-Path $WorkDirectory ('package-' + [guid]::NewGuid().ToString('N'))
$outputDirectory = Join-Path $WorkDirectory 'output'
New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $WorkDirectory 'input'), (Join-Path $WorkDirectory 'app') | Out-Null
& $Translator bundle $Module $Model $Translator $package --zig-directory $ZigDirectory --linker (Join-Path $LinkerDirectory 'wasm-ld.exe') --wasm-opt $OptimizerExecutable
$optimizerDirectory = Split-Path $OptimizerExecutable
$env:PATH = ($env:PATH -split ';' | Where-Object { $_ -ne $ZigDirectory -and $_ -ne $LinkerDirectory -and $_ -ne $optimizerDirectory }) -join ';'
$runArguments = @('run', $package, '--mount', 'C:\', $WorkDirectory, '--mount-ro', 'C:\input', $InputDirectory, '--mount-ro', 'C:\app', $InputDirectory, '--cwd', 'C:\',
    '--memory-mib', '256', '--gas', '50000000000', '--timeout-ms', '300000', '--cache', 'off')
foreach ($iteration in 0, 1) {
    $PSNativeCommandUseErrorActionPreference = $false
    & $Runtime @runArguments
    $exitCode = $LASTEXITCODE
    $PSNativeCommandUseErrorActionPreference = $true
    if ($exitCode -ne 13) { throw "Bundle execution returned $exitCode; expected 13." }
    foreach ($name in 'copy.bin', 'nested.bin') {
        if ([Convert]::ToHexString([IO.File]::ReadAllBytes((Join-Path $outputDirectory $name))) -ne '418013') {
            throw "The bundle $name output differs from the input."
        }
    }
    "Bundle execution $iteration returned 13."
}
$modelPath = Join-Path $package 'model.ir'
[IO.File]::AppendAllText($modelPath, "`n")
$PSNativeCommandUseErrorActionPreference = $false
$diagnostic = & $Runtime @runArguments 2>&1
$exitCode = $LASTEXITCODE
$PSNativeCommandUseErrorActionPreference = $true
if ($exitCode -eq 0 -or ($diagnostic -join "`n") -notmatch 'Package component identity mismatch') {
    throw "A modified package was not rejected: $diagnostic"
}
Copy-Item -LiteralPath $Model -Destination $modelPath -Force
"Modified package component rejected before execution."
$optimizerPath = Join-Path $package 'tools/wasm-opt.exe'
$optimizerBytes = [IO.File]::ReadAllBytes($optimizerPath)
try {
    [IO.File]::AppendAllText($optimizerPath, 'modified')
    $PSNativeCommandUseErrorActionPreference = $false
    $diagnostic = & $Runtime @runArguments 2>&1
    $exitCode = $LASTEXITCODE
    $PSNativeCommandUseErrorActionPreference = $true
    if ($exitCode -eq 0 -or ($diagnostic -join "`n") -notmatch 'Package component identity mismatch') {
        throw "A modified optimizer was not rejected: $diagnostic"
    }
} finally {
    [IO.File]::WriteAllBytes($optimizerPath, $optimizerBytes)
}
"Modified package optimizer rejected before execution."
$manifestPath = Join-Path $package 'package.txt'
$manifest = [IO.File]::ReadAllBytes($manifestPath)
$lines = [IO.File]::ReadAllLines($manifestPath)
$lines[$lines.Length - 1] = '1'
[IO.File]::WriteAllLines($manifestPath, $lines)
foreach ($name in 'copy.bin', 'nested.bin') {
    Remove-Item -LiteralPath (Join-Path $outputDirectory $name)
}
try {
    $PSNativeCommandUseErrorActionPreference = $false
    $diagnostic = & $Runtime @runArguments 2>&1
    $exitCode = $LASTEXITCODE
    $PSNativeCommandUseErrorActionPreference = $true
    if ($exitCode -ne -1) { throw "SDK ABI rejection returned $exitCode; expected -1." }
    foreach ($name in 'copy.bin', 'nested.bin') {
        if (Test-Path -LiteralPath (Join-Path $outputDirectory $name)) {
            throw 'The application ran before SDK ABI validation.'
        }
    }
} finally {
    [IO.File]::WriteAllBytes($manifestPath, $manifest)
}
"Mismatched SDK ABI rejected before guest file effects. Package: $package"
