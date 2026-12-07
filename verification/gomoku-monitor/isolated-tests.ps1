#requires -Version 7.0
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'monitor-core.ps1')
$testRoot = New-GomokuMonitorDirectory (Join-Path $PSScriptRoot ('isolated-' + [guid]::NewGuid().ToString('N')))
$checks = [Collections.Generic.List[string]]::new()
$pwsh = Join-Path $PSHOME 'pwsh.exe'
function Assert-Test { param([bool]$Condition,[string]$Name) if (-not $Condition) { throw "Isolated check failed: $Name" }; $checks.Add($Name) }
function New-TestDirectory { param([string]$Name) return New-GomokuMonitorDirectory (Join-Path $testRoot $Name) }
function Start-SyntheticChild {
    param([string]$Code)
    $encoded=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($Code))
    $child=Start-Process -FilePath $pwsh -ArgumentList "-NoLogo -NoProfile -NonInteractive -EncodedCommand $encoded" -WindowStyle Hidden -PassThru
    $null=$child.Handle
    return $child
}
function New-TestEvent {
    param([int]$Id,[long]$RecordId,[Collections.IDictionary]$Fields,[DateTime]$TimeUtc)
    $data = foreach ($key in $Fields.Keys) { '<Data Name="' + [Security.SecurityElement]::Escape($key) + '">' + [Security.SecurityElement]::Escape([string]$Fields[$key]) + '</Data>' }
    $event=[pscustomobject]@{Id=$Id; RecordId=$RecordId; TimeCreated=$TimeUtc; FixtureXml=('<Event><EventData>' + ($data -join '') + '</EventData></Event>'); Message='SYNTHETIC_PRIVATE_MARKER_DO_NOT_SAVE'}
    $event | Add-Member -MemberType ScriptMethod -Name ToXml -Value { return $this.FixtureXml }
    return $event
}

$cases=@(
    @{name='fast-zero';code='exit 0';signed=0;hex='0x00000000'},
    @{name='nonzero';code='exit 7';signed=7;hex='0x00000007'},
    @{name='signed-native';code='[Environment]::Exit(-1073741819)';signed=-1073741819;hex='0xC0000005'},
    @{name='delayed';code='Start-Sleep -Milliseconds 600; exit 0';signed=0;hex='0x00000000'}
)
foreach ($case in $cases) {
    $run=New-TestDirectory $case.name
    $child=Start-SyntheticChild $case.code
    $null=Watch-GomokuProcess -Process $child -RunDirectory $run -AppPath $pwsh -AppSha256 'synthetic' -EventDelaySeconds 0 -EventQuery { param($from,$to) @() }
    $exitRecord=Get-Content -LiteralPath (Join-Path $run 'exit.json') -Raw | ConvertFrom-Json
    Assert-Test ($exitRecord.exit_signed -eq $case.signed -and $exitRecord.exit_hex -eq $case.hex) ($case.name + '-signed-and-hex')
    Assert-Test (-not $exitRecord.window_seen) ($case.name + '-no-gui-window')
    Assert-Test (Test-Path -LiteralPath (Join-Path $run 'complete.json')) ($case.name + '-completed')
    $child.Dispose()
}

$run=New-TestDirectory 'event-access-denied'
$query={ param($from,$to)
    if (-not (Test-Path -LiteralPath (Join-Path $run 'exit.json'))) { throw [InvalidOperationException]::new('Exit was not durable before event query.') }
    throw [UnauthorizedAccessException]::new('SYNTHETIC_PRIVATE_MARKER_DO_NOT_SAVE')
}.GetNewClosure()
$child=Start-SyntheticChild 'exit 9'
$null=Watch-GomokuProcess -Process $child -RunDirectory $run -AppPath $pwsh -AppSha256 'synthetic' -EventDelaySeconds 0 -EventQuery $query
$eventReport=Get-Content -LiteralPath (Join-Path $run 'events.json') -Raw | ConvertFrom-Json
$exitRecord=Get-Content -LiteralPath (Join-Path $run 'exit.json') -Raw | ConvertFrom-Json
Assert-Test ($exitRecord.exit_signed -eq 9 -and $eventReport.status -eq 'unavailable') 'event-denied-preserves-exit'
Assert-Test ($eventReport.error.type -eq 'System.UnauthorizedAccessException') 'event-query-after-durable-exit'
$child.Dispose()

