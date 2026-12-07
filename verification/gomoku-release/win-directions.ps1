#Requires -Version 7.0
[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
$projectRoot='F:\qi语言'
Set-Location -LiteralPath $projectRoot
. (Join-Path $PSScriptRoot 'stress-native.ps1')
$delivery=Get-Content -LiteralPath 'target/verification/release-delivery-active.json' -Raw|ConvertFrom-Json
$executable=Join-Path $projectRoot '五子棋.exe'
if($delivery.root_executable -ne $executable -or (Get-FileHash -LiteralPath $executable).Hash -ne $delivery.release_sha256){throw 'Root executable differs from verified release.'}
$evidenceRoot=[IO.Path]::GetFullPath((Split-Path -Parent $delivery.backup_path))
if(-not $evidenceRoot.StartsWith('F:\qi语言\verification\releases\',[StringComparison]::OrdinalIgnoreCase)){throw 'Unexpected release evidence root.'}
for($cursor=$evidenceRoot;$cursor;$cursor=[IO.Path]::GetDirectoryName($cursor)){if(((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)-ne 0){throw 'Release evidence has a reparse ancestor.'}}
$runRoot=Join-Path $evidenceRoot ('win-directions-'+[Guid]::NewGuid().ToString('N').Substring(0,8))
$null=New-Item -ItemType Directory -Path $runRoot
$filler=@(0,2,4,6,17)
$lines=[ordered]@{horizontal=@(38,39,40,41,42);vertical=@(22,31,40,49,58);diagonal_down=@(20,30,40,50,60);diagonal_up=@(56,48,40,32,24)}
$cases=@(foreach($direction in $lines.Keys){foreach($side in @('black','white')){
    $moves=[Collections.Generic.List[int]]::new()
    for($i=0;$i -lt 5;$i++){
        if($side -eq 'white'){$moves.Add($filler[$i]);$moves.Add($lines[$direction][$i])}
        else{$moves.Add($lines[$direction][$i]);if($i -lt 4){$moves.Add($filler[$i])}}
    }
    [pscustomobject]@{name=$side+'-'+$direction;winner=$side;direction=$direction;moves=@($moves.ToArray())}
}})
$cases|ConvertTo-Json -Depth 6|Set-Content -LiteralPath (Join-Path $runRoot 'cases.json') -Encoding UTF8

function Get-Point([int]$Index){[pscustomobject]@{x=[int](18+(($Index%9)+0.5)*654/9);y=[int](150+([Math]::Floor($Index/9)+0.5)*654/9)}}
function Get-ColorSide([uint32]$Color){
    $red=$Color -band 255;$green=($Color -shr 8)-band 255;$blue=($Color -shr 16)-band 255
    if($red -lt 70 -and $green -lt 70 -and $blue -lt 70){return 'black'}
    if($red -gt 210 -and $green -gt 210 -and $blue -gt 210){return 'white'}
    return 'empty'
}
function Read-Cell([int]$Index){$point=Get-Point $Index;Get-ColorSide ([QiStressNative]::OwnedPixel($script:window,$script:owned.Id,$point.x,$point.y))}
function Assert-CaptureBoard([string]$Path,[hashtable]$Expected){
    Add-Type -AssemblyName System.Drawing
    $bitmap=[Drawing.Bitmap]::new($Path)
    try{
        if($bitmap.Width -ne 690 -or $bitmap.Height -ne 870){throw 'Unexpected client geometry.'}
        for($index=0;$index -lt 81;$index++){
            $point=Get-Point $index;$pixel=$bitmap.GetPixel($point.x,$point.y)
            $color=[uint32]$pixel.R -bor ([uint32]$pixel.G -shl 8) -bor ([uint32]$pixel.B -shl 16)
            $actual=Get-ColorSide $color
            $expectedSide=if($Expected.ContainsKey($index)){$Expected[$index]}else{'empty'}
            if($actual -ne $expectedSide){throw ('Complete board pixel check failed at cell '+$index)}
        }
    }finally{$bitmap.Dispose()}
}
function Assert-NoEarlyWin([hashtable]$Board){
    foreach($side in @('black','white')){foreach($index in @($Board.Keys)){
        if($Board[$index] -ne $side){continue};$row=[int][Math]::Floor($index/9);$column=$index%9
        foreach($step in @(@(0,1),@(1,0),@(1,1),@(1,-1))){
            $count=0
            for($n=0;$n -lt 5;$n++){$r=$row+$n*$step[0];$c=$column+$n*$step[1];if($r -lt 0 -or $r -ge 9 -or $c -lt 0 -or $c -ge 9){break};$key=[int]($r*9+$c);if(-not $Board.ContainsKey($key) -or $Board[$key] -ne $side){break};$count++}
            if($count -eq 5){throw 'Fixture produced an earlier five-in-a-row.'}
        }
    }}
}
$results=[Collections.Generic.List[object]]::new()
$script:owned=$null
$report=[ordered]@{schema='qi-release-win-directions-v1';run_root=$runRoot;started_at_utc=[DateTime]::UtcNow.ToString('o');executable=$executable;executable_sha256=$delivery.release_sha256;backend='inherited default, no backend override';cases_requested=8;cases_passed=0;status='running';error=$null;close_requested=$false;exit_code=$null}
try{
    # Preserve the environment and stdout/stderr behavior of a normal launch.
    $script:owned=Start-Process -FilePath $executable -WorkingDirectory $projectRoot -WindowStyle Normal -PassThru
    $null=$script:owned.Handle
    $report.process_id=$script:owned.Id
    $report.process_start_utc=$script:owned.StartTime.ToUniversalTime().ToString('o')
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do{$script:owned.Refresh();if($script:owned.HasExited){throw ('Release exited before window verification: '+$script:owned.ExitCode)};if($script:owned.MainWindowTitle -eq 'Qi 五子棋'){break};Start-Sleep -Milliseconds 50}while($watch.ElapsedMilliseconds -lt 8000)
    Start-Sleep -Milliseconds 600
    $script:window=Focus-OwnedWindow $script:owned
    $bounds=[QiStressNative+Rect]::new();$null=[QiStressNative]::GetClientRect($script:window,[ref]$bounds)
    if($bounds.Right -ne 690 -or $bounds.Bottom -ne 870){throw 'This window verification requires a 690x870 client.'}
    foreach($case in $cases){
        [QiStressNative]::Click($script:window,$script:owned.Id,645,30,60,220)
        $expected=@{}
        $emptyCapture=Save-OwnedClient $script:owned (Join-Path $runRoot ($case.name+'-start.png'))
        Assert-CaptureBoard $emptyCapture.path $expected
        $retries=0;$moveNumber=0
        foreach($index in $case.moves){
            $index=[int]$index
            if($expected.ContainsKey($index)){throw 'Fixture repeated an occupied cell.'}
            Assert-NoEarlyWin $expected
            $side=if($moveNumber%2 -eq 0){'black'}else{'white'}
            $point=Get-Point $index;$confirmed=$false
            for($attempt=0;$attempt -lt 3;$attempt++){
                $script:window=Get-OwnedWindow $script:owned
                [QiStressNative]::Click($script:window,$script:owned.Id,$point.x,$point.y,60,220)
                $actual=Read-Cell $index
                if($actual -eq $side){$confirmed=$true;break}
                if($actual -ne 'empty'){throw 'Window placed the wrong player.'}
                $retries++
            }
            if(-not $confirmed){throw 'Move input never produced its expected stone.'}
            $expected[$index]=$side;$moveNumber++
        }
        $terminalPoint=Get-Point 80
        [QiStressNative]::Click($script:window,$script:owned.Id,$terminalPoint.x,$terminalPoint.y,60,220)
        $winCapture=Save-OwnedClient $script:owned (Join-Path $runRoot ($case.name+'-win-terminal.png'))
        Assert-CaptureBoard $winCapture.path $expected
        [QiStressNative]::Click($script:window,$script:owned.Id,645,30,60,220)
        $resetCapture=Save-OwnedClient $script:owned (Join-Path $runRoot ($case.name+'-reset.png'))
        Assert-CaptureBoard $resetCapture.path @{}
        $entry=[pscustomobject]@{case=$case.name;winner=$case.winner;direction=$case.direction;moves=$moveNumber;input_retries=$retries;all_81_cells_match=$true;terminal_empty_cell_rejected=$true;reset_all_cells_empty=$true;win_capture=$winCapture;reset_capture=$resetCapture}
        $results.Add($entry);$report.cases_passed++
        $entry|ConvertTo-Json -Depth 8|Set-Content -LiteralPath (Join-Path $runRoot ($case.name+'.json')) -Encoding UTF8
    }
    $report.status='passed'
}catch{$report.status='failed';$report.error=$_.Exception.Message}
finally{
    if($script:owned){
        $script:owned.Refresh()
        if($script:owned.HasExited){$report.unexpected_exit_before_close=$true;$report.exit_code=$script:owned.ExitCode}
        else{
            $report.close_requested_at_utc=[DateTime]::UtcNow.ToString('o')
            $report.close_requested=$script:owned.CloseMainWindow()
            $report.exited_within_3s=$script:owned.WaitForExit(3000)
            if($report.exited_within_3s){$report.exit_code=$script:owned.ExitCode}
        }
    }
    if($report.status -eq 'passed' -and (-not $report.close_requested -or $report.exit_code -ne 0)){$report.status='failed';$report.error='Owned window did not close normally after the cases.'}
    $report.finished_at_utc=[DateTime]::UtcNow.ToString('o');$report.cases=@($results.ToArray())
    $report|ConvertTo-Json -Depth 12|Set-Content -LiteralPath (Join-Path $runRoot 'result.json') -Encoding UTF8
    $report|ConvertTo-Json -Depth 12|Set-Content -LiteralPath 'target/verification/win-directions-active.json' -Encoding UTF8
}
[pscustomobject]@{status=$report.status;run_root=$runRoot;cases_passed=$report.cases_passed;close_requested=$report.close_requested;exit_code=$report.exit_code;error=$report.error}|ConvertTo-Json
if($report.status -ne 'passed'){exit 1}
