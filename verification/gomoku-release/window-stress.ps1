#Requires -Version 7.0
[CmdletBinding()]
param([ValidateRange(1,30)][int]$CancelCycles=20,[ValidateRange(1,12)][int]$CloseCycles=8)
$ErrorActionPreference='Stop'
$projectRoot='F:\qi语言'
Set-Location -LiteralPath $projectRoot
. (Join-Path $PSScriptRoot 'stress-native.ps1')
$delivery=Get-Content -LiteralPath 'target/verification/release-delivery-active.json' -Raw|ConvertFrom-Json
$rootExecutable=Join-Path $projectRoot '五子棋.exe'
if($delivery.root_executable -ne $rootExecutable -or (Get-FileHash -LiteralPath $rootExecutable).Hash -ne $delivery.release_sha256){throw 'Root executable does not match verified delivery.'}
$backupRoot=[IO.Path]::GetFullPath((Split-Path -Parent $delivery.backup_path))
if(-not $backupRoot.StartsWith((Join-Path $projectRoot 'verification/releases/'),[StringComparison]::OrdinalIgnoreCase)){throw 'Delivery evidence is outside the authorized project directory.'}
for($cursor=$backupRoot;$cursor;$cursor=[IO.Path]::GetDirectoryName($cursor)){if(((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)-ne 0){throw 'Delivery evidence has a reparse ancestor.'}}
$runRoot=Join-Path (Split-Path -Parent $delivery.backup_path) ('window-stress-'+[Guid]::NewGuid().ToString('N').Substring(0,8))
$null=New-Item -ItemType Directory -Path $runRoot
$events=[Collections.Generic.List[object]]::new()
$owned=$null

function Start-Owned([string]$Name,[bool]$Dx12) {
    $before=$env:WGPU_BACKEND
    try {
        $env:WGPU_BACKEND=if($Dx12){'dx12'}else{$null}
        $process=Start-Process -FilePath $rootExecutable -WorkingDirectory $projectRoot -WindowStyle Normal -PassThru -RedirectStandardOutput (Join-Path $runRoot ($Name+'-stdout.log')) -RedirectStandardError (Join-Path $runRoot ($Name+'-stderr.log'))
        $null=$process.Handle
    } finally {$env:WGPU_BACKEND=$before}
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do {$process.Refresh();if($process.HasExited){throw ('Owned process exited during startup: '+$process.ExitCode)};if($process.MainWindowTitle -eq 'Qi 五子棋'){break};Start-Sleep -Milliseconds 50} while($limit.ElapsedMilliseconds -lt 8000)
    if($process.MainWindowTitle -ne 'Qi 五子棋'){throw 'Owned game window did not appear.'}
    Start-Sleep -Milliseconds 600
    $null=Focus-OwnedWindow $process
    return $process
}

function Find-Worker([Diagnostics.Process]$Process) {
    $Process.Refresh()
    foreach($thread in $Process.Threads){
        $handle=[QiStressNative]::OpenThread(0x42,$false,[uint32]$thread.Id)
        if($handle -eq [IntPtr]::Zero){continue}
        if([QiStressNative]::ThreadName($handle) -eq 'qi-gomoku-rules'){return $handle}
        [void][QiStressNative]::CloseHandle($handle)
    }
    throw 'Exact named rules worker unavailable.'
}

function Close-Owned([Diagnostics.Process]$Process,[string]$Case) {
    $Process.Refresh()
    if($Process.HasExited){throw ('Unexpected exit before intentional close: '+$Process.ExitCode)}
    $closeAt=[DateTime]::UtcNow.ToString('o')
    $watch=[Diagnostics.Stopwatch]::StartNew()
    $requested=$Process.CloseMainWindow()
    $ended=$Process.WaitForExit(3000)
    $watch.Stop()
    $entry=[pscustomobject]@{case=$Case;process_id=$Process.Id;intentional_close_at_utc=$closeAt;close_requested=$requested;exited_within_3s=$ended;elapsed_ms=$watch.Elapsed.TotalMilliseconds;exit_code=$(if($ended){$Process.ExitCode}else{$null})}
    $events.Add($entry)
    if(-not $requested -or -not $ended -or $Process.ExitCode -ne 0){throw 'Owned window close failed.'}
}

function Test-CancelCapture([string]$Path) {
    Add-Type -AssemblyName System.Drawing
    $referencePath=Join-Path $PSScriptRoot 'cancel-reference.png'
    if((Get-FileHash -LiteralPath $referencePath).Hash -ne '9A90ABF8F3332BA5A622C88B8FC44A5A41D2F7BA9D7385C39E8982F2198ECEDE'){throw 'Approved cancellation image changed.'}
    $reference=[Drawing.Bitmap]::new($referencePath)
    $actual=[Drawing.Bitmap]::new($Path)
    try {
        if($actual.Width -ne 690 -or $actual.Height -ne 870){return $false}
        # Compare the actual cancellation message pixels, not just presence of red.
        for($y=80;$y -lt 110;$y++){for($x=0;$x -lt 340;$x++){if($actual.GetPixel($x,$y).ToArgb() -ne $reference.GetPixel($x,$y).ToArgb()){return $false}}}
        # Every cell centre must retain the empty board after the cancelled move.
        for($row=0;$row -lt 9;$row++){for($column=0;$column -lt 9;$column++){
            $pixel=$actual.GetPixel([int](18+($column+0.5)*654/9),[int](166+($row+0.5)*654/9))
            if($pixel.R -lt 170 -or $pixel.G -lt 100 -or $pixel.B -lt 60 -or $pixel.B -gt 180){return $false}
        }}
        return $true
    } finally {$actual.Dispose();$reference.Dispose()}
}

function Get-CellSide([IntPtr]$Window,[int]$ProcessId,[int]$X,[int]$Y) {
    $color=[QiStressNative]::OwnedPixel($Window,$ProcessId,$X,$Y)
    $red=$color -band 255;$green=($color -shr 8) -band 255;$blue=($color -shr 16) -band 255
    if($red -lt 70 -and $green -lt 70 -and $blue -lt 70){return 'black'}
    if($red -gt 210 -and $green -gt 210 -and $blue -gt 210){return 'white'}
    return 'empty'
}

$result=[ordered]@{schema='qi-release-window-stress-v1';executable=$rootExecutable;executable_sha256=$delivery.release_sha256;started_at_utc=[DateTime]::UtcNow.ToString('o');run_root=$runRoot;cancel_input='Exact owned HWND mouse messages after observing rendered Cancel button';fault_injection='Only exact named VM worker suspended; always resumed in finally';cancel_cycles_requested=$CancelCycles;cancel_cycles_passed=0;restart_input_clicks=0;close_cycles_requested=$CloseCycles;close_cycles_passed=0;close_while_pending_observed=0;unexpected_exits=0;status='running';error=$null}
try {
    $owned=Start-Owned 'cancel-restart' $true
    $window=Get-OwnedWindow $owned
    [bool]$inJob=$false
    $result.job_query_succeeded=[QiStressNative]::IsProcessInJob($owned.Handle,[IntPtr]::Zero,[ref]$inJob)
    $result.process_in_job=$inJob
    $worker=Find-Worker $owned
    try {
        for($cycle=1;$cycle -le $CancelCycles;$cycle++){
            $window=Get-OwnedWindow $owned
            [QiStressNative]::Click($window,$owned.Id,645,30,20,180)
            $timings=[QiStressNative]::PauseObserveAndCancel($window,$owned.Id,$worker)
            Start-Sleep -Milliseconds 100
            $capture=Save-OwnedClient $owned (Join-Path $runRoot ('cancel-'+$cycle.ToString('D2')+'.png'))
            $passed=$timings[0] -eq 1 -and (Test-CancelCapture $capture.path)
            $entry=[pscustomobject]@{case='cancel';cycle=$cycle;process_id=$owned.Id;button_observed=($timings[0]-eq 1);button_detected_at_ms=$timings[1];controlled_pause_sequence_ms=$timings[2];capture=$capture;cancel_message_and_all_empty_cells_match=$passed}
            $events.Add($entry)
            $entry|ConvertTo-Json -Depth 6|Set-Content -LiteralPath (Join-Path $runRoot ('cancel-'+$cycle.ToString('D2')+'.json')) -Encoding UTF8
            if($passed){$result.cancel_cycles_passed++}else{throw ('Cancellation capture did not prove success at cycle '+$cycle)}
        }
    } finally {[void][QiStressNative]::CloseHandle($worker)}
    # Burst actual owned-window reset input; accepted action count is intentionally not inferred.
    for($click=0;$click -lt 40;$click++){[QiStressNative]::Click($window,$owned.Id,645,30,8,8);$result.restart_input_clicks++}
    [QiStressNative]::Click($window,$owned.Id,645,30,20,200)
    $result.restart_final_capture=Save-OwnedClient $owned (Join-Path $runRoot 'restart-final.png')
    [QiStressNative]::Click($window,$owned.Id,345,477,20,200)
    $result.recovery_move_capture=Save-OwnedClient $owned (Join-Path $runRoot 'recovery-move.png')
    [QiStressNative]::Click($window,$owned.Id,645,30,20,200)
    $result.win_move_retries=0
    $moveNumber=0
    foreach($point in @(@(54,186),@(54,259),@(127,186),@(127,259),@(200,186),@(200,259),@(272,186),@(272,259),@(345,186))){
        $expected=if($moveNumber % 2 -eq 0){'black'}else{'white'}
        $confirmed=$false
        for($attempt=0;$attempt -lt 3;$attempt++){
            [QiStressNative]::Click($window,$owned.Id,$point[0],$point[1],60,220)
            $actual=Get-CellSide $window $owned.Id $point[0] $point[1]
            if($actual -eq $expected){$confirmed=$true;break}
            if($actual -ne 'empty'){throw 'A move produced the wrong side.'}
            $result.win_move_retries++
        }
        if(-not $confirmed){throw 'Move input did not produce its expected stone.'}
        $moveNumber++
    }
    $result.nine_expected_stones_confirmed=$true
    [QiStressNative]::Click($window,$owned.Id,54,332,60,220)
    if((Get-CellSide $window $owned.Id 54 332) -ne 'empty'){throw 'Terminal board accepted another move.'}
    $result.terminal_empty_cell_rejection_passed=$true
    $result.win_terminal_capture=Save-OwnedClient $owned (Join-Path $runRoot 'win-terminal.png')
    [QiStressNative]::Click($window,$owned.Id,645,30,20,200)
    for($row=0;$row -lt 9;$row++){for($column=0;$column -lt 9;$column++){
        if((Get-CellSide $window $owned.Id ([int](18+($column+0.5)*654/9)) ([int](150+($row+0.5)*654/9))) -ne 'empty'){throw 'Reset after win retained a stone.'}
    }}
    $result.reset_after_win_empty_board_passed=$true
    $result.reset_after_win_capture=Save-OwnedClient $owned (Join-Path $runRoot 'reset-after-win.png')
    Close-Owned $owned 'after-cancel-restart'
    $owned=$null

    for($cycle=1;$cycle -le $CloseCycles;$cycle++){
        $dx12=($cycle % 2 -eq 0)
        $owned=Start-Owned ('close-'+$cycle) $dx12
        $window=Get-OwnedWindow $owned
        $pendingCase=($cycle % 2 -eq 0)
        if($pendingCase){
            $worker=Find-Worker $owned
            try {
                $previous=[QiStressNative]::SuspendThread($worker)
                if($previous -ne 0){if($previous -ne [uint32]::MaxValue){[void][QiStressNative]::ResumeThread($worker)};throw 'Worker was not available for pending-close probe.'}
                try {
                    [QiStressNative]::Click($window,$owned.Id,345,477,8,8)
                    $watch=[Diagnostics.Stopwatch]::StartNew()
                    $visible=$false
                    while($watch.ElapsedMilliseconds -lt 150){if([QiStressNative]::BusyButtonVisible($window,$owned.Id)){$visible=$true;break};Start-Sleep -Milliseconds 1}
                    if($visible){$result.close_while_pending_observed++}
                    Close-Owned $owned ('pending-close-'+$cycle)
                } finally {[void][QiStressNative]::ResumeThread($worker)}
            } finally {[void][QiStressNative]::CloseHandle($worker)}
        } else {
            [QiStressNative]::Click($window,$owned.Id,345,477,20,120)
            Close-Owned $owned ('ordinary-close-'+$cycle)
        }
        $result.close_cycles_passed++
        $owned=$null
    }
    $result.status='passed'
} catch {
    $result.status='failed'
    $result.error=$_.Exception.Message
    if($owned){$owned.Refresh();if($owned.HasExited){$result.unexpected_exits++;$result.unexpected_exit_code=$owned.ExitCode}else{$null=$owned.CloseMainWindow();$null=$owned.WaitForExit(3000)}}
} finally {
    $result.finished_at_utc=[DateTime]::UtcNow.ToString('o')
    $result.events=@($events.ToArray())
    $result|ConvertTo-Json -Depth 12|Set-Content -LiteralPath (Join-Path $runRoot 'result.json') -Encoding UTF8
    $result|ConvertTo-Json -Depth 12|Set-Content -LiteralPath 'target/verification/release-window-stress-active.json' -Encoding UTF8
}
[pscustomobject]@{status=$result.status;run_root=$runRoot;cancel_cycles_passed=$result.cancel_cycles_passed;restart_input_clicks=$result.restart_input_clicks;close_cycles_passed=$result.close_cycles_passed;close_while_pending_observed=$result.close_while_pending_observed;unexpected_exits=$result.unexpected_exits;error=$result.error}|ConvertTo-Json
if($result.status -ne 'passed'){exit 1}
