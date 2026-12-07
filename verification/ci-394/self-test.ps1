#Requires -Version 7.0
[CmdletBinding()]
param([string]$OutputDirectory = '')

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$project = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$prepareScript = Join-Path $project 'scripts/ci-prepare-shared.ps1'
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $project ('target/verification/ci-394-controls-' + [guid]::NewGuid().ToString('N')) }
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Choose a new control evidence directory' }
[IO.Directory]::CreateDirectory($output) | Out-Null
$cases = [Collections.Generic.List[object]]::new()
$utf8 = [Text.UTF8Encoding]::new($false)
$pwsh = Join-Path $PSHOME 'pwsh.exe'
$oldRepository = $env:LYI_REPOSITORY
$oldRevision = $env:LYI_REVISION
$env:LYI_REPOSITORY = ''
$env:LYI_REVISION = ''

function Write-ControlManifest($Fixture, $Entries) {
    $paths = [string[]]@($Entries | ForEach-Object path)
    [Array]::Sort($paths,[StringComparer]::Ordinal)
    $ordered = @($paths | ForEach-Object { $path = $_; $Entries | Where-Object path -CEQ $path })
    $canonical = ($ordered | ForEach-Object { $_.path + "`t" + $_.bytes.ToString([Globalization.CultureInfo]::InvariantCulture) + "`t" + $_.sha256 + "`n" }) -join ''
    $snapshot = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($utf8.GetBytes($canonical))).ToLowerInvariant()
    $manifest = [ordered]@{schema_version=1;source_snapshot=$snapshot;source_scope='Synthetic control fixture; no product or Cargo execution';files=$ordered}
    [IO.File]::WriteAllText($Fixture.manifest,($manifest | ConvertTo-Json -Depth 8),$utf8)
}

