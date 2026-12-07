#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$CargoPath = 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe',
    [string]$RustcPath = 'C:\Users\Xiao Lin\.cargo\bin\rustc.exe'
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$powershell = (Get-Command pwsh -CommandType Application).Source
$realCargo = (Get-Command $CargoPath -CommandType Application).Source
$realRustc = (Get-Command $RustcPath -CommandType Application).Source
$outputRoot = Join-Path $projectRoot ('target/verification/local-ci/run-' + [Guid]::NewGuid().ToString('N'))
if (-not $outputRoot.StartsWith($projectRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Invalid isolated output root' }
$cursor = $outputRoot
while ($cursor) {
    if (Test-Path -LiteralPath $cursor) {
        if (((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Self-test refuses reparse output paths' }
    }
    if ($cursor -eq $projectRoot) { break }
    $cursor = [IO.Path]::GetDirectoryName($cursor)
}
$null = New-Item -ItemType Directory -Path $outputRoot
$utf8 = [Text.UTF8Encoding]::new($false)
function Write-Text([string]$Path, [string]$Text) {
    if (-not [IO.Path]::GetFullPath($Path).StartsWith($outputRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Fixture write escaped isolated output root' }
    $null = New-Item -ItemType Directory -Path (Split-Path -Parent $Path) -Force
    [IO.File]::WriteAllText($Path, $Text, $utf8)
}
function Clone-Json($Object) { return ($Object | ConvertTo-Json -Depth 30 | ConvertFrom-Json) }
. (Join-Path $projectRoot 'scripts/golden-source-scope.ps1')
$checks = [Collections.Generic.List[object]]::new()
function Expect-Failure([string]$Name, [scriptblock]$Action, [string]$Fragment) {
    $rejected = $false
    try { & $Action } catch { if ($_.Exception.Message -notlike "*$Fragment*") { throw }; $rejected = $true }
    if (-not $rejected) { throw "Negative case was accepted: $Name" }
    $checks.Add([ordered]@{name=$Name;passed=$true;kind='formal-source-policy'})
}
$original = Get-Content -LiteralPath (Join-Path $projectRoot 'verification/shared-inputs/baseline.json') -Raw | ConvertFrom-Json
$null = Assert-GoldenSourceScope $original $original $original.sha256 $original.sha256
$checks.Add([ordered]@{name='unchanged-source-policy';passed=$true;kind='formal-source-policy'})
$guiOnly = Clone-Json $original
$guiEntry = @($guiOnly.files | Where-Object path -eq 'crates/qi_gomoku_app/src/main.rs')[0]
$guiEntry.sha256 = 'A' * 64
$guiOnly.files += [pscustomobject]@{group='qi';path='crates/qi_gomoku_app/src/engine/tests.rs';bytes=7;sha256=('B'*64)}
$guiOnly.sha256 = Get-CanonicalInputFingerprint @($guiOnly.files)
$allowed = Assert-GoldenSourceScope $original $guiOnly $original.sha256 $guiOnly.sha256
if ($allowed.gui_host_differences.Count -ne 2) { throw 'GUI host-only changes were not recorded precisely' }
$checks.Add([ordered]@{name='only-gui-host-rust-differences-accepted';passed=$true;kind='formal-source-policy'})
foreach ($path in @('crates/qi_frontend/src/sema.rs','crates/qi_cli/src/main.rs','Cargo.toml','Cargo.lock','crates/qi_gomoku_app/Cargo.toml','crates/qi_gomoku_app/src/game.qi')) {
    $changed = Clone-Json $original
    @($changed.files | Where-Object { $_.group -eq 'qi' -and $_.path -eq $path })[0].sha256 = 'C' * 64
    $changed.sha256 = Get-CanonicalInputFingerprint @($changed.files)
    Expect-Failure "protected-qi-input-$path" { Assert-GoldenSourceScope $original $changed $original.sha256 $changed.sha256 } 'outside GUI Rust'
}
foreach ($entry in @(
    [pscustomobject]@{group='qi';path='crates/qi_frontend/src/new_untracked.rs';bytes=1;sha256=('D'*64)},
    [pscustomobject]@{group='shared';path='crates/lyi_vm/src/new_untracked.rs';bytes=1;sha256=('D'*64)}
)) {
    $changed = Clone-Json $original
    $changed.files += $entry
    $changed.sha256 = Get-CanonicalInputFingerprint @($changed.files)
    Expect-Failure "new-protected-input-$($entry.group)" { Assert-GoldenSourceScope $original $changed $original.sha256 $changed.sha256 } 'outside GUI Rust'
}
$sharedChanged = Clone-Json $original
@($sharedChanged.files | Where-Object group -eq 'shared')[0].sha256 = 'E' * 64
$sharedChanged.sha256 = Get-CanonicalInputFingerprint @($sharedChanged.files)
Expect-Failure 'changed-shared-source' { Assert-GoldenSourceScope $original $sharedChanged $original.sha256 $sharedChanged.sha256 } 'outside GUI Rust'
$missing = Clone-Json $original
$missing.files = @($missing.files | Where-Object path -ne 'crates/qi_frontend/src/parser.rs')
$missing.sha256 = Get-CanonicalInputFingerprint @($missing.files)
Expect-Failure 'deleted-frontend-input' { Assert-GoldenSourceScope $original $missing $original.sha256 $missing.sha256 } 'outside GUI Rust'
$tampered = Clone-Json $original
$tampered.files[0].sha256 = 'F' * 64
Expect-Failure 'initial-manifest-body-tampering' { Assert-GoldenSourceScope $tampered $original $original.sha256 $original.sha256 } 'sealed golden producer'
$tampered.sha256 = Get-CanonicalInputFingerprint @($tampered.files)
Expect-Failure 'initial-manifest-resealing' { Assert-GoldenSourceScope $tampered $original $original.sha256 $original.sha256 } 'sealed golden producer'

# This fixture runs the actual CI script and both actual source/golden scripts.
# Only Cargo's test output is simulated. Its metadata/version commands delegate
# to the real Cargo, and no real Cargo build or test command is invoked.
$fixture = Join-Path $outputRoot 'fixture'
$qi = Join-Path $fixture 'qi'
$shared = Join-Path $fixture 'lianyi编程语言'
Write-Text (Join-Path $qi 'Cargo.toml') "[workspace]`nmembers = [`"crates/*`"]`nresolver = `"2`"`n"
Write-Text (Join-Path $shared 'Cargo.toml') "[workspace]`nmembers = [`"crates/*`"]`nresolver = `"2`"`n"
$sharedNames = @('lyi_diagnostics','lyi_stdlib','lyi_hir','lyi_bytecode','lyi_vm','lyi_build')
foreach ($name in $sharedNames) {
    Write-Text (Join-Path $shared "crates/$name/Cargo.toml") "[package]`nname = `"$name`"`nversion = `"0.1.0`"`nedition = `"2021`"`n"
    Write-Text (Join-Path $shared "crates/$name/src/lib.rs") "pub fn marker() {}`n"
}
foreach ($name in @('qi_frontend','qi_cli','qi_gomoku_app')) {
    $extra = if ($name -eq 'qi_gomoku_app') { "`n[[bin]]`nname = `"qi_gomoku`"`npath = `"src/main.rs`"`n" } else { '' }
    Write-Text (Join-Path $qi "crates/$name/Cargo.toml") "[package]`nname = `"$name`"`nversion = `"0.1.0`"`nedition = `"2021`"`n$extra"
    $sourceName = if ($name -eq 'qi_frontend') { 'lib.rs' } else { 'main.rs' }
    Write-Text (Join-Path $qi "crates/$name/src/$sourceName") $(if ($sourceName -eq 'lib.rs') { "pub fn marker() {}`n" } else { "fn main() {}`n" })
}
Write-Text (Join-Path $qi 'crates/qi_frontend/tests/regressions.rs') "#[test] fn fixture() {}`n"
Write-Text (Join-Path $qi 'crates/qi_cli/tests/cli_regressions.rs') "#[test] fn fixture() {}`n"
$lockHeader = "version = 4`n"
$sharedLock = $lockHeader
foreach ($name in $sharedNames) { $sharedLock += "`n[[package]]`nname = `"$name`"`nversion = `"0.1.0`"`n" }
$qiLock = $lockHeader
foreach ($name in @('qi_cli','qi_frontend','qi_gomoku_app')) { $qiLock += "`n[[package]]`nname = `"$name`"`nversion = `"0.1.0`"`n" }
Write-Text (Join-Path $qi 'Cargo.lock') $qiLock
Write-Text (Join-Path $shared 'Cargo.lock') $sharedLock
$null = New-Item -ItemType Directory -Path (Join-Path $qi 'scripts') -Force
foreach ($name in @('ci.ps1','shared-inputs.ps1','verify-artifact-v10.ps1','golden-source-scope.ps1')) { Copy-Item -LiteralPath (Join-Path $projectRoot "scripts/$name") -Destination (Join-Path $qi "scripts/$name") }
$fixtureGolden = Join-Path $qi 'verification/artifact-v10'
$null = New-Item -ItemType Directory -Path (Split-Path -Parent $fixtureGolden) -Force
Copy-Item -LiteralPath (Join-Path $projectRoot 'verification/artifact-v10') -Destination $fixtureGolden -Recurse
$recordLog = @(& $powershell -NoProfile -File (Join-Path $qi 'scripts/shared-inputs.ps1') record -ProjectRoot $qi -SharedRoot $shared -CargoPath $realCargo -RustcPath $realRustc 2>&1 | ForEach-Object { $_.ToString() })
if ($LASTEXITCODE -ne 0) { throw ($recordLog -join "`n") }
$baseline = Join-Path $qi 'verification/shared-inputs/baseline.json'
$stubRoot = Join-Path $outputRoot 'cargo-stub'
$configPath = Join-Path $stubRoot 'config.json'
$frontendSource = Join-Path $qi 'crates/qi_frontend/src/lib.rs'
$frontendBytes = [IO.File]::ReadAllBytes($frontendSource)
$ciText = Get-Content -LiteralPath (Join-Path $projectRoot 'scripts/ci.ps1') -Raw
$minimum = [regex]::Match($ciText, "qi_gomoku_app' -BinTarget 'qi_gomoku' -MinimumPassed (?<minimum>\d+)")
if (-not $minimum.Success) { throw 'Cannot locate the formal desktop test threshold.' }
$desktopMinimum = [int]$minimum.Groups['minimum'].Value
Write-Text (Join-Path $stubRoot 'cargo-stub.ps1') @'
$CargoArguments = @($args)
$ErrorActionPreference = 'Stop'
$configuration = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'config.json') -Raw | ConvertFrom-Json
if ($CargoArguments[0] -ne 'test') {
    & $configuration.real_cargo @CargoArguments
    exit $LASTEXITCODE
}
$package = $CargoArguments[[Array]::IndexOf($CargoArguments, '-p') + 1]
if ($configuration.mode -eq 'native-exit' -and $package -eq 'qi_frontend') { exit 37 }
$passed = switch ($package) { 'qi_frontend' {24} 'qi_cli' {33} 'qi_gomoku_app' {$configuration.desktop_minimum} default {throw 'Unexpected fake test package'} }
if ($configuration.package -eq $package) {
    if ($configuration.mode -eq 'zero') { $passed = 0 }
    if ($configuration.mode -eq 'insufficient') { $passed -= 1 }
}
if ($configuration.mode -eq 'source-drift' -and $package -eq 'qi_frontend') {
    [IO.File]::AppendAllText($configuration.fixture_source, "// isolated source drift`n", [Text.UTF8Encoding]::new($false))
}
Write-Output "running $passed tests (isolated Cargo stub; not real Rust evidence)"
Write-Output "test result: ok. $passed passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;"
exit 0
'@
$stubCmd = Join-Path $stubRoot 'cargo-stub.cmd'
Write-Text $stubCmd ("@echo off`r`nif /I `"%~1`"==`"test`" goto stub`r`n`"$realCargo`" %*`r`nexit /b %ERRORLEVEL%`r`n:stub`r`n`"$powershell`" -NoProfile -File `"%~dp0cargo-stub.ps1`" %*`r`nexit /b %ERRORLEVEL%`r`n")
$cases = @(
    @{name='cargo-native-exit-preserved';mode='native-exit';package='';exit=37;fragment='exit 37'},
    @{name='frontend-zero';mode='zero';package='qi_frontend';exit=1;fragment='at least 24'},
    @{name='frontend-insufficient';mode='insufficient';package='qi_frontend';exit=1;fragment='at least 24'},
    @{name='cli-zero';mode='zero';package='qi_cli';exit=1;fragment='at least 33'},
    @{name='cli-insufficient';mode='insufficient';package='qi_cli';exit=1;fragment='at least 33'},
    @{name='desktop-zero';mode='zero';package='qi_gomoku_app';exit=1;fragment="at least $desktopMinimum"},
    @{name='desktop-insufficient';mode='insufficient';package='qi_gomoku_app';exit=1;fragment="at least $desktopMinimum"},
    @{name='actual-source-drift';mode='source-drift';package='';exit=1;fragment='Input baseline mismatch'},
    @{name='golden-failure-propagates';mode='golden-failure';package='';exit=1;fragment='Fixture source hash differs'},
    @{name='initial-fingerprint-failure';mode='initial-failure';package='';exit=1;fragment='Input baseline mismatch'}
)
$firstFixture = Join-Path $fixtureGolden 'fixtures/minimal/src/main.qi'
$firstFixtureBytes = [IO.File]::ReadAllBytes($firstFixture)
foreach ($case in $cases) {
    [IO.File]::WriteAllBytes($frontendSource, $frontendBytes)
    [IO.File]::WriteAllBytes($firstFixture, $firstFixtureBytes)
    # Fingerprint baselines must stay inside the selected project root.
    $caseBaseline = Join-Path $qi "verification/shared-inputs/$($case.name).json"
    Copy-Item -LiteralPath $baseline -Destination $caseBaseline
    if ($case.mode -eq 'initial-failure') {
        $bad = Get-Content -LiteralPath $caseBaseline -Raw | ConvertFrom-Json
        $bad.sha256 = '0' * 64
        Write-Text $caseBaseline ($bad | ConvertTo-Json -Depth 30)
    }
    if ($case.mode -eq 'golden-failure') { [IO.File]::AppendAllText($firstFixture, "// isolated corrupt fixture`n", $utf8) }
    $configuration = [ordered]@{real_cargo=$realCargo;desktop_minimum=$desktopMinimum;mode=$case.mode;package=$case.package;fixture_source=$frontendSource}
    Write-Text $configPath ($configuration | ConvertTo-Json)
    $lines = @(& $powershell -NoProfile -File (Join-Path $qi 'scripts/ci.ps1') -CargoPath $stubCmd -RustcPath $realRustc -BaselinePath $caseBaseline -GoldenFixtureRoot $fixtureGolden 2>&1 | ForEach-Object { $_.ToString() })
    $exitCode = $LASTEXITCODE
    $text = $lines -join "`n"
    Write-Text (Join-Path $outputRoot "$($case.name).log") $text
    if ($exitCode -ne $case.exit -or $text -notlike "*$($case.fragment)*") { throw "CI negative case $($case.name) failed assertions: exit $exitCode`n$text" }
    if ($case.mode -ne 'initial-failure' -and $text -notlike '*Running source-after gate*') { throw "CI skipped its final source gate: $($case.name)" }
    $checks.Add([ordered]@{name=$case.name;passed=$true;kind='actual-ci-isolated-project';exit_code=$exitCode})
}
[IO.File]::WriteAllBytes($frontendSource,$frontendBytes)
[IO.File]::WriteAllBytes($firstFixture,$firstFixtureBytes)
$result = [ordered]@{
    schema='qi-local-ci-self-test-v1';passed=$checks.Count;failed=0;checks=@($checks)
    regression_minima=[ordered]@{frontend=24;cli=33;desktop=$desktopMinimum}
    real_cargo_build_or_test_invoked=$false;formal_gates_used=$true;fixture_retained=$true;output_root=$outputRoot
}
Write-Text (Join-Path $outputRoot 'result.json') ($result | ConvertTo-Json -Depth 12)
$result | ConvertTo-Json -Depth 12
