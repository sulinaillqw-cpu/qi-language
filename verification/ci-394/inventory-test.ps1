#Requires -Version 7.0
[CmdletBinding()]
param([string]$OutputDirectory = '')

$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$shared = Join-Path (Split-Path -Parent $project) 'lianyi编程语言'
. (Join-Path $project 'scripts/ci-common.ps1')
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $project ('target/verification/ci-394-inventory-' + [guid]::NewGuid().ToString('N')) }
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Choose a new inventory control output directory' }
[IO.Directory]::CreateDirectory($output) | Out-Null
$checks = [Collections.Generic.List[object]]::new()
$result = [ordered]@{requirements_version=394;status='failed';scope='Byte copies of the actual selected source inputs under a target ancestor; inventory and drift checks without compilation';checks=$checks}
try {
    $original = Get-CISourceInventory $project $shared
    Write-CIJson (Join-Path $output 'original.json') $original
    $mirrorParent = Join-Path $output 'target/source-copy'
    $mirrorQi = Join-Path $mirrorParent 'qi'
    $mirrorShared = Join-Path $mirrorParent 'lianyi编程语言'
    foreach ($entry in $original.files) {
        $sourceRoot = if ($entry.group -eq 'qi') {$project} else {$shared}
        $destinationRoot = if ($entry.group -eq 'qi') {$mirrorQi} else {$mirrorShared}
        $destination = Join-Path $destinationRoot $entry.path
        [IO.Directory]::CreateDirectory((Split-Path -Parent $destination)) | Out-Null
        [IO.File]::Copy((Join-Path $sourceRoot $entry.path),$destination,$false)
    }
    $before = Get-CISourceInventory $mirrorQi $mirrorShared
    Write-CIJson (Join-Path $output 'copied-before.json') $before
    $checks.Add([pscustomobject]@{name='all_input_bytes_and_count_survive_target_ancestor';passed=($before.file_count -eq $original.file_count -and $before.sha256 -ceq $original.sha256);file_count=$before.file_count})
    foreach ($path in @('apps/config-checker/src/main.qi','verification/config-checker/fixtures/good-crlf.qcfg','verification/for-semantics/end-rechecked/src/main.qi','_ci/shared-source/MANIFEST.json','_ci/shared-source/crates/lyi_build/src/codec.rs')) {
        $checks.Add([pscustomobject]@{name="selected_input:$path";passed=(@($before.files | Where-Object {$_.group -eq 'qi' -and $_.path -ceq $path}).Count -eq 1)})
    }
    $generated = Join-Path $mirrorQi 'crates/qi_frontend/target/generated.tmp'
    [IO.Directory]::CreateDirectory((Split-Path -Parent $generated)) | Out-Null
    [IO.File]::WriteAllText($generated,'synthetic build output')
    $withBuildOutput = Get-CISourceInventory $mirrorQi $mirrorShared
    $checks.Add([pscustomobject]@{name='relative_crate_target_output_excluded';passed=($withBuildOutput.sha256 -ceq $before.sha256)})
    foreach ($privateDirectory in @((Join-Path $mirrorQi 'crates/qi_frontend/ci-inventory-control/nested'),(Join-Path $mirrorShared 'crates/ci-inventory-control/nested'))) {
        [IO.Directory]::CreateDirectory($privateDirectory) | Out-Null
        foreach ($name in @('CODEX_CONTEXT.txt','EXECUTION_BRIEF.en.md','AGENTS.md')) {
            [IO.File]::WriteAllText((Join-Path $privateDirectory $name),'synthetic internal context')
        }
    }
    $withInternalFiles = Get-CISourceInventory $mirrorQi $mirrorShared
    $checks.Add([pscustomobject]@{name='nested_internal_context_filenames_excluded_in_both_repositories';passed=($withInternalFiles.sha256 -ceq $before.sha256 -and $withInternalFiles.file_count -eq $before.file_count)})
    $changed = Join-Path $mirrorQi 'apps/config-checker/src/main.qi'
    [IO.File]::AppendAllText($changed,"`n// inventory control`n")
    $afterMutation = Get-CISourceInventory $mirrorQi $mirrorShared
    Write-CIJson (Join-Path $output 'copied-after-mutation.json') $afterMutation
    $checks.Add([pscustomobject]@{name='configuration_application_source_drift_detected';passed=($afterMutation.sha256 -cne $before.sha256 -and $afterMutation.file_count -eq $before.file_count)})
    $added = Join-Path $mirrorQi 'verification/config-checker/fixtures/inventory-control.qcfg'
    [IO.File]::WriteAllText($added,'synthetic=new')
    $afterAddition = Get-CISourceInventory $mirrorQi $mirrorShared
    Write-CIJson (Join-Path $output 'copied-after-addition.json') $afterAddition
    $checks.Add([pscustomobject]@{name='new_fixture_input_detected';passed=($afterAddition.sha256 -cne $afterMutation.sha256 -and $afterAddition.file_count -eq $before.file_count+1)})
    $result.source_file_count = $original.file_count
    $result.source_sha256 = $original.sha256
    $result.passed = @($checks | Where-Object passed).Count
    $result.failed = @($checks | Where-Object {-not $_.passed}).Count
    if ($result.failed) { throw 'An inventory regression control failed' }
    $result.status = 'passed'
} catch {
    $result.error = $_.Exception.Message
} finally {
    Write-CIJson (Join-Path $output 'result.json') $result
}
if ($result.status -ne 'passed') { exit 1 }
exit 0
