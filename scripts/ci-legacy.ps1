#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$CargoPath = 'cargo',
    [string]$RustcPath = '',
    [string]$BaselinePath = 'verification/shared-inputs/baseline-desktop-verified.json',
    [string]$GoldenFixtureRoot = ''
)

$ErrorActionPreference = 'Stop'
# Inspect native exit codes ourselves so a caller's preference cannot hide them.
$PSNativeCommandUseErrorActionPreference = $false
$env:CARGO_TERM_COLOR = 'never'

$projectRoot = Split-Path -Parent $PSScriptRoot
$sharedRoot = Join-Path (Split-Path -Parent $projectRoot) 'lianyi编程语言'
foreach ($requiredFile in @(
    'Cargo.toml',
    'Cargo.lock',
    'crates/qi_frontend/tests/regressions.rs',
    'crates/qi_cli/tests/cli_regressions.rs',
    'crates/qi_gomoku_app/src/main.rs',
    'scripts/shared-inputs.ps1',
    'scripts/verify-artifact-v10.ps1',
    'scripts/golden-source-scope.ps1'
)) {
    if (-not (Test-Path -LiteralPath (Join-Path $projectRoot $requiredFile) -PathType Leaf)) {
        throw "Required Qi file is missing: $requiredFile"
    }
}

foreach ($sharedCrate in @('lyi_diagnostics', 'lyi_hir', 'lyi_bytecode', 'lyi_vm')) {
    $sharedManifest = Join-Path $sharedRoot "crates/$sharedCrate/Cargo.toml"
    if (-not (Test-Path -LiteralPath $sharedManifest -PathType Leaf)) {
        throw "Missing shared dependency manifest for $sharedCrate. Check out Lyi beside Qi as 'lianyi编程语言'; see CI.md."
    }
}

$resolvedCargo = (Get-Command $CargoPath -CommandType Application -ErrorAction Stop).Source
if ($RustcPath) {
    $resolvedRustc = (Get-Command $RustcPath -CommandType Application -ErrorAction Stop).Source
} else {
    $rustcName = if ($IsWindows) { 'rustc.exe' } else { 'rustc' }
    $siblingRustc = Join-Path (Split-Path -Parent $resolvedCargo) $rustcName
    $resolvedRustc = if (Test-Path -LiteralPath $siblingRustc -PathType Leaf) { $siblingRustc } else { (Get-Command 'rustc' -CommandType Application -ErrorAction Stop).Source }
}
$powershell = (Get-Command pwsh -CommandType Application -ErrorAction Stop).Source
$sourceGate = Join-Path $projectRoot 'scripts/shared-inputs.ps1'
$goldenGate = Join-Path $projectRoot 'scripts/verify-artifact-v10.ps1'
if (-not [IO.Path]::IsPathRooted($BaselinePath)) { $BaselinePath = Join-Path $projectRoot $BaselinePath }
if (-not (Test-Path -LiteralPath $BaselinePath -PathType Leaf)) {
    throw "Approved source baseline is missing: $BaselinePath. CI never records or refreshes it; record an explicitly approved candidate first."
}

function Invoke-ScriptGate {
    param([string]$Name, [string]$Script, [string[]]$ScriptArguments, [switch]$Json)
    Write-Host "Running $Name gate."
    $lines = @(& $powershell -NoProfile -File $Script @ScriptArguments 2>&1 | ForEach-Object { $_.ToString() })
    $nativeExit = $LASTEXITCODE
    foreach ($line in $lines) { Write-Host $line }
    if ($nativeExit -ne 0) {
        $failure = [Exception]::new("$Name gate failed (exit $nativeExit).")
        $failure.Data['NativeExitCode'] = $nativeExit
        throw $failure
    }
    if ($Json) {
        $result = ($lines -join "`n") | ConvertFrom-Json
        if (-not $result.ok -or $result.mode -ne 'verify' -or $result.baseline_refreshed) { throw "$Name did not return a read-only verified fingerprint." }
        return $result
    }
}