$gapRun=New-TestDirectory 'observer-write-failure'
Write-GomokuMonitorJsonNew (Join-Path $gapRun 'start.json') @{existing='must_not_overwrite'}
$child=Start-SyntheticChild 'Start-Sleep -Milliseconds 1500; exit 17'
$observerFailed=$false
try { $null=Watch-GomokuProcess -Process $child -RunDirectory $gapRun -AppPath $pwsh -AppSha256 'synthetic' -EventDelaySeconds 0 -EventQuery { param($from,$to) @() } } catch { $observerFailed=$true }
$child.Refresh()
Assert-Test ($observerFailed -and -not $child.HasExited) 'observer-failure-does-not-stop-child'
$gapRecord=Get-Content -LiteralPath (Join-Path $gapRun 'monitor-error.json') -Raw | ConvertFrom-Json
Assert-Test ($gapRecord.state -eq 'observation_gap' -and -not $gapRecord.app_termination_requested -and -not (Test-Path -LiteralPath (Join-Path $gapRun 'exit.json'))) 'observer-failure-records-gap-without-invented-exit'
Assert-Test ($child.WaitForExit(10000) -and $child.ExitCode -eq 17) 'observer-failed-child-exits-naturally'
$child.Dispose()

$now=[DateTime]::UtcNow
$reportId=[guid]::NewGuid().ToString('D')
$app='F:\qi语言\五子棋.exe'
$identity=@{ProcessId='123456';ProcessCreationTime=('0x{0:X}' -f $now.ToFileTimeUtc());AppPath=$app;IntegratorReportId=$reportId;ExceptionCode='c0000005';Secret='SYNTHETIC_PRIVATE_MARKER_DO_NOT_SAVE'}
$fixtures=@(
    (New-TestEvent 1000 1 $identity $now),
    (New-TestEvent 1001 2 @{ReportId=$reportId;P1='SYNTHETIC_PRIVATE_MARKER_DO_NOT_SAVE'} $now),
    (New-TestEvent 1000 3 @{ProcessId='999';ProcessCreationTime=$now.ToFileTimeUtc();AppPath=$app} $now),
    (New-TestEvent 1000 4 @{ProcessId='123456';ProcessCreationTime=$now.AddMinutes(-10).ToFileTimeUtc();AppPath=$app} $now),
    (New-TestEvent 1000 5 @{ProcessId='123456';ProcessCreationTime=$now.ToFileTimeUtc();AppPath='F:\other.exe'} $now),
    (New-TestEvent 1001 6 @{ReportId=[guid]::NewGuid().ToString();AppName='五子棋.exe'} $now),
    (New-TestEvent 1002 7 @{ProcessId='123456';StartTime=$now.ToFileTimeUtc();ExeFileName=$app} $now),
    (New-TestEvent 1000 8 @{ProcessId='123456';AppPath=$app} $now),
    (New-TestEvent 1000 9 $identity $now.AddHours(-1))
)
$selected=@(Select-GomokuProcessEvents -Events $fixtures -AppProcessId 123456 -AppStartUtc $now -AppPath $app -FromUtc $now.AddSeconds(-2) -ToUtc $now.AddSeconds(2))
Assert-Test (($selected.record_id -join ',') -eq '1,2,7') 'event-pid-start-path-report-and-time-matching'
$serialized=$selected | ConvertTo-Json -Depth 10
Assert-Test (-not $serialized.Contains('SYNTHETIC_PRIVATE_MARKER') -and -not $serialized.Contains('FixtureXml') -and -not $serialized.Contains('Secret')) 'event-field-whitelist'
Assert-Test ($selected[0].exception_code -eq '0xC0000005') 'event-exception-normalized'
Write-GomokuMonitorJsonNew (Join-Path $testRoot 'selected-events.json') $selected

