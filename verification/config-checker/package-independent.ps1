[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$FinalExePath,
    [Parameter(Mandatory=$true)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ExpectedExeSha256,
    [Parameter(Mandatory=$true)][string]$BuildEvidencePath,
    [Parameter(Mandatory=$true)][string]$SourceInventoryPath,
    [ValidateSet('config-checker-329','config-checker-329-r2')][string]$PackageName='config-checker-329-r2'
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'independent-check.ps1') -FunctionsOnly
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$destination=[IO.Path]::GetFullPath((Join-Path $project ('dist\'+$PackageName)))
$archive=[IO.Path]::GetFullPath((Join-Path $project ('dist\'+$PackageName+'.zip')))
$archiveHash=$archive+'.sha256'; $receiptPath=[IO.Path]::GetFullPath((Join-Path $project ('dist\'+$PackageName+'.package.json')))
foreach($path in @($destination,$archive,$archiveHash,$receiptPath)) {
    if(Test-Path -LiteralPath $path) { throw "Refusing to replace existing delivery: $path" }
}
$exe=(Resolve-Path -LiteralPath $FinalExePath).Path
$buildPath=(Resolve-Path -LiteralPath $BuildEvidencePath).Path
$inventoryPath=(Resolve-Path -LiteralPath $SourceInventoryPath).Path
$hash=Get-IndependentSha256 $exe; $inventoryHash=Get-IndependentSha256 $inventoryPath
if($hash -ne $ExpectedExeSha256.ToLowerInvariant()) { throw 'Final executable SHA256 does not match the explicit final-build identity' }
$build=[IO.File]::ReadAllText($buildPath) | ConvertFrom-Json
if($build.schema -ne 'qi-config-checker-release-build-329' -or $build.confirmed_requirements -ne 329 -or $build.exit_code -ne 0 -or
    ([string]$build.exe_sha256).ToLowerInvariant() -ne $hash -or ([string]$build.source_inventory_sha256).ToLowerInvariant() -ne $inventoryHash -or
    ([string]$build.log_sha256) -notmatch '^[a-fA-F0-9]{64}$') { throw 'Release receipt does not bind this executable and source inventory to the successful 329 build' }
$inventory=[IO.File]::ReadAllText($inventoryPath) | ConvertFrom-Json
if($inventory.schema -ne 'qi-config-checker-source-hashes-329' -or $inventory.source_contents_saved -ne $false) { throw 'Unexpected source hash inventory contract' }
$sources=@(); $seen=@{}
foreach($entry in @($inventory.files)) {
    $path=[string]$entry.path; $sha=[string]$entry.sha256
    if($path -notmatch '^(Qi|Shared)/' -or $path -match '(^|/)\.\.(/|$)|[:\\\x00-\x1f]' -or $sha -notmatch '^[a-fA-F0-9]{64}$' -or $seen.ContainsKey($path)) { throw 'Invalid/duplicate source inventory metadata' }
    $seen[$path]=$true; $sources+=@([pscustomobject]@{path=$path;sha256=$sha.ToLowerInvariant()})
}
if(-not $seen.ContainsKey('Qi/apps/config-checker/src/main.qi') -or
    @($sources | Where-Object {$_.path -like 'Qi/crates/qi_app_runner/src/*'}).Count -eq 0 -or
    @($sources | Where-Object {$_.path -like 'Shared/crates/*'}).Count -eq 0) { throw 'Source inventory must bind actual Qi business, runner and shared source hashes' }
$hostRecord=Get-IndependentHost; $pe=Get-IndependentPe $exe
if($hostRecord.platform -ne 'Win32NT' -or $hostRecord.native_architecture -ne 'AMD64' -or $pe.architecture -ne 'AMD64') { throw 'This package recipe currently supports Windows AMD64 only' }
$verification=[IO.Path]::GetFullPath((Join-Path $project 'target\verification'))
[void][IO.Directory]::CreateDirectory($verification)
$stamp=[DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss-fff')
$stage=[IO.Path]::GetFullPath((Join-Path $verification ('独立 包 staging-'+$PackageName+'-'+$stamp+'-'+$PID)))
if(-not $stage.StartsWith($verification.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase) -or (Test-Path -LiteralPath $stage)) { throw 'Invalid/fresh package stage required' }
[void][IO.Directory]::CreateDirectory($stage)
Write-Output ('Preparing only binary, synthetic data, checker and metadata: '+$stage)
[void][IO.Directory]::CreateDirectory((Join-Path $stage 'fixtures'))
[void][IO.Directory]::CreateDirectory((Join-Path $stage 'goldens'))
# The whitelist is intentional. No production .rs/.qi, build log, session or
# development directory is copied into the delivery.
Copy-Item -LiteralPath $exe -Destination (Join-Path $stage 'qi-config-check.exe')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'independent-check.ps1') -Destination (Join-Path $stage 'independent-check.ps1')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'INDEPENDENT_ACCEPTANCE.md') -Destination (Join-Path $stage 'INDEPENDENT_ACCEPTANCE.md')
foreach($name in @('rules.qrules','good.qcfg','bad-values.qcfg','missing.qcfg','bad-utf8.qcfg','truncated-utf8.qcfg')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot ('fixtures\'+$name)) -Destination (Join-Path $stage ('fixtures\'+$name))
}
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'fixtures\original-three.expected.jsonl') -Destination (Join-Path $stage 'goldens\original-three.expected.jsonl')
$good=@(
    '{"record":"header","schema":"qi-config-check-report-candidate-1"}',
    '{"record":"file_result","file":"good.qcfg","status":"passed","diagnostics":0}',
    '{"record":"summary","status":"passed","complete":true,"files_requested":1,"files_processed":1,"files_passed":1,"files_failed":0,"files_unreadable":0,"files_not_checked":0,"diagnostics":0}'
)
$utf8=@(
    '{"record":"header","schema":"qi-config-check-report-candidate-1"}',
    '{"record":"diagnostic","file":"bad-utf8.qcfg","line":null,"column":null,"key":null,"code":"KV_IO_INVALID_UTF8","message":"无法完整读取输入文件"}',
    '{"record":"file_result","file":"bad-utf8.qcfg","status":"unreadable","diagnostics":1}',
    '{"record":"diagnostic","file":"truncated-utf8.qcfg","line":null,"column":null,"key":null,"code":"KV_IO_INVALID_UTF8","message":"无法完整读取输入文件"}',
    '{"record":"file_result","file":"truncated-utf8.qcfg","status":"unreadable","diagnostics":1}',
    '{"record":"file_result","file":"good.qcfg","status":"passed","diagnostics":0}',
    '{"record":"summary","status":"partial","complete":false,"files_requested":3,"files_processed":1,"files_passed":1,"files_failed":0,"files_unreadable":2,"files_not_checked":0,"diagnostics":2}'
)
Write-IndependentUtf8 (Join-Path $stage 'goldens\good.expected.jsonl') (($good -join "`n")+"`n")
Write-IndependentUtf8 (Join-Path $stage 'goldens\utf8-continue.expected.jsonl') (($utf8 -join "`n")+"`n")
$info=[pscustomobject][ordered]@{schema='qi-config-checker-independent-package-329';confirmed_requirements=329;created_utc=[DateTime]::UtcNow.ToString('o');
    exe_sha256=$hash;source_inventory_sha256=$inventoryHash;source_contents_saved=$false;source_hashes=$sources;
    release=[pscustomobject]@{command=$build.command;target=$build.target;exit_code=$build.exit_code;exe_sha256=$hash;source_inventory_sha256=$inventoryHash;log_sha256=([string]$build.log_sha256).ToLowerInvariant();build_evidence_sha256=(Get-IndependentSha256 $buildPath)};
    builder=$hostRecord;pe=$pe;independent_machine='unverified';missing_dependency_experiment='not performed';
    payload_policy='Only final executable, synthetic fixtures/goldens, checker, instructions and hash-only build metadata. No production source or private data.'}
Write-IndependentJson (Join-Path $stage 'BUILD_INFO.json') $info
$entries=@()
foreach($relative in @(Get-IndependentPayloadPaths)) {
    $path=Join-Path $stage $relative
    $entries+=@([pscustomobject]@{path=$relative;length=(Get-Item -LiteralPath $path).Length;sha256=(Get-IndependentSha256 $path)})
}
Write-IndependentJson (Join-Path $stage 'SHA256SUMS.json') ([pscustomobject]@{schema='qi-config-checker-payload-sha256-329';files=$entries})
[void](Assert-IndependentManifest $stage)
Add-Type -AssemblyName System.IO.Compression.FileSystem
$stagedZip=Join-Path $verification ('package-independent-'+$PackageName+'-'+$stamp+'-'+$PID+'.zip')
[IO.Compression.ZipFile]::CreateFromDirectory($stage,$stagedZip,[IO.Compression.CompressionLevel]::Optimal,$false)
$zipHash=Get-IndependentSha256 $stagedZip
$zip= [IO.Compression.ZipFile]::OpenRead($stagedZip)
try {
    $wanted=@(Get-IndependentPayloadPaths)+@('SHA256SUMS.json')
    $actual=@($zip.Entries | ForEach-Object {$_.FullName.Replace('\','/')})
    if($actual.Count -ne $wanted.Count -or @($actual | Where-Object {$_ -notin $wanted}).Count -ne 0) { throw 'ZIP does not contain exactly the whitelisted payload' }
} finally { $zip.Dispose() }
$preflightEvidence=Join-Path $verification ('独立 发布前验收 '+$PackageName+'-'+$stamp+'-'+$PID)
$preflightLog=$preflightEvidence+'.log'
$powershell51=Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
# Exercise the exact checker bytes sealed into this ZIP, with -File and no
# explicit PackageRoot, before any delivery path becomes visible.
& $powershell51 -NoProfile -ExecutionPolicy Bypass -File (Join-Path $stage 'independent-check.ps1') `
    -EnvironmentLabel ('builder-local prepublication '+$PackageName) -RunKind local-rehearsal `
    -PackageZipPath $stagedZip -ExpectedZipSha256 $zipHash -EvidenceRoot $preflightEvidence > $preflightLog 2>&1
if($LASTEXITCODE -ne 0) { throw ('Prepublication PowerShell 5.1 rehearsal failed; staging and evidence retained: '+$preflightLog) }
[void](Assert-IndependentZipPayload $stagedZip $stage)
[void][IO.Directory]::CreateDirectory((Split-Path $destination -Parent))
# Verify absolute source/destination boundaries immediately before moving the
# generated directory. No recursive deletion and no replacement are performed.
$resolvedStage=(Resolve-Path -LiteralPath $stage).Path
if(-not $resolvedStage.StartsWith($verification.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase) -or
    [IO.Path]::GetFullPath($destination) -ne [IO.Path]::GetFullPath((Join-Path $project ('dist\'+$PackageName)))) { throw 'Publication path boundary mismatch' }
$stagedHash=$stagedZip+'.sha256'; $stagedReceipt=$stagedZip+'.package.json'
Write-IndependentUtf8 $stagedHash ($zipHash+'  '+$PackageName+'.zip'+"`n")
$receipt=[pscustomobject][ordered]@{schema='qi-config-checker-package-receipt-329';created_utc=[DateTime]::UtcNow.ToString('o');
    directory=$destination;zip=$archive;zip_sha256=$zipHash;exe_sha256=$hash;payload_manifest_sha256=(Get-IndependentSha256 (Join-Path $resolvedStage 'SHA256SUMS.json'));
    source_inventory_sha256=$inventoryHash;payload_files=$entries.Count;builder=$hostRecord;pe=$pe;independent_machine='unverified';
    local_rehearsal='passed six cases/seven actual CLI processes in Windows PowerShell 5.1 before publication';local_evidence=$preflightEvidence;local_log=$preflightLog;failure_staging_preserved=$true}
Write-IndependentJson $stagedReceipt $receipt
# .NET Move rejects a destination created after the initial check. PowerShell
# Move-Item could instead nest the stage inside that existing directory.
# The four moves are individually no-replace; interruption may leave a partial
# delivery, which is retained and never silently overwritten on a retry.
[IO.Directory]::Move($resolvedStage,$destination)
[IO.File]::Move($stagedZip,$archive)
[IO.File]::Move($stagedHash,$archiveHash)
[IO.File]::Move($stagedReceipt,$receiptPath)
Write-Output ('Package: '+$archive)
Write-Output ('ZIP SHA256: '+$zipHash)
Write-Output ('Final EXE SHA256: '+$hash)
Write-Output ('No independent-machine or missing-dependency run is claimed by packaging.')
