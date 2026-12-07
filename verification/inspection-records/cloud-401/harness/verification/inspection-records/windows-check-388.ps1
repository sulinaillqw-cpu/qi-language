param(
    [Parameter(Mandatory = $true)][string] $ExePath,
    [string] $AndroidImportPath = 'F:\qi语言\target\verification\cross-platform-379-second\android-export.json',
    [string] $OutputDirectory = '',
    [int] $TimeoutSeconds = 30
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName UIAutomationClientsideProviders
[System.Windows.Automation.AutomationElement]::RootElement | Out-Null
$inspectionProxyTable = [UIAutomationClientsideProviders.UIAutomationClientSideProviders]::ClientSideProviderDescriptionTable
[System.Windows.Automation.ClientSettings]::RegisterClientSideProviders($inspectionProxyTable)
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class QiInspectionWindow {
    private delegate bool EnumProc(IntPtr handle, IntPtr argument);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr argument);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr handle, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr handle, StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr handle, int command);
    public static IntPtr Find(int process, string title) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((handle, argument) => {
            uint owner;
            GetWindowThreadProcessId(handle, out owner);
            if (owner != process) return true;
            var text = new StringBuilder(512);
            GetWindowText(handle, text, text.Capacity);
            if (text.ToString() == title) { found = handle; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
'@

$script:inspectionExe = (Resolve-Path -LiteralPath $ExePath).Path
$script:androidInput = (Resolve-Path -LiteralPath $AndroidImportPath).Path
if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $OutputDirectory = Join-Path 'F:\qi语言\target\verification' ('windows-ui-379-' + [guid]::NewGuid().ToString('N'))
}
$script:evidenceRoot = [System.IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $script:evidenceRoot) { throw 'UI verification requires a new output directory.' }
$script:dataDirectory = Join-Path $script:evidenceRoot ('data-' + [guid]::NewGuid().ToString('N'))
$script:outputDirectory = Join-Path $script:evidenceRoot 'output'
[System.IO.Directory]::CreateDirectory($script:dataDirectory) | Out-Null
[System.IO.Directory]::CreateDirectory($script:outputDirectory) | Out-Null
$script:steps = [System.Collections.Generic.List[object]]::new()
$script:ownedProcess = $null
$script:lockProcess = $null
$script:lockStdoutTask = $null
$script:lockStderrTask = $null
$script:mainWindow = $null
$script:currentStep = 'startup'
$script:expectedNotes = "第一行`r`n第二行 😀"
$script:retryTitle = '重试草稿😀'
$script:retryCategory = '重试设备😀'
$script:retryNotes = "失败时保留😀`r`n释放锁后重试"
$script:utf8 = [System.Text.UTF8Encoding]::new($false)

function Wait-InspectionCondition {
    param([scriptblock] $Condition, [string] $Description)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    $lastError = ''
    while ([DateTime]::UtcNow -lt $deadline) {
        try {
            $conditionResult = & $Condition
            if ($conditionResult) { return $conditionResult }
        } catch { $lastError = $_.Exception.Message }
        Start-Sleep -Milliseconds 100
    }
    throw ('Timed out waiting for ' + $Description + '. ' + $lastError)
}

function Get-InspectionElements {
    param([System.Windows.Automation.AutomationElement] $Root, [System.Windows.Automation.ControlType] $Type)
    if ($Root -eq $script:mainWindow -and $script:ownedProcess) {
        $handle = [QiInspectionWindow]::Find($script:ownedProcess.Id, 'Qi 巡检记录')
        if ($handle -ne [IntPtr]::Zero) {
            $Root = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
            $script:mainWindow = $Root
        }
    }
    $condition = [System.Windows.Automation.Condition]::TrueCondition
    if ($Type) { $condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $Type) }
    $found = $Root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)
    foreach ($element in $found) { $element }
}

function Get-InspectionButton {
    param([string] $Name, [System.Windows.Automation.AutomationElement] $Root = $script:mainWindow)
    foreach ($element in @(Get-InspectionElements -Root $Root -Type ([System.Windows.Automation.ControlType]::Button))) {
        if ($element.Current.Name -eq $Name -and $element.Current.IsEnabled) { return $element }
    }
    return $null
}

function Invoke-InspectionButton {
    param([string] $Name)
    $button = Wait-InspectionCondition { Get-InspectionButton -Name $Name } ('enabled button ' + $Name)
    $pattern = $null
    if (-not $button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $pattern)) { throw ('InvokePattern unavailable for ' + $Name) }
    ([System.Windows.Automation.InvokePattern] $pattern).Invoke()
}

function Get-InspectionValueElement {
    param([string] $Label, [switch] $Last)
    $matches = @()
    foreach ($element in @(Get-InspectionElements -Root $script:mainWindow -Type ([System.Windows.Automation.ControlType]::Edit))) {
        $name = $element.Current.Name
        $labelElement = $element.Current.LabeledBy
        if ($name -eq $Label -or ($labelElement -and $labelElement.Current.Name -eq $Label)) {
            if ($element.Current.IsEnabled) { $matches += $element }
        }
    }
    if ($matches.Count -eq 0) { return $null }
    if ($Last) { return $matches[-1] }
    return $matches[0]
}

