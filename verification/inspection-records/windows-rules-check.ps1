param(
    [Parameter(Mandatory = $true)][string] $ExePath,
    [string] $OutputDirectory = '',
    [ValidateSet('unspecified', 'development_machine', 'independent_target')][string] $TargetRelation = 'unspecified',
    [int] $TimeoutSeconds = 30
)

$ErrorActionPreference = 'Stop'
$helperPath = Join-Path $PSScriptRoot 'windows-check.ps1'
$parseErrors = $null
$tokens = $null
$helperAst = [System.Management.Automation.Language.Parser]::ParseFile($helperPath, [ref] $tokens, [ref] $parseErrors)
if ($parseErrors.Count) { throw 'Cannot parse the existing UIA helper script.' }
# Load the existing provider setup and named functions without executing its flow.
$setup = $helperAst.FindAll({ param($node) $node -is [System.Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'Add-Type' }, $true)
foreach ($statement in $setup) { . ([scriptblock]::Create($statement.Extent.Text)) }
[System.Windows.Automation.AutomationElement]::RootElement | Out-Null
$proxyTable = [UIAutomationClientsideProviders.UIAutomationClientSideProviders]::ClientSideProviderDescriptionTable
[System.Windows.Automation.ClientSettings]::RegisterClientSideProviders($proxyTable)
$helperNames = @('Wait-InspectionCondition', 'Get-InspectionElements', 'Get-InspectionButton', 'Invoke-InspectionButton',
    'Get-InspectionValueElement', 'Set-InspectionValue', 'Get-InspectionDraftValue', 'Test-InspectionText',
    'Save-InspectionTree', 'Stop-InspectionApp', 'Add-InspectionStep')
$helperDefinitions = $helperAst.FindAll({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in $helperNames }, $true)
if ($helperDefinitions.Count -ne $helperNames.Count) { throw 'Required UIA helpers are missing.' }
foreach ($definition in $helperDefinitions) { . ([scriptblock]::Create($definition.Extent.Text)) }

$script:inspectionExe = (Resolve-Path -LiteralPath $ExePath).Path
if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $OutputDirectory = Join-Path (Get-Location).Path ('windows-rules-' + [guid]::NewGuid().ToString('N'))
}
$script:evidenceRoot = [System.IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $script:evidenceRoot) { throw 'Use a new evidence directory.' }
$script:dataDirectory = Join-Path $script:evidenceRoot ('data-' + [guid]::NewGuid().ToString('N'))
[System.IO.Directory]::CreateDirectory($script:dataDirectory) | Out-Null
$script:utf8 = [System.Text.UTF8Encoding]::new($false)
$script:steps = [System.Collections.Generic.List[object]]::new()
$script:actions = [System.Collections.Generic.List[object]]::new()
$script:ownedProcess = $null
$script:mainWindow = $null
$script:currentStep = 'startup'
$script:ruleLabel = '已处理记录必须填写备注（本次会话）'
$script:databasePath = Join-Path $script:dataDirectory 'inspection.sqlite3'
$script:title = '回调验收😀'
$script:category = '设备'
$script:resolvedNotes = "已更换接地线😀`r`n复核完成"
$script:machine = [pscustomobject] @{ name = [System.Environment]::MachineName;
    os = [System.Runtime.InteropServices.RuntimeInformation]::OSDescription;
    process_architecture = [System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString();
    powershell_version = $PSVersionTable.PSVersion.ToString() }

function Start-RulesApp {
    $arguments = '--data-dir "' + $script:dataDirectory + '"'
    $script:ownedProcess = Start-Process -FilePath $script:inspectionExe -ArgumentList $arguments -WindowStyle Hidden -PassThru
    $handle = Wait-InspectionCondition {
        $candidate = [QiInspectionWindow]::Find($script:ownedProcess.Id, 'Qi 巡检记录')
        if ($candidate -ne [IntPtr]::Zero) { return $candidate }
        return $null
    } 'owned rules application window'
    [QiInspectionWindow]::ShowWindow($handle, 4) | Out-Null
    $script:mainWindow = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
    Wait-InspectionCondition { Get-InspectionButton -Name '新增记录' } 'loaded rules session' | Out-Null
}

function Get-RuleCheckbox {
    foreach ($element in @(Get-InspectionElements -Root $script:mainWindow -Type ([System.Windows.Automation.ControlType]::CheckBox))) {
        if ($element.Current.Name -ceq $script:ruleLabel -and $element.Current.IsEnabled) { return $element }
    }
    return $null
}

function Get-RuleState {
    $checkbox = Wait-InspectionCondition { Get-RuleCheckbox } 'rule checkbox'
    $pattern = $null
    if ($checkbox.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $pattern)) {
        return (([System.Windows.Automation.TogglePattern] $pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On)
    }
    if ($checkbox.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref] $pattern)) {
        return ([System.Windows.Automation.SelectionItemPattern] $pattern).Current.IsSelected
    }
    if ($checkbox.TryGetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern, [ref] $pattern)) {
        return (([System.Windows.Automation.LegacyIAccessiblePattern] $pattern).Current.State -band 16) -ne 0
    }
    throw ('Cannot read checkbox state from supported patterns ' + (($checkbox.GetSupportedPatterns() | ForEach-Object ProgrammaticName) -join ','))
}