$outsideRejected=$false
try { $null=Assert-GomokuMonitorPath 'F:\qi语言\verification\outside-monitor.json' } catch { $outsideRejected=$true }
Assert-Test $outsideRejected 'output-boundary-rejects-outside'
$collision=Join-Path $testRoot 'create-new.json'
Write-GomokuMonitorJsonNew $collision @{value='first'}
$original=[IO.File]::ReadAllText($collision)
$collisionRejected=$false
try { Write-GomokuMonitorJsonNew $collision @{value='second'} } catch { $collisionRejected=$true }
Assert-Test ($collisionRejected -and [IO.File]::ReadAllText($collision) -eq $original) 'create-new-never-overwrites'
$junction=Join-Path $testRoot 'reparse-fixture'
$junctionTarget=New-TestDirectory 'junction-target'
$null=New-Item -ItemType Junction -Path $junction -Target $junctionTarget
$reparseRejected=$false
try { $null=Assert-GomokuMonitorPath (Join-Path $junction 'blocked.json') } catch { $reparseRejected=$true }
Assert-Test $reparseRejected 'output-boundary-rejects-reparse'

# A separate hidden helper monitors a synthetic non-GUI child, then exits by itself.
$backgroundRun=New-TestDirectory 'hidden-helper'
$corePath=Join-Path $PSScriptRoot 'monitor-core.ps1'
$childEncoded=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes('Start-Sleep -Milliseconds 400; exit 13'))
$helperCode=@"
`$ErrorActionPreference='Stop'
. '$($corePath.Replace("'","''"))'
`$child=Start-Process -FilePath '$($pwsh.Replace("'","''"))' -ArgumentList '-NoLogo -NoProfile -NonInteractive -EncodedCommand $childEncoded' -WindowStyle Hidden -PassThru
`$null=`$child.Handle
`$null=Watch-GomokuProcess -Process `$child -RunDirectory '$($backgroundRun.Replace("'","''"))' -AppPath '$($pwsh.Replace("'","''"))' -AppSha256 'synthetic' -Mode synthetic -EventDelaySeconds 0 -EventQuery { param(`$from,`$to) @() }
"@
$helper=Start-SyntheticChild $helperCode
$helperFinished=$helper.WaitForExit(15000)
Assert-Test $helperFinished 'hidden-helper-completes-without-app-termination-request'
Assert-Test ($helper.ExitCode -eq 0 -and (Test-Path -LiteralPath (Join-Path $backgroundRun 'complete.json'))) 'hidden-helper-records-child'
$backgroundExit=Get-Content -LiteralPath (Join-Path $backgroundRun 'exit.json') -Raw | ConvertFrom-Json
Assert-Test ($backgroundExit.exit_signed -eq 13) 'hidden-helper-preserves-nonzero'
$helper.Dispose()

$productionFiles=@((Join-Path $PSScriptRoot 'monitor-core.ps1'), 'F:\qi语言\scripts\start-gomoku-monitored.ps1')
foreach ($file in $productionFiles) {
    $tokens=$null; $parseErrors=$null
    $ast=[Management.Automation.Language.Parser]::ParseFile($file,[ref]$tokens,[ref]$parseErrors)
    Assert-Test ($parseErrors.Count -eq 0) ('parse-' + [IO.Path]::GetFileName($file))
    $forbidden=@($ast.FindAll({param($node)
        ($node -is [Management.Automation.Language.CommandAst] -and $node.GetCommandName() -in @('Stop-Process','taskkill')) -or
        ($node -is [Management.Automation.Language.InvokeMemberExpressionAst] -and $node.Member.Value -in @('Kill','CloseMainWindow','PostMessage','SendMessage'))
    },$true))
    Assert-Test ($forbidden.Count -eq 0) ('no-app-close-or-kill-' + [IO.Path]::GetFileName($file))
}
$savedText=@(Get-ChildItem -LiteralPath $testRoot -File -Recurse | ForEach-Object { [IO.File]::ReadAllText($_.FullName) }) -join "`n"
Assert-Test (-not $savedText.Contains('SYNTHETIC_PRIVATE_MARKER')) 'all-saved-records-exclude-private-marker'
$summary=[ordered]@{schema=1; passed=$checks.Count; checks=@($checks); test_directory=$testRoot; finished_utc=[DateTime]::UtcNow.ToString('o'); actual_gomoku_launched=$false}
Write-GomokuMonitorJsonNew (Join-Path $testRoot 'test-result.json') $summary
[pscustomobject]@{passed=$checks.Count; test_directory=$testRoot; actual_gomoku_launched=$false}
