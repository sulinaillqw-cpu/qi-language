#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$ProjectRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$SharedRepository = $env:LYI_REPOSITORY,
    [string]$SharedRevision = $env:LYI_REVISION,
    [string]$GitPath = 'git',
    [string]$OutputDirectory = '',
    [switch]$VerifyOnly
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
. (Join-Path $PSScriptRoot 'ci-common.ps1')
$project = [IO.Path]::GetFullPath($ProjectRoot)
$parent = Split-Path -Parent $project
$shared = Join-Path $parent 'lianyi编程语言'
$bundle = Join-Path $project '_ci/shared-source'
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $project ('target/verification/ci-prepare-394-' + [guid]::NewGuid().ToString('N')) }
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Choose a new shared preparation output directory' }
[IO.Directory]::CreateDirectory($output) | Out-Null
$result = [ordered]@{
    requirements_version=394;status='failed';started_utc=[DateTime]::UtcNow.ToString('o')
    mode=$null;action=$null;shared_path=$shared;verify_only=[bool]$VerifyOnly
    hosted_run=($env:GITHUB_ACTIONS -eq 'true');github_run_id=$env:GITHUB_RUN_ID
    processes=[Collections.Generic.List[object]]::new()
}
$exitCode = 0

function Assert-SharedPath([string]$Root, [string]$Relative) {
    if ($Relative -notmatch '^(Cargo\.toml|Cargo\.lock|crates/[^/]+/.+)$' -or $Relative -match '[\\:\x00-\x1f]' -or $Relative -match '(^|/)(\.|\.\.)(/|$)' -or $Relative -match '//|/$') { throw "Invalid shared source path $Relative" }
    foreach ($part in $Relative.Split('/')) {
        if ($part -match '[. ]$' -or $part -match '^(?i:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|$)') { throw "Invalid Windows shared source path $Relative" }
    }
    $resolved = [IO.Path]::GetFullPath((Join-Path $Root $Relative))
    if (-not $resolved.StartsWith($Root.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)) { throw "Shared source path escapes its root $Relative" }
    $resolved
}

