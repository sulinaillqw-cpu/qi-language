# Functions only. Dot-sourcing this file never starts or stops a process.
Set-StrictMode -Version Latest

function Assert-GomokuMonitorPath {
    param([Parameter(Mandatory)][string]$Path, [switch]$AllowRoot)
    $allowed = [IO.Path]::GetFullPath('F:\qi语言\verification\gomoku-monitor').TrimEnd('\')
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\')
    if (($AllowRoot -and $full.Equals($allowed, [StringComparison]::OrdinalIgnoreCase)) -or
        $full.StartsWith($allowed + '\', [StringComparison]::OrdinalIgnoreCase)) {
        $cursor = $full
        while ($cursor) {
            if (Test-Path -LiteralPath $cursor) {
                $item = Get-Item -LiteralPath $cursor -Force -ErrorAction Stop
                if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                    throw [InvalidOperationException]::new('Monitor paths cannot traverse reparse points.')
                }
            }
            $parent = [IO.Path]::GetDirectoryName($cursor)
            if ($parent -eq $cursor) { break }
            $cursor = $parent
        }
        return $full
    }
    throw [InvalidOperationException]::new('Monitor output must stay in the fixed verification directory.')
}

function New-GomokuMonitorDirectory {
    param([Parameter(Mandatory)][string]$Path, [switch]$AllowRoot)
    $full = Assert-GomokuMonitorPath -Path $Path -AllowRoot:$AllowRoot
    if (-not (Test-Path -LiteralPath $full)) { $null = New-Item -ItemType Directory -Path $full -ErrorAction Stop }
    $null = Assert-GomokuMonitorPath -Path $full -AllowRoot:$AllowRoot
    return $full
}

function Write-GomokuMonitorJsonNew {
    param([Parameter(Mandatory)][string]$Path, [Parameter(Mandatory)]$Value)
    $full = Assert-GomokuMonitorPath -Path $Path
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes(($Value | ConvertTo-Json -Depth 10) + "`n")
    $stream = [IO.FileStream]::new($full, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read)
    try { $stream.Write($bytes, 0, $bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
}

function Get-GomokuSafeError {
    param([Parameter(Mandatory)][Exception]$Exception)
    # Message, stack, invocation text, and arbitrary data are deliberately excluded.
    return [ordered]@{ type = $Exception.GetType().FullName; hresult = ('0x{0:X8}' -f ([long]$Exception.HResult -band 4294967295L)) }
}

function Get-GomokuUnsignedHex {
    param([int]$ExitCode)
    return '0x{0:X8}' -f ([long]$ExitCode -band 4294967295L)
}

function ConvertFrom-GomokuEventInteger {
    param([string]$Value)
    if ($Value -match '^0x([0-9a-fA-F]{1,16})$') { return [Convert]::ToUInt64($Matches[1], 16) }
    if ($Value -match '^\d{1,20}$') { return [ulong]::Parse($Value, [Globalization.CultureInfo]::InvariantCulture) }
    return $null
}

function ConvertFrom-GomokuEventTime {
    param([string]$Value)
    try {
        $number = ConvertFrom-GomokuEventInteger -Value $Value
        if ($null -ne $number) { return [DateTime]::FromFileTimeUtc([long]$number) }
        $parsed = [DateTimeOffset]::MinValue
        if ([DateTimeOffset]::TryParse($Value, [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::AssumeUniversal, [ref]$parsed)) { return $parsed.UtcDateTime }
    } catch { }
    return $null
}

function Get-GomokuEventField {
    param([Collections.IDictionary]$Fields, [string[]]$Names)
    foreach ($name in $Names) { if ($Fields.Contains($name)) { return [string]$Fields[$name] } }
    return $null
}

function ConvertTo-GomokuEventCandidate {
    param([Parameter(Mandatory)]$Event)
    # XML is parsed in memory only. Neither XML nor Event.Message is logged.
    [xml]$xml = $Event.ToXml()
    $fields = [ordered]@{}
    foreach ($node in @($xml.Event.EventData.Data)) {
        if ($null -ne $node -and $node.HasAttribute('Name')) { $fields[$node.GetAttribute('Name')] = $node.InnerText }
    }
    $eventId = [int]$Event.Id
    if ($eventId -notin @(1000, 1001, 1002)) { return $null }
    $report = Get-GomokuEventField $fields @('IntegratorReportId', 'ReportId', 'ReportIdentifier')
    $reportGuid = [guid]::Empty
    if (-not [guid]::TryParse($report, [ref]$reportGuid) -or $reportGuid -eq [guid]::Empty) { $report = $null }
    else { $report = $reportGuid.ToString('D') }
    return [pscustomobject]@{
        Id = $eventId; RecordId = [long]$Event.RecordId; TimeUtc = $Event.TimeCreated.ToUniversalTime()
        Fields = $fields; ReportId = $report
    }
}

function Select-GomokuProcessEvents {
    param([object[]]$Events, [int]$AppProcessId, [DateTime]$AppStartUtc, [string]$AppPath,
        [DateTime]$FromUtc, [DateTime]$ToUtc)
    $candidates = @()
    foreach ($event in $Events) {
        try {
            $candidate = ConvertTo-GomokuEventCandidate -Event $event
            if ($null -ne $candidate -and $candidate.TimeUtc -ge $FromUtc -and $candidate.TimeUtc -le $ToUtc) { $candidates += $candidate }
        } catch { } # Invalid event data is never copied into the report.
    }
    $direct = @()
    foreach ($candidate in $candidates) {
        $fields = $candidate.Fields
        $eventPid = ConvertFrom-GomokuEventInteger (Get-GomokuEventField $fields @('ProcessId','FaultingProcessId','AppProcessId','Pid'))
        $eventStart = ConvertFrom-GomokuEventTime (Get-GomokuEventField $fields @('ProcessCreationTime','ProcessStartTime','StartTime'))
        if ($null -eq $eventPid -or $eventPid -ne $AppProcessId -or $null -eq $eventStart -or
            [Math]::Abs(($eventStart - $AppStartUtc).TotalSeconds) -gt 1) { continue }
        $identity = Get-GomokuEventField $fields @('AppPath','ApplicationPath','ExePath','ExeFileName','ApplicationName','AppName')
        # Require an executable identity as well as PID + creation time; System.Execution is the provider PID.
        if ([string]::IsNullOrWhiteSpace($identity)) { continue }
        $identityMatch = $identity.Equals($AppPath, [StringComparison]::OrdinalIgnoreCase) -or
            $identity.Equals([IO.Path]::GetFileName($AppPath), [StringComparison]::OrdinalIgnoreCase)
        if (-not $identityMatch) { continue }
        $direct += $candidate
    }
    $reports = @($direct | Where-Object { $_.ReportId } | ForEach-Object { $_.ReportId })
    $selected = @()
    foreach ($candidate in $candidates) {
        $isDirect = $candidate -in $direct
        if (-not $isDirect -and -not ($candidate.Id -eq 1001 -and $candidate.ReportId -and $candidate.ReportId -in $reports)) { continue }
        $safe = [ordered]@{
            event_id = $candidate.Id; record_id = $candidate.RecordId; time_utc = $candidate.TimeUtc.ToString('o')
            app_pid = $AppProcessId; app_start_utc = $AppStartUtc.ToString('o')
            app_name = [IO.Path]::GetFileName($AppPath)
            match = $(if ($isDirect) { 'pid_creation_time_executable' } else { 'report_id_linked_to_direct_match' })
        }
        if ($candidate.ReportId) { $safe.report_id = $candidate.ReportId }
        $exception = Get-GomokuEventField $candidate.Fields @('ExceptionCode')
        if ($exception -match '^(?:0x)?([0-9a-fA-F]{8})$') { $safe.exception_code = '0x' + $Matches[1].ToUpperInvariant() }
        $selected += [pscustomobject]$safe
    }
    return $selected
}

function Get-GomokuApplicationEvents {
    param([DateTime]$FromUtc, [DateTime]$ToUtc)
    try {
        return @(Get-WinEvent -FilterHashtable @{ LogName='Application'; Id=1000,1001,1002; StartTime=$FromUtc; EndTime=$ToUtc } -MaxEvents 256 -ErrorAction Stop)
    } catch {
        if ($_.FullyQualifiedErrorId -like 'NoMatchingEventsFound*') { return @() }
        throw
    }
}

function Watch-GomokuProcess {
    param([Parameter(Mandatory)][Diagnostics.Process]$Process, [Parameter(Mandatory)][string]$RunDirectory,
        [Parameter(Mandatory)][string]$AppPath, [Parameter(Mandatory)][string]$AppSha256,
        [ValidateSet('foreground','background','synthetic')][string]$Mode = 'synthetic',
        [scriptblock]$EventQuery = ${function:Get-GomokuApplicationEvents},
        [ValidateRange(0,10)][int]$EventDelaySeconds = 2)
    $run = Assert-GomokuMonitorPath $RunDirectory
    $heartbeatStream = $null
    try {
        # Keep the native handle alive before any polling or log query, including very fast exits.
        $null = $Process.Handle
        $appStart = $Process.StartTime.ToUniversalTime()
        $helper = [Diagnostics.Process]::GetCurrentProcess()
        $started = [DateTime]::UtcNow
        Write-GomokuMonitorJsonNew (Join-Path $run 'start.json') ([ordered]@{
            schema=1; state='observing'; mode=$Mode; app_path=$AppPath; app_sha256=$AppSha256
            app_pid=$Process.Id; app_start_utc=$appStart.ToString('o'); monitor_observed_start_utc=$started.ToString('o')
            monitor_pid=$PID; monitor_start_utc=$helper.StartTime.ToUniversalTime().ToString('o')
            environment='inherited_without_changes'; stdout_stderr='not_redirected_or_captured'
        })
        $heartbeatPath = Assert-GomokuMonitorPath (Join-Path $run 'heartbeat.jsonl')
        $heartbeatStream = [IO.FileStream]::new($heartbeatPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read)
        $windowSeen = $false
        $lastBeat = [DateTime]::MinValue
        while ($true) {
            $Process.Refresh()
            if (-not $Process.HasExited) {
                try { if ($Process.MainWindowHandle -ne [IntPtr]::Zero) { $windowSeen = $true } } catch { }
            }
            $now = [DateTime]::UtcNow
            if (($now - $lastBeat).TotalSeconds -ge 5) {
                $line = ([ordered]@{ time_utc=$now.ToString('o'); monitor_pid=$PID; app_pid=$Process.Id; window_seen=$windowSeen; state='observing' } | ConvertTo-Json -Compress) + "`n"
                $bytes = [Text.UTF8Encoding]::new($false).GetBytes($line)
                $heartbeatStream.Write($bytes,0,$bytes.Length); $heartbeatStream.Flush($true); $lastBeat=$now
            }
            if ($Process.WaitForExit(100)) { break }
        }
        $observedExit = [DateTime]::UtcNow
        $exitCode = [int]$Process.ExitCode
        $exitTime = $observedExit; $exitTimeSource = 'monitor_observation'
        try { $exitTime = $Process.ExitTime.ToUniversalTime(); $exitTimeSource = 'process_exit_time' } catch { }
        $exitRecord = [ordered]@{
            schema=1; state='exited'; app_pid=$Process.Id; app_start_utc=$appStart.ToString('o')
            exit_utc=$exitTime.ToString('o'); exit_time_source=$exitTimeSource; monitor_observed_exit_utc=$observedExit.ToString('o')
            window_seen=$windowSeen; window_sampling_ms=100; exit_signed=$exitCode; exit_hex=(Get-GomokuUnsignedHex $exitCode)
            cause='not_determined'; zero_exit_does_not_prove_user_close=$true
        }
        # This durable write precedes optional event-log access and delay.
        Write-GomokuMonitorJsonNew (Join-Path $run 'exit.json') $exitRecord
        $heartbeatStream.Dispose(); $heartbeatStream=$null
        $fromUtc = $appStart.AddSeconds(-2)
        $toUtc = $exitTime.AddSeconds($EventDelaySeconds)
        if ($EventDelaySeconds -gt 0) { Start-Sleep -Seconds $EventDelaySeconds }
        $eventsReport = [ordered]@{
            schema=1; status='available'; log='Application'; requested_event_ids=@(1000,1001,1002)
            from_utc=$fromUtc.ToString('o'); to_utc=$toUtc.ToString('o'); query_limit=256
            unmatched_records_not_saved=$true; raw_message_xml_not_saved=$true; events=@()
        }
        try {
            $rawEvents = @(& $EventQuery $fromUtc $toUtc)
            $eventsReport.events = @(Select-GomokuProcessEvents -Events $rawEvents -AppProcessId $Process.Id -AppStartUtc $appStart -AppPath $AppPath -FromUtc $fromUtc -ToUtc $toUtc)
        } catch {
            $eventsReport.status='unavailable'; $eventsReport.error=Get-GomokuSafeError $_.Exception
        }
        Write-GomokuMonitorJsonNew (Join-Path $run 'events.json') $eventsReport
        Write-GomokuMonitorJsonNew (Join-Path $run 'complete.json') ([ordered]@{schema=1; state='complete'; monitor_completed_utc=[DateTime]::UtcNow.ToString('o'); app_pid=$Process.Id; events_status=$eventsReport.status})
        return [pscustomobject]$exitRecord
    } catch {
        $errorPath = Join-Path $run 'monitor-error.json'
        if (-not (Test-Path -LiteralPath $errorPath)) {
            try { Write-GomokuMonitorJsonNew $errorPath ([ordered]@{ schema=1; state='observation_gap'; time_utc=[DateTime]::UtcNow.ToString('o'); error=(Get-GomokuSafeError $_.Exception); app_termination_requested=$false }) } catch { }
        }
        throw
    } finally {
        if ($null -ne $heartbeatStream) { $heartbeatStream.Dispose() }
        # No close/kill request. Releasing our handle never terminates the app.
    }
}
