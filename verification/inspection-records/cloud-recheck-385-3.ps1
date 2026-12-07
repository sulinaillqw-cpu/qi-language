[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$originalRoot = 'D:\QiAcceptance385'
$recheckRoot = 'D:\QiCloudRecheck385Third'
$returnZip = 'D:\qi-cloud-evidence-385-recheck3.zip'
if (Test-Path -LiteralPath $recheckRoot) {
    Write-Host 'D:\QiCloudRecheck385Third already exists. Existing evidence has been preserved.'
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
    $trace = [ordered] @{ requested_path = $Path; status = 'running'; method = 'filename-host-ValuePattern-single-invoke'; started_utc = [DateTime]::UtcNow.ToString('o') }
    function Get-DialogNode([System.Windows.Automation.AutomationElement] $Element) {
        try {
            $current = $Element.Current
            $node = [ordered] @{ name = $current.Name; id = $current.AutomationId; type = $current.ControlType.ProgrammaticName;
                class_name = $current.ClassName; handle = $current.NativeWindowHandle; process_id = $current.ProcessId;
                enabled = $current.IsEnabled; offscreen = $current.IsOffscreen; keyboard_focus = $current.HasKeyboardFocus;
                focusable = $current.IsKeyboardFocusable; bounds = $current.BoundingRectangle.ToString(); framework = $current.FrameworkId;
                patterns = @($Element.GetSupportedPatterns() | ForEach-Object ProgrammaticName) }
            $pattern = $null
            if ($Element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $pattern)) {
                $node.value = ([System.Windows.Automation.ValuePattern] $pattern).Current.Value
                $node.read_only = ([System.Windows.Automation.ValuePattern] $pattern).Current.IsReadOnly
            }
            if ($Element.TryGetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern, [ref] $pattern)) {
                $node.modal = ([System.Windows.Automation.WindowPattern] $pattern).Current.IsModal
                $node.window_state = ([System.Windows.Automation.WindowPattern] $pattern).Current.WindowInteractionState.ToString()
            }
            return $node
        } catch { return @{ error = $_.Exception.Message } }
    }
    function Save-OwnedDialogWindows([string] $Phase) {
        $condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $script:ownedProcess.Id)
        $windows = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $condition)
        $dump = @(
            foreach ($window in $windows) {
                $info = Get-DialogNode $window
                $children = @(
                    foreach ($element in @(Get-InspectionElements -Root $window)) { Get-DialogNode $element }
                )
                [ordered] @{ window = $info; descendants = $children }
            }
        )
        $dumpPath = Join-Path $script:evidenceRoot ('owned-windows-' + $Phase + '-' + [guid]::NewGuid().ToString('N') + '.json')
        [IO.File]::WriteAllText($dumpPath, ($dump | ConvertTo-Json -Depth 14), $script:utf8)
        return $dumpPath
    }
    function Read-DialogValue([System.Windows.Automation.AutomationElement] $Element) {
        $pattern = $null
        if (-not $Element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $pattern)) { throw 'Required native ValuePattern is missing.' }
        return ([System.Windows.Automation.ValuePattern] $pattern).Current.Value
    }
    try {
        $fullPath = [IO.Path]::GetFullPath($Path)
        $parentPath = [IO.Path]::GetDirectoryName($fullPath)
        $trace.path_check = @{ full_path = $fullPath; parent = $parentPath; parent_exists = [IO.Directory]::Exists($parentPath); file_exists_before = [IO.File]::Exists($fullPath); characters = $fullPath.Length }
        if (-not [IO.Directory]::Exists($parentPath)) { throw 'The requested path parent directory does not exist.' }
        $expectedOutput = [IO.Path]::GetFullPath((Join-Path $script:evidenceRoot 'output'))
        if ($parentPath -ceq $expectedOutput) {
            if ([IO.File]::Exists($fullPath)) { throw 'The synthetic export target already exists.' }
            $probeName = '.qi-path-probe-' + [guid]::NewGuid().ToString('N') + '.tmp'
            $probe = [IO.Path]::GetFullPath((Join-Path $parentPath $probeName))
            if ([IO.Path]::GetDirectoryName($probe) -cne $expectedOutput -or [IO.Path]::GetFileName($probe) -cne $probeName) { throw 'Probe containment check failed.' }
            $stream = [IO.File]::Open($probe, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
            try { $stream.WriteByte(42); $stream.Flush($true) } finally { $stream.Dispose() }
            [IO.File]::Delete($probe)
            $trace.directory_write_probe = @{ path = $probe; create_write_sync = 'passed'; single_file_cleanup = -not [IO.File]::Exists($probe) }
        }
        $defaultFile = Join-Path ([Environment]::GetFolderPath([Environment+SpecialFolder]::MyDocuments)) '巡检记录.json'
        $trace.previous_default_export = @{ path = $defaultFile; exists = [IO.File]::Exists($defaultFile) }
        $dialog = Wait-InspectionCondition { Get-InspectionFileDialog } 'owned native file dialog'
        $trace.dialog = Get-DialogNode $dialog
        $trace.before_windows = Save-OwnedDialogWindows 'before-set'
        $hosts = @(
            foreach ($element in @(Get-InspectionElements -Root $dialog -Type ([System.Windows.Automation.ControlType]::ComboBox))) {
                if ($element.Current.AutomationId -eq 'FileNameControlHost' -and $element.Current.IsEnabled) { $element }
            }
        )
        if ($hosts.Count -ne 1) { throw 'Expected one FileNameControlHost ComboBox.' }
        $hostControl = $hosts[0]
        $edits = @(
            foreach ($element in @(Get-InspectionElements -Root $hostControl -Type ([System.Windows.Automation.ControlType]::Edit))) {
                if ($element.Current.AutomationId -eq '1001' -and $element.Current.IsEnabled) { $element }
            }
        )
        if ($edits.Count -ne 1) { throw 'Expected one filename Edit under FileNameControlHost.' }
        $edit = $edits[0]
        $trace.host_before = Get-DialogNode $hostControl
        $trace.edit_before = Get-DialogNode $edit
        $hostPattern = $null
        if (-not $hostControl.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $hostPattern) -or
            ([System.Windows.Automation.ValuePattern] $hostPattern).Current.IsReadOnly) { throw 'Filename host ValuePattern is not editable.' }
        $edit.SetFocus()
        ([System.Windows.Automation.ValuePattern] $hostPattern).SetValue($fullPath)
        Wait-InspectionCondition {
            (Read-DialogValue $hostControl) -ceq $fullPath -and (Read-DialogValue $edit) -ceq $fullPath
        } 'matching parent and child path after host SetValue' | Out-Null
        $trace.host_after_set = Get-DialogNode $hostControl
        $trace.edit_after_set = Get-DialogNode $edit
        $trace.after_set_windows = Save-OwnedDialogWindows 'after-parent-set'
        $buttons = @(
            foreach ($element in @(Get-InspectionElements -Root $dialog -Type ([System.Windows.Automation.ControlType]::Button))) {
                if ($element.Current.AutomationId -eq '1' -and $element.Current.IsEnabled -and $element.Current.Name -match '^(保存|打开|Save|Open)') { $element }
            }
        )
        if ($buttons.Count -ne 1) { throw 'Expected one named Save/Open button 1.' }
        $button = $buttons[0]
        $trace.save_button = Get-DialogNode $button
        $button.SetFocus()
        Wait-InspectionCondition {
            (Read-DialogValue $hostControl) -ceq $fullPath -and (Read-DialogValue $edit) -ceq $fullPath
        } 'matching parent and child path after focus transfer' | Out-Null
        $trace.host_after_focus = Get-DialogNode $hostControl
        $trace.edit_after_focus = Get-DialogNode $edit
        $trace.after_focus_windows = Save-OwnedDialogWindows 'after-focus'
        $invoke = $null
        if (-not $button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $invoke)) { throw 'Save/Open button has no InvokePattern.' }
        $trace.invoke_count = 1
        ([System.Windows.Automation.InvokePattern] $invoke).Invoke()
        Start-Sleep -Milliseconds 300
        $trace.after_invoke_windows = Save-OwnedDialogWindows 'after-invoke'
        [IO.File]::WriteAllText($tracePath, ($trace | ConvertTo-Json -Depth 14), $script:utf8)
        Wait-InspectionCondition { -not (Get-InspectionFileDialog) } 'all owned native dialogs closed after single Save/Open invoke' | Out-Null
        Wait-InspectionCondition { Get-InspectionButton -Name '新增记录' } 'file operation completion' | Out-Null
        $trace.application_feedback = @(
            foreach ($element in @(Get-InspectionElements -Root $script:mainWindow -Type ([System.Windows.Automation.ControlType]::Text))) {
                if ($element.Current.Name -match '已导出到|文件校验通过|文件操作未完成') { $element.Current.Name }
            }
        )
        $trace.file_exists_after = [IO.File]::Exists($fullPath)
        $trace.completed_windows = Save-OwnedDialogWindows 'completed'
        $trace.status = 'completed'
    } catch {
        $trace.status = 'failed'
        $trace.error = $_.Exception.Message
        try { $trace.failure_windows = Save-OwnedDialogWindows 'failure' } catch { $trace.dump_error = $_.Exception.Message }
        [IO.File]::WriteAllText($tracePath, ($trace | ConvertTo-Json -Depth 14), $script:utf8)
        Write-Host ('Dialog diagnosis written ' + $tracePath + '. Keeping the owned modal available for 60 seconds.')
        Start-Sleep -Seconds 60
        throw
    } finally {
        $trace.completed_utc = [DateTime]::UtcNow.ToString('o')
        [IO.File]::WriteAllText($tracePath, ($trace | ConvertTo-Json -Depth 14), $script:utf8)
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
    $output = Join-Path $evidenceRoot 'generic-third'
    Write-Host 'Running the same 12-stage sequence through the filename ComboBox provider with owned-window diagnostics.'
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