function Assert-SharedDirectory([string]$Path) {
    $directory = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    if (-not $directory.PSIsContainer -or ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Shared source directory is missing or a reparse point $Path" }
}

function Get-SharedFiles([string]$Root) {
    Assert-SharedDirectory $Root
    $files = [Collections.Generic.List[object]]::new()
    foreach ($name in @('Cargo.toml','Cargo.lock')) { $files.Add((Get-Item -LiteralPath (Join-Path $Root $name) -Force -ErrorAction Stop)) }
    $crates = Join-Path $Root 'crates'
    Assert-SharedDirectory $crates
    foreach ($item in Get-ChildItem -LiteralPath $crates -Recurse -Force) {
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Shared source input uses a reparse point $($item.FullName)" }
        $relativePath = [IO.Path]::GetRelativePath($Root,$item.FullName).Replace('\','/')
        if (-not $item.PSIsContainer -and $relativePath -notmatch '(^|/)(target|__pycache__|\.git)/') { $files.Add($item) }
    }
    $identities = [Collections.Generic.List[object]]::new()
    foreach ($file in $files) {
        if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Shared source file is not a regular file $($file.FullName)" }
        $id = Get-CIIdentity $file.FullName
        $relative = [IO.Path]::GetRelativePath($Root,$file.FullName).Replace('\','/')
        [void](Assert-SharedPath $Root $relative)
        $identities.Add([pscustomobject]@{path=$relative;bytes=$id.bytes;sha256=$id.sha256})
    }
    $identities.ToArray()
}

function Get-SharedSnapshot($Files) {
    $orderedPaths = [string[]]@($Files | ForEach-Object path)
    [Array]::Sort($orderedPaths,[StringComparer]::Ordinal)
    $byPath = @{}
    foreach ($file in $Files) {
        if ($byPath.ContainsKey($file.path)) { throw "Duplicate shared source path $($file.path)" }
        $byPath[$file.path] = $file
    }
    $canonical = [Text.StringBuilder]::new()
    foreach ($path in $orderedPaths) {
        $file = $byPath[$path]
        [void]$canonical.Append($path).Append("`t").Append(([long]$file.bytes).ToString([Globalization.CultureInfo]::InvariantCulture)).Append("`t").Append($file.sha256).Append("`n")
    }
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($canonical.ToString()))).ToLowerInvariant()
}

try {
    if (Test-Path -LiteralPath "$project/native_bootstrap/toolchain.lock.json") {
        $result.mode = 'native'
        $result.shared_path = & "$PSScriptRoot/resolve-jin.ps1" -ProjectRoot $project
        $result.status = 'passed'
        $result.action = 'verified-jin-toolchain'
        Write-Host "Verified Jin installation $($result.shared_path)"
        return
    }
    if ([bool]$SharedRepository -ne [bool]$SharedRevision) { throw 'Supply both SharedRepository and the full SharedRevision, or leave both empty for the bundled source' }
    if ($SharedRepository) {
        $result.mode = 'external'
        if ($SharedRepository -notmatch '^[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9_.-]+$' -or $SharedRevision -notmatch '^[0-9a-fA-F]{40}$') { throw 'External shared source requires owner/repository and a full 40-character commit SHA' }
        $git = (Get-Command $GitPath -CommandType Application -ErrorAction Stop).Source
        $process = Invoke-CINative $git @('--no-optional-locks','-C',$shared,'rev-parse','HEAD') (Join-Path $output 'shared-head.log')
        $result.processes.Add(($process | Select-Object * -ExcludeProperty lines))
        Assert-CINative $process 'Verify external shared revision'
        $actualRevision = ($process.lines -join '').Trim()
        if ($actualRevision -ine $SharedRevision) { throw 'The checked-out shared HEAD differs from SharedRevision' }
        $files = @(Get-SharedFiles $shared)
        $result.repository = $SharedRepository
        $result.revision = $actualRevision
        $result.source_snapshot = Get-SharedSnapshot $files
        $result.file_count = $files.Count
        $result.action = 'verified_external_checkout'
    } else {
        $result.mode = 'bundled'
        Assert-SharedDirectory $project
        Assert-SharedDirectory (Join-Path $project '_ci')
        Assert-SharedDirectory $bundle
        $manifestPath = Join-Path $bundle 'MANIFEST.json'
        $manifestItem = Get-Item -LiteralPath $manifestPath -Force -ErrorAction Stop
        if ($manifestItem.PSIsContainer -or ($manifestItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'The bundled MANIFEST must be a regular file' }
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
        if ($manifest.schema_version -ne 1 -or $manifest.source_snapshot -cnotmatch '^[0-9a-f]{64}$' -or $manifest.source_scope -isnot [string] -or -not $manifest.source_scope -or @($manifest.files).Count -lt 3) { throw 'Invalid bundled shared MANIFEST schema' }
        $paths = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        $previous = $null
        foreach ($file in $manifest.files) {
            if ($file.path -isnot [string] -or $file.bytes -isnot [long] -or $file.bytes -lt 0 -or $file.sha256 -cnotmatch '^[0-9a-f]{64}$') { throw 'Invalid shared MANIFEST file identity' }
            [void](Assert-SharedPath $bundle $file.path)
            if (-not $paths.Add($file.path) -or ($null -ne $previous -and [StringComparer]::Ordinal.Compare($previous,$file.path) -ge 0)) { throw 'Shared MANIFEST paths must be unique and ordered by Ordinal path' }
            $previous = $file.path
        }
        $actualBundleFiles = @(Get-ChildItem -LiteralPath $bundle -Recurse -Force | ForEach-Object {
            if (($_.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Bundled shared source uses a reparse point $($_.FullName)" }
            if (-not $_.PSIsContainer -and $_.FullName -ne $manifestPath) { [IO.Path]::GetRelativePath($bundle,$_.FullName).Replace('\','/') }
        })
        if ($actualBundleFiles.Count -ne $paths.Count -or @($actualBundleFiles | Where-Object {-not $paths.Contains($_)}).Count) { throw 'The bundled shared file set differs from MANIFEST' }
        $files = @(Get-SharedFiles $bundle)
        if ($files.Count -ne $manifest.files.Count -or (Get-SharedSnapshot $manifest.files) -cne $manifest.source_snapshot -or (Get-SharedSnapshot $files) -cne $manifest.source_snapshot) { throw 'Bundled shared source identity differs from MANIFEST' }
        $result.manifest = Get-CIIdentity $manifestPath
        $result.source_snapshot = $manifest.source_snapshot
        $result.source_scope = $manifest.source_scope
        $result.file_count = $files.Count
        if (Test-Path -LiteralPath $shared) {
            $existing = @(Get-SharedFiles $shared)
            if ($existing.Count -ne $files.Count -or (Get-SharedSnapshot $existing) -cne $manifest.source_snapshot) { throw 'The existing sibling shared source differs from the bundle; it was preserved' }
            $result.action = if ($VerifyOnly) {'verified_existing_sibling'} else {'reused_identical_sibling'}
        } else {
            if ($VerifyOnly) { throw 'VerifyOnly requires an existing identical sibling shared source' }
            $temporary = Join-Path $parent ('lianyi-shared-stage-' + [guid]::NewGuid().ToString('N'))
            $result.staging_path = $temporary
            [IO.Directory]::CreateDirectory($temporary) | Out-Null
            foreach ($file in $files) {
                $destination = Assert-SharedPath $temporary $file.path
                [IO.Directory]::CreateDirectory((Split-Path -Parent $destination)) | Out-Null
                [IO.File]::Copy((Join-Path $bundle $file.path),$destination,$false)
            }
            $stagedFiles = @(Get-SharedFiles $temporary)
            if ($stagedFiles.Count -ne $files.Count -or (Get-SharedSnapshot $stagedFiles) -cne $manifest.source_snapshot) { throw 'Copied shared source identity differs from MANIFEST' }
            [IO.Directory]::Move($temporary,$shared)
            $result.action = 'created_verified_sibling'
        }
        $result.prepared_snapshot = Get-SharedSnapshot @(Get-SharedFiles $shared)
        if ($result.prepared_snapshot -cne $manifest.source_snapshot) { throw 'Prepared sibling changed during verification' }
    }
    $result.status = 'passed'
} catch {
    $result.error = $_.Exception.Message
    [Console]::Error.WriteLine($result.error)
    $exitCode = if ($_.Exception.Data.Contains('NativeExitCode')) {[int]$_.Exception.Data['NativeExitCode']} else {1}
} finally {
    $result.exit_code = $exitCode
    $result.completed_utc = [DateTime]::UtcNow.ToString('o')
    Write-CIJson (Join-Path $output 'result.json') $result
}
exit $exitCode
