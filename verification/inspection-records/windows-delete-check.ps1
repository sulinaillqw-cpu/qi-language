#Requires -Version 7.0
param(
    [Parameter(Mandatory)][string]$ExePath,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [int]$TimeoutSeconds = 30
)
$ErrorActionPreference = 'Stop'
$helper = Join-Path $PSScriptRoot 'windows-check-388.ps1'
$parseErrors = $null
$tokens = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($helper, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count) { throw 'Cannot parse the existing UI automation helper.' }
foreach ($statement in $ast.FindAll({ param($node) $node -is [Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'Add-Type' }, $true)) {
    . ([scriptblock]::Create($statement.Extent.Text))
}
[Windows.Automation.AutomationElement]::RootElement | Out-Null
[Windows.Automation.ClientSettings]::RegisterClientSideProviders([UIAutomationClientsideProviders.UIAutomationClientSideProviders]::ClientSideProviderDescriptionTable)
$names = @('Wait-InspectionCondition', 'Get-InspectionElements', 'Get-InspectionButton', 'Invoke-InspectionButton',
    'Get-InspectionValueElement', 'Set-InspectionValue', 'Test-InspectionText', 'Save-InspectionTree',
    'Start-InspectionApp', 'Stop-InspectionApp', 'Get-InspectionFileDialog', 'Complete-InspectionFileDialog',
    'Export-InspectionJson', 'Add-InspectionStep')
$definitions = $ast.FindAll({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in $names }, $true)
if ($definitions.Count -ne $names.Count) { throw 'Required existing UI helpers are missing.' }
foreach ($definition in $definitions) { . ([scriptblock]::Create($definition.Extent.Text)) }
$script:inspectionExe = (Resolve-Path -LiteralPath $ExePath).Path
$script:evidenceRoot = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $script:evidenceRoot) { throw 'Choose a new evidence directory.' }
$script:dataDirectory = Join-Path $script:evidenceRoot ('data-' + [guid]::NewGuid().ToString('N'))
$script:outputDirectory = Join-Path $script:evidenceRoot 'output'
[IO.Directory]::CreateDirectory($script:dataDirectory) | Out-Null
[IO.Directory]::CreateDirectory($script:outputDirectory) | Out-Null
$script:utf8 = [Text.UTF8Encoding]::new($false)
$script:steps = [Collections.Generic.List[object]]::new()
$script:ownedProcess = $null
$script:mainWindow = $null
$script:reader = $null
$script:database = Join-Path $script:dataDirectory 'inspection.sqlite3'
$script:probe = Join-Path $PSScriptRoot 'sqlite-operation-probe.py'
$script:python = (& py -3 -c 'import sys; print(sys.executable)').Trim()
if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve Python for independent SQLite checks.' }
$script:currentStep = 'startup'

function Read-DeleteStore([string]$Name) {
    $result = & $script:python -B $script:probe read --database $script:database --output (Join-Path $script:evidenceRoot ($Name + '-store.json'))
    if ($LASTEXITCODE -ne 0) { throw 'Independent read-only SQLite check failed.' }
    return ($result | ConvertFrom-Json)
}

function Assert-SameStore($Before, $After) {
    if ($Before.storage_version -ne $After.storage_version -or $Before.revision -ne $After.revision -or
        $Before.payload_sha256 -cne $After.payload_sha256) { throw 'A canceled or failed delete changed committed state.' }
}

function Add-DeleteRecord([string]$Title) {
    Invoke-InspectionButton -Name '新增记录'
    Set-InspectionValue -Label '标题' -Value $Title
    Set-InspectionValue -Label '类别' -Value '设备' -Last
    Set-InspectionValue -Label '备注' -Value "删除流程😀`r`n完整字段核对"
    Invoke-InspectionButton -Name '保存记录'
    Wait-InspectionCondition { (Test-InspectionText -Text '显示 1 条记录') -and (Test-InspectionText -Text $Title -Contains) } 'saved synthetic record' | Out-Null
}