function New-ControlFixture([string]$Name) {
    $root = Join-Path $output $Name
    $qi = Join-Path $root 'qi'
    $bundle = Join-Path $qi '_ci/shared-source'
    [IO.Directory]::CreateDirectory((Join-Path $bundle 'crates/sample/src')) | Out-Null
    $content = [ordered]@{'Cargo.toml'="[workspace]`nmembers=['crates/sample']`n";'Cargo.lock'="# synthetic lock`n";'crates/sample/src/lib.rs'="// synthetic source`r`n"}
    $entries = @($content.GetEnumerator() | ForEach-Object {
        $file = Join-Path $bundle $_.Key
        [IO.File]::WriteAllText($file,$_.Value,$utf8)
        [pscustomobject]@{path=$_.Key;bytes=(Get-Item -LiteralPath $file).Length;sha256=(Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()}
    })
    $fixture = [pscustomobject]@{root=$root;project=$qi;bundle=$bundle;shared=(Join-Path $root 'lianyi编程语言');manifest=(Join-Path $bundle 'MANIFEST.json');entries=$entries}
    Write-ControlManifest $fixture $entries
    $fixture
}

function Copy-ControlSibling($Fixture) {
    foreach ($entry in $Fixture.entries) {
        $file = Join-Path $Fixture.shared $entry.path
        [IO.Directory]::CreateDirectory((Split-Path -Parent $file)) | Out-Null
        [IO.File]::Copy((Join-Path $Fixture.bundle $entry.path),$file,$false)
    }
}

function Invoke-Control([string]$Name, [scriptblock]$Arrange, [int]$ExpectedExit = 1, [string[]]$ExtraArguments = @(), [scriptblock]$Verify = {}) {
    $fixture = New-ControlFixture $Name
    & $Arrange $fixture
    $before = @((Get-ChildItem -LiteralPath $fixture.bundle -Recurse -Force -File | Where-Object { -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) }) | ForEach-Object { $_.FullName + ':' + (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }) -join "`n"
    $evidence = Join-Path $fixture.root 'evidence'
    $lines = @(& $pwsh -NoProfile -File $prepareScript -ProjectRoot $fixture.project -OutputDirectory $evidence @ExtraArguments 2>&1)
    $actualExit = $LASTEXITCODE
    [IO.File]::WriteAllLines((Join-Path $fixture.root 'invocation.log'),[string[]]$lines,$utf8)
    $receipt = Get-Content -LiteralPath (Join-Path $evidence 'result.json') -Raw | ConvertFrom-Json
    $after = @((Get-ChildItem -LiteralPath $fixture.bundle -Recurse -Force -File | Where-Object { -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) }) | ForEach-Object { $_.FullName + ':' + (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }) -join "`n"
    $verification = & $Verify $fixture $receipt
    $passed = $actualExit -eq $ExpectedExit -and $receipt.exit_code -eq $ExpectedExit -and $receipt.status -eq $(if ($ExpectedExit -eq 0) {'passed'} else {'failed'}) -and $before -ceq $after -and $verification -ne $false
    $cases.Add([pscustomobject]@{name=$Name;passed=$passed;expected_exit=$ExpectedExit;actual_exit=$actualExit;receipt=(Join-Path $evidence 'result.json');source_unchanged=($before -ceq $after);verification=$verification})
    Write-Host "$Name $passed"
}

function Invoke-EntryVersionControl([string]$Name, [string]$ScriptName, [string[]]$EntryArguments, [int]$ExpectedVersion, [switch]$UseDefault) {
    $fixture = New-ControlFixture $Name
    $scriptDirectory = Join-Path $fixture.project 'scripts'
    [IO.Directory]::CreateDirectory($scriptDirectory) | Out-Null
    foreach ($file in @($ScriptName,'ci-common.ps1','ci-contract.json')) {
        [IO.File]::Copy((Join-Path $project "scripts/$file"),(Join-Path $scriptDirectory $file),$false)
    }
    $missingCargo = Join-Path $fixture.root 'missing-cargo.exe'
    $arguments = @('-NoProfile','-File',(Join-Path $scriptDirectory $ScriptName),'-CargoPath',$missingCargo) + $EntryArguments
    if (-not $UseDefault) { $arguments += @('-RequirementsVersion',([string]$ExpectedVersion)) }
    $lines = @(& $pwsh @arguments 2>&1)
    $actualExit = $LASTEXITCODE
    [IO.File]::WriteAllLines((Join-Path $fixture.root 'invocation.log'),[string[]]$lines,$utf8)
    $receipts = @(Get-ChildItem -LiteralPath (Join-Path $fixture.project 'target/verification') -Filter result.json -Recurse -File)
    if ($receipts.Count -ne 1) { throw "Expected one entry receipt for $Name" }
    $receipt = Get-Content -LiteralPath $receipts[0].FullName -Raw | ConvertFrom-Json
    $prefix = if ($ScriptName -eq 'ci.ps1') {"ci-$ExpectedVersion-"} else {"ci-platform-$ExpectedVersion-"}
    $passed = $actualExit -eq 1 -and $receipt.exit_code -eq 1 -and $receipt.status -eq 'failed' -and $receipt.requirements_version -eq $ExpectedVersion -and $receipt.processes.Count -eq 0 -and $receipt.error.Contains($missingCargo) -and $receipts[0].Directory.Name.StartsWith($prefix,[StringComparison]::Ordinal)
    $cases.Add([pscustomobject]@{name=$Name;passed=$passed;expected_exit=1;actual_exit=$actualExit;requirements_version=$receipt.requirements_version;default_version=[bool]$UseDefault;receipt=$receipts[0].FullName;native_processes=$receipt.processes.Count})
    Write-Host "$Name $passed"
}

try {
    Invoke-Control 'create-verified-sibling' {} 0 @() {param($f,$r) $r.action -eq 'created_verified_sibling' -and [IO.File]::ReadAllText((Join-Path $f.shared 'crates/sample/src/lib.rs')) -ceq "// synthetic source`r`n"}
    Invoke-Control 'reuse-identical-sibling' {param($f) Copy-ControlSibling $f} 0 @() {param($f,$r) $r.action -eq 'reused_identical_sibling'}
    Invoke-Control 'verify-only-identical-sibling' {param($f) Copy-ControlSibling $f} 0 @('-VerifyOnly') {param($f,$r) $r.action -eq 'verified_existing_sibling'}
    Invoke-Control 'verify-only-missing-sibling' {} 1 @('-VerifyOnly') {param($f,$r) -not (Test-Path -LiteralPath $f.shared)}
    Invoke-Control 'preserve-different-sibling' {param($f) Copy-ControlSibling $f;[IO.File]::WriteAllText((Join-Path $f.shared 'Cargo.lock'),'preserved',$utf8)} 1 @() {param($f,$r) [IO.File]::ReadAllText((Join-Path $f.shared 'Cargo.lock')) -ceq 'preserved'}
    Invoke-Control 'reject-extra-sibling-source' {param($f) Copy-ControlSibling $f;[IO.File]::WriteAllText((Join-Path $f.shared 'crates/sample/src/extra.rs'),'extra',$utf8)}
    Invoke-Control 'reject-bundle-tamper' {param($f) [IO.File]::AppendAllText((Join-Path $f.bundle 'Cargo.lock'),'changed',$utf8)}
    Invoke-Control 'reject-unlisted-bundle-file' {param($f) [IO.File]::WriteAllText((Join-Path $f.bundle 'extra.txt'),'extra',$utf8)}
    Invoke-Control 'reject-missing-bundle-file' {param($f) Remove-Item -LiteralPath (Join-Path $f.bundle 'Cargo.lock')}
    Invoke-Control 'reject-missing-required-lock' {param($f) Remove-Item -LiteralPath (Join-Path $f.bundle 'Cargo.lock');Write-ControlManifest $f @($f.entries | Where-Object path -ne 'Cargo.lock')}
    Invoke-Control 'reject-wrong-snapshot' {param($f) $m=Get-Content -LiteralPath $f.manifest -Raw | ConvertFrom-Json;$m.source_snapshot='0'*64;[IO.File]::WriteAllText($f.manifest,($m | ConvertTo-Json -Depth 8),$utf8)}
    Invoke-Control 'reject-false-file-length' {param($f) $f.entries[0].bytes++;Write-ControlManifest $f $f.entries}
    Invoke-Control 'reject-traversal-path' {param($f) $f.entries[0].path='../escape';Write-ControlManifest $f $f.entries}
    Invoke-Control 'reject-absolute-path' {param($f) $f.entries[0].path='C:/escape';Write-ControlManifest $f $f.entries}
    Invoke-Control 'reject-backslash-path' {param($f) $f.entries[0].path='crates\sample\src\lib.rs';Write-ControlManifest $f $f.entries}
    Invoke-Control 'reject-windows-alternate-stream' {param($f) $f.entries[0].path='crates/sample/src/lib.rs:stream';Write-ControlManifest $f $f.entries}
    Invoke-Control 'reject-windows-reserved-name' {param($f) $f.entries[0].path='crates/sample/CON.txt';Write-ControlManifest $f $f.entries}
    Invoke-Control 'reject-duplicate-path' {param($f) $m=Get-Content -LiteralPath $f.manifest -Raw | ConvertFrom-Json;$m.files+=@($m.files[0]);[IO.File]::WriteAllText($f.manifest,($m | ConvertTo-Json -Depth 8),$utf8)}
    Invoke-Control 'reject-case-colliding-path' {param($f) $m=Get-Content -LiteralPath $f.manifest -Raw | ConvertFrom-Json;$m.files[1].path=$m.files[0].path.ToLowerInvariant();[IO.File]::WriteAllText($f.manifest,($m | ConvertTo-Json -Depth 8),$utf8)}
    Invoke-Control 'reject-unsorted-manifest' {param($f) $m=Get-Content -LiteralPath $f.manifest -Raw | ConvertFrom-Json;[Array]::Reverse($m.files);[IO.File]::WriteAllText($f.manifest,($m | ConvertTo-Json -Depth 8),$utf8)}
    Invoke-Control 'reject-bundle-junction' {param($f) $target=Join-Path $f.root 'junction-owned';[IO.Directory]::CreateDirectory($target) | Out-Null;New-Item -ItemType Junction -Path (Join-Path $f.bundle 'crates/junction') -Target $target | Out-Null}
    Invoke-Control 'reject-sibling-root-junction' {param($f) New-Item -ItemType Junction -Path $f.shared -Target $f.bundle | Out-Null}
    Invoke-Control 'reject-one-external-setting' {} 1 @('-SharedRepository','example/shared')
    Invoke-Control 'reject-invalid-external-revision' {} 1 @('-SharedRepository','example/shared','-SharedRevision','short')
    $fakeGit = Join-Path $output 'synthetic-git.cmd'
    [IO.File]::WriteAllText($fakeGit,"@echo off`r`necho $('a'*40)`r`nexit /b 0`r`n",[Text.Encoding]::ASCII)
    Invoke-Control 'external-head-matches-explicit-ref' {param($f) Copy-ControlSibling $f} 0 @('-SharedRepository','example/shared','-SharedRevision',('a'*40),'-GitPath',$fakeGit) {param($f,$r) $r.mode -eq 'external' -and $r.action -eq 'verified_external_checkout'}
    Invoke-Control 'external-head-mismatch' {param($f) Copy-ControlSibling $f} 1 @('-SharedRepository','example/shared','-SharedRevision',('b'*40),'-GitPath',$fakeGit)
    $failingGit = Join-Path $output 'synthetic-git-exit37.cmd'
    [IO.File]::WriteAllText($failingGit,"@echo off`r`nexit /b 37`r`n",[Text.Encoding]::ASCII)
    Invoke-Control 'external-native-exit37-preserved' {param($f) Copy-ControlSibling $f} 37 @('-SharedRepository','example/shared','-SharedRevision',('a'*40),'-GitPath',$failingGit)
    foreach ($entry in @(
        @{name='core';script='ci.ps1';arguments=@()},
        @{name='windows';script='ci-platform.ps1';arguments=@('-Platform','Windows')},
        @{name='android';script='ci-platform.ps1';arguments=@('-Platform','Android')}
    )) {
        Invoke-EntryVersionControl ($entry.name + '-default-requirements-391') $entry.script $entry.arguments 391 -UseDefault
        Invoke-EntryVersionControl ($entry.name + '-explicit-requirements-394') $entry.script $entry.arguments 394
    }
} finally {
    $env:LYI_REPOSITORY = $oldRepository
    $env:LYI_REVISION = $oldRevision
}
$failures = @($cases | Where-Object {-not $_.passed})
$result = [ordered]@{requirements_version=394;status=$(if ($failures.Count) {'failed'} else {'passed'});scope='Synthetic shared-source preparation and requirement-version receipt controls; no product compilation or hosted CI';passed=$cases.Count-$failures.Count;failed=$failures.Count;cases=@($cases)}
[IO.File]::WriteAllText((Join-Path $output 'result.json'),($result | ConvertTo-Json -Depth 12),$utf8)
if ($failures.Count) { exit 1 }
exit 0
