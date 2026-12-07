[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$originalRoot = 'D:\QiAcceptance385'
$recheckRoot = 'D:\QiCloudRecheck385'
$returnZip = 'D:\qi-cloud-evidence-385-recheck.zip'
if (Test-Path -LiteralPath $recheckRoot) {
    Write-Host 'D:\QiCloudRecheck385 already exists. Existing evidence has been preserved.'
    exit 2
}
$evidenceRoot = Join-Path $recheckRoot 'evidence'
$harnessRoot = Join-Path $recheckRoot 'harness'
[IO.Directory]::CreateDirectory($evidenceRoot) | Out-Null
[IO.Directory]::CreateDirectory($harnessRoot) | Out-Null
$utf8 = New-Object Text.UTF8Encoding($false)
$result = [ordered]@{
    requirements_version = 385
    status = 'setup_failed'
    started_utc = [DateTime]::UtcNow.ToString('o')
    target_relation = 'independent_target'
    target_relation_source = 'caller_supplied'
    target_label = 'NetEase-UU-user-provided-cloud'
    environment = [ordered]@{
        machine_name = [Environment]::MachineName
        os = [Environment]::OSVersion.VersionString
        os_64_bit = [Environment]::Is64BitOperatingSystem
        process_64_bit = [Environment]::Is64BitProcess
        powershell = $PSVersionTable.PSVersion.ToString()
        session_id = [Diagnostics.Process]::GetCurrentProcess().SessionId
        session_name = $env:SESSIONNAME
        user_interactive = [Environment]::UserInteractive
    }
    inputs = [Collections.Generic.List[object]]::new()
}
function Get-RecheckIdentity([string]$Path) {
    $file = Get-Item -LiteralPath $Path
    [ordered]@{ path = $file.FullName; bytes = $file.Length; sha256 = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
}
function Assert-RecheckHash([string]$Path, [string]$Expected) {
    $identity = Get-RecheckIdentity $Path
    $result.inputs.Add($identity)
    if ($identity.sha256 -ine $Expected) { throw ('SHA256 mismatch for ' + $Path) }
    return $identity
}

$replacement = @'
function Complete-InspectionFileDialog {
    param([string] $Path)
    $tracePath = Join-Path $script:evidenceRoot ('dialog-path-' + [guid]::NewGuid().ToString('N') + '.json')
    $trace = [ordered] @{ requested_path = $Path; status = 'running'; started_utc = [DateTime]::UtcNow.ToString('o') }
    try {
        $dialog = Wait-InspectionCondition { Get-InspectionFileDialog } 'owned native file dialog'
        $trace.dialog = @{ name = $dialog.Current.Name; handle = $dialog.Current.NativeWindowHandle; process_id = $dialog.Current.ProcessId }
        $trace.candidates = @(
            foreach ($element in @(Get-InspectionElements -Root $dialog)) {
                if ($element.Current.AutomationId -eq '1001' -or $element.Current.AutomationId -eq 'FileNameControlHost') {
                    $pattern = $null
                    $value = $null
                    if ($element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $pattern)) { $value = ([System.Windows.Automation.ValuePattern] $pattern).Current.Value }
                    [ordered] @{ name = $element.Current.Name; id = $element.Current.AutomationId; type = $element.Current.ControlType.ProgrammaticName;
                        class_name = $element.Current.ClassName; value = $value; patterns = @($element.GetSupportedPatterns() | ForEach-Object ProgrammaticName) }
                }
            }
        )
        $edit = Wait-InspectionCondition {
            $dialog = Get-InspectionFileDialog
            $matches = @(
                foreach ($element in @(Get-InspectionElements -Root $dialog -Type ([System.Windows.Automation.ControlType]::Edit))) {
                    if ($element.Current.AutomationId -ne '1001' -or -not $element.Current.IsEnabled) { continue }
                    $parent = [System.Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($element)
                    $label = $element.Current.LabeledBy
                    if (($parent -and $parent.Current.AutomationId -eq 'FileNameControlHost') -or
                        $element.Current.Name -match '文件名|File name' -or ($label -and $label.Current.Name -match '文件名|File name')) {
                        $value = $null
                        if ($element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $value) -and
                            -not ([System.Windows.Automation.ValuePattern] $value).Current.IsReadOnly) { $element }
                    }
                }
            )
            if ($matches.Count -gt 1) { throw 'Multiple editable filename controls matched.' }
            if ($matches.Count -eq 1) { return $matches[0] }
            return $null
        } 'filename Edit 1001 in filename host'
        $valuePattern = $null
        $edit.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $valuePattern) | Out-Null
        $trace.selected = @{ name = $edit.Current.Name; id = $edit.Current.AutomationId; type = $edit.Current.ControlType.ProgrammaticName; handle = $edit.Current.NativeWindowHandle }
        $trace.value_before = ([System.Windows.Automation.ValuePattern] $valuePattern).Current.Value
        $edit.SetFocus()
        ([System.Windows.Automation.ValuePattern] $valuePattern).SetValue($Path)
        Wait-InspectionCondition {
            $fresh = $null
            return ($edit.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $fresh) -and
                ([System.Windows.Automation.ValuePattern] $fresh).Current.Value -ceq $Path)
        } 'exact filename path readback after SetValue' | Out-Null
        $trace.value_after_set = ([System.Windows.Automation.ValuePattern] $valuePattern).Current.Value
        $button = Wait-InspectionCondition {
            foreach ($element in @(Get-InspectionElements -Root $dialog -Type ([System.Windows.Automation.ControlType]::Button))) {
                if ($element.Current.AutomationId -eq '1' -and $element.Current.IsEnabled) { return $element }
            }
            return $null
        } 'enabled Save/Open button 1'
        $button.SetFocus()
        Wait-InspectionCondition {
            $fresh = $null
            return ($edit.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $fresh) -and
                ([System.Windows.Automation.ValuePattern] $fresh).Current.Value -ceq $Path)
        } 'filename path retained after focus transfer' | Out-Null
        $trace.value_after_focus = ([System.Windows.Automation.ValuePattern] $valuePattern).Current.Value
        $invoke = $null
        if (-not $button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $invoke)) { throw 'Save/Open button has no InvokePattern.' }
        ([System.Windows.Automation.InvokePattern] $invoke).Invoke()
        Wait-InspectionCondition { -not (Get-InspectionFileDialog) } 'native file dialog completion' | Out-Null
        Wait-InspectionCondition { Get-InspectionButton -Name '新增记录' } 'file operation completion' | Out-Null
        $trace.application_feedback = @(
            foreach ($element in @(Get-InspectionElements -Root $script:mainWindow -Type ([System.Windows.Automation.ControlType]::Text))) {
                $name = $element.Current.Name
                if ($name -match '已导出到|文件校验通过|文件操作未完成') { $name }
            }
        )
        $trace.status = 'completed'
    } catch {
        $trace.status = 'failed'
        $trace.error = $_.Exception.Message
        throw
    } finally {
        $trace.completed_utc = [DateTime]::UtcNow.ToString('o')
        [IO.File]::WriteAllText($tracePath, ($trace | ConvertTo-Json -Depth 12), $script:utf8)
    }
}
'@

