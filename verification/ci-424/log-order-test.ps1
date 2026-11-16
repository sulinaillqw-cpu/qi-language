#Requires -Version 7.0
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '../../scripts/ci-common.ps1')
$lines = @(
    '     Running unittests src/lib.rs (lib.exe)',
    '     Running tests/first.rs (first.exe)',
    'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;',
    '     Running tests/second.rs (second.exe)',
    '   Doc-tests fixture',
    'test ignored_fixture ... ignored, invoked by a parent',
    'test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out;',
    'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;',
    'test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;'
)
$contract = [pscustomobject]@{
    targets = @(
        [pscustomobject]@{name='lib';minimum_passed=1},
        [pscustomobject]@{name='test:first';minimum_passed=1},
        [pscustomobject]@{name='test:second';minimum_passed=2},
        [pscustomobject]@{name='doc';minimum_passed=0}
    )
    ignored = @([pscustomobject]@{target='test:first';name='ignored_fixture'})
    host_test_scope = 'CI stream ordering regression'
}
$result = Read-CITestOutput $lines 'fixture' $contract
if ($result.passed -ne 4 -or $result.targets.Count -ne 4 -or $result.ignored[0].target -ne 'test:first') {
    throw 'Interleaved streams changed target association'
}
function Assert-Rejected([string[]]$InputLines) {
    $rejected = $false
    try { Read-CITestOutput $InputLines 'fixture' $contract | Out-Null } catch { $rejected = $true }
    if (-not $rejected) { throw 'Malformed libtest output was accepted' }
}
Assert-Rejected @($lines | ForEach-Object { $_.Replace('0 failed','1 failed') })
Assert-Rejected @($lines | Select-Object -SkipLast 1)
Assert-Rejected @($lines + $lines[-1])
Assert-Rejected @($lines | ForEach-Object { $_.Replace('ignored_fixture','unexpected_fixture') })
[pscustomobject]@{status='passed';checks=5;failed=0}