function Set-InspectionValue {
    param([string] $Label, [AllowEmptyString()][string] $Value, [switch] $Last)
    $element = Wait-InspectionCondition { Get-InspectionValueElement -Label $Label -Last:$Last } ('value control ' + $Label)
    $pattern = $null
    if (-not $element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $pattern)) { throw ('ValuePattern unavailable for ' + $Label) }
    ([System.Windows.Automation.ValuePattern] $pattern).SetValue($Value)
    Wait-InspectionCondition {
        $current = Get-InspectionValueElement -Label $Label -Last:$Last
        $currentPattern = $null
        if ($current -and $current.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $currentPattern)) {
            return (([System.Windows.Automation.ValuePattern] $currentPattern).Current.Value -ceq $Value)
        }
        return $false
    } ('accepted text for ' + $Label) | Out-Null
}

function Test-InspectionText {
    param([string] $Text, [switch] $Contains)
    foreach ($element in @(Get-InspectionElements -Root $script:mainWindow)) {
        try {
            $name = $element.Current.Name
            if ($Contains -and $name.Contains($Text)) { return $true }
            if (-not $Contains -and $name -ceq $Text) { return $true }
        } catch { }
    }
    return $false
}

function Save-InspectionTree {
    param([string] $Name)
    if (-not $script:mainWindow) { return }
    $rootInfo = [pscustomobject] @{ name = $script:mainWindow.Current.Name; process_id = $script:mainWindow.Current.ProcessId; handle = $script:mainWindow.Current.NativeWindowHandle; class_name = $script:mainWindow.Current.ClassName; offscreen = $script:mainWindow.Current.IsOffscreen }
    [System.IO.File]::WriteAllText((Join-Path $script:evidenceRoot ($Name + '-window.json')), ($rootInfo | ConvertTo-Json -Depth 5), $script:utf8)
    $nodes = @()
    foreach ($element in @(Get-InspectionElements -Root $script:mainWindow)) {
        try {
            $pattern = $null
            $value = $null
            if ($element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $pattern)) { $value = ([System.Windows.Automation.ValuePattern] $pattern).Current.Value }
            $nodes += [pscustomobject] @{ name = $element.Current.Name; automation_id = $element.Current.AutomationId; control_type = $element.Current.ControlType.ProgrammaticName; enabled = $element.Current.IsEnabled; value = $value }
        } catch { }
    }
    [System.IO.File]::WriteAllText((Join-Path $script:evidenceRoot ($Name + '.json')), ($nodes | ConvertTo-Json -Depth 8), $script:utf8)
}

function Start-InspectionApp {
    $arguments = '--data-dir "' + $script:dataDirectory + '"'
    $script:ownedProcess = Start-Process -FilePath $script:inspectionExe -ArgumentList $arguments -WindowStyle Normal -PassThru
    $handle = Wait-InspectionCondition {
        $candidate = [QiInspectionWindow]::Find($script:ownedProcess.Id, 'Qi 巡检记录')
        if ($candidate -ne [IntPtr]::Zero) { return $candidate }
        return $null
    } 'new application window'
    # SW_SHOWNOACTIVATE shows only this newly created window, without a focus request.
    [QiInspectionWindow]::ShowWindow($handle, 4) | Out-Null
    $script:mainWindow = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
    Wait-InspectionCondition { Get-InspectionButton -Name '新增记录' } 'initial database load' | Out-Null
}

function Stop-InspectionApp {
    if (-not $script:ownedProcess) { return }
    $script:ownedProcess.Refresh()
    if (-not $script:ownedProcess.HasExited) {
        $closed = $false
        try {
            $pattern = $null
            if ($script:mainWindow -and $script:mainWindow.TryGetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern, [ref] $pattern)) {
                ([System.Windows.Automation.WindowPattern] $pattern).Close()
                $closed = $true
            }
        } catch { }
        if (-not $closed) { $script:ownedProcess.CloseMainWindow() | Out-Null }
        if (-not $script:ownedProcess.WaitForExit(5000)) {
            $script:ownedProcess.Kill()
            $script:ownedProcess.WaitForExit()
            throw 'The owned application did not complete a graceful close.'
        }
    }
    $script:mainWindow = $null
    $script:ownedProcess = $null
}

function Get-InspectionFileDialog {
    $processCondition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $script:ownedProcess.Id)
    $windows = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $processCondition)
    foreach ($window in $windows) { if ($window.Current.ClassName -eq '#32770') { return $window } }
    return $null
}

