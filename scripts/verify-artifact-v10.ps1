#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$RustcPath = 'rustc',
    [string]$CargoPath = 'cargo',
    [string]$FixtureRoot = '',
    [string]$BaselinePath = 'verification/shared-inputs/baseline-desktop-verified.json',
    [string]$InitialBaselinePath = 'verification/shared-inputs/baseline.json'
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$projectRoot = [IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$sharedRoot = Join-Path (Split-Path -Parent $projectRoot) 'lianyi编程语言'
. (Join-Path $PSScriptRoot 'golden-source-scope.ps1')

function Assert-WritableProjectPath([string]$Path) {
    $fullPath = [IO.Path]::GetFullPath($Path)
    if (-not $fullPath.StartsWith($projectRoot.TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Verification output escaped the Qi project: $fullPath"
    }
    # Check every existing ancestor before the first mkdir/write. Lexical
    # containment alone does not prevent target/verification being a junction.
    $cursor = $fullPath
    while ($cursor) {
        if (Test-Path -LiteralPath $cursor) {
            $item = Get-Item -LiteralPath $cursor -Force
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Reparse point in verification output path: $cursor"
            }
        }
        $parent = [IO.Path]::GetDirectoryName($cursor)
        if ($parent -eq $cursor) { break }
        $cursor = $parent
    }
}

if ($projectRoot.TrimEnd('\', '/') -eq [IO.Path]::GetPathRoot($projectRoot).TrimEnd('\', '/') -or
    $projectRoot -eq [Environment]::GetFolderPath('UserProfile') -or
    $projectRoot -match '(?i)[\\/](Windows|System32|AppData|Desktop|\.codex)$') {
    throw 'A protected or broad directory is not the selected Qi project.'
}
if (-not (Test-Path -LiteralPath (Join-Path $projectRoot 'crates/qi_frontend/src/lib.rs') -PathType Leaf)) {
    throw 'Run this script from the selected Qi project; its frontend source is missing.'
}
if (-not $FixtureRoot) { $FixtureRoot = Join-Path $projectRoot 'verification/artifact-v10' }
$fixtureDirectory = (Resolve-Path -LiteralPath $FixtureRoot).Path
$outputBase = [IO.Path]::GetFullPath((Join-Path $projectRoot 'target/verification/artifact-v10'))
Assert-WritableProjectPath $outputBase
$runRoot = Join-Path $outputBase ('run-' + [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffZ') + '-' + [guid]::NewGuid().ToString('N'))
Assert-WritableProjectPath $runRoot
[void](New-Item -ItemType Directory -Path $runRoot)
$results = [System.Collections.Generic.List[object]]::new()
$producer = $null
$status = 'failed'
$failure = $null

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
}

function Resolve-FixturePath([string]$Relative) {
    if ([IO.Path]::IsPathRooted($Relative) -or $Relative -match '(^|[\\/])\.\.([\\/]|$)') {
        throw "Invalid relative fixture path: $Relative"
    }
    $resolved = [IO.Path]::GetFullPath((Join-Path $fixtureDirectory $Relative))
    if (-not $resolved.StartsWith($fixtureDirectory.TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Fixture path escaped its root: $Relative"
    }
    return $resolved
}

function Assert-FixtureSourceSet([object]$Case) {
    $sourcePaths = @($Case.sources | ForEach-Object { $_.path } | Sort-Object -CaseSensitive)
    $actualPaths = @(Get-ChildItem -LiteralPath (Resolve-FixturePath "fixtures/$($Case.name)/src") -File -Filter '*.qi' |
        ForEach-Object { "fixtures/$($Case.name)/src/$($_.Name)" } | Sort-Object -CaseSensitive)
    if (($sourcePaths -join "`n") -cne ($actualPaths -join "`n")) { throw "Fixture file set differs: $($Case.name)" }
}

function Invoke-LoggedNative([string]$Executable, [string[]]$Arguments, [string]$LogPath) {
    Assert-WritableProjectPath $LogPath
    $lines = & $Executable @Arguments 2>&1
    $nativeExit = $LASTEXITCODE
    Assert-WritableProjectPath $LogPath
    @($lines | ForEach-Object { $_.ToString() }) | Set-Content -LiteralPath $LogPath -Encoding utf8NoBOM
    if ($nativeExit -ne 0) { throw "Native verification failed (exit $nativeExit); see $LogPath" }
    return @($lines | ForEach-Object { $_.ToString() })
}

try {
    $manifestPath = Resolve-FixturePath 'golden/manifest.json'
    $approvedManifestPath = Join-Path $projectRoot 'verification/artifact-v10/golden/manifest.json'
    $approvedProducerPath = Join-Path $projectRoot 'verification/artifact-v10/golden/baseline-producer.json'
    if ((Get-Sha256 $manifestPath) -cne (Get-Sha256 $approvedManifestPath)) {
        throw 'Selected fixture manifest differs from the fixed approved golden manifest; candidate resealing is not accepted.'
    }
    $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
    if ($manifest.schema -ne 'qi-artifact-v10-golden-v1' -or $manifest.envelope_version -ne 10 -or $manifest.internal_version -ne 1) {
        throw 'Unsupported golden manifest schema or version.'
    }
    $cases = @($manifest.cases)
    if ($cases.Count -eq 0 -or @($cases.name | Select-Object -Unique).Count -ne $cases.Count) {
        throw 'Golden case names must be nonempty and unique.'
    }
    # Immutable fixture and golden inputs are checked before any producer runs.
    foreach ($case in $cases) {
        if ($case.name -notmatch '^[a-z][a-z0-9-]+$') { throw 'Invalid golden case name.' }
        Assert-FixtureSourceSet $case
        foreach ($source in $case.sources) {
            if ($source.path -notmatch ('^fixtures/' + [regex]::Escape($case.name) + '/src/[^/\\]+\.qi$')) {
                throw 'Manifest source does not belong to its fixture.'
            }
            if ((Get-Sha256 (Resolve-FixturePath $source.path)) -cne $source.sha256) { throw "Fixture source hash differs: $($source.path)" }
        }
        if ($case.artifact -cne "golden/$($case.name).lybc") { throw 'Unexpected golden artifact path.' }
        if ((Get-Sha256 (Resolve-FixturePath $case.artifact)) -cne $case.sha256) { throw "Golden artifact hash differs: $($case.name)" }
    }

    $rustc = (Get-Command $RustcPath -CommandType Application -ErrorAction Stop).Source
    $cargo = (Get-Command $CargoPath -CommandType Application -ErrorAction Stop).Source
    $sourceGate = Join-Path $projectRoot 'scripts/shared-inputs.ps1'
    $powershell = (Get-Command pwsh -CommandType Application -ErrorAction Stop).Source
    $sourceGateArguments = @('-NoProfile', '-File', $sourceGate, 'verify', '-ProjectRoot', $projectRoot,
        '-SharedRoot', $sharedRoot, '-CargoPath', $cargo, '-RustcPath', $rustc, '-BaselinePath', $BaselinePath)
    $beforeLog = Join-Path $runRoot 'source-fingerprint-before.log'
    $fingerprintBefore = ((Invoke-LoggedNative $powershell $sourceGateArguments $beforeLog) -join "`n") | ConvertFrom-Json
    if (-not $fingerprintBefore.ok) { throw 'Source fingerprint verification failed.' }
    $baselineProducerPath = Resolve-FixturePath 'golden/baseline-producer.json'
    if ((Get-Sha256 $baselineProducerPath) -cne (Get-Sha256 $approvedProducerPath)) {
        throw 'Selected initial producer differs from the fixed approved golden producer record.'
    }
    if ((Get-Sha256 $baselineProducerPath) -cne $manifest.baseline_producer_sha256) {
        throw 'Initial producer record hash differs from its sealed manifest.'
    }
    $baselineProducer = Get-Content -LiteralPath $baselineProducerPath -Raw | ConvertFrom-Json
    if (-not [IO.Path]::IsPathRooted($BaselinePath)) { $BaselinePath = Join-Path $projectRoot $BaselinePath }
    if (-not [IO.Path]::IsPathRooted($InitialBaselinePath)) { $InitialBaselinePath = Join-Path $projectRoot $InitialBaselinePath }
    foreach ($sourceManifest in @($BaselinePath, $InitialBaselinePath)) { Assert-WritableProjectPath $sourceManifest }
    $initialSources = Get-Content -LiteralPath $InitialBaselinePath -Raw | ConvertFrom-Json
    $currentSources = Get-Content -LiteralPath $BaselinePath -Raw | ConvertFrom-Json
    $sourceScope = Assert-GoldenSourceScope $initialSources $currentSources $baselineProducer.source_fingerprint.sha256 $fingerprintBefore.sha256
    $deps = Join-Path $projectRoot 'target/debug/deps'
    $libraries = [ordered]@{}
    $inputFiles = [System.Collections.Generic.List[object]]::new()
    foreach ($crate in @('qi_frontend', 'lyi_bytecode', 'lyi_diagnostics', 'lyi_hir', 'lyi_stdlib', 'lyi_vm')) {
        $rlibCandidates = @(Get-ChildItem -LiteralPath $deps -File -Filter "lib$crate-*.rlib")
        if ($rlibCandidates.Count -ne 1) { throw "Expected exactly one $crate rlib, found $($rlibCandidates.Count). Run the documented Cargo build in an isolated target or resolve ambiguity explicitly." }
        $library = $rlibCandidates[0]
        $libraries[$crate] = $library.FullName
        $inputFiles.Add([ordered]@{ role = 'compiled-rlib'; path = $library.FullName; sha256 = Get-Sha256 $library.FullName })
        $crateRoot = if ($crate -eq 'qi_frontend') { Join-Path $projectRoot 'crates/qi_frontend' } else { Join-Path $sharedRoot "crates/$crate" }
        $sourceInputs = @(Get-ChildItem -LiteralPath (Join-Path $crateRoot 'src') -Recurse -File) + @(Get-Item -LiteralPath (Join-Path $crateRoot 'Cargo.toml'))
        foreach ($inputFile in $sourceInputs) {
            if ($inputFile.LastWriteTimeUtc -gt $library.LastWriteTimeUtc) { throw "Source input is newer than the selected $crate rlib: $($inputFile.FullName). Rebuild before verification." }
        }
    }
    $baselineLibraries = @($baselineProducer.producer.inputs | Where-Object role -eq 'compiled-rlib')
    if ($baselineLibraries.Count -ne $libraries.Count) { throw 'Initial producer library set differs.' }
    foreach ($inputLibrary in $inputFiles) {
        $record = @($baselineLibraries | Where-Object path -CEQ $inputLibrary.path)
        if ($record.Count -ne 1 -or $record[0].sha256 -cne $inputLibrary.sha256) {
            throw "Compiled library differs from the approved initial producer: $($inputLibrary.path)"
        }
    }
    $writerSource = Join-Path $sharedRoot 'crates/lyi_build/src/lib.rs'
    $initialEmitterPath = Join-Path $projectRoot 'verification/artifact-v10/emit.rs'
    $emitterSource = Resolve-FixturePath 'emit.rs'
    $initialEmitter = @($baselineProducer.producer.inputs | Where-Object path -CEQ $initialEmitterPath)
    if ($initialEmitter.Count -ne 1 -or (Get-Sha256 $emitterSource) -cne $initialEmitter[0].sha256) {
        throw 'Emitter source differs from the immutable initial producer record.'
    }
    foreach ($inputPath in @($writerSource, $emitterSource, $manifestPath, $baselineProducerPath, $BaselinePath, $InitialBaselinePath)) {
        $inputFiles.Add([ordered]@{ role = 'source-or-manifest'; path = $inputPath; sha256 = Get-Sha256 $inputPath })
    }
    $writerLibrary = Join-Path $runRoot 'liblyi_build.rlib'
    $writerArguments = @('--crate-name', 'lyi_build', '--crate-type', 'rlib', '--edition', '2021',
        '-C', 'metadata=qi_v10_golden_writer', '-L', "dependency=$deps",
        '--extern', "lyi_bytecode=$($libraries.lyi_bytecode)", '--extern', "lyi_diagnostics=$($libraries.lyi_diagnostics)",
        $writerSource, '-o', $writerLibrary)
    $null = Invoke-LoggedNative $rustc $writerArguments (Join-Path $runRoot 'compile-writer.log')
    $emitter = Join-Path $runRoot 'qi-artifact-v10-emit.exe'
    $emitterArguments = @('--crate-name', 'qi_artifact_v10_emit', '--edition', '2021', '-L', "dependency=$deps",
        '--extern', "lyi_build=$writerLibrary")
    foreach ($crate in $libraries.Keys) { $emitterArguments += @('--extern', "$crate=$($libraries[$crate])") }
    $emitterArguments += @($emitterSource, '-o', $emitter)
    $null = Invoke-LoggedNative $rustc $emitterArguments (Join-Path $runRoot 'compile-emitter.log')
    $rustVersion = @(& $rustc -Vv) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'Cannot record Rust compiler identity.' }
    $producer = [ordered]@{
        rustc = $rustc; rustc_version = $rustVersion; writer_arguments = $writerArguments; emitter_arguments = $emitterArguments
        inputs = $inputFiles.ToArray(); writer_rlib_sha256 = Get-Sha256 $writerLibrary; emitter_sha256 = Get-Sha256 $emitter
        source_fingerprint_before = $fingerprintBefore
        source_scope = $sourceScope
        rlib_selection = 'Exactly one matching rlib per crate, fixed initial rlib SHA, and source/manifest timestamp guards; shared source fingerprint verify before/after. No Cargo build/test is run.'
        provenance_limit = 'Compiled rlib hashes identify actual inputs. Timestamp guards alone do not establish a cryptographic source-to-rlib build attestation; use the separate shared input record/verify gate around the build.'
    }
    foreach ($case in $cases) {
        $caseOutput = Join-Path $runRoot $case.name
        Assert-WritableProjectPath $caseOutput
        [void](New-Item -ItemType Directory -Path $caseOutput)
        $expected = Join-Path $caseOutput 'expected-stdout.txt'
        Assert-WritableProjectPath $expected
        [IO.File]::WriteAllText($expected, [string]$case.expected_stdout, [Text.UTF8Encoding]::new($false))
        $lines = Invoke-LoggedNative $emitter @((Resolve-FixturePath "fixtures/$($case.name)"), $caseOutput, $expected,
            (Resolve-FixturePath $case.artifact)) (Join-Path $caseOutput 'run.log')
        $evidence = ($lines -join "`n") | ConvertFrom-Json
        $firstHash = Get-Sha256 (Join-Path $caseOutput 'first.lybc')
        $secondHash = Get-Sha256 (Join-Path $caseOutput 'second.lybc')
        if ($firstHash -cne $case.sha256 -or $secondHash -cne $case.sha256) { throw "Golden generated hash mismatch: $($case.name)" }
        $results.Add([ordered]@{ name = $case.name; status = 'passed'; sha256 = $firstHash; evidence = $evidence })
    }
    foreach ($input in $inputFiles) {
        if ((Get-Sha256 $input.path) -cne $input.sha256) { throw "Producer input changed during verification: $($input.path)" }
    }
    foreach ($case in $cases) {
        Assert-FixtureSourceSet $case
        foreach ($source in $case.sources) {
            if ((Get-Sha256 (Resolve-FixturePath $source.path)) -cne $source.sha256) { throw 'Fixture source changed during verification.' }
        }
        if ((Get-Sha256 (Resolve-FixturePath $case.artifact)) -cne $case.sha256) { throw 'Golden artifact changed during verification.' }
    }
    $afterLog = Join-Path $runRoot 'source-fingerprint-after.log'
    $fingerprintAfter = ((Invoke-LoggedNative $powershell $sourceGateArguments $afterLog) -join "`n") | ConvertFrom-Json
    if (-not $fingerprintAfter.ok -or $fingerprintAfter.sha256 -cne $fingerprintBefore.sha256) {
        throw 'Producer source inputs drifted during verification.'
    }
    $producer.source_fingerprint_after = $fingerprintAfter
    $status = 'passed'
}
catch {
    $failure = $_.Exception.Message
}
finally {
    $result = [ordered]@{
        schema = 'qi-artifact-v10-verification-v1'; status = $status; cases_passed = $results.Count
        fixture_root = $fixtureDirectory; run_root = $runRoot; cases = $results.ToArray(); producer = $producer; error = $failure
        golden_files_modified = $false; cargo_build_or_test_invoked = $false
        cargo_metadata_and_version_via_fingerprint = $true; artifact_reader_tested = $false
    }
    $resultPath = Join-Path $runRoot 'result.json'
    Assert-WritableProjectPath $resultPath
    $result | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $resultPath -Encoding utf8NoBOM
}
if ($status -ne 'passed') { throw "Artifact v10 verification failed: $failure. Evidence: $runRoot" }
Write-Output "Artifact v10 golden gate passed: $($results.Count) samples. Evidence: $runRoot"