function Set-RulesEnabled {
    param([bool] $Enabled)
    if ((Get-RuleState) -eq $Enabled) { throw 'Expected a state transition for this rule check.' }
    $checkbox = Get-RuleCheckbox
    $pattern = $null
    if ($checkbox.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $pattern)) {
        $action = 'TogglePattern.Toggle'
        ([System.Windows.Automation.TogglePattern] $pattern).Toggle()
    } elseif ($checkbox.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $pattern)) {
        $action = 'InvokePattern.Invoke'
        ([System.Windows.Automation.InvokePattern] $pattern).Invoke()
    } elseif ($checkbox.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref] $pattern)) {
        $action = 'SelectionItemPattern'
        if ($Enabled) { ([System.Windows.Automation.SelectionItemPattern] $pattern).Select() }
        else { ([System.Windows.Automation.SelectionItemPattern] $pattern).RemoveFromSelection() }
    } else { throw 'Rule checkbox has no supported action.' }
    $feedback = if ($Enabled) { '已启用处理备注要求，本次会话有效' } else { '已关闭处理备注要求，本次会话有效' }
    Wait-InspectionCondition { (Test-InspectionText -Text $feedback) -and ((Get-RuleState) -eq $Enabled) } 'acknowledged rule state' | Out-Null
    $script:actions.Add([pscustomobject] @{ target = $script:ruleLabel; action = $action; enabled = $Enabled })
}

function Get-DraftStatus {
    foreach ($combo in @(Get-InspectionElements -Root $script:mainWindow -Type ([System.Windows.Automation.ControlType]::ComboBox))) {
        $pattern = $null
        if ($combo.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $pattern)) {
            $value = ([System.Windows.Automation.ValuePattern] $pattern).Current.Value
            if ($value -in @('待处理', '已处理')) { return [pscustomobject] @{ element = $combo; value = $value } }
        }
    }
    return $null
}

function Set-DraftResolved {
    $status = Wait-InspectionCondition { Get-DraftStatus } 'draft status combobox'
    if ($status.value -ceq '已处理') { return }
    $pattern = $null
    if ($status.element.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref] $pattern)) {
        ([System.Windows.Automation.ExpandCollapsePattern] $pattern).Expand()
        $action = 'ExpandCollapsePattern.Expand'
    } elseif ($status.element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $pattern)) {
        ([System.Windows.Automation.InvokePattern] $pattern).Invoke()
        $action = 'InvokePattern.Invoke'
    } else { throw ('Draft combobox cannot open ' + (($status.element.GetSupportedPatterns() | ForEach-Object ProgrammaticName) -join ',')) }
    $option = Wait-InspectionCondition {
        foreach ($element in @(Get-InspectionElements -Root $script:mainWindow)) {
            if ($element.Current.Name -ceq '已处理' -and $element.Current.IsEnabled) {
                $candidatePattern = $null
                if ($element.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref] $candidatePattern) -or
                    $element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $candidatePattern) -or
                    $element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $candidatePattern)) { return $element }
                $patternInfo = [pscustomobject] @{ name = $element.Current.Name; patterns = @($element.GetSupportedPatterns() | ForEach-Object ProgrammaticName) }
                [System.IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'status-option-patterns.json'), ($patternInfo | ConvertTo-Json -Depth 5), $script:utf8)
            }
        }
        return $null
    } 'resolved status option'
    if ($option.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref] $pattern)) {
        ([System.Windows.Automation.SelectionItemPattern] $pattern).Select()
        $selectionAction = 'SelectionItemPattern.Select'
    } elseif ($option.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $pattern)) {
        ([System.Windows.Automation.InvokePattern] $pattern).Invoke()
        $selectionAction = 'InvokePattern.Invoke'
    } else {
        $option.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $pattern) | Out-Null
        ([System.Windows.Automation.TogglePattern] $pattern).Toggle()
        $selectionAction = 'TogglePattern.Toggle'
    }
    Wait-InspectionCondition { (Get-DraftStatus).value -ceq '已处理' } 'resolved draft status' | Out-Null
    $script:actions.Add([pscustomobject] @{ target = 'draft-status'; action = $action; selection = $selectionAction })
}