function Complete-InspectionFileDialog {
    param([string] $Path)
    $tracePath = Join-Path $script:evidenceRoot ('dialog-path-' + [guid]::NewGuid().ToString('N') + '.json')
    $trace = [ordered] @{ requested_path = $Path; status = 'running'; method = 'verified-cloud-dialog-SendInput-user-edit-single-invoke'; started_utc = [DateTime]::UtcNow.ToString('o') }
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
    if (-not ('QiNativeDialogKeys385' -as [type])) {
        Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Threading;
public static class QiNativeDialogKeys385 {
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public UNION data; }
    [StructLayout(LayoutKind.Explicit)] struct UNION {
        [FieldOffset(0)] public KEYBOARD keyboard;
        [FieldOffset(0)] public MOUSE mouse;
        [FieldOffset(0)] public HARDWARE hardware;
    }
    [StructLayout(LayoutKind.Sequential)] struct KEYBOARD { public ushort vk, scan; public uint flags, time; public UIntPtr extra; }
    [StructLayout(LayoutKind.Sequential)] struct MOUSE { public int x, y; public uint mouseData, flags, time; public UIntPtr extra; }
    [StructLayout(LayoutKind.Sequential)] struct HARDWARE { public uint message; public ushort low, high; }
    [DllImport("user32.dll", SetLastError=true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint first, uint second, bool attach);
    [DllImport("user32.dll")] static extern short GetAsyncKeyState(int key);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window, System.Text.StringBuilder text, int count);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr window);
    [DllImport("user32.dll")] static extern bool IsChild(IntPtr parent, IntPtr child);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll", SetLastError=true)] static extern IntPtr SendMessageTimeout(IntPtr window, uint message, UIntPtr wParam, IntPtr lParam, uint flags, uint timeout, out UIntPtr result);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    static void CheckOwner(IntPtr window, int expectedProcess) {
        uint process;
        GetWindowThreadProcessId(window, out process);
        if (process != (uint)expectedProcess) throw new InvalidOperationException("Native dialog PID mismatch.");
    }
    public static bool IsForeground(IntPtr window, int expectedProcess) {
        CheckOwner(window, expectedProcess);
        return GetForegroundWindow() == window;
    }
    public static void ClickNativeButton(IntPtr dialog, IntPtr button, int expectedProcess) {
        CheckOwner(dialog, expectedProcess);
        CheckOwner(button, expectedProcess);
        var className = new System.Text.StringBuilder(256);
        GetClassName(button, className, className.Capacity);
        if (!className.ToString().Equals("Button", StringComparison.OrdinalIgnoreCase) || GetDlgCtrlID(button) != 1 ||
            !IsChild(dialog, button) || !IsWindowEnabled(button) || !IsForeground(dialog, expectedProcess))
            throw new InvalidOperationException("Native Save/Open button identity or active dialog mismatch.");
        UIntPtr result;
        if (SendMessageTimeout(button, 0x00F5, UIntPtr.Zero, IntPtr.Zero, 0x0003, 2000, out result) == IntPtr.Zero)
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Native Save/Open BM_CLICK did not complete.");
    }
    public static void Activate(IntPtr window, int expectedProcess) {
        CheckOwner(window, expectedProcess);
        SetForegroundWindow(window);
        if (GetForegroundWindow() == window) return;
        uint ignored;
        uint currentThread = GetCurrentThreadId();
        uint foregroundThread = GetWindowThreadProcessId(GetForegroundWindow(), out ignored);
        uint targetThread = GetWindowThreadProcessId(window, out ignored);
        bool attachedForeground = false, attachedTarget = false;
        try {
            if (currentThread != foregroundThread) attachedForeground = AttachThreadInput(currentThread, foregroundThread, true);
            if (currentThread != targetThread) attachedTarget = AttachThreadInput(currentThread, targetThread, true);
            SetForegroundWindow(window);
        } finally {
            if (attachedTarget) AttachThreadInput(currentThread, targetThread, false);
            if (attachedForeground) AttachThreadInput(currentThread, foregroundThread, false);
        }
        if (GetForegroundWindow() != window) throw new InvalidOperationException("Could not foreground the verified cloud dialog.");
    }
    static INPUT Key(ushort vk, ushort scan, uint flags) {
        INPUT input = new INPUT(); input.type = 1;
        input.data.keyboard = new KEYBOARD { vk = vk, scan = scan, flags = flags };
        return input;
    }
    static int SendBatch(IntPtr window, int expectedProcess, INPUT[] inputs) {
        if (!IsForeground(window, expectedProcess)) throw new InvalidOperationException("Cloud dialog lost foreground before input.");
        uint sent = SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
        if (sent != inputs.Length) throw new Win32Exception(Marshal.GetLastWin32Error(), "Incomplete native keyboard input.");
        return (int)sent;
    }
    public static int TypePath(IntPtr window, int expectedProcess, string text) {
        for (int index = 0; index < text.Length; index++) {
            char scalar = text[index];
            if (char.IsControl(scalar)) throw new InvalidOperationException("A path contains a control character.");
            if (char.IsHighSurrogate(scalar)) {
                if (index + 1 >= text.Length || !char.IsLowSurrogate(text[index + 1])) throw new InvalidOperationException("A path contains an unpaired surrogate.");
                index++;
            } else if (char.IsLowSurrogate(scalar)) throw new InvalidOperationException("A path contains an unpaired surrogate.");
        }
        foreach (int modifier in new int[] {16,17,18,91,92})
            if ((GetAsyncKeyState(modifier) & 0x8000) != 0) throw new InvalidOperationException("A keyboard modifier is already held.");
        int sent = SendBatch(window, expectedProcess, new INPUT[] {Key(17,0,0),Key(65,0,0),Key(65,0,2),Key(17,0,2)});
        Thread.Sleep(75);
        List<INPUT> typing = new List<INPUT>();
        foreach (char scalar in text) { typing.Add(Key(0,scalar,4)); typing.Add(Key(0,scalar,6)); }
        sent += SendBatch(window, expectedProcess, typing.ToArray());
        Thread.Sleep(150);
        sent += SendBatch(window, expectedProcess, new INPUT[] {Key(9,0,0),Key(9,0,2)});
        return sent;
    }
}
"@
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
                $current = $element.Current
                if ($current.IsEnabled -and ($current.AutomationId -eq 'FileNameControlHost' -or
                    ($current.AutomationId -eq '1148' -and $current.ClassName -eq 'ComboBox' -and $current.Name -match '文件名|File name'))) { $element }
            }
        )
        if ($hosts.Count -ne 1) { throw 'Expected one verified filename ComboBox.' }
        $hostControl = $hosts[0]
        $editId = if ($hostControl.Current.AutomationId -eq '1148') { '1148' } else { '1001' }
        $trace.filename_layout = if ($editId -eq '1148') { 'win32-open-combo-1148' } else { 'directui-filename-host-edit-1001' }
        $edits = @(
            foreach ($element in @(Get-InspectionElements -Root $hostControl -Type ([System.Windows.Automation.ControlType]::Edit))) {
                if ($element.Current.AutomationId -eq $editId -and $element.Current.IsEnabled) { $element }
            }
        )
        if ($edits.Count -ne 1) { throw 'Expected one filename Edit under the verified ComboBox.' }
        $edit = $edits[0]
        $trace.host_before = Get-DialogNode $hostControl
        $trace.edit_before = Get-DialogNode $edit
        $dialogHandle = [IntPtr] $dialog.Current.NativeWindowHandle
        [QiNativeDialogKeys385]::Activate($dialogHandle, $script:ownedProcess.Id)
        $edit.SetFocus()
        Wait-InspectionCondition {
            $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
            [QiNativeDialogKeys385]::IsForeground($dialogHandle, $script:ownedProcess.Id) -and
                $focused.Current.ProcessId -eq $script:ownedProcess.Id -and
                $focused.Current.ControlType -eq [System.Windows.Automation.ControlType]::Edit -and
                $focused.Current.AutomationId -eq $editId -and
                $focused.Current.NativeWindowHandle -eq $edit.Current.NativeWindowHandle
        } 'verified cloud filename focus before native input' | Out-Null
        $trace.keyboard_target = Get-DialogNode ([System.Windows.Automation.AutomationElement]::FocusedElement)
        $trace.input_events = [QiNativeDialogKeys385]::TypePath($dialogHandle, $script:ownedProcess.Id, $fullPath)
        Wait-InspectionCondition {
            (Read-DialogValue $hostControl) -ceq $fullPath -and (Read-DialogValue $edit) -ceq $fullPath
        } 'matching parent and child path after native typing and Tab' | Out-Null
        $trace.host_after_typing = Get-DialogNode $hostControl
        $trace.edit_after_typing = Get-DialogNode $edit
        $trace.after_set_windows = Save-OwnedDialogWindows 'after-native-typing'
        $buttons = @(
            foreach ($element in @(Get-InspectionElements -Root $dialog)) {
                $current = $element.Current
                if ($current.AutomationId -eq '1' -and $current.IsEnabled -and $current.ClassName -eq 'Button' -and
                    $current.ProcessId -eq $script:ownedProcess.Id -and $current.NativeWindowHandle -ne 0 -and
                    $current.Name -match '^(保存|打开|Save|Open)') { $element }
            }
        )
        if ($buttons.Count -ne 1) { throw 'Expected one named Save/Open button 1.' }
        $button = $buttons[0]
        $trace.save_button = Get-DialogNode $button
        $invoke = $null
        $hasInvoke = $button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $invoke)
        if ($hasInvoke -and $button.Current.IsKeyboardFocusable) { $button.SetFocus() }
        Wait-InspectionCondition {
            (Read-DialogValue $hostControl) -ceq $fullPath -and (Read-DialogValue $edit) -ceq $fullPath
        } 'matching parent and child path after focus transfer' | Out-Null
        $trace.host_after_focus = Get-DialogNode $hostControl
        $trace.edit_after_focus = Get-DialogNode $edit
        $trace.after_focus_windows = Save-OwnedDialogWindows 'after-focus'
        $trace.invoke_count = 1
        if ($hasInvoke) {
            $trace.save_action = 'UIAutomation.InvokePattern'
            ([System.Windows.Automation.InvokePattern] $invoke).Invoke()
        } else {
            $trace.save_action = 'Win32.BM_CLICK.SendMessageTimeout'
            [QiNativeDialogKeys385]::ClickNativeButton($dialogHandle, [IntPtr]$button.Current.NativeWindowHandle, $script:ownedProcess.Id)
        }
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

