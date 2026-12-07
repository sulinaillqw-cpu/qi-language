[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$BundleDirectory,
    [string]$AndroidImportPath = '',
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [string]$TargetLabel = '',
    [ValidateSet('unspecified', 'development_machine', 'independent_target')]
    [string]$TargetRelation = 'unspecified',
    [switch]$Preflight
)

$ErrorActionPreference = 'Stop'
$evidenceRoot = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $evidenceRoot) { throw 'Choose a new evidence directory.' }
[IO.Directory]::CreateDirectory($evidenceRoot) | Out-Null
$result = [ordered]@{
    started_utc = [DateTime]::UtcNow.ToString('o')
    status = 'preflight_failed'
    passed = $false
    ui_status = 'not_run'
    target_label = $TargetLabel
    target_relation = $TargetRelation
    target_relation_source = 'caller_supplied'
    environment = [ordered]@{
        machine_name = [Environment]::MachineName
        os = [Runtime.InteropServices.RuntimeInformation]::OSDescription
        os_architecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        process_architecture = [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()
        powershell = $PSVersionTable.PSVersion.ToString()
        user_interactive = [Environment]::UserInteractive
        session_id = [Diagnostics.Process]::GetCurrentProcess().SessionId
    }
    checks = [Collections.Generic.List[object]]::new()
}

function Get-Identity([string]$Path) {
    $file = Get-Item -LiteralPath $Path
    [ordered]@{ path = $file.FullName; bytes = $file.Length; sha256 = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
}

try {
    if (-not $IsWindows -or $PSVersionTable.PSVersion.Major -lt 7) { throw 'Use PowerShell 7 on Windows x64.' }
    if ($result.environment.os_architecture -ne 'X64') { throw 'This bundle requires Windows x64.' }
    $bundleRoot = (Resolve-Path -LiteralPath $BundleDirectory).Path
    $bundlePrefix = $bundleRoot.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
    $buildInfoPath = Join-Path $bundleRoot 'BUILD_INFO.json'
    $buildInfo = Get-Content -LiteralPath $buildInfoPath -Raw -Encoding utf8 | ConvertFrom-Json
    $result.bundle_build_info = Get-Identity $buildInfoPath
    $result.requirements_version = $buildInfo.requirements_version
    $listedFiles = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in $buildInfo.files) {
        $path = [IO.Path]::GetFullPath((Join-Path $bundleRoot $entry.path))
        if (-not $path.StartsWith($bundlePrefix, [StringComparison]::OrdinalIgnoreCase)) { throw 'Manifest path escapes the bundle.' }
        if (-not $listedFiles.Add($path)) { throw 'Duplicate bundle manifest path.' }
        $actual = Get-Identity $path
        if ($actual.bytes -ne $entry.bytes -or $actual.sha256 -ine $entry.sha256) { throw ('Bundle identity mismatch for ' + $entry.path) }
    }
    foreach ($path in @(Get-ChildItem -LiteralPath $bundleRoot -File -Recurse)) {
        if ($path.FullName -ne $buildInfoPath -and -not $listedFiles.Contains($path.FullName)) { throw ('Unlisted bundle file ' + $path.FullName) }
    }
    $result.checks.Add(@{ name = 'bundle_manifest'; passed = $true; files = $listedFiles.Count + 1 })
    $exePath = Join-Path $bundleRoot 'Qi巡检记录.exe'
    $result.executable = Get-Identity $exePath
    $uiScript = Join-Path $PSScriptRoot 'windows-check.ps1'
    $result.ui_script = Get-Identity $uiScript
    $result.entry_script = Get-Identity $PSCommandPath
    if (-not $AndroidImportPath) { $AndroidImportPath = Join-Path $PSScriptRoot 'windows-acceptance\android-export-379.json' }
    $inputPath = (Resolve-Path -LiteralPath $AndroidImportPath).Path
    $result.android_exchange = Get-Identity $inputPath
    $snapshot = Get-Content -LiteralPath $inputPath -Raw -Encoding utf8 | ConvertFrom-Json
    if ($snapshot.format_version -ne 1 -or @($snapshot.records).Count -ne 1 -or $snapshot.records[0].status -ne 'resolved') {
        throw 'The UI sequence requires the supplied single resolved Android exchange snapshot.'
    }
    $pythonInfo = & py -3 -B -X utf8 -c 'import json,sys,sqlite3; print(json.dumps({"version":sys.version,"sqlite_version":sqlite3.sqlite_version,"executable":sys.executable}))'
    if ($LASTEXITCODE -ne 0) { throw 'Python 3 and sqlite3 are required via py -3.' }
    $result.environment.python = $pythonInfo | ConvertFrom-Json
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    Add-Type -AssemblyName UIAutomationClientsideProviders
    if ([Windows.Automation.AutomationElement]::RootElement -eq $null) { throw 'An interactive desktop with UI Automation is required.' }
    $result.checks.Add(@{ name = 'python_sqlite_and_uia'; passed = $true })
    if ($Preflight) {
        $result.status = 'preflight_passed'
    } else {
        $uiRoot = Join-Path $evidenceRoot 'ui'
        $result.ui_status = 'running'
        $pwshPath = Join-Path $PSHOME 'pwsh.exe'
        & $pwshPath -NoProfile -File $uiScript -ExePath $exePath -AndroidImportPath $inputPath -OutputDirectory $uiRoot *> (Join-Path $evidenceRoot 'ui-process.log')
        $result.ui_exit_code = $LASTEXITCODE
        $uiResultPath = Join-Path $uiRoot 'result.json'
        if (Test-Path -LiteralPath $uiResultPath) {
            $uiResult = Get-Content -LiteralPath $uiResultPath -Raw -Encoding utf8 | ConvertFrom-Json
            $result.ui_result = Get-Identity $uiResultPath
            $result.ui_steps = $uiResult.steps
        }
        if ($LASTEXITCODE -ne 0 -or -not $uiResult -or $uiResult.status -ne 'passed') { throw 'UI acceptance failed. Inspect ui-process.log and ui/result.json.' }
        if ($uiResult.exe_sha256 -ine $result.executable.sha256 -or @($uiResult.steps).Count -ne 12) { throw 'Unexpected UI result identity or step count.' }
        # Confirm the application and test input stayed unchanged during acceptance.
        if ((Get-Identity $exePath).sha256 -ne $result.executable.sha256 -or (Get-Identity $inputPath).sha256 -ne $result.android_exchange.sha256) { throw 'An acceptance input changed during execution.' }
        $result.status = 'passed'
        $result.ui_status = 'passed'
        $result.passed = $true
    }
} catch {
    $result.error = $_.Exception.Message
    if ($result.ui_status -eq 'running') { $result.ui_status = 'failed'; $result.status = 'failed' }
} finally {
    $result.completed_utc = [DateTime]::UtcNow.ToString('o')
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'result.json'), ($result | ConvertTo-Json -Depth 25), [Text.UTF8Encoding]::new($false))
}
if ($result.status -notin @('passed', 'preflight_passed')) { throw $result.error }
Write-Output ($result.status + ' ' + $evidenceRoot)
