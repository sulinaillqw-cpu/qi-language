#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$CargoPath = 'cargo',
    [string]$RustcPath = 'rustc',
    [string]$PythonPath = '',
    [string]$OutputDirectory = '',
    [int]$RequirementsVersion = 391
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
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
$env:QI_STORAGE_RECOVERY_EVIDENCE = Join-Path $output 'storage-recovery'
Push-Location -LiteralPath $project
try {
    $cargo = (Get-Command $CargoPath -CommandType Application -ErrorAction Stop).Source
    $rustc = (Get-Command $RustcPath -CommandType Application -ErrorAction Stop).Source
    $python = Resolve-CIPythonPath $PythonPath
    foreach ($tool in @(@{name='cargo';path=$cargo},@{name='rustc';path=$rustc},@{name='python';path=$python})) {
        $probe = Invoke-CINative $tool.path @('--version') (Join-Path $output ($tool.name + '-version.log'))
        $result.processes.Add(($probe | Select-Object * -ExcludeProperty lines))
        Assert-CINative $probe $tool.name
    }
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
    Pop-Location
}
Write-Host ("CI {0} evidence {1}" -f $result.status,$output)
exit $exitCode