function Export-InspectionJson {
    param([string] $Path)
    if (Test-Path -LiteralPath $Path) { throw ('Export requires a new file ' + $Path) }
    Invoke-InspectionButton -Name '导出全部'
    Complete-InspectionFileDialog -Path $Path
    Wait-InspectionCondition { Test-Path -LiteralPath $Path } 'export file creation' | Out-Null
    Wait-InspectionCondition { Test-InspectionText -Text '已导出到' -Contains } 'completed export feedback' | Out-Null
}

$storeProbeText = @'
import argparse
import hashlib
import json
import os
import sqlite3
import time
from contextlib import closing
from pathlib import Path

def write(path, value):
    path = Path(path)
    temporary = path.with_suffix(path.suffix + '.tmp')
    temporary.write_text(json.dumps(value, ensure_ascii=True, indent=2), encoding='utf-8')
    temporary.replace(path)

def connect(path):
    return sqlite3.connect(Path(path).resolve().as_uri() + '?mode=ro', uri=True, isolation_level=None, timeout=2.0)

def read(connection):
    rows = connection.execute('SELECT storage_version, revision, payload FROM inspection_snapshot WHERE slot=1').fetchall()
    assert len(rows) == 1
    version, revision, payload = rows[0]
    if isinstance(payload, str):
        payload = payload.encode('utf-8')
    return {'storage_version': version, 'revision': revision,
        'payload_sha256': hashlib.sha256(payload).hexdigest(),
        'payload': json.loads(payload.decode('utf-8', errors='strict'))}

