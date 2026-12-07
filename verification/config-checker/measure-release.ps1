param(
    [Parameter(Mandatory=$true)][string]$BasePath,
    [string]$ExePath = (Join-Path $PSScriptRoot '..\..\target\verification\application-build\release\qi-config-check.exe')
)
$ErrorActionPreference='Stop'
$base = (Resolve-Path -LiteralPath $BasePath).Path
$exe = (Resolve-Path -LiteralPath $ExePath).Path
if ($base.Contains(' ') -or $exe.Contains(' ')) { throw 'This measurement script requires paths without spaces; runner path support is tested separately.' }
$stamp = [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss-fff')
$runs = @()
for ($run=1; $run -le 3; $run++) {
    $report = "release-process-$stamp-$run.jsonl"
    $outPath = Join-Path $base "process-$stamp-$run.stdout.txt"
    $errPath = Join-Path $base "process-$stamp-$run.stderr.txt"
    $argsList = @('--app-base',$base,'--allow-read-file','rules.qrules')
    for ($index=0; $index -lt 32; $index++) { $argsList += @('--allow-read-file',('input-{0:d2}.qcfg' -f $index)) }
    $argsList += @('--allow-new-utf8',$report,'--','--rules','rules.qrules','--report-new',$report)
    for ($index=0; $index -lt 32; $index++) { $argsList += ('input-{0:d2}.qcfg' -f $index) }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $exe -ArgumentList $argsList -WindowStyle Hidden -PassThru -RedirectStandardOutput $outPath -RedirectStandardError $errPath
    [void]$process.Handle
    $observedPeak=0L
    while (-not $process.HasExited) {
        $process.Refresh()
        try { $observedPeak=[Math]::Max($observedPeak,$process.PeakWorkingSet64) } catch {}
        [void]$process.WaitForExit(1)
    }
    $process.WaitForExit()
    $watch.Stop()
    if ($process.ExitCode -ne 0) { throw "Release process exited $($process.ExitCode): $errPath" }
    $reportPath=Join-Path $base $report
    $records=@(Get-Content -LiteralPath $reportPath -Encoding UTF8 | ForEach-Object { $_ | ConvertFrom-Json })
    $summary=$records[-1]
    if ($records.Count -ne 34 -or $summary.files_passed -ne 32 -or $summary.complete -ne $true -or $summary.diagnostics -ne 0) { throw 'Unexpected process report' }
    if ([IO.File]::ReadAllText($outPath) -ne "passed: report saved to $report`n" -or (Get-Item -LiteralPath $errPath).Length -ne 0) { throw 'Unexpected process terminal output' }
    $runs += [pscustomobject]@{run=$run;seconds=$watch.Elapsed.TotalSeconds;exit_code=$process.ExitCode;sampled_peak_working_set_bytes=$observedPeak;report=$reportPath;report_bytes=(Get-Item -LiteralPath $reportPath).Length;report_sha256=(Get-FileHash -LiteralPath $reportPath -Algorithm SHA256).Hash;argv=$argsList}
}
$result=[pscustomobject]@{schema='qi-config-checker-release-process-v1';os=[Environment]::OSVersion.VersionString;architecture=$env:PROCESSOR_ARCHITECTURE;exe=$exe;exe_sha256=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash;input_files=32;input_bytes=262144;includes='process startup, embedded source compilation, preparation, execution, report publication and terminal output';memory='sampled OS peak working set while process alive; not a resource budget or guaranteed final RSS peak';runs=$runs}
$resultPath=Join-Path $base "release-process-$stamp.json"
$result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $resultPath -Encoding UTF8
$result.runs | Select-Object run,seconds,exit_code,sampled_peak_working_set_bytes,report_bytes
Write-Output $resultPath
