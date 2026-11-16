"""Stage current UI checks with a native dialog ValuePattern actuator."""
import argparse
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SOURCE = ROOT / 'verification/inspection-records'
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--output', required=True, type=Path)
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=False)
names = ['windows-check-388.ps1', 'windows-check.ps1', 'windows-rules-check.ps1',
         'windows-delete-check.ps1', 'windows-notes-capacity-check.ps1',
         'sqlite-operation-probe.py', 'notes-capacity-gui.py']
entries = []
for name in names:
    original = (SOURCE / name).read_bytes()
    data = original
    if name == 'windows-check-388.ps1':
        text = original.decode('utf-8-sig').replace('\r\n', '\n')
        start = text.index('        [QiNativeDialogKeys385]::Activate($dialogHandle, $script:ownedProcess.Id)')
        end = text.index('        Wait-InspectionCondition {\n            (Read-DialogValue $hostControl)', start)
        text = text[:start] + '''        if ($edit.Current.ProcessId -ne $script:ownedProcess.Id -or
            $dialog.Current.ProcessId -ne $script:ownedProcess.Id) { throw 'Native dialog ownership changed.' }
        $valuePattern = $null
        if (-not $edit.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref] $valuePattern)) {
            throw 'The verified filename edit has no ValuePattern.'
        }
        ([System.Windows.Automation.ValuePattern] $valuePattern).SetValue($fullPath)
        $trace.method = 'owned-native-dialog-ValuePattern-single-InvokePattern'
''' + text[end:]
        focus = '        if ($hasInvoke -and $button.Current.IsKeyboardFocusable) { $button.SetFocus() }\n'
        assert text.count(focus) == 1
        text = text.replace(focus, '')
        text = text.replace("        Start-Sleep -Seconds 60\n", '')
        text = text.replace("'. Keeping the owned modal available for 60 seconds.'", "'.'")
        data = text.encode('utf-8')
    (args.output / name).write_bytes(data)
    entries.append({'path': name, 'source_sha256': hashlib.sha256(original).hexdigest(),
                    'staged_sha256': hashlib.sha256(data).hexdigest(), 'bytes': len(data),
                    'actuator_changed': data != original})
receipt = {'requirements_version': 417, 'purpose': 'Actual local UI checks through owned native dialogs.',
           'dialog_input': 'ValuePattern on verified filename Edit, readback on parent and child, one owned Save/Open invoke.',
           'files': entries}
(args.output / 'MANIFEST.json').write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')
print(json.dumps({'status': 'prepared', 'files': len(entries), 'output': str(args.output)}))