def expected(title, category, notes):
    return {'format_version': 1, 'next_id': 2, 'records': [{
        'id': 1, 'title': title, 'category': category, 'status': 'open', 'notes': notes}]}

parser = argparse.ArgumentParser()
parser.add_argument('--mode', required=True, choices=['hold', 'unchanged', 'retried'])
parser.add_argument('--database', required=True)
parser.add_argument('--ready')
parser.add_argument('--release')
parser.add_argument('--before')
parser.add_argument('--output', required=True)
parser.add_argument('--max-seconds', type=float, default=120.0)
args = parser.parse_args()
if args.mode == 'hold':
    connection = connect(args.database)
    try:
        journal = connection.execute('PRAGMA journal_mode').fetchone()[0]
        assert journal.lower() == 'delete', 'the test requires the product rollback-journal configuration'
        connection.execute('BEGIN')
        before = read(connection)
        assert before['payload'] == expected('\u684c\u9762\u5de1\u68c0\U0001f600', '\u8bbe\u5907',
            '\u7b2c\u4e00\u884c\r\n\u7b2c\u4e8c\u884c \U0001f600')
        ready = {'status': 'ready', 'lock': 'SHARED', 'journal_mode': journal,
            'connection_mode': 'ro', 'pid': os.getpid(), 'stored': before}
        write(args.ready, ready)
        deadline = time.monotonic() + args.max_seconds
        while not Path(args.release).exists():
            if time.monotonic() >= deadline:
                raise TimeoutError('bounded shared-reader handshake expired')
            time.sleep(0.05)
        connection.execute('ROLLBACK')
        connection.close()
        connection = None
        write(args.output, {'status': 'released', 'pid': os.getpid(), 'stored_before': before})
    except BaseException as error:
        write(args.output, {'status': 'failed', 'message': str(error), 'pid': os.getpid()})
        raise
    finally:
        if connection is not None:
            connection.close()
else:
    before = json.loads(Path(args.before).read_text(encoding='utf-8'))['stored']
    with closing(connect(args.database)) as connection:
        current = read(connection)
    if args.mode == 'unchanged':
        assert current == before, 'failed GUI save changed the committed revision or exact payload bytes'
    else:
        assert current['storage_version'] == before['storage_version']
        assert current['revision'] == before['revision'] + 1, 'the same-draft retry must commit exactly once'
        assert current['payload'] == expected('\u91cd\u8bd5\u8349\u7a3f\U0001f600', '\u91cd\u8bd5\u8bbe\u5907\U0001f600',
            '\u5931\u8d25\u65f6\u4fdd\u7559\U0001f600\r\n\u91ca\u653e\u9501\u540e\u91cd\u8bd5')
    result = {'status': 'passed', 'check': args.mode, 'stored': current}
    write(args.output, result)
    print(json.dumps(result, ensure_ascii=True))
'@
$script:storeProbePath = Join-Path $script:evidenceRoot 'sqlite_shared_reader.py'
[System.IO.File]::WriteAllText($script:storeProbePath, $storeProbeText, $script:utf8)
$script:lockReadyPath = Join-Path $script:evidenceRoot 'shared-reader-ready.json'
$script:lockReleasePath = Join-Path $script:evidenceRoot 'shared-reader-release.signal'
$script:lockResultPath = Join-Path $script:evidenceRoot 'shared-reader-result.json'
$script:databasePath = Join-Path $script:dataDirectory 'inspection.sqlite3'

