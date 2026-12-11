param([Parameter(Mandatory)][string]$FixturesDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory)
Set-StrictMode -Version 3.0
$ErrorActionPreference='Stop'
$root=$WorkDirectory
$SourcePath=$FixturesDirectory
$Prefix='crt-scan'
New-Item -ItemType Directory -Force $root | Out-Null
Set-Location -LiteralPath $root
[Environment]::CurrentDirectory=$root
foreach($width in @(32,64)) {
    $file=Join-Path $root "$Prefix$width.exe"
    Copy-Item -LiteralPath (Join-Path $SourcePath "$Prefix$width.exe") -Destination $file -Force
    $start=[Diagnostics.ProcessStartInfo]::new($file)
    $start.UseShellExecute=$false
    $start.WorkingDirectory=$root
    $start.RedirectStandardOutput=$true
    $start.RedirectStandardError=$true
    $process=[Diagnostics.Process]::Start($start)
    try {
        $output=$process.StandardOutput.ReadToEndAsync()
        $errors=$process.StandardError.ReadToEndAsync()
        if(!$process.WaitForExit(20000)) { $process.Kill($true); throw 'Native CRT scanner fixture timed out.' }
        $text=$output.GetAwaiter().GetResult()
        $errorText=$errors.GetAwaiter().GetResult()
        if($process.ExitCode -ne 13 -or $text -or $errorText) { throw "Native CRT scanner $width failed: stdout '$text', stderr '$errorText'" }
        "CRT_SCAN_NATIVE`t$width`t$($process.ExitCode)"
    } finally { $process.Dispose() }
}
