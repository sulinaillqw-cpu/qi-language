#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$CargoPath = 'cargo',
    [string]$RustcPath = 'rustc',
    [string]$PythonPath = '',
    [string]$NodePath = 'node',
    [string]$OutputDirectory = '',
    [int]$RequirementsVersion = 391
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if (Test-Path -LiteralPath "$PSScriptRoot/../native_bootstrap/toolchain.lock.json") {
    $env:QI_NO_CACHE = '1'
    & "$PSScriptRoot/../native_bootstrap/build-native.ps1" -Verify
    if (!$PythonPath) { $PythonPath = 'python' }
    & $PythonPath -B "$PSScriptRoot/../sdk/python/test_native.py"
    if ($LASTEXITCODE) {throw 'Python native integration failed'}
    return
}
$env:CARGO_TERM_COLOR = 'never'

[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$OutputEncoding = [Console]::OutputEncoding
$project = Split-Path -Parent $PSScriptRoot
$shared = Join-Path (Split-Path -Parent $project) 'lianyi编程语言'
. (Join-Path $PSScriptRoot 'ci-common.ps1')
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $project ('target/verification/ci-' + $RequirementsVersion + '-' + [guid]::NewGuid().ToString('N')) }
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Choose a new CI output directory' }
[IO.Directory]::CreateDirectory($output) | Out-Null
$contract = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'ci-contract.json') -Raw | ConvertFrom-Json
$result = [ordered]@{
    requirements_version=$RequirementsVersion;status='failed';started_utc=[DateTime]::UtcNow.ToString('o')
    source_scope='Current seven Qi packages, inspection source/fixtures, standard library, CI/compatibility scripts and shared crates'
    packages=[Collections.Generic.List[object]]::new();processes=[Collections.Generic.List[object]]::new()
    platforms=[ordered]@{windows_ui='separate_job';android_ui='separate_job'}
    hosted_run=($env:GITHUB_ACTIONS -eq 'true');github_run_id=$env:GITHUB_RUN_ID
}
$before = $null
$exitCode = 0
$oldRecoveryEvidence = $env:QI_STORAGE_RECOVERY_EVIDENCE
$oldEditorCli = $env:QI_TEST_BIN
$oldAsyncEvidence = $env:QI_ASYNC_LSP_EVIDENCE_DIR
$env:QI_STORAGE_RECOVERY_EVIDENCE = Join-Path $output 'storage-recovery'
$env:QI_ASYNC_LSP_EVIDENCE_DIR = Join-Path $output 'async-lsp'
Push-Location -LiteralPath $project
try {
    $cargo = (Get-Command $CargoPath -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
    $rustc = (Get-Command $RustcPath -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
    $python = Resolve-CIPythonPath $PythonPath
    $node = (Get-Command $NodePath -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
    foreach ($tool in @(@{name='cargo';path=$cargo},@{name='rustc';path=$rustc},@{name='python';path=$python},@{name='node';path=$node})) {
        $probe = Invoke-CINative $tool.path @('--version') (Join-Path $output ($tool.name + '-version.log'))
        $result.processes.Add(($probe | Select-Object * -ExcludeProperty lines))
        Assert-CINative $probe $tool.name
    }
    $parserCheck = & (Join-Path $project 'verification/ci-424/log-order-test.ps1')
    if ($parserCheck.status -ne 'passed') { throw 'CI parser regression failed' }
    Write-CIJson (Join-Path $output 'ci-parser-self-test.json') $parserCheck
    $result.ci_log_parser = $parserCheck
    $before = Get-CISourceInventory $project $shared
    Write-CIJson (Join-Path $output 'source-before.json') $before
    $result.source_before_sha256 = $before.sha256
    $compatibility = Invoke-CINative $python @('-B',(Join-Path $project 'verification/compatibility/check-policy.py'),'--output',(Join-Path $output 'compatibility-result.json')) (Join-Path $output 'compatibility.log')
    $result.processes.Add(($compatibility | Select-Object * -ExcludeProperty lines))
    Assert-CINative $compatibility 'compatibility policy'
    $policyResult = Get-Content -LiteralPath (Join-Path $output 'compatibility-result.json') -Raw | ConvertFrom-Json
    if ($policyResult.status -ne 'passed') { throw 'Compatibility policy did not report passed' }
    if ($contract.shared_vm) {
        $vmProcess = Invoke-CINative $cargo @('test','--manifest-path',(Join-Path $shared 'Cargo.toml'),'-p',$contract.shared_vm.name,'--test','checked_execution_limits','--locked','--color','never','--','--test-threads=1') (Join-Path $output 'shared-vm-limits.log')
        $result.processes.Add(($vmProcess | Select-Object * -ExcludeProperty lines))
        Assert-CINative $vmProcess 'shared checked VM limits'
        $result.shared_vm = Read-CITestOutput $vmProcess.lines $contract.shared_vm.name $contract.shared_vm
    }
    foreach ($package in $contract.packages) {
        $arguments = @('test','-p',$package.name,'--locked','--color','never')
        if ($package.cargo_profile -eq 'release') { $arguments += '--release' }
        $arguments += @('--','--test-threads=1')
        $process = Invoke-CINative $cargo $arguments (Join-Path $output ($package.name + '.log'))
        $result.processes.Add(($process | Select-Object * -ExcludeProperty lines))
        Assert-CINative $process $package.name
        $result.packages.Add((Read-CITestOutput $process.lines $package.name $package))
    }
    $targetDirectory = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $project 'target' }
    if (-not [IO.Path]::IsPathRooted($targetDirectory)) { $targetDirectory = Join-Path $project $targetDirectory }
    $cliName = if ($IsWindows) { 'qi.exe' } else { 'qi' }
    $editorCli = Join-Path $targetDirectory ('debug/' + $cliName)
    $env:QI_TEST_BIN = (Get-Item -LiteralPath $editorCli -ErrorAction Stop).FullName
    $editorProcess = Invoke-CINative $node @('--test','--test-reporter=tap',(Join-Path $project 'editors/vscode-qi/test/protocol.test.cjs')) (Join-Path $output 'editor-protocol.log')
    $result.processes.Add(($editorProcess | Select-Object * -ExcludeProperty lines))
    Assert-CINative $editorProcess 'editor protocol'
    $editorSummary = $editorProcess.lines -join "`n"
    if ($editorSummary -notmatch '(?m)^# pass ([1-9][0-9]*)\s*$') { throw 'Editor protocol did not report passing tests' }
    $editorPassed = [int]$Matches[1]
    if ($editorPassed -lt $contract.editor_protocol_minimum_passed) { throw 'Editor protocol pass minimum was not reached' }
    if ($editorSummary -notmatch '(?m)^# fail 0\s*$' -or $editorSummary -notmatch '(?m)^# skipped 0\s*$') { throw 'Editor protocol reported failures or skipped tests' }
    $result.editor_protocol = [pscustomobject]@{passed=$editorPassed;failed=0;skipped=0;selected_cli=(Get-CIIdentity $env:QI_TEST_BIN);node=(Get-CIIdentity $node)}
    $result.passed = [int](($result.packages | Measure-Object passed -Sum).Sum)
    $result.failed = 0
    $result.ignored = @($result.packages | ForEach-Object { $_.ignored }).Count
    if ($result.packages.Count -ne 7 -or $result.passed -lt $contract.minimum_total_passed) { throw 'The complete seven-package pass minimum was not reached' }
    $result.status = 'passed'
}
catch {
    $exitCode = if ($_.Exception.Data.Contains('NativeExitCode')) { [int]$_.Exception.Data['NativeExitCode'] } else { 1 }
    $result.error = $_.Exception.Message
    Write-Host $result.error
}
finally {
    if ($before) {
        try {
            $after = Get-CISourceInventory $project $shared
            Write-CIJson (Join-Path $output 'source-after.json') $after
            $result.source_after_sha256 = $after.sha256
            if ($before.sha256 -cne $after.sha256) { throw 'Source inputs drifted during CI' }
        } catch { $exitCode = 1; $result.status='failed'; $result.source_error=$_.Exception.Message }
    }
    $result.exit_code = $exitCode
    $result.completed_utc = [DateTime]::UtcNow.ToString('o')
    Write-CIJson (Join-Path $output 'result.json') $result
    $env:QI_STORAGE_RECOVERY_EVIDENCE = $oldRecoveryEvidence
    $env:QI_TEST_BIN = $oldEditorCli
    $env:QI_ASYNC_LSP_EVIDENCE_DIR = $oldAsyncEvidence
    Pop-Location
}
Write-Host ("CI {0} evidence {1}" -f $result.status,$output)
exit $exitCode
