param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$Model,
    [Parameter(Mandatory)][string]$ApplicationsDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [string]$ZigDirectory,
    [string]$LinkerDirectory,
    [string]$OptimizerDirectory,
    [string[]]$Names = @('delay','exception','cpp-exception')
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
foreach ($width in @(32,64)) {
    foreach ($name in $Names) {
        $application = Join-Path $ApplicationsDirectory "$name$width.wasm"
        $work = Join-Path $WorkDirectory "$name$width"
        New-Item -ItemType Directory -Force (Join-Path $work 'app') | Out-Null
        New-Item -ItemType Directory -Force (Join-Path $work 'output') | Out-Null
        $arguments = @('run', $application, '--mount', 'C:\', $work, '--cwd', 'C:\',
            '--memory-mib', '256', '--gas', '50000000000', '--timeout-ms', '300000', '--cache', 'off',
            '--translator', $Translator, '--translation-model', $Model,
            '--translation-cache', (Join-Path $work 'code-cache'))
        foreach ($iteration in @(0,1)) {
            $PSNativeCommandUseErrorActionPreference = $false
            & $Runtime @arguments
            $code = $LASTEXITCODE
            $PSNativeCommandUseErrorActionPreference = $true
            if ($code -ne 13) { throw "$name$width iteration $iteration returned $code; expected 13." }
            if ($name -eq 'crt-alias') {
                $bytes = [Convert]::ToHexString([IO.File]::ReadAllBytes((Join-Path $work 'output\crt-alias.bin')))
                if ($bytes -cne '418013') { throw "CRT alias output differs: $bytes" }
            }
            "GUEST`t$name`t$width`t$iteration`t$code"
        }
    }
}
