param(
    [Parameter(Mandatory)][string]$ProjectSource,
    [Parameter(Mandatory)][string]$GeneratedSource,
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$TranslationModel,
    [Parameter(Mandatory)][string]$TranslationCache,
    [string]$ZigExecutable = 'zig.exe',
    [string]$LinkerExecutable = 'wasm-ld.exe',
    [string]$OptimizerExecutable = 'wasm-opt.exe',
    [string]$WorkDirectory = (Join-Path $env:TEMP 'Win32Wasmify-host-translation')
)
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandArgumentPassing = 'Standard'
$PSNativeCommandUseErrorActionPreference = $true
$ZigExecutable = (Get-Command $ZigExecutable).Source
$LinkerExecutable = (Get-Command $LinkerExecutable).Source
$OptimizerExecutable = (Get-Command $OptimizerExecutable).Source
$env:PATH = "$(Split-Path $ZigExecutable);$(Split-Path $LinkerExecutable);$(Split-Path $OptimizerExecutable);$env:PATH"
if (![IO.Path]::IsPathFullyQualified($WorkDirectory) -or $WorkDirectory.StartsWith('\\')) {
    throw 'The work directory must be a Windows-local absolute path.'
}
New-Item -ItemType Directory -Path $WorkDirectory -Force | Out-Null
# Source paths can cross the workspace boundary only for these copies.
foreach ($name in @('semantics.zig')) {
    Copy-Item -LiteralPath (Join-Path $GeneratedSource $name) -Destination $WorkDirectory
}
foreach ($name in @('support.zig', 'number.zig', 'translation.zig', 'translation-exports.zig', 'allocation.zig')) {
    Copy-Item -LiteralPath (Join-Path $ProjectSource "runtime/$name") -Destination $WorkDirectory
}
Copy-Item -LiteralPath (Join-Path $ProjectSource 'runtime/code-profile.zig') -Destination (Join-Path $WorkDirectory 'profile.zig')
Copy-Item -LiteralPath (Join-Path $ProjectSource 'runtime/native_memory.zig') -Destination (Join-Path $WorkDirectory 'memory.zig')
Copy-Item -LiteralPath (Join-Path $ProjectSource 'tests/direct/host-miss.zig') -Destination (Join-Path $WorkDirectory 'main.zig')
Copy-Item -LiteralPath (Join-Path $ProjectSource 'tools/test-wani.ps1') -Destination $WorkDirectory
Set-Location -LiteralPath $WorkDirectory
[Environment]::CurrentDirectory = $WorkDirectory
& $ZigExecutable build-obj main.zig -target wasm64-freestanding -mcpu 'baseline+atomics+bulk_memory+tail_call' -O ReleaseFast -fllvm -fsingle-threaded -fcompiler-rt '-femit-bin=application.o'
& $LinkerExecutable -m wasm64 --no-entry --global-base=65536 -z 'stack-size=16777216' --shared-memory '--import-memory=wani_v6,memory' --export-memory --max-memory=268500992 --export=wani_main --export=w32w_application_abi --export=w32w_register_slot --export=w32w_reserve --export=w32w_current_pc --export=__stack_pointer --export-table --growable-table application.o -o application.wasm
& $OptimizerExecutable application.wasm --strip-dwarf -Oz --enable-memory64 --enable-threads --enable-mutable-globals --enable-nontrapping-float-to-int --enable-bulk-memory --enable-sign-ext --enable-tail-call --enable-multivalue --enable-extended-const --enable-bulk-memory-opt --enable-call-indirect-overlong -o optimized.wasm
Move-Item -LiteralPath optimized.wasm -Destination application.wasm -Force
& (Join-Path $WorkDirectory 'test-wani.ps1') -Runtime $Runtime -SourceModule (Join-Path $WorkDirectory 'application.wasm') -TimeoutMs 300000 -Translator $Translator -TranslationModel $TranslationModel -TranslationCache $TranslationCache
