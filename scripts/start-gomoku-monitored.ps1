#requires -Version 7.0
[CmdletBinding()]
param(
    [switch]$Foreground,
    [Parameter(DontShow)][switch]$InternalWorker,
    [Parameter(DontShow)][ValidatePattern('^[0-9a-f]{32}$')][string]$InternalRunId
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'This monitor requires Windows PowerShell 7.' }
$projectRoot = 'F:\qi语言'
$appPath = Join-Path $projectRoot '五子棋.exe'
$expectedSha256 = 'F3F5E6EB546AECC5162AB8C301AB687001E422A2BC9B46094AC9A5A5B63754F1'
$monitorRoot = Join-Path $projectRoot 'verification\gomoku-monitor'
$launcherPath = Join-Path $projectRoot 'scripts\start-gomoku-monitored.ps1'
. (Join-Path $monitorRoot 'monitor-core.ps1')

function Assert-DeliveryExecutable {
    $item = Get-Item -LiteralPath $appPath -ErrorAction Stop
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'The fixed delivery executable cannot be a reparse point.' }
    if ((Get-FileHash -LiteralPath $appPath -Algorithm SHA256).Hash -ne $expectedSha256) { throw 'The fixed delivery executable SHA256 does not match the approved release.' }
}

Assert-DeliveryExecutable
$null = New-GomokuMonitorDirectory -Path $monitorRoot -AllowRoot
$runsRoot = New-GomokuMonitorDirectory -Path (Join-Path $monitorRoot 'runs')
if ($InternalWorker) {
    if (-not $InternalRunId -or $Foreground) { throw 'Invalid internal worker arguments.' }
    $runId = $InternalRunId
    $runDirectory = Assert-GomokuMonitorPath (Join-Path $runsRoot $runId)
    if (-not (Test-Path -LiteralPath (Join-Path $runDirectory 'launch.json'))) { throw 'The monitor run has no launch record.' }
} else {
    if ($InternalRunId) { throw 'Internal run IDs require worker mode.' }
    $runId = [guid]::NewGuid().ToString('N')
    $runDirectory = Join-Path $runsRoot $runId
    if (Test-Path -LiteralPath $runDirectory) { throw 'The new monitor run already exists.' }
    $null = New-GomokuMonitorDirectory -Path $runDirectory
    Write-GomokuMonitorJsonNew (Join-Path $runDirectory 'launch.json') ([ordered]@{
        schema=1; run_id=$runId; requested_utc=[DateTime]::UtcNow.ToString('o')
        mode=$(if ($Foreground) {'foreground'} else {'background'}); app_path=$appPath; app_sha256=$expectedSha256
        state='requested'; missing_exit_means='observation_gap_or_still_running_not_proof_of_app_crash'
    })
    if (-not $Foreground) {
        $pwshPath = Join-Path $PSHOME 'pwsh.exe'
        # Only fixed paths and a generated hexadecimal GUID are placed in the argument string.
        $arguments = '-NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -File "' + $launcherPath + '" -InternalWorker -InternalRunId ' + $runId
        try {
            $worker = Start-Process -FilePath $pwshPath -ArgumentList $arguments -WorkingDirectory $projectRoot -WindowStyle Hidden -PassThru
            $null = $worker.Handle
            Write-GomokuMonitorJsonNew (Join-Path $runDirectory 'helper-start.json') ([ordered]@{
                schema=1; helper_pid=$worker.Id; helper_start_utc=$worker.StartTime.ToUniversalTime().ToString('o')
                recorded_utc=[DateTime]::UtcNow.ToString('o'); state='helper_started_not_yet_app_started'
            })
            [pscustomobject]@{ run_directory=$runDirectory; helper_pid=$worker.Id; state='background_monitor_requested'; exit_record=(Join-Path $runDirectory 'exit.json') }
        } catch {
            Write-GomokuMonitorJsonNew (Join-Path $runDirectory 'launcher-error.json') ([ordered]@{schema=1; state='observation_gap'; time_utc=[DateTime]::UtcNow.ToString('o'); error=(Get-GomokuSafeError $_.Exception)})
            throw
        }
        return
    }
}

try {
    # A repeated worker cannot launch a second app for the same run.
    Write-GomokuMonitorJsonNew (Join-Path $runDirectory 'worker-claim.json') ([ordered]@{schema=1; helper_pid=$PID; claimed_utc=[DateTime]::UtcNow.ToString('o')})
    Assert-DeliveryExecutable
    Write-GomokuMonitorJsonNew (Join-Path $runDirectory 'monitor-start.json') ([ordered]@{schema=1; helper_pid=$PID; helper_start_utc=[Diagnostics.Process]::GetCurrentProcess().StartTime.ToUniversalTime().ToString('o'); state='starting_app'; time_utc=[DateTime]::UtcNow.ToString('o')})
    # No environment changes, app flags, stream redirection, or termination requests.
    $app = Start-Process -FilePath $appPath -WorkingDirectory $projectRoot -WindowStyle Normal -PassThru
    $null = $app.Handle
    $mode = if ($InternalWorker) { 'background' } else { 'foreground' }
    $null = Watch-GomokuProcess -Process $app -RunDirectory $runDirectory -AppPath $appPath -AppSha256 $expectedSha256 -Mode $mode
    if (-not $InternalWorker) { [pscustomobject]@{run_directory=$runDirectory; state='complete'; exit_record=(Join-Path $runDirectory 'exit.json')} }
} catch {
    $errorPath = Join-Path $runDirectory 'monitor-error.json'
    if (-not (Test-Path -LiteralPath $errorPath)) {
        Write-GomokuMonitorJsonNew $errorPath ([ordered]@{schema=1; state='observation_gap'; time_utc=[DateTime]::UtcNow.ToString('o'); error=(Get-GomokuSafeError $_.Exception); app_termination_requested=$false})
    }
    if (-not $InternalWorker) { throw }
    exit 1
}
