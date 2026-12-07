#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$BundleDirectory,
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [Parameter(Mandatory = $true)][string]$PythonPath,
    [string]$PackageReceipt,
    [ValidateSet('unspecified', 'development_machine', 'independent_target')][string]$TargetRelation = 'unspecified',
    [switch]$Preflight
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$utf8 = [Text.UTF8Encoding]::new($false)
$project = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
$output = [IO.Path]::GetFullPath($OutputDirectory)
$bundle = (Resolve-Path -LiteralPath $BundleDirectory).Path
$bundlePrefix = $bundle.TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
if (Test-Path -LiteralPath $output) { throw 'Choose a new acceptance output directory.' }
if ($output -eq $bundle -or $output.StartsWith($bundlePrefix, [StringComparison]::OrdinalIgnoreCase)) { throw 'Keep acceptance output outside the bundle.' }
New-Item -ItemType Directory -Path $output -ErrorAction Stop | Out-Null
$pathBefore = $env:PATH
$exitCode = 0
$result = [ordered]@{
    requirements_version = 394
    status = 'failed'
    passed = $false
    ui_status = 'not_run'
    product_actions_started = $false
    execution_location = 'local'
    target_relation = $TargetRelation
    mode = $(if ($Preflight) { 'preflight' } else { 'actual_acceptance' })
    preflight_passed = $false
    inner_contract_requirements_version = 385
    started_utc = [DateTime]::UtcNow.ToString('o')
    passed_stages = 0
    processes = [Collections.Generic.List[object]]::new()
    environment = [ordered]@{
        machine_name = [Environment]::MachineName
        os = [Runtime.InteropServices.RuntimeInformation]::OSDescription
        os_architecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        process_architecture = [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()
        powershell = $PSVersionTable.PSVersion.ToString()
        user_interactive = [Environment]::UserInteractive
        session_id = [Diagnostics.Process]::GetCurrentProcess().SessionId
    }
}

function Get-CandidateIdentity([string]$Path) {
    $file = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Expected a regular file $Path" }
    [pscustomobject]@{ path = $file.FullName; bytes = $file.Length; sha256 = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
}

function Assert-CandidatePayload([string]$Root) {
    if ((Get-Item -LiteralPath $Root -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'The bundle root must be a regular directory.' }
    $manifestPath = Join-Path $Root 'BUILD_INFO.json'
    $manifestIdentity = Get-CandidateIdentity $manifestPath
    $manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding utf8 | ConvertFrom-Json
    if ($manifest.requirements_version -ne 394 -or $manifest.target -cne 'x86_64-pc-windows-msvc' -or
        $manifest.release_status -cne 'development_candidate') { throw 'Expected the 394 Windows x64 candidate manifest.' }
    if (@($manifest.files).Count -lt 1) { throw 'Candidate manifest has no payload files.' }
    $prefix = $Root.TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
    $listed = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in $manifest.files) {
        if (-not ($entry.path -is [string]) -or [IO.Path]::IsPathRooted($entry.path) -or
            $entry.path.Contains('\') -or $entry.path.Contains(':') -or @($entry.path -split '/' | Where-Object { $_ -in @('', '.', '..') }).Count) { throw 'Invalid relative payload path.' }
        $path = [IO.Path]::GetFullPath((Join-Path $Root $entry.path))
        if ($path -eq $manifestPath -or -not $path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -or -not $listed.Add($path)) { throw 'Duplicate or escaping payload path.' }
        if (-not ($entry.sha256 -is [string]) -or $entry.sha256 -notmatch '^[0-9a-fA-F]{64}$' -or
            -not ($entry.bytes -is [long] -or $entry.bytes -is [int]) -or $entry.bytes -lt 0) { throw 'Invalid payload identity fields.' }
        $actual = Get-CandidateIdentity $path
        if ($actual.bytes -ne $entry.bytes -or $actual.sha256 -ine $entry.sha256) { throw ('Payload identity mismatch ' + $entry.path) }
    }
    $actualCount = 0
    foreach ($item in Get-ChildItem -LiteralPath $Root -Recurse -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw ('Payload reparse point ' + $item.FullName) }
        if (-not $item.PSIsContainer) {
            $actualCount++
            if ($item.FullName -ine $manifestPath -and -not $listed.Contains($item.FullName)) { throw ('Unlisted payload file ' + $item.FullName) }
        }
    }
    if ($actualCount -ne $listed.Count + 1) { throw 'Candidate payload file set differs from its manifest.' }
    $required = @('Qi巡检记录.exe', 'qi.exe', '使用说明.md', 'docs/inspection-records/RULE_CALLBACKS_385.md',
        'docs/RELEASE_COMPATIBILITY_391.md', 'docs/inspection-records/STORAGE_RECOVERY_391.md',
        'verification/compatibility/policy.json', 'verification/compatibility/fixtures/manifest.json',
        'editors/vscode-qi/package.json', 'examples/hello/qi.toml', 'examples/hello/src/main.qi')
    $required += 'qi-language-' + $manifest.component_versions.editor + '-394.vsix'
    $policy = Get-Content -LiteralPath (Join-Path $Root 'verification/compatibility/policy.json') -Raw -Encoding utf8 | ConvertFrom-Json
    $fixturesPath = Join-Path $Root 'verification/compatibility/fixtures/manifest.json'
    $fixtures = Get-Content -LiteralPath $fixturesPath -Raw -Encoding utf8 | ConvertFrom-Json
    if ($policy.requirements_version -ne 391 -or $fixtures.requirements_version -ne 391 -or
        (Get-CandidateIdentity $fixturesPath).sha256 -cne $policy.fixture_manifest_sha256 -or
        @($fixtures.fixtures).Count -ne 4 -or ((@($fixtures.fixtures.version | Sort-Object) -join ',') -cne '10,11,12,13')) { throw 'The frozen compatibility fixture manifest differs from the requirement 391 policy.' }
    foreach ($fixture in $fixtures.fixtures) {
        if ($fixture.path -cne ('v' + $fixture.version + '.lybc') -or $fixture.source -cne ('v' + $fixture.version + '.qi')) { throw 'Unexpected frozen compatibility fixture path.' }
        $artifactRelative = 'verification/compatibility/fixtures/' + $fixture.path
        $sourceRelative = 'verification/compatibility/fixtures/' + $fixture.source
        $required += @($artifactRelative, $sourceRelative)
        $artifact = Get-CandidateIdentity (Join-Path $Root $artifactRelative)
        if ($artifact.bytes -ne $fixture.bytes -or $artifact.sha256 -cne $fixture.sha256 -or
            (Get-CandidateIdentity (Join-Path $Root $sourceRelative)).sha256 -cne $fixture.source_sha256) { throw 'Frozen compatibility fixture identity mismatch.' }
    }
    $expectedCallers = @('crates/qi_cli/tests/release_compatibility.rs', 'crates/qi_host_sdk/tests/release_consumer_v0.rs',
        'libraries/qi_std/examples/consumer/qi.toml', 'libraries/qi_std/examples/consumer/src/main.qi')
    if (@($policy.frozen_callers).Count -ne 4 -or
        (@($policy.frozen_callers.path | Sort-Object) -join ',') -cne (@($expectedCallers | Sort-Object) -join ',')) { throw 'Expected the four registered frozen compatibility callers.' }
    foreach ($caller in $policy.frozen_callers) {
        $required += $caller.path
        if ((Get-CandidateIdentity (Join-Path $Root $caller.path)).sha256 -cne $caller.sha256) { throw 'Frozen compatibility caller identity mismatch.' }
    }
    foreach ($relative in $required) {
        if (-not $listed.Contains([IO.Path]::GetFullPath((Join-Path $Root $relative)))) { throw ('Required payload entry is missing ' + $relative) }
    }
    [pscustomobject]@{ manifest = $manifestIdentity; files = $listed.Count; executable = (Get-CandidateIdentity (Join-Path $Root 'Qi巡检记录.exe')); cli = (Get-CandidateIdentity (Join-Path $Root 'qi.exe')); runtime_dependencies = $manifest.runtime_dependencies }
}

function Invoke-CandidateProcess([string]$Name, [string]$Executable, [string[]]$Arguments, [string]$ChildPath, [string]$WorkingDirectory) {
    $stdoutPath = Join-Path $output ($Name + '.stdout.log')
    $stderrPath = Join-Path $output ($Name + '.stderr.log')
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Executable
    $info.WorkingDirectory = $WorkingDirectory
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.Environment['PATH'] = $ChildPath
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    $stdout = [IO.File]::Open($stdoutPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::ReadWrite)
    $stderr = [IO.File]::Open($stderrPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::ReadWrite)
    $watch = [Diagnostics.Stopwatch]::StartNew()
    try {
        $process.Start() | Out-Null
        $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($stdout)
        $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderr)
        $process.WaitForExit()
        $stdoutTask.GetAwaiter().GetResult()
        $stderrTask.GetAwaiter().GetResult()
        $nativeExit = $process.ExitCode
    } finally {
        $watch.Stop()
        $stdout.Dispose()
        $stderr.Dispose()
        $process.Dispose()
    }
    $run = [pscustomobject]@{ name = $Name; executable = $Executable; arguments = $Arguments; exit_code = $nativeExit;
        elapsed_ms = $watch.Elapsed.TotalMilliseconds; stdout = (Get-CandidateIdentity $stdoutPath); stderr = (Get-CandidateIdentity $stderrPath);
        create_no_window = $false; path_scope = 'child_process'; working_directory = $WorkingDirectory }
    $result.processes.Add($run)
    if ($nativeExit -ne 0) {
        $failure = [Exception]::new("$Name exited with code $nativeExit. Inspect its native logs.")
        $failure.Data['NativeExitCode'] = $nativeExit
        throw $failure
    }
    $run
}

function Assert-CandidateStages($Receipt, [string[]]$Expected, [string]$ExeSha256) {
    $steps = @($Receipt.steps)
    if ($Receipt.status -cne 'passed' -or $Receipt.exe_sha256 -ine $ExeSha256 -or $steps.Count -ne $Expected.Count) { throw 'UI result status, executable identity or stage count differs.' }
    for ($index = 0; $index -lt $Expected.Count; $index++) {
        if ($steps[$index].status -cne 'passed' -or $steps[$index].name -cne $Expected[$index]) { throw ('Unexpected UI stage at index ' + $index) }
    }
}

try {
    $result.entry_script = Get-CandidateIdentity $PSCommandPath
    $before = Assert-CandidatePayload $bundle
    $result.bundle_before = $before
    if ($PackageReceipt) {
        $receiptPath = (Resolve-Path -LiteralPath $PackageReceipt).Path
        $result.package_receipt = Get-CandidateIdentity $receiptPath
        $receipt = Get-Content -LiteralPath $receiptPath -Raw -Encoding utf8 | ConvertFrom-Json
        if ($receipt.requirements_version -ne 394 -or $receipt.status -cne 'packaged' -or
            $receipt.manifest.sha256 -cne $before.manifest.sha256 -or $receipt.manifest.bytes -ne $before.manifest.bytes) { throw 'The external package receipt does not identify this candidate manifest.' }
    }
    if (-not $IsWindows -or $result.environment.os_architecture -cne 'X64' -or $result.environment.process_architecture -cne 'X64') { throw 'Use PowerShell 7 on Windows x64.' }
    $pythonCommand = (Get-Command $PythonPath -CommandType Application -ErrorAction Stop).Source
    $pythonArguments = @('-B', '-X', 'utf8', '-c', 'import json,sys,sqlite3;print(json.dumps(dict(executable=sys.executable,version=sys.version,major=sys.version_info[0],sqlite_version=sqlite3.sqlite_version)))')
    if ([IO.Path]::GetFileNameWithoutExtension($pythonCommand) -ieq 'py') { $pythonArguments = @('-3') + $pythonArguments }
    $pythonProbe = Invoke-CandidateProcess 'python-probe' $pythonCommand $pythonArguments $pathBefore $output
    $pythonFacts = Get-Content -LiteralPath $pythonProbe.stdout.path -Raw -Encoding utf8 | ConvertFrom-Json
    if ($pythonFacts.major -ne 3) { throw 'Python 3 with sqlite3 is required.' }
    $python = (Resolve-Path -LiteralPath $pythonFacts.executable).Path
    $result.python = Get-CandidateIdentity $python
    $result.environment.python = $pythonFacts
    $sourceHarness = Join-Path $project 'verification/inspection-records'
    $helper = Join-Path $sourceHarness 'windows-check-388.ps1'
    $rules = Join-Path $sourceHarness 'windows-rules-check.ps1'
    $fixture = Join-Path $sourceHarness 'windows-acceptance/android-export-379.json'
    $result.helper_input = Get-CandidateIdentity $helper
    $result.rules_input = Get-CandidateIdentity $rules
    $result.exchange_input = Get-CandidateIdentity $fixture
    $frozenInputs = @(
        @($result.helper_input, 48359, 'c0cb0aa79edce8c7f966935bece74c74f906c3d4eb45c6b0bf2cadae407e6949'),
        @($result.rules_input, 18499, '91a4401c8576c00e5147d5aa9918f87b5d7d46c365b1e3fa27bc5577b9406643'),
        @($result.exchange_input, 167, '5b6ebaddb36c02805d033c90d202fb4dd1c0c023952550bbd80e6dd4bbe0ee2b')
    )
    foreach ($inputIdentity in $frozenInputs) {
        if ($inputIdentity[0].bytes -ne $inputIdentity[1] -or $inputIdentity[0].sha256 -cne $inputIdentity[2]) { throw ('Preserved acceptance input identity changed ' + $inputIdentity[0].path) }
    }
    $exchange = Get-Content -LiteralPath $fixture -Raw -Encoding utf8 | ConvertFrom-Json
    if ($exchange.format_version -ne 1 -or @($exchange.records).Count -ne 1 -or $exchange.records[0].status -cne 'resolved') { throw 'Expected the preserved Android exchange fixture.' }
    if ($Preflight) {
        $result.preflight_passed = $true
        $result.status = 'preflight_passed'
    } else {
        if (-not [Environment]::UserInteractive -or $result.environment.session_id -eq 0) { throw 'Run actual acceptance in an unlocked interactive Windows desktop session.' }
        $harness = Join-Path $output 'harness'
        New-Item -ItemType Directory -Path $harness | Out-Null
        Copy-Item -LiteralPath $helper -Destination (Join-Path $harness 'windows-check.ps1')
        Copy-Item -LiteralPath $rules -Destination (Join-Path $harness 'windows-rules-check.ps1')
        Copy-Item -LiteralPath $fixture -Destination (Join-Path $harness 'android-export-379.json')
        $escapedPython = $python.Replace("'", "''")
        $adapter = "if (`$args.Count -gt 0 -and `$args[0] -eq '-3') { `$args = @(`$args | Select-Object -Skip 1) }`n& '$escapedPython' @args`nexit `$LASTEXITCODE`n"
        [IO.File]::WriteAllText((Join-Path $harness 'py.ps1'), $adapter, $utf8)
        $childPath = $harness + [IO.Path]::PathSeparator + $pathBefore
        $pwsh = Join-Path $PSHOME 'pwsh.exe'
        $result.powershell = Get-CandidateIdentity $pwsh
        $result.product_actions_started = $true
        $result.ui_status = 'running'
        $genericArguments = @('-NoProfile', '-File', (Join-Path $harness 'windows-check.ps1'), '-ExePath', $before.executable.path,
            '-AndroidImportPath', (Join-Path $harness 'android-export-379.json'), '-OutputDirectory', (Join-Path $output 'generic'))
        Invoke-CandidateProcess 'generic' $pwsh $genericArguments $childPath $harness | Out-Null
        $genericPath = Join-Path $output 'generic/result.json'
        $generic = Get-Content -LiteralPath $genericPath -Raw -Encoding utf8 | ConvertFrom-Json
        $genericNames = @('first-start-empty', 'add-chinese-emoji-crlf', 'storage-commit-busy-preserves-draft-and-old-store',
            'storage-release-retry-commits-same-draft-once', 'edit-title', 'cancel-form-preserves-record', 'filter-zero-and-clear-one',
            'restart-restores-record', 'native-export-independent-field-check', 'native-import-preview', 'android-preview-confirm-export-exact-fields', 'graceful-close')
        Assert-CandidateStages $generic $genericNames $before.executable.sha256
        $result.generic = Get-CandidateIdentity $genericPath
        $result.generic_steps = $generic.steps
        $ruleArguments = @('-NoProfile', '-File', (Join-Path $harness 'windows-rules-check.ps1'), '-ExePath', $before.executable.path,
            '-OutputDirectory', (Join-Path $output 'rules'), '-TargetRelation', $TargetRelation)
        Invoke-CandidateProcess 'rules' $pwsh $ruleArguments $childPath $harness | Out-Null
        $rulesPath = Join-Path $output 'rules/result.json'
        $ruleResult = Get-Content -LiteralPath $rulesPath -Raw -Encoding utf8 | ConvertFrom-Json
        $ruleNames = @('new-session-rule-default-off', 'add-open-record-with-empty-notes', 'enable-acknowledged-rule-keeps-database',
            'empty-and-whitespace-notes-reject-with-draft-and-store-preserved', 'corrected-same-draft-commits-once',
            'disabled-rule-allows-resolved-empty-notes', 'restart-default-off-recovers-existing-resolved-record', 'graceful-final-close')
        Assert-CandidateStages $ruleResult $ruleNames $before.executable.sha256
        if ($ruleResult.requirements_version -ne 385) { throw 'The preserved inner rule contract identity changed.' }
        $result.rules = Get-CandidateIdentity $rulesPath
        $result.rule_steps = $ruleResult.steps
        foreach ($pair in @(@($helper, $result.helper_input), @($rules, $result.rules_input), @($fixture, $result.exchange_input))) {
            if ((Get-CandidateIdentity $pair[0]).sha256 -cne $pair[1].sha256) { throw 'An acceptance source input changed during execution.' }
        }
        $result.passed_stages = 20
        $result.passed = $true
        $result.ui_status = 'passed'
        $result.status = 'passed'
    }
    $after = Assert-CandidatePayload $bundle
    if ($after.manifest.sha256 -cne $before.manifest.sha256) { throw 'The candidate manifest changed during acceptance.' }
    $result.bundle_after = $after
} catch {
    $exitCode = if ($_.Exception.Data.Contains('NativeExitCode')) { [int]$_.Exception.Data['NativeExitCode'] } else { 1 }
    $result.status = 'failed'
    $result.passed = $false
    $result.preflight_passed = $false
    if ($result.ui_status -eq 'running' -or $result.ui_status -eq 'passed') { $result.ui_status = 'failed' }
    $result.error = $_.Exception.Message
} finally {
    $env:PATH = $pathBefore
    $result.exit_code = $exitCode
    $result.completed_utc = [DateTime]::UtcNow.ToString('o')
    [IO.File]::WriteAllText((Join-Path $output 'result.json'), ($result | ConvertTo-Json -Depth 40), $utf8)
}
Write-Output ($result | ConvertTo-Json -Depth 40)
exit $exitCode