$probeText = @'
import hashlib
import json
import sqlite3
import sys
from pathlib import Path
database = Path(sys.argv[1]).resolve()
with sqlite3.connect(database.as_uri() + '?mode=ro', uri=True) as connection:
    check = connection.execute('PRAGMA quick_check').fetchone()[0]
    assert check == 'ok', check
    version, revision, payload = connection.execute(
        'SELECT storage_version,revision,payload FROM inspection_snapshot WHERE slot=1').fetchone()
    assert isinstance(payload, bytes)
    snapshot = json.loads(payload.decode('utf-8', errors='strict'))
result = {'quick_check': check, 'storage_version': version, 'revision': revision,
    'payload_sha256': hashlib.sha256(payload).hexdigest(), 'snapshot': snapshot}
Path(sys.argv[2]).write_text(json.dumps(result, ensure_ascii=True, indent=2), encoding='utf-8')
print(json.dumps(result, ensure_ascii=True))
'@
$script:probePath = Join-Path $script:evidenceRoot 'read_store.py'
[System.IO.File]::WriteAllText($script:probePath, $probeText, $script:utf8)

function Read-RulesStore {
    param([string] $Name)
    $output = Join-Path $script:evidenceRoot ($Name + '-store.json')
    $read = & py -3 -B $script:probePath $script:databasePath $output
    if ($LASTEXITCODE -ne 0) { throw 'Independent SQLite verification failed.' }
    return ($read | ConvertFrom-Json)
}

function Assert-RulesStore {
    param([object] $Store, [int] $Revision, [string] $Status, [AllowEmptyString()][string] $Notes)
    if ($Store.storage_version -ne 1 -or $Store.revision -ne $Revision -or
        $Store.snapshot.format_version -ne 1 -or $Store.snapshot.next_id -ne 2 -or $Store.snapshot.records.Count -ne 1) { throw 'Unexpected store revision or snapshot shape.' }
    $record = $Store.snapshot.records[0]
    if ($record.id -ne 1 -or $record.title -cne $script:title -or $record.category -cne $script:category -or
        $record.status -cne $Status -or $record.notes -cne $Notes) { throw 'Unexpected independently read record fields.' }
}