function Invoke-RegressionTarget {
    param(
        [string]$Package,
        [string]$TestTarget = '',
        [string]$BinTarget = '',
        [int]$MinimumPassed
    )

    if (([bool]$TestTarget) -eq ([bool]$BinTarget)) { throw 'Choose exactly one Cargo regression target.' }
    $targetName = if ($TestTarget) { $TestTarget } else { $BinTarget }
    $targetFlag = if ($TestTarget) { '--test' } else { '--bin' }
    $cargoArguments = @('test', '-p', $Package, $targetFlag, $targetName, '--locked')
    Write-Host "cargo $($cargoArguments -join ' ')"
    $lines = [System.Collections.Generic.List[string]]::new()
    & $resolvedCargo @cargoArguments 2>&1 | ForEach-Object {
        $line = $_.ToString()
        $lines.Add($line)
        Write-Host $line
    }
    $cargoExit = $LASTEXITCODE
    if ($cargoExit -ne 0) {
        $failure = [Exception]::new("Cargo failed for $Package/$targetName (exit $cargoExit).")
        $failure.Data['NativeExitCode'] = $cargoExit
        throw $failure
    }

    # Each explicit --test/--bin target runs one libtest binary. Require its actual pass count;
    # a zero-test invocation or missing summary must not turn CI green.
    $summaries = [regex]::Matches(
        ($lines -join "`n"),
        '(?m)^test result: ok\. (?<passed>\d+) passed; (?<failed>\d+) failed; (?<ignored>\d+) ignored;'
    )
    if ($summaries.Count -ne 1) {
        throw "Expected one test summary for $Package/$targetName; could not verify actual coverage."
    }
    $passed = [int]$summaries[0].Groups['passed'].Value
    $failed = [int]$summaries[0].Groups['failed'].Value
    if ($failed -ne 0 -or $passed -lt $MinimumPassed) {
        throw "$Package/$targetName reported $passed passed and $failed failed; at least $MinimumPassed passed tests are required."
    }
    Write-Host "Verified $Package/$targetName`: $passed passed."
    return $passed
}

$sourceArguments = @('verify', '-ProjectRoot', $projectRoot, '-SharedRoot', $sharedRoot,
    '-CargoPath', $resolvedCargo, '-RustcPath', $resolvedRustc, '-BaselinePath', $BaselinePath)
$fingerprintBefore = $null
$failureExit = 0
Push-Location -LiteralPath $projectRoot
try {
    $fingerprintBefore = Invoke-ScriptGate -Name 'source-before' -Script $sourceGate -ScriptArguments $sourceArguments -Json
    $frontendPassed = Invoke-RegressionTarget -Package 'qi_frontend' -TestTarget 'regressions' -MinimumPassed 24
    $cliPassed = Invoke-RegressionTarget -Package 'qi_cli' -TestTarget 'cli_regressions' -MinimumPassed 33
    $desktopPassed = Invoke-RegressionTarget -Package 'qi_gomoku_app' -BinTarget 'qi_gomoku' -MinimumPassed 19
    $goldenArguments = @('-CargoPath', $resolvedCargo, '-RustcPath', $resolvedRustc, '-BaselinePath', $BaselinePath)
    if ($GoldenFixtureRoot) { $goldenArguments += @('-FixtureRoot', $GoldenFixtureRoot) }
    Invoke-ScriptGate -Name 'artifact-v10' -Script $goldenGate -ScriptArguments $goldenArguments
}
catch {
    $failureExit = if ($_.Exception.Data.Contains('NativeExitCode')) { [int]$_.Exception.Data['NativeExitCode'] } else { 1 }
    Write-Host $_.Exception.Message -ForegroundColor Red
}
finally {
    if ($fingerprintBefore) {
        try {
            $fingerprintAfter = Invoke-ScriptGate -Name 'source-after' -Script $sourceGate -ScriptArguments $sourceArguments -Json
            if ($fingerprintAfter.sha256 -cne $fingerprintBefore.sha256) { throw 'Source inputs drifted across the local CI run.' }
        }
        catch {
            if ($failureExit -eq 0) { $failureExit = 1 }
            Write-Host "Final source verification failed: $($_.Exception.Message)" -ForegroundColor Red
        }
    }
    Pop-Location
}
if ($failureExit -ne 0) { exit $failureExit }
Write-Host "Qi local CI passed: $frontendPassed frontend + $cliPassed CLI + $desktopPassed desktop = $($frontendPassed + $cliPassed + $desktopPassed) Rust tests; source fingerprints and v10 goldens passed."
