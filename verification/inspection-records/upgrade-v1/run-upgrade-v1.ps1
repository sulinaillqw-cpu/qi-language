param(
    [string]$OutputDirectory,
    [string]$CargoTargetDirectory,
    [string]$CargoPath
)

$ErrorActionPreference = 'Stop'
$projectRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$fixtureDirectory = Join-Path $PSScriptRoot 'fixtures'
$manifestPath = Join-Path $fixtureDirectory 'manifest.json'
$manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
if (-not $CargoPath) {
    $CargoPath = Join-Path $env:USERPROFILE '.rustup/toolchains/stable-x86_64-pc-windows-msvc/bin/cargo.exe'
}
$CargoPath = (Resolve-Path -LiteralPath $CargoPath).Path
if (-not $OutputDirectory) {
    $OutputDirectory = Join-Path $projectRoot 'target/verification/continuation-401-v1-upgrade'
}
$OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
$verificationRoot = [IO.Path]::GetFullPath((Join-Path $projectRoot 'target/verification'))
if (-not $OutputDirectory.StartsWith($verificationRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'OutputDirectory must be a new directory inside target/verification.'
}
if (Test-Path -LiteralPath $OutputDirectory) {
    throw "Evidence directory already exists: $OutputDirectory"
}
New-Item -ItemType Directory -Path $OutputDirectory -ErrorAction Stop | Out-Null
$utf8 = [Text.UTF8Encoding]::new($false)

function Get-UpgradeFileIdentity([string]$Path) {
    $item = Get-Item -LiteralPath $Path
    [ordered]@{
        path = $item.FullName
        bytes = $item.Length
        sha256 = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
    }
}

function Save-UpgradeJson([string]$Name, $Value) {
    [IO.File]::WriteAllText((Join-Path $OutputDirectory $Name), ($Value | ConvertTo-Json -Depth 30), $utf8)
}

$protectedBefore = @()
$fixtureIdentities = @()
$sourceAvailability = @()
foreach ($fixture in $manifest.fixtures) {
    $fixturePath = Join-Path $fixtureDirectory $fixture.database
    $fixtureIdentity = Get-UpgradeFileIdentity $fixturePath
    if ($fixtureIdentity.bytes -ne $fixture.bytes -or $fixtureIdentity.sha256 -cne $fixture.sha256) {
        throw "Historical fixture identity mismatch: $($fixture.name)"
    }
    $fixtureIdentities += $fixtureIdentity
    $sourcePath = Join-Path $projectRoot $fixture.source_database
    $sourceResult = Join-Path $projectRoot $fixture.source_result
    $sourceAvailability += [ordered]@{
        fixture = $fixture.name
        original_database_available = (Test-Path -LiteralPath $sourcePath)
        original_result_available = (Test-Path -LiteralPath $sourceResult)
    }
    if (Test-Path -LiteralPath $sourcePath) {
        $sourceIdentity = Get-UpgradeFileIdentity $sourcePath
        if ($sourceIdentity.bytes -ne $fixture.bytes -or $sourceIdentity.sha256 -cne $fixture.sha256) {
            throw "Historical source identity mismatch: $($fixture.name)"
        }
        $sidecars = @(Get-ChildItem -LiteralPath (Split-Path -Parent $sourcePath) -File |
            Where-Object Name -Like 'inspection.sqlite3-*')
        if ($sidecars.Count -ne 0) {
            throw "Historical source has SQLite sidecars: $($fixture.name)"
        }
        $protectedBefore += $sourceIdentity
    }
    if (Test-Path -LiteralPath $sourceResult) {
        $protectedBefore += Get-UpgradeFileIdentity $sourceResult
    }
}
Save-UpgradeJson 'protected-before.json' $protectedBefore
Save-UpgradeJson 'fixture-identities.json' $fixtureIdentities
$entrySources = @(
    'crates/qi_inspection_core/tests/upgrade_v1.rs',
    'crates/qi_inspection_core/src/session.rs',
    'crates/qi_inspection_core/src/store.rs',
    'crates/qi_inspection_core/src/engine.rs',
    'crates/qi_inspection_core/src/codec.rs',
    'crates/qi_inspection_core/src/limits.rs',
    'crates/qi_inspection_core/src/dto.rs',
    'crates/qi_inspection_core/src/lib.rs',
    'apps/inspection-records/src/main.qi',
    'verification/inspection-records/upgrade-v1/run-upgrade-v1.ps1',
    'verification/inspection-records/upgrade-v1/fixtures/manifest.json',
    'verification/inspection-records/upgrade-v1/fixtures/historical-379.expected.json',
    'verification/inspection-records/upgrade-v1/fixtures/historical-394.expected.json'
) | ForEach-Object { Get-UpgradeFileIdentity (Join-Path $projectRoot $_) }
Save-UpgradeJson 'entry-sources.json' $entrySources

$previousEvidence = [Environment]::GetEnvironmentVariable('QI_INSPECTION_UPGRADE_EVIDENCE', 'Process')
$previousPath = $env:PATH
$env:QI_INSPECTION_UPGRADE_EVIDENCE = $OutputDirectory
$env:PATH = (Split-Path -Parent $CargoPath) + [IO.Path]::PathSeparator + $env:PATH
$arguments = @('test', '--locked', '--offline', '-p', 'qi_inspection_core', '--test', 'upgrade_v1')
if ($CargoTargetDirectory) {
    $arguments += @('--target-dir', [IO.Path]::GetFullPath($CargoTargetDirectory))
}
$arguments += @('--', '--nocapture', '--test-threads=1')
$started = [DateTime]::UtcNow
$watch = [Diagnostics.Stopwatch]::StartNew()
$cargoExit = $null
$failure = $null
Push-Location $projectRoot
try {
    & $CargoPath @arguments 2>&1 | Tee-Object -FilePath (Join-Path $OutputDirectory 'cargo-test.log')
    $cargoExit = $LASTEXITCODE
    if ($cargoExit -ne 0) {
        throw "Cargo upgrade acceptance exited with code $cargoExit."
    }
} catch {
    $failure = $_.Exception.Message
} finally {
    Pop-Location
    [Environment]::SetEnvironmentVariable('QI_INSPECTION_UPGRADE_EVIDENCE', $previousEvidence, 'Process')
    $env:PATH = $previousPath
    $watch.Stop()
}

$protectedAfter = @($protectedBefore | ForEach-Object { Get-UpgradeFileIdentity $_.path })
Save-UpgradeJson 'protected-after.json' $protectedAfter
$preserved = ($protectedBefore | ConvertTo-Json -Depth 5 -Compress) -ceq ($protectedAfter | ConvertTo-Json -Depth 5 -Compress)
$fixtureAfter = @($manifest.fixtures | ForEach-Object { Get-UpgradeFileIdentity (Join-Path $fixtureDirectory $_.database) })
$fixturesPreserved = ($fixtureIdentities | ConvertTo-Json -Depth 5 -Compress) -ceq ($fixtureAfter | ConvertTo-Json -Depth 5 -Compress)
$entrySourcesAfter = @($entrySources | ForEach-Object { Get-UpgradeFileIdentity $_.path })
$entrySourcesPreserved = ($entrySources | ConvertTo-Json -Depth 5 -Compress) -ceq ($entrySourcesAfter | ConvertTo-Json -Depth 5 -Compress)
Save-UpgradeJson 'entry-sources-after.json' $entrySourcesAfter
$testExecutables = @()
$scenarios = @(Get-ChildItem -LiteralPath $OutputDirectory -Directory | ForEach-Object {
    $resultPath = Join-Path $_.FullName 'result.json'
    if (Test-Path -LiteralPath $resultPath) {
        $scenario = Get-Content -LiteralPath $resultPath -Raw | ConvertFrom-Json
        $script:testExecutables += $scenario.test_executable
        [ordered]@{ path = $resultPath; fixture = $scenario.fixture; status = $scenario.status; checks = $scenario.steps.Count }
    }
})
$scenarioNames = @($scenarios | ForEach-Object { $_.fixture } | Sort-Object)
$expectedNames = @($manifest.fixtures | ForEach-Object { $_.name } | Sort-Object)
$scenarioCoverage = ($scenarioNames | ConvertTo-Json -Compress) -ceq ($expectedNames | ConvertTo-Json -Compress)
$testExecutableIdentities = @($testExecutables | Sort-Object -Unique | ForEach-Object { Get-UpgradeFileIdentity $_ })
$passed = $cargoExit -eq 0 -and $null -eq $failure -and $preserved -and $fixturesPreserved -and $entrySourcesPreserved -and $scenarioCoverage -and $testExecutableIdentities.Count -eq 1 -and @($scenarios | Where-Object { $_.status -ne 'passed' }).Count -eq 0
$result = [ordered]@{
    requirements_version = 401
    status = $(if ($passed) { 'passed' } else { 'failed' })
    started_utc = $started.ToString('o')
    completed_utc = [DateTime]::UtcNow.ToString('o')
    elapsed_ms = $watch.Elapsed.TotalMilliseconds
    cargo_exit_code = $cargoExit
    cargo_executable = $CargoPath
    cargo_arguments = $arguments
    failure = $failure
    storage_version = 1
    exchange_format_version = 1
    acceptance = 'Same-format v1 compatibility upgrade, backup rollback and exported-snapshot restoration through the current Qi Session'
    original_source_availability = $sourceAvailability
    available_historical_sources_preserved = $preserved
    copied_fixtures_preserved = $fixturesPreserved
    entry_sources_preserved = $entrySourcesPreserved
    scenario_coverage_matches_manifest = $scenarioCoverage
    scenarios = $scenarios
    entry_sources = $entrySources
    test_executables = $testExecutableIdentities
}
Save-UpgradeJson 'result.json' $result
if (-not $passed) {
    throw "V1 upgrade acceptance failed. See $(Join-Path $OutputDirectory 'result.json')"
}
Write-Output "PASS v1 upgrade acceptance, $($scenarios.Count) historical fixtures, $((($scenarios | ForEach-Object { $_.checks }) | Measure-Object -Sum).Sum) checks"