$started = [DateTime]::UtcNow
try {
    Start-RulesApp
    $pythonVersion = & py -3 -B -c 'import platform; print(platform.python_version())'
    if ($LASTEXITCODE -ne 0) { throw 'Python 3 is required for the independent SQLite verifier.' }
    $script:machine | Add-Member -NotePropertyName python_version -NotePropertyValue ([string] $pythonVersion)
    if (Get-RuleState) { throw 'New session rule must default off.' }
    Wait-InspectionCondition { Test-InspectionText -Text '显示 0 条记录' } 'new isolated database' | Out-Null
    Add-InspectionStep 'new-session-rule-default-off'

    $script:currentStep = 'add-open-record'
    Invoke-InspectionButton -Name '新增记录'
    Set-InspectionValue -Label '标题' -Value $script:title
    Set-InspectionValue -Label '类别' -Value $script:category -Last
    Set-InspectionValue -Label '备注' -Value ''
    Invoke-InspectionButton -Name '保存记录'
    Wait-InspectionCondition { (Test-InspectionText -Text '显示 1 条记录') -and -not (Get-InspectionButton -Name '保存记录') } 'saved open record' | Out-Null
    $before = Read-RulesStore 'initial'
    Assert-RulesStore $before 1 'open' ''
    Add-InspectionStep 'add-open-record-with-empty-notes' $before

    $script:currentStep = 'enable-rule'
    Set-RulesEnabled $true
    $configured = Read-RulesStore 'configured'
    if ($configured.revision -ne $before.revision -or $configured.payload_sha256 -cne $before.payload_sha256) { throw 'Configuration changed the record database.' }
    Add-InspectionStep 'enable-acknowledged-rule-keeps-database' $configured

    $script:currentStep = 'reject-empty-resolved-notes'
    Invoke-InspectionButton -Name '编辑'
    Set-DraftResolved
    foreach ($notes in @('', " `t`r`n ")) {
        Set-InspectionValue -Label '备注' -Value $notes
        Invoke-InspectionButton -Name '保存记录'
        Wait-InspectionCondition { (Test-InspectionText -Text '已处理记录需要填写处理备注') -and (Get-InspectionButton -Name '保存记录') } 'callback business rejection' | Out-Null
        if ((Get-InspectionDraftValue '标题') -cne $script:title -or
            (Get-InspectionDraftValue '类别' -Last) -cne $script:category -or
            (Get-InspectionDraftValue '备注') -cne $notes -or (Get-DraftStatus).value -cne '已处理') { throw 'Rejected draft fields were lost.' }
    }
    $rejected = Read-RulesStore 'rejected'
    if ($rejected.revision -ne $before.revision -or $rejected.payload_sha256 -cne $before.payload_sha256) { throw 'Callback rejection changed stored payload bytes.' }
    Save-InspectionTree -Name 'rejected-draft'
    Add-InspectionStep 'empty-and-whitespace-notes-reject-with-draft-and-store-preserved' $rejected

    $script:currentStep = 'satisfy-rule'
    Set-InspectionValue -Label '备注' -Value $script:resolvedNotes
    Invoke-InspectionButton -Name '保存记录'
    Wait-InspectionCondition { (Test-InspectionText -Text '设备 · 已处理') -and -not (Get-InspectionButton -Name '保存记录') } 'resolved record after note correction' | Out-Null
    $resolved = Read-RulesStore 'resolved'
    Assert-RulesStore $resolved 2 'resolved' $script:resolvedNotes
    Add-InspectionStep 'corrected-same-draft-commits-once' $resolved

    $script:currentStep = 'disable-rule'
    Set-RulesEnabled $false
    Invoke-InspectionButton -Name '编辑'
    Set-InspectionValue -Label '备注' -Value ''
    Invoke-InspectionButton -Name '保存记录'
    Wait-InspectionCondition { (Test-InspectionText -Text '设备 · 已处理') -and -not (Get-InspectionButton -Name '保存记录') } 'blank notes accepted with rule off' | Out-Null
    $disabled = Read-RulesStore 'disabled'
    Assert-RulesStore $disabled 3 'resolved' ''
    Add-InspectionStep 'disabled-rule-allows-resolved-empty-notes' $disabled

    $script:currentStep = 'restart-default-and-existing-record'
    Set-RulesEnabled $true
    Stop-InspectionApp
    Start-RulesApp
    if (Get-RuleState) { throw 'Reopened UI session retained a session-scoped rule.' }
    Wait-InspectionCondition { (Test-InspectionText -Text '设备 · 已处理') -and (Test-InspectionText -Text $script:title -Contains) } 'existing record recovered' | Out-Null
    $reopened = Read-RulesStore 'reopened'
    Assert-RulesStore $reopened 3 'resolved' ''
    if ($reopened.payload_sha256 -cne $disabled.payload_sha256) { throw 'Reopen changed exact snapshot bytes.' }
    Add-InspectionStep 'restart-default-off-recovers-existing-resolved-record' $reopened
    Stop-InspectionApp
    Add-InspectionStep 'graceful-final-close'
    $result = [pscustomobject] @{ status = 'passed'; requirements_version = 385; started_utc = $started.ToString('o'); completed_utc = [DateTime]::UtcNow.ToString('o');
        exe = $script:inspectionExe; exe_sha256 = (Get-FileHash -LiteralPath $script:inspectionExe -Algorithm SHA256).Hash.ToLowerInvariant();
        helper_script = $helperPath; helper_sha256 = (Get-FileHash -LiteralPath $helperPath -Algorithm SHA256).Hash.ToLowerInvariant();
        script_path = $PSCommandPath; script_sha256 = (Get-FileHash -LiteralPath $PSCommandPath -Algorithm SHA256).Hash.ToLowerInvariant();
        data_directory = $script:dataDirectory; steps = $script:steps; uia_actions = $script:actions;
        target_relation = $TargetRelation; target_relation_source = 'caller_supplied'; machine = $script:machine }
    [System.IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'result.json'), ($result | ConvertTo-Json -Depth 15), $script:utf8)
    Write-Output ('Rules UI evidence ' + $script:evidenceRoot)
} catch {
    $failure = $_
    try { Save-InspectionTree -Name 'failure-tree' } catch { }
    $result = [pscustomobject] @{ status = 'failed'; requirements_version = 385; step = $script:currentStep; message = $failure.Exception.Message; script_stack = $failure.ScriptStackTrace;
        steps = $script:steps; uia_actions = $script:actions;
        target_relation = $TargetRelation; target_relation_source = 'caller_supplied'; machine = $script:machine }
    [System.IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'result.json'), ($result | ConvertTo-Json -Depth 15), $script:utf8)
    throw $failure
} finally {
    if ($script:ownedProcess) { try { Stop-InspectionApp } catch { Write-Warning $_.Exception.Message } }
}