function Start-DeleteReader {
    $script:ready = Join-Path $script:evidenceRoot 'reader-ready.json'
    $script:release = Join-Path $script:evidenceRoot 'reader-release.signal'
    $script:readerResult = Join-Path $script:evidenceRoot 'reader-result.json'
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $script:python
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($argument in @('-B', $script:probe, 'hold', '--database', $script:database, '--output', $script:readerResult,
            '--ready', $script:ready, '--release', $script:release, '--max-seconds', '120')) { $start.ArgumentList.Add($argument) }
    $script:reader = [Diagnostics.Process]::new()
    $script:reader.StartInfo = $start
    $script:reader.Start() | Out-Null
    $script:readerOut = $script:reader.StandardOutput.ReadToEndAsync()
    $script:readerError = $script:reader.StandardError.ReadToEndAsync()
    Wait-InspectionCondition {
        if ($script:reader.HasExited) { throw 'Shared-reader exited before ready.' }
        Test-Path -LiteralPath $script:ready
    } 'independent SHARED transaction' | Out-Null
    $ready = Get-Content -LiteralPath $script:ready -Raw | ConvertFrom-Json
    if ($ready.status -cne 'ready' -or $ready.lock -cne 'SHARED' -or $ready.pid -ne $script:reader.Id) {
        throw 'The owned reader did not confirm its read transaction.'
    }
    return $ready
}

function Stop-DeleteReader {
    if (-not $script:reader) { return }
    [IO.File]::WriteAllText($script:release, 'release', $script:utf8)
    if (-not $script:reader.WaitForExit(5000)) {
        $script:reader.Kill()
        throw 'Owned SQLite reader did not release after its handshake.'
    }
    [IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'reader.stdout.log'), $script:readerOut.GetAwaiter().GetResult(), $script:utf8)
    [IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'reader.stderr.log'), $script:readerError.GetAwaiter().GetResult(), $script:utf8)
    if ($script:reader.ExitCode -ne 0) { throw 'Owned SQLite reader failed.' }
    $script:reader = $null
}

function Assert-ExportMatchesStore([string]$Path, $Store) {
    $export = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json
    if (($export | ConvertTo-Json -Depth 20 -Compress) -cne ($Store.snapshot | ConvertTo-Json -Depth 20 -Compress)) {
        throw 'GUI export differs from the complete committed snapshot.'
    }
}