function Start-InspectionSharedReader {
    $pythonExecutable = (& py -3 -c 'import sys; print(sys.executable)').Trim()
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $pythonExecutable)) { throw 'Cannot resolve the concrete Python executable.' }
    $lockArguments = @('-B', $script:storeProbePath, '--mode', 'hold', '--database', $script:databasePath,
        '--ready', $script:lockReadyPath, '--release', $script:lockReleasePath, '--output', $script:lockResultPath, '--max-seconds', '120')
    $lockStart = [System.Diagnostics.ProcessStartInfo]::new()
    $lockStart.FileName = $pythonExecutable
    $lockStart.UseShellExecute = $false
    $lockStart.CreateNoWindow = $true
    $lockStart.RedirectStandardOutput = $true
    $lockStart.RedirectStandardError = $true
    foreach ($lockArgument in $lockArguments) { $lockStart.ArgumentList.Add($lockArgument) }
    $script:lockProcess = [System.Diagnostics.Process]::new()
    $script:lockProcess.StartInfo = $lockStart
    $script:lockProcess.Start() | Out-Null
    $script:lockStdoutTask = $script:lockProcess.StandardOutput.ReadToEndAsync()
    $script:lockStderrTask = $script:lockProcess.StandardError.ReadToEndAsync()
    $lockReadyDeadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while (-not (Test-Path -LiteralPath $script:lockReadyPath)) {
        if ($script:lockProcess.HasExited) {
            Save-InspectionReaderLogs
            throw ('SQLite shared-reader exited before ready. ' + $script:lockStderrTask.GetAwaiter().GetResult())
        }
        if ([DateTime]::UtcNow -ge $lockReadyDeadline) { throw 'Timed out waiting for the independent SQLite shared-reader ready handshake.' }
        Start-Sleep -Milliseconds 100
    }
    $ready = Get-Content -LiteralPath $script:lockReadyPath -Raw | ConvertFrom-Json
    if ($ready.status -ne 'ready' -or $ready.lock -ne 'SHARED') { throw 'The independent shared-reader did not acquire its read transaction.' }
    return $ready
}

function Save-InspectionReaderLogs {
    if ($script:lockStdoutTask) { [System.IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'shared-reader.stdout.log'), $script:lockStdoutTask.GetAwaiter().GetResult(), $script:utf8) }
    if ($script:lockStderrTask) { [System.IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'shared-reader.stderr.log'), $script:lockStderrTask.GetAwaiter().GetResult(), $script:utf8) }
}

function Stop-InspectionSharedReader {
    if (-not $script:lockProcess) { return }
    [System.IO.File]::WriteAllText($script:lockReleasePath, 'release', $script:utf8)
    if (-not $script:lockProcess.WaitForExit(5000)) {
        $script:lockProcess.Kill()
        throw 'The bounded SQLite shared-reader did not release after the handshake.'
    }
    Save-InspectionReaderLogs
    if ($script:lockProcess.ExitCode -ne 0) { throw 'The independent SQLite shared-reader failed.' }
    $released = Get-Content -LiteralPath $script:lockResultPath -Raw | ConvertFrom-Json
    if ($released.status -ne 'released') { throw 'The SQLite shared-reader did not confirm release.' }
    $script:lockProcess = $null
    return $released
}

function Verify-InspectionStoredState {
    param([string] $Mode)
    $probeOutput = Join-Path $script:evidenceRoot ('storage-' + $Mode + '.json')
    $probeArguments = @('-3', '-B', $script:storeProbePath, '--mode', $Mode, '--database', $script:databasePath,
        '--before', $script:lockReadyPath, '--output', $probeOutput)
    $probeResult = & py @probeArguments
    if ($LASTEXITCODE -ne 0) { throw ('Independent read-only SQLite verification failed for ' + $Mode) }
    return ($probeResult | ConvertFrom-Json)
}

function Get-InspectionDraftValue {
    param([string] $Label, [switch] $Last)
    $element = Get-InspectionValueElement -Label $Label -Last:$Last
    $valuePattern = $null
    if (-not $element -or -not $element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $valuePattern)) { throw ('Draft ValuePattern is missing for ' + $Label) }
    return ([System.Windows.Automation.ValuePattern] $valuePattern).Current.Value
}

function Verify-InspectionRetryDraft {
    $title = Get-InspectionDraftValue -Label '标题'
    $category = Get-InspectionDraftValue -Label '类别' -Last
    $notes = Get-InspectionDraftValue -Label '备注'
    if ($title -cne $script:retryTitle -or $category -cne $script:retryCategory -or $notes -cne $script:retryNotes) { throw 'A field of the failed edit draft was lost or changed.' }
    $statusValues = @()
    foreach ($combo in @(Get-InspectionElements -Root $script:mainWindow -Type ([System.Windows.Automation.ControlType]::ComboBox))) {
        $comboPattern = $null
        if ($combo.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $comboPattern)) { $statusValues += ([System.Windows.Automation.ValuePattern] $comboPattern).Current.Value }
    }
    if ($statusValues -notcontains '待处理') { throw 'The failed edit draft status was lost.' }
    return [pscustomobject] @{ title = $title; category = $category; status = 'open'; notes = $notes }
}