$transcriptStarted = $false
try {
    Start-Transcript -Path (Join-Path $evidenceRoot 'recheck.log') | Out-Null
    $transcriptStarted = $true
    $result.bootstrap = Get-RecheckIdentity $PSCommandPath
    $originalUi = Join-Path $originalRoot 'windows-check.ps1'
    $originalEntry = Join-Path $originalRoot 'independent-windows-check.ps1'
    Assert-RecheckHash $originalUi '8bc29c504170400b8bea7d0f07b25297cf036456ba98bd61c8bb53a6598d7e11' | Out-Null
    Assert-RecheckHash $originalEntry '355a5d5faca1641525e6971e44e47ec165b2c3438da6a1e3418392eeaa3fb6bb' | Out-Null
    $bundle = Join-Path $originalRoot 'bundle'
    $fixture = Join-Path $originalRoot 'windows-acceptance\android-export-379.json'
    $pwsh = Join-Path $originalRoot 'tools\pwsh\pwsh.exe'
    $result.inputs.Add((Get-RecheckIdentity $pwsh))
    $result.inputs.Add((Get-RecheckIdentity $fixture))
    $sourceText = [IO.File]::ReadAllText($originalUi, [Text.Encoding]::UTF8)
    $tokens = $null
    $parseErrors = $null
    $sourceAst = [System.Management.Automation.Language.Parser]::ParseInput($sourceText, [ref] $tokens, [ref] $parseErrors)
    if ($parseErrors.Count) { throw 'Original helper parse failed.' }
    $functions = @($sourceAst.FindAll({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Complete-InspectionFileDialog' }, $true))
    if ($functions.Count -ne 1) { throw 'Expected exactly one original dialog function.' }
    $extent = $functions[0].Extent
    $patchedText = $sourceText.Substring(0, $extent.StartOffset) + $replacement + $sourceText.Substring($extent.EndOffset)
    $patchedUi = Join-Path $harnessRoot 'windows-check.ps1'
    [IO.File]::WriteAllText($patchedUi, $patchedText, $utf8)
    $patchedAst = [System.Management.Automation.Language.Parser]::ParseInput($patchedText, [ref] $tokens, [ref] $parseErrors)
    if ($parseErrors.Count) { throw 'Patched helper parse failed.' }
    $entryPath = Join-Path $harnessRoot 'independent-windows-check.ps1'
    Copy-Item -LiteralPath $originalEntry -Destination $entryPath
    $result.transformation = [ordered] @{ function = 'Complete-InspectionFileDialog'; start_offset = $extent.StartOffset; end_offset = $extent.EndOffset;
        original_ui = Get-RecheckIdentity $originalUi; patched_ui = Get-RecheckIdentity $patchedUi; copied_entry = Get-RecheckIdentity $entryPath }
    if ($result.transformation.copied_entry.sha256 -ine '355a5d5faca1641525e6971e44e47ec165b2c3438da6a1e3418392eeaa3fb6bb') { throw 'Copied entry bytes differ.' }
    $bootstrapResult = Join-Path $originalRoot 'evidence\result.json'
    $prior = Get-Content -LiteralPath $bootstrapResult -Raw -Encoding UTF8 | ConvertFrom-Json
    $launcher = [string] $prior.python_launcher.path
    if (-not $launcher -or -not (Test-Path -LiteralPath $launcher)) { throw 'The recorded original Python launcher is unavailable.' }
    $result.inputs.Add((Get-RecheckIdentity $bootstrapResult))
    $result.python_launcher = Get-RecheckIdentity $launcher
    $launcherDirs = @((Split-Path -Parent $launcher), (Join-Path $originalRoot 'tools\python'))
    $env:PATH = ($launcherDirs -join ';') + ';' + (Split-Path -Parent $pwsh) + ';' + $env:PATH
    $env:PYTHONIOENCODING = 'utf-8'
    $pythonInfo = & py -3 -B -c 'import json,sys,sqlite3; print(json.dumps(dict(version=sys.version,executable=sys.executable,sqlite_version=sqlite3.sqlite_version)))'
    if ($LASTEXITCODE -ne 0) { throw 'Existing Python launcher could not run sqlite3.' }
    $result.environment.python = $pythonInfo | ConvertFrom-Json
    $output = Join-Path $evidenceRoot 'generic-second'
    Write-Host 'Running the same 12-stage sequence with a filename-dialog compatibility helper.'
    $previousErrorPreference = $ErrorActionPreference
    try {
        # Windows PowerShell can turn native stderr into terminating error records.
        $ErrorActionPreference = 'Continue'
        & $pwsh -NoProfile -ExecutionPolicy Bypass -File $entryPath -BundleDirectory $bundle -AndroidImportPath $fixture -OutputDirectory $output -TargetRelation independent_target -TargetLabel NetEase-UU-user-provided-cloud *> (Join-Path $evidenceRoot 'generic-process.log')
        $result.child_exit_code = $LASTEXITCODE
    } finally { $ErrorActionPreference = $previousErrorPreference }
    $childResultPath = Join-Path $output 'result.json'
    if (Test-Path -LiteralPath $childResultPath) {
        $result.child_result_identity = Get-RecheckIdentity $childResultPath
        $result.child_result = Get-Content -LiteralPath $childResultPath -Raw -Encoding UTF8 | ConvertFrom-Json
    }
    $result.status = 'failed'
    if ($result.child_exit_code -eq 0 -and $result.child_result.status -eq 'passed' -and @($result.child_result.ui_steps).Count -eq 12) { $result.status = 'passed' }
    Assert-RecheckHash $originalUi '8bc29c504170400b8bea7d0f07b25297cf036456ba98bd61c8bb53a6598d7e11' | Out-Null
    Assert-RecheckHash $originalEntry '355a5d5faca1641525e6971e44e47ec165b2c3438da6a1e3418392eeaa3fb6bb' | Out-Null
} catch {
    $result.error = $_.Exception.Message
    $result.script_stack = $_.ScriptStackTrace
    Write-Host ('RECHECK FAILED ' + $_.Exception.Message)
} finally {
    $result.completed_utc = [DateTime]::UtcNow.ToString('o')
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'result.json'), ($result | ConvertTo-Json -Depth 40), $utf8)
    if ($transcriptStarted) { Stop-Transcript | Out-Null }
    try {
        if (Test-Path -LiteralPath $returnZip) { throw 'Existing recheck evidence ZIP has been preserved.' }
        Compress-Archive -LiteralPath $evidenceRoot -DestinationPath $returnZip
        Write-Host ('Evidence ZIP ' + $returnZip)
        Write-Host ('Evidence SHA256 ' + (Get-FileHash -LiteralPath $returnZip -Algorithm SHA256).Hash.ToLowerInvariant())
    } catch { Write-Host ('Evidence ZIP failed ' + $_.Exception.Message) }
}
Write-Host ('RESULT ' + $result.status)
if ($result.status -ne 'passed') { exit 1 }
exit 0
