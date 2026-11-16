#Requires -Version 7.0
param(
    [Parameter(Mandatory)][string]$ExePath,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [int]$TimeoutSeconds = 90
)
$ErrorActionPreference = 'Stop'
$tokens = $null
$parseErrors = $null
$helper = Join-Path $PSScriptRoot 'windows-check-388.ps1'
$ast = [Management.Automation.Language.Parser]::ParseFile($helper, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count) { throw 'Cannot parse the existing UI helper.' }
foreach ($statement in $ast.FindAll({ param($node) $node -is [Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'Add-Type' }, $true)) {
    . ([scriptblock]::Create($statement.Extent.Text))
}
[Windows.Automation.AutomationElement]::RootElement | Out-Null
[Windows.Automation.ClientSettings]::RegisterClientSideProviders([UIAutomationClientsideProviders.UIAutomationClientSideProviders]::ClientSideProviderDescriptionTable)
$names = @('Wait-InspectionCondition', 'Get-InspectionElements', 'Get-InspectionButton', 'Invoke-InspectionButton',
    'Test-InspectionText', 'Save-InspectionTree', 'Start-InspectionApp', 'Stop-InspectionApp',
    'Get-InspectionFileDialog', 'Complete-InspectionFileDialog', 'Export-InspectionJson', 'Add-InspectionStep')
foreach ($definition in $ast.FindAll({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in $names }, $true)) {
    . ([scriptblock]::Create($definition.Extent.Text))
}
$ruleAst = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'windows-rules-check.ps1'), [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count) { throw 'Cannot parse the existing rule helper.' }
$ruleNames = @('Get-RuleCheckbox', 'Get-RuleState', 'Set-RulesEnabled')
foreach ($definition in $ruleAst.FindAll({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in $ruleNames }, $true)) {
    . ([scriptblock]::Create($definition.Extent.Text))
}
$script:inspectionExe = (Resolve-Path -LiteralPath $ExePath).Path
$script:evidenceRoot = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $script:evidenceRoot) { throw 'Use a new evidence directory.' }
$script:dataDirectory = Join-Path $script:evidenceRoot ('data-' + [guid]::NewGuid().ToString('N'))
$script:outputDirectory = Join-Path $script:evidenceRoot 'output'
[IO.Directory]::CreateDirectory($script:dataDirectory) | Out-Null
[IO.Directory]::CreateDirectory($script:outputDirectory) | Out-Null
$script:utf8 = [Text.UTF8Encoding]::new($false)
$script:steps = [Collections.Generic.List[object]]::new()
$script:actions = [Collections.Generic.List[object]]::new()
$script:ownedProcess = $null
$script:mainWindow = $null
$script:ruleLabel = '已处理记录必须填写备注（本次会话）'
$script:currentStep = 'prepare'
$python = (& py -3 -c 'import sys;print(sys.executable)').Trim()
if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve Python.' }
$probe = Join-Path $PSScriptRoot 'notes-capacity-gui.py'
$fixture = Join-Path $script:evidenceRoot 'resolved-1000-long-notes.json'
& $python -B $probe prepare --fixture $fixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot prepare the synthetic capacity fixture.' }
$started = [DateTime]::UtcNow
try {
    Start-InspectionApp
    Set-RulesEnabled $true
    Add-InspectionStep 'enable-actual-notes-rule'
    $script:currentStep = 'preview-1000-long-notes'
    Invoke-InspectionButton -Name '从文件恢复并替换'
    Complete-InspectionFileDialog -Path $fixture
    Wait-InspectionCondition { Get-InspectionButton -Name '确认恢复并替换' } 'rule-enabled 1000-record import preview' | Out-Null
    Add-InspectionStep 'preview-original-408-input-through-native-picker'
    $script:currentStep = 'commit-1000-long-notes'
    Invoke-InspectionButton -Name '确认恢复并替换'
    Wait-InspectionCondition { Test-InspectionText -Text '显示 1000 条记录' } 'committed 1000-record list' | Out-Null
    Add-InspectionStep 'commit-1000-rule-enabled-records'
    $script:currentStep = 'export-and-reopen'
    $export = Join-Path $script:outputDirectory 'capacity-export.json'
    Export-InspectionJson -Path $export
    Stop-InspectionApp
    Start-InspectionApp
    Wait-InspectionCondition { Test-InspectionText -Text '显示 1000 条记录' } 'reopened full-capacity store' | Out-Null
    $verification = & $python -B $probe verify --fixture $fixture --database (Join-Path $script:dataDirectory 'inspection.sqlite3') --export $export --output (Join-Path $script:evidenceRoot 'independent-check.json')
    if ($LASTEXITCODE -ne 0) { throw 'Full independent capacity snapshot verification failed.' }
    Add-InspectionStep 'export-reopen-and-independent-all-fields' ($verification | ConvertFrom-Json)
    Save-InspectionTree -Name 'full-capacity-completed'
    Stop-InspectionApp
    $result = @{ requirements_version = 417; status = 'passed'; execution_location = 'development_machine';
        started_utc = $started.ToString('o'); completed_utc = [DateTime]::UtcNow.ToString('o');
        executable = $script:inspectionExe; exe_sha256 = (Get-FileHash -LiteralPath $script:inspectionExe).Hash.ToLowerInvariant();
        data_directory = $script:dataDirectory; steps = $script:steps; rule_actions = $script:actions }
} catch {
    $failure = $_
    try { Save-InspectionTree -Name 'failure-tree' } catch { }
    $result = @{ requirements_version = 417; status = 'failed'; step = $script:currentStep;
        message = $failure.Exception.Message; script_stack = $failure.ScriptStackTrace; steps = $script:steps }
    throw $failure
} finally {
    try { if ($script:ownedProcess) { Stop-InspectionApp } } catch {
        if (-not $result) { $result = @{ requirements_version = 417; steps = $script:steps } }
        $result.status = 'failed'
        $result.cleanup_error = $_.Exception.Message
    }
    if ($result) { [IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'result.json'), ($result | ConvertTo-Json -Depth 20), $script:utf8) }
    if ($result.cleanup_error) { throw ('Capacity GUI cleanup failed. ' + $result.cleanup_error) }
}