$verifierText = @'
import argparse
import json
from pathlib import Path

def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError('duplicate JSON key: ' + key)
        result[key] = value
    return result

def load(path):
    return json.loads(Path(path).read_bytes().decode('utf-8', errors='strict'), object_pairs_hook=unique)

parser = argparse.ArgumentParser()
parser.add_argument('--actual', required=True)
parser.add_argument('--reference')
args = parser.parse_args()
actual = load(args.actual)
if args.reference:
    expected = load(args.reference)
    assert all(record['status'] == 'resolved' for record in expected['records'])
    assert all('\r\n' in record['notes'] for record in expected['records'])
else:
    expected = {'format_version': 1, 'next_id': 2, 'records': [{
        'id': 1, 'title': 'JNI\u4e2d\u6587\U0001f600', 'category': '\u8bbe\u5907',
        'status': 'open', 'notes': '\u7b2c\u4e00\u884c\r\n\u7b2c\u4e8c\u884c \U0001f600'
    }]}
assert actual == expected, 'exported snapshot differs from independent expected state'
print(json.dumps({'status': 'passed', 'records': len(actual['records']), 'next_id': actual['next_id'],
    'snapshot': actual}, ensure_ascii=True))
'@
$script:verifierPath = Join-Path $script:evidenceRoot 'verify_export.py'
[System.IO.File]::WriteAllText($script:verifierPath, $verifierText, $script:utf8)

function Verify-InspectionExport {
    param([string] $Path, [string] $Reference = '')
    $arguments = @('-3', '-B', $script:verifierPath, '--actual', $Path)
    if ($Reference) { $arguments += @('--reference', $Reference) }
    $result = & py @arguments
    if ($LASTEXITCODE -ne 0) { throw 'Independent Python export verification failed.' }
    return ($result | ConvertFrom-Json)
}

function Add-InspectionStep {
    param([string] $Name, [object] $Evidence = $null)
    $script:steps.Add([pscustomobject] @{ name = $Name; status = 'passed'; at_utc = [DateTime]::UtcNow.ToString('o'); evidence = $Evidence })
    Write-Output ('PASS ' + $Name)
}