$started = [DateTime]::UtcNow
try {
    Start-InspectionApp
    Add-DeleteRecord '待删除巡检😀'
    $before = Read-DeleteStore 'before'
    if ($before.revision -ne 1 -or $before.snapshot.next_id -ne 2 -or $before.snapshot.records[0].id -ne 1) { throw 'Unexpected initial synthetic database.' }
    Add-InspectionStep 'add-original-record' $before
    $script:currentStep = 'cancel-delete'
    Invoke-InspectionButton -Name '删除'
    Wait-InspectionCondition { Get-InspectionButton -Name '确认删除' } 'delete confirmation' | Out-Null
    Invoke-InspectionButton -Name '取消删除'
    Assert-SameStore $before (Read-DeleteStore 'after-cancel')
    if (-not (Test-InspectionText -Text '待删除巡检😀' -Contains)) { throw 'Canceled delete removed the visible record.' }
    Add-InspectionStep 'cancel-delete-preserves-full-store'
    $script:currentStep = 'delete-storage-busy'
    Start-DeleteReader | Out-Null
    Invoke-InspectionButton -Name '删除'
    Invoke-InspectionButton -Name '确认删除'
    Wait-InspectionCondition { Test-InspectionText -Text '删除未完成，请重试或取消删除' } 'failed storage delete feedback' | Out-Null
    Invoke-InspectionButton -Name '查看详情'
    Wait-InspectionCondition { (Test-InspectionText -Text 'CommitFailed' -Contains) -and (Test-InspectionText -Text 'database is locked' -Contains) } 'actual COMMIT Busy diagnostic' | Out-Null
    Assert-SameStore $before (Read-DeleteStore 'after-failed-delete')
    if (-not (Test-InspectionText -Text '待删除巡检😀' -Contains)) { throw 'Failed delete changed committed list view.' }
    Save-InspectionTree -Name 'delete-storage-busy'
    Add-InspectionStep 'delete-commit-busy-preserves-revision-and-payload'
    Stop-DeleteReader
    $script:currentStep = 'retry-delete'
    Invoke-InspectionButton -Name '确认删除'
    Wait-InspectionCondition { Test-InspectionText -Text '显示 0 条记录' } 'delete committed after lock release' | Out-Null
    $deleted = Read-DeleteStore 'after-delete'
    if ($deleted.revision -ne 2 -or $deleted.snapshot.next_id -ne 2 -or $deleted.snapshot.records.Count -ne 0) { throw 'Delete did not preserve monotonic ID or commit exactly once.' }
    Add-InspectionStep 'retry-delete-commits-once-preserves-next-id' $deleted
    $script:currentStep = 'reopen-deleted-store'
    Stop-InspectionApp
    Start-InspectionApp
    Wait-InspectionCondition { Test-InspectionText -Text '显示 0 条记录' } 'reopened empty committed store' | Out-Null
    Assert-SameStore $deleted (Read-DeleteStore 'after-reopen')
    $emptyExport = Join-Path $script:outputDirectory 'empty-after-delete.json'
    Export-InspectionJson -Path $emptyExport
    Assert-ExportMatchesStore $emptyExport $deleted
    Add-InspectionStep 'reopen-and-export-deleted-store'
    $script:currentStep = 'add-after-delete'
    Add-DeleteRecord '删除后新增😀'
    $added = Read-DeleteStore 'after-new-add'
    if ($added.revision -ne 3 -or $added.snapshot.next_id -ne 3 -or $added.snapshot.records.Count -ne 1 -or $added.snapshot.records[0].id -ne 2) { throw 'A deleted ID was reused or the next addition committed incorrectly.' }
    $finalExport = Join-Path $script:outputDirectory 'new-record-after-delete.json'
    Export-InspectionJson -Path $finalExport
    Assert-ExportMatchesStore $finalExport $added
    Stop-InspectionApp
    Start-InspectionApp
    Assert-SameStore $added (Read-DeleteStore 'final-reopen')
    Wait-InspectionCondition { Test-InspectionText -Text '删除后新增😀' -Contains } 'new record after second reopen' | Out-Null
    Add-InspectionStep 'next-add-uses-next-id-and-reopens' $added
    Save-InspectionTree -Name 'completed-delete-flow'
    Stop-InspectionApp
    $result = @{ requirements_version = 417; status = 'passed'; execution_location = 'development_machine';
        started_utc = $started.ToString('o'); completed_utc = [DateTime]::UtcNow.ToString('o');
        executable = $script:inspectionExe; exe_sha256 = (Get-FileHash -LiteralPath $script:inspectionExe).Hash.ToLowerInvariant();
        data_directory = $script:dataDirectory; steps = $script:steps }
} catch {
    $failure = $_
    try { Save-InspectionTree -Name 'failure-tree' } catch { }
    $result = @{ requirements_version = 417; status = 'failed'; step = $script:currentStep;
        message = $failure.Exception.Message; script_stack = $failure.ScriptStackTrace; steps = $script:steps }
    throw $failure
} finally {
    $cleanupErrors = [Collections.Generic.List[string]]::new()
    try { if ($script:reader) { Stop-DeleteReader } } catch { $cleanupErrors.Add($_.Exception.Message) }
    try { if ($script:ownedProcess) { Stop-InspectionApp } } catch { $cleanupErrors.Add($_.Exception.Message) }
    if ($cleanupErrors.Count) {
        if (-not $result) { $result = @{ requirements_version = 417; steps = $script:steps } }
        $result.status = 'failed'
        $result.cleanup_errors = @($cleanupErrors)
    }
    if ($result) { [IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'result.json'), ($result | ConvertTo-Json -Depth 25), $script:utf8) }
    if ($cleanupErrors.Count) { throw ('Acceptance cleanup failed. ' + ($cleanupErrors -join ' ')) }
}