$started = [DateTime]::UtcNow
try {
    Start-InspectionApp
    Wait-InspectionCondition { Test-InspectionText -Text '显示 0 条记录' } 'empty initial state' | Out-Null
    Add-InspectionStep 'first-start-empty'
    $script:currentStep = 'add-record'
    Invoke-InspectionButton -Name '新增记录'
    Set-InspectionValue -Label '标题' -Value '桌面巡检😀'
    Set-InspectionValue -Label '类别' -Value '设备' -Last
    Set-InspectionValue -Label '备注' -Value $script:expectedNotes
    Invoke-InspectionButton -Name '保存记录'
    Wait-InspectionCondition { (Test-InspectionText -Text '显示 1 条记录') -and (Test-InspectionText -Text '桌面巡检😀' -Contains) } 'saved desktop record' | Out-Null
    Add-InspectionStep 'add-chinese-emoji-crlf'
    $script:currentStep = 'storage-busy-draft-preservation'
    Invoke-InspectionButton -Name '编辑'
    Set-InspectionValue -Label '标题' -Value $script:retryTitle
    Set-InspectionValue -Label '类别' -Value $script:retryCategory -Last
    Set-InspectionValue -Label '备注' -Value $script:retryNotes
    $readerReady = Start-InspectionSharedReader
    Invoke-InspectionButton -Name '保存记录'
    Wait-InspectionCondition { (Test-InspectionText -Text '操作未完成，请查看详情后重试或重新载入') -and (Get-InspectionButton -Name '保存记录') } 'failed storage commit with retryable form' | Out-Null
    Invoke-InspectionButton -Name '查看详情'
    Wait-InspectionCondition { (Test-InspectionText -Text 'StorageFailed' -Contains) -and (Test-InspectionText -Text 'CommitFailed' -Contains) -and (Test-InspectionText -Text 'database is locked' -Contains) } 'actual SQLite COMMIT Busy diagnostic' | Out-Null
    $retainedDraft = Verify-InspectionRetryDraft
    if (-not (Test-InspectionText -Text '桌面巡检😀' -Contains) -or -not (Test-InspectionText -Text '显示 1 条记录')) { throw 'The failed save changed the committed list view.' }
    $unchangedStore = Verify-InspectionStoredState -Mode 'unchanged'
    Save-InspectionTree -Name 'storage-busy-preserved-draft'
    Add-InspectionStep 'storage-commit-busy-preserves-draft-and-old-store' ([pscustomobject] @{ reader = $readerReady; draft = $retainedDraft; committed = $unchangedStore })
    $script:currentStep = 'storage-release-retry'
    $readerReleased = Stop-InspectionSharedReader
    Invoke-InspectionButton -Name '保存记录'
    Wait-InspectionCondition { (Test-InspectionText -Text '已保存') -and (Test-InspectionText -Text $script:retryTitle -Contains) -and -not (Get-InspectionButton -Name '保存记录') } 'same draft saved after shared-reader release' | Out-Null
    $retriedStore = Verify-InspectionStoredState -Mode 'retried'
    Add-InspectionStep 'storage-release-retry-commits-same-draft-once' ([pscustomobject] @{ reader = $readerReleased; committed = $retriedStore })
    $script:currentStep = 'edit-record'
    Invoke-InspectionButton -Name '编辑'
    Set-InspectionValue -Label '标题' -Value 'JNI中文😀'
    Set-InspectionValue -Label '类别' -Value '设备' -Last
    Set-InspectionValue -Label '备注' -Value $script:expectedNotes
    Invoke-InspectionButton -Name '保存记录'
    Wait-InspectionCondition { Test-InspectionText -Text 'JNI中文😀' -Contains } 'edited title' | Out-Null
    Add-InspectionStep 'edit-title'
    $script:currentStep = 'cancel-draft'
    Invoke-InspectionButton -Name '新增记录'
    Set-InspectionValue -Label '标题' -Value '应取消的草稿😀'
    Invoke-InspectionButton -Name '放弃编辑'
    Wait-InspectionCondition { (Test-InspectionText -Text '显示 1 条记录') -and -not (Get-InspectionButton -Name '保存记录') } 'discarded form draft' | Out-Null
    Add-InspectionStep 'cancel-form-preserves-record'
    $script:currentStep = 'filter'
    Set-InspectionValue -Label '标题包含' -Value '不存在的巡检记录'
    Invoke-InspectionButton -Name '筛选'
    Wait-InspectionCondition { Test-InspectionText -Text '显示 0 条记录' } 'zero filter matches' | Out-Null
    Invoke-InspectionButton -Name '清空筛选'
    Wait-InspectionCondition { Test-InspectionText -Text '显示 1 条记录' } 'cleared filter' | Out-Null
    Add-InspectionStep 'filter-zero-and-clear-one'
    Save-InspectionTree -Name 'desktop-before-restart'
    $script:currentStep = 'restart'
    Stop-InspectionApp
    Start-InspectionApp
    Wait-InspectionCondition { (Test-InspectionText -Text '显示 1 条记录') -and (Test-InspectionText -Text 'JNI中文😀' -Contains) } 'restart recovery' | Out-Null
    Add-InspectionStep 'restart-restores-record'
    $script:currentStep = 'native-export'
    $desktopExport = Join-Path $script:outputDirectory 'window-export.json'
    Export-InspectionJson -Path $desktopExport
    Add-InspectionStep 'native-export-independent-field-check' (Verify-InspectionExport -Path $desktopExport)
    $script:currentStep = 'native-import-preview'
    Invoke-InspectionButton -Name '从文件恢复并替换'
    Complete-InspectionFileDialog -Path $script:androidInput
    Wait-InspectionCondition { Get-InspectionButton -Name '确认恢复并替换' } 'validated import preview' | Out-Null
    Save-InspectionTree -Name 'android-import-preview'
    Add-InspectionStep 'native-import-preview'
    $script:currentStep = 'confirm-import'
    Invoke-InspectionButton -Name '确认恢复并替换'
    Wait-InspectionCondition { (Test-InspectionText -Text '显示 1 条记录') -and (Test-InspectionText -Text '已处理' -Contains) } 'resolved imported record' | Out-Null
    $importedExport = Join-Path $script:outputDirectory 'window-imported-export.json'
    Export-InspectionJson -Path $importedExport
    Add-InspectionStep 'android-preview-confirm-export-exact-fields' (Verify-InspectionExport -Path $importedExport -Reference $script:androidInput)
    Save-InspectionTree -Name 'completed-state'
    $script:currentStep = 'final-close'
    Stop-InspectionApp
    Add-InspectionStep 'graceful-close'
    $result = [pscustomobject] @{ status = 'passed'; started_utc = $started.ToString('o'); completed_utc = [DateTime]::UtcNow.ToString('o'); exe = $script:inspectionExe; exe_sha256 = (Get-FileHash -LiteralPath $script:inspectionExe -Algorithm SHA256).Hash.ToLowerInvariant(); data_directory = $script:dataDirectory; android_import = $script:androidInput; steps = $script:steps }
    [System.IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'result.json'), ($result | ConvertTo-Json -Depth 15), $script:utf8)
    Write-Output ('UI verification evidence ' + $script:evidenceRoot)
} catch {
    $failure = $_
    try { Save-InspectionTree -Name 'failure-tree' } catch { }
    $result = [pscustomobject] @{ status = 'failed'; step = $script:currentStep; message = $failure.Exception.Message; script_stack = $failure.ScriptStackTrace; process_id = $(if ($script:ownedProcess) { $script:ownedProcess.Id } else { $null }); steps = $script:steps }
    [System.IO.File]::WriteAllText((Join-Path $script:evidenceRoot 'result.json'), ($result | ConvertTo-Json -Depth 15), $script:utf8)
    throw $failure
} finally {
    if ($script:lockProcess) {
        try { Stop-InspectionSharedReader | Out-Null } catch { }
    }
    if ($script:ownedProcess) {
        try { Stop-InspectionApp } catch { }
    }
}
