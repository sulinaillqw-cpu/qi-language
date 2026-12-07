#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [ValidateSet('record', 'verify', 'self-test')]
    [string]$Mode = 'verify',
    [string]$ProjectRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$SharedRoot = '',
    [string]$BaselinePath = 'verification/shared-inputs/baseline.json',
    [string]$CargoPath = 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe',
    [string]$RustcPath = 'C:\Users\Xiao Lin\.cargo\bin\rustc.exe'
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$seedCrates = @('lyi_diagnostics', 'lyi_hir', 'lyi_bytecode', 'lyi_vm', 'lyi_stdlib', 'lyi_build')

function Assert-ContainedPath([string]$Root, [string]$Path, [switch]$AllowMissing) {
    $rootPath = [IO.Path]::GetFullPath($Root).TrimEnd([IO.Path]::DirectorySeparatorChar)
    $fullPath = [IO.Path]::GetFullPath($Path)
    if ($fullPath -ne $rootPath -and -not $fullPath.StartsWith($rootPath + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Input escapes its declared workspace: $fullPath"
    }
    $cursor = $fullPath
    while ($cursor.Length -ge $rootPath.Length) {
        if (Test-Path -LiteralPath $cursor) {
            $item = Get-Item -LiteralPath $cursor -Force
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Reparse points are not accepted as fingerprint inputs: $cursor"
            }
        } elseif (-not $AllowMissing) {
            throw "Required fingerprint input is missing: $cursor"
        }
        if ($cursor -eq $rootPath) { break }
        $cursor = [IO.Path]::GetDirectoryName($cursor)
    }
    return $fullPath
}

function Get-SafeRoot([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path).TrimEnd([IO.Path]::DirectorySeparatorChar)
    $drive = [IO.Path]::GetPathRoot($full).TrimEnd([IO.Path]::DirectorySeparatorChar)
    if ($full -eq $drive -or $full -eq [Environment]::GetFolderPath('UserProfile') -or $full -match '(?i)\\(Windows|System32|AppData|Desktop|\.codex)$') {
        throw "A broad or protected directory is not a project: $full"
    }
    $null = Assert-ContainedPath $full $full
    $null = Assert-ContainedPath $full (Join-Path $full 'Cargo.toml')
    return $full
}

function Invoke-ReadOnlyMetadata([string]$Root) {
    $metadataText = & $script:cargoExe metadata --no-deps --offline --locked --format-version 1 --manifest-path (Join-Path $Root 'Cargo.toml') 2> $null
    if ($LASTEXITCODE -ne 0) { throw "Read-only Cargo metadata failed for $Root (offline/locked); baseline was not changed." }
    return ($metadataText -join "`n" | ConvertFrom-Json)
}

function Assert-MetadataBoundary([string]$QiRoot, [string]$LyiRoot) {
    $queue = [Collections.Generic.Queue[string]]::new()
    $visited = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($root in @($QiRoot, $LyiRoot)) {
        $queue.Enqueue((Join-Path $root 'Cargo.toml'))
        $crateDirectory = Join-Path $root 'crates'
        if (Test-Path -LiteralPath $crateDirectory) {
            foreach ($file in Get-CrateFiles $root $crateDirectory) {
                if ([IO.Path]::GetFileName($file) -eq 'Cargo.toml') { $queue.Enqueue($file) }
            }
        }
    }
    while ($queue.Count -gt 0) {
        $manifest = $queue.Dequeue()
        if (-not $visited.Add($manifest)) { continue }
        $root = if ($manifest.StartsWith($QiRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { $QiRoot } elseif ($manifest.StartsWith($LyiRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { $LyiRoot } else { throw "Local manifest escapes declared workspaces: $manifest" }
        $null = Assert-ContainedPath $root $manifest
        $dependencySection = $false
        foreach ($line in Get-Content -LiteralPath $manifest) {
            if ($line -match '^\s*\[(?<section>[^\]]+)\]') { $dependencySection = $Matches['section'] -match '(?:^|\.)(?:dependencies|dev-dependencies|build-dependencies)(?:\.|$)' }
            if ($dependencySection -and $line -match '\bpath\s*=\s*"(?<path>[^"\r\n]+)"') {
                $dependencyManifest = [IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $manifest) (Join-Path $Matches['path'] 'Cargo.toml')))
                $dependencyRoot = if ($dependencyManifest.StartsWith($QiRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { $QiRoot } elseif ($dependencyManifest.StartsWith($LyiRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { $LyiRoot } else { throw "Local dependency escapes declared workspaces: $dependencyManifest" }
                $null = Assert-ContainedPath $dependencyRoot $dependencyManifest
                $queue.Enqueue($dependencyManifest)
            }
        }
    }
}

function Get-CrateFiles([string]$Root, [string]$CrateRoot) {
    # A conservative inventory includes all Rust files and all src resources,
    # not merely Git-tracked files. Directory traversal rejects links first.
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($CrateRoot)
    while ($pending.Count -gt 0) {
        $directory = $pending.Pop()
        $null = Assert-ContainedPath $Root $directory
        foreach ($item in Get-ChildItem -LiteralPath $directory -Force) {
            $null = Assert-ContainedPath $Root $item.FullName
            if ($item.PSIsContainer) {
                if ($item.Name -notin @('target', '.git')) { $pending.Push($item.FullName) }
            } elseif ($item.Extension -eq '.rs' -or $item.Name -eq 'Cargo.toml' -or $item.FullName.StartsWith((Join-Path $CrateRoot 'src') + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
                $item.FullName
            }
        }
    }
}

function Add-Input([Collections.Generic.Dictionary[string,object]]$Inputs, [string]$Group, [string]$Root, [string]$Path) {
    $full = Assert-ContainedPath $Root $Path
    if (-not (Test-Path -LiteralPath $full -PathType Leaf)) { throw "Expected input file: $full" }
    $relative = [IO.Path]::GetRelativePath($Root, $full).Replace('\', '/')
    $key = "$Group/$relative"
    if (-not $Inputs.ContainsKey($key)) {
        $Inputs.Add($key, [pscustomobject]@{ group = $Group; path = $relative; full_path = $full })
    }
}

function Add-RustReferences([Collections.Generic.Dictionary[string,object]]$Inputs, [string]$Group, [string]$Root) {
    $scanned = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    while ($true) {
        $unscanned = @($Inputs.Values | Where-Object { $_.group -eq $Group -and $_.full_path.EndsWith('.rs') -and -not $scanned.Contains($_.full_path) })
        if ($unscanned.Count -eq 0) { break }
        foreach ($input in $unscanned) {
            $null = $scanned.Add($input.full_path)
            $source = Get-Content -LiteralPath $input.full_path -Raw
            $directory = Split-Path -Parent $input.full_path
            # Literal include resources are followed even outside src and even
            # when untracked. Dynamic expressions fail closed rather than omit.
            foreach ($include in [regex]::Matches($source, '\binclude(?:_str|_bytes)?\s*!\s*\((?<argument>[^)]*)\)')) {
                $argument = $include.Groups['argument'].Value.Trim()
                if ($argument -notmatch '^"(?<path>[^"\r\n]+)"\s*,?$') {
                    throw "Dynamic include requires an explicit input policy; refusing incomplete inventory: $($input.path)"
                }
                $resource = Join-Path $directory $Matches['path']
                Add-Input $Inputs $Group $Root $resource
            }
            if ([regex]::Matches($source, '\binclude(?:_str|_bytes)?\s*!\s*\(').Count -ne [regex]::Matches($source, '\binclude(?:_str|_bytes)?\s*!\s*\([^)]*\)').Count) {
                throw "Unrecognized include expression: $($input.path)"
            }
            foreach ($attribute in [regex]::Matches($source, '#\[\s*path\s*=\s*"(?<path>[^"\r\n]+)"\s*\]')) {
                Add-Input $Inputs $Group $Root (Join-Path $directory $attribute.Groups['path'].Value)
            }
            if ([regex]::Matches($source, '#\[[^\]]*\bpath\s*=').Count -ne [regex]::Matches($source, '#\[\s*path\s*=\s*"[^"\r\n]+"\s*\]').Count) {
                throw "Unrecognized Rust path attribute requires explicit input review: $($input.path)"
            }
            foreach ($module in [regex]::Matches($source, '(?m)(?<attributes>(?:^\s*#\[[^\]]+\]\s*\r?\n)*)^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(?<name>[A-Za-z_][A-Za-z0-9_]*)\s*;')) {
                $attributes = $module.Groups['attributes'].Value
                $explicit = [regex]::Match($attributes, '#\[path\s*=\s*"(?<path>[^"\r\n]+)"\]')
                if ($explicit.Success) {
                    Add-Input $Inputs $Group $Root (Join-Path $directory $explicit.Groups['path'].Value)
                    continue
                }
                $stem = [IO.Path]::GetFileNameWithoutExtension($input.full_path)
                $moduleDirectory = if ($stem -in @('lib', 'main', 'mod', 'build')) { $directory } else { Join-Path $directory $stem }
                $name = $module.Groups['name'].Value
                $candidates = @((Join-Path $moduleDirectory "$name.rs"), (Join-Path $moduleDirectory "$name/mod.rs"))
                $existing = @($candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf })
                if ($existing.Count -ne 1) { throw "Missing or ambiguous Rust module $name referenced from $($input.path)" }
                Add-Input $Inputs $Group $Root $existing[0]
            }
        }
    }
}

function Get-Hash([byte[]]$Bytes) {
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes))
}

function Get-GitIdentity([string]$Root) {
    $head = & git -C $Root rev-parse HEAD 2> $null
    $headExit = $LASTEXITCODE
    $status = @(& git -C $Root status --porcelain=v1 --untracked-files=normal 2> $null)
    $statusExit = $LASTEXITCODE
    return [ordered]@{
        head = if ($headExit -eq 0) { ($head -join '').Trim() } else { $null }
        dirty = if ($statusExit -eq 0) { $status.Count -gt 0 } else { $null }
        changed_entry_count = if ($statusExit -eq 0) { $status.Count } else { $null }
        status_sha256 = if ($statusExit -eq 0) { Get-Hash ([Text.Encoding]::UTF8.GetBytes(($status -join "`n"))) } else { $null }
    }
}

function Get-InputSnapshot([string]$QiRoot, [string]$LyiRoot) {
    Assert-MetadataBoundary $QiRoot $LyiRoot
    $qiMetadata = Invoke-ReadOnlyMetadata $QiRoot
    $sharedMetadata = Invoke-ReadOnlyMetadata $LyiRoot
    $allPackages = @{}
    $packagesByManifest = @{}
    foreach ($metadata in @($qiMetadata, $sharedMetadata)) {
        foreach ($package in $metadata.packages) {
            $allPackages[$package.id] = $package
            $packagesByManifest[[IO.Path]::GetFullPath($package.manifest_path)] = $package
        }
    }
    $todo = [Collections.Generic.Stack[string]]::new()
    foreach ($id in $qiMetadata.workspace_members) { $todo.Push($id) }
    foreach ($name in $script:seedCrates) {
        $matches = @($sharedMetadata.packages | Where-Object { $_.name -eq $name -and $null -eq $_.source })
        if ($matches.Count -ne 1) { throw "Expected exactly one shared package named $name" }
        $todo.Push($matches[0].id)
    }
    $selected = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $inputs = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
    foreach ($pair in @(@('qi', $QiRoot), @('shared', $LyiRoot))) {
        foreach ($required in @('Cargo.toml', 'Cargo.lock')) { Add-Input $inputs $pair[0] $pair[1] (Join-Path $pair[1] $required) }
        foreach ($optional in @('rust-toolchain', 'rust-toolchain.toml')) {
            $path = Join-Path $pair[1] $optional
            if (Test-Path -LiteralPath $path) { Add-Input $inputs $pair[0] $pair[1] $path }
        }
    }
    $crateRecords = [Collections.Generic.List[object]]::new()
    while ($todo.Count -gt 0) {
        $id = $todo.Pop()
        if (-not $selected.Add($id)) { continue }
        $package = $allPackages[$id]
        if ($null -ne $package.source) { continue } # Registry packages are lockfile-controlled.
        $manifest = [IO.Path]::GetFullPath($package.manifest_path)
        $group = if ($manifest.StartsWith($LyiRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { 'shared' } elseif ($manifest.StartsWith($QiRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { 'qi' } else { throw "Local dependency is outside both declared workspaces: $manifest" }
        $root = if ($group -eq 'shared') { $LyiRoot } else { $QiRoot }
        $null = Assert-ContainedPath $root $manifest
        $crateRoot = Split-Path -Parent $manifest
        $crateRecords.Add([pscustomobject]@{ group = $group; name = $package.name; manifest = [IO.Path]::GetRelativePath($root, $manifest).Replace('\','/') })
        foreach ($file in Get-CrateFiles $root $crateRoot) { Add-Input $inputs $group $root $file }
        foreach ($target in $package.targets) {
            Add-Input $inputs $group $root $target.src_path
            if ('custom-build' -in $target.kind) {
                # Rust build scripts can read arbitrary files or spawn tools.
                # Hashing build.rs alone cannot establish its external inputs;
                # a new build script requires explicit external-input review.
                throw "Build script requires an explicit external-input policy before recording: $($package.name)"
            }
        }
        foreach ($dependency in $package.dependencies) {
            if (-not $dependency.path) { continue }
            $dependencyManifest = [IO.Path]::GetFullPath((Join-Path $dependency.path 'Cargo.toml'))
            $dependencyRoot = if ($dependencyManifest.StartsWith($QiRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { $QiRoot } elseif ($dependencyManifest.StartsWith($LyiRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { $LyiRoot } else { throw "Local dependency escapes declared workspaces: $dependencyManifest" }
            $null = Assert-ContainedPath $dependencyRoot $dependencyManifest
            if (-not $packagesByManifest.ContainsKey($dependencyManifest)) {
                $additional = Invoke-ReadOnlyMetadata (Split-Path -Parent $dependencyManifest)
                foreach ($addedPackage in $additional.packages) {
                    $allPackages[$addedPackage.id] = $addedPackage
                    $packagesByManifest[[IO.Path]::GetFullPath($addedPackage.manifest_path)] = $addedPackage
                }
            }
            if (-not $packagesByManifest.ContainsKey($dependencyManifest)) { throw "Could not resolve local dependency identity: $dependencyManifest" }
            $todo.Push($packagesByManifest[$dependencyManifest].id)
        }
    }
    Add-RustReferences $inputs 'qi' $QiRoot
    Add-RustReferences $inputs 'shared' $LyiRoot
    $keys = [Collections.Generic.List[string]]::new()
    foreach ($key in $inputs.Keys) { $keys.Add($key) }
    $keys.Sort([StringComparer]::Ordinal)
    $files = @(
        foreach ($key in $keys) {
            $input = $inputs[$key]
            # Check containment again immediately before opening file bytes.
            $root = if ($input.group -eq 'shared') { $LyiRoot } else { $QiRoot }
            $null = Assert-ContainedPath $root $input.full_path
            $hash = (Get-FileHash -LiteralPath $input.full_path -Algorithm SHA256).Hash
            [pscustomobject][ordered]@{ group = $input.group; path = $input.path; bytes = (Get-Item -LiteralPath $input.full_path).Length; sha256 = $hash }
        }
    )
    $lines = @($files | ForEach-Object { "$($_.group)`t$($_.path)`t$($_.bytes)`t$($_.sha256)" })
    $sharedLines = @($files | Where-Object group -eq 'shared' | ForEach-Object { "$($_.path)`t$($_.bytes)`t$($_.sha256)" })
    $qiLines = @($files | Where-Object group -eq 'qi' | ForEach-Object { "$($_.path)`t$($_.bytes)`t$($_.sha256)" })
    return [pscustomobject][ordered]@{
        schema = 'qi-shared-inputs-v1'
        sha256 = Get-Hash ([Text.Encoding]::UTF8.GetBytes(($lines -join "`n") + "`n"))
        shared_sha256 = Get-Hash ([Text.Encoding]::UTF8.GetBytes(($sharedLines -join "`n") + "`n"))
        qi_producer_sha256 = Get-Hash ([Text.Encoding]::UTF8.GetBytes(($qiLines -join "`n") + "`n"))
        crates = @($crateRecords | Sort-Object group,name)
        files = $files
    }
}

function Get-StableSnapshot([string]$QiRoot, [string]$LyiRoot, [scriptblock]$BetweenReads) {
    $first = Get-InputSnapshot $QiRoot $LyiRoot
    if ($BetweenReads) { & $BetweenReads }
    $second = Get-InputSnapshot $QiRoot $LyiRoot
    if ($first.sha256 -ne $second.sha256) { throw 'Input drift detected between independent inventories; baseline was not changed.' }
    return $second
}

function Assert-Baseline($Baseline, $Snapshot) {
    if ($Baseline.schema -ne 'qi-shared-inputs-v1') { throw 'Unrecognized input baseline schema.' }
    if ($Baseline.sha256 -ne $Snapshot.sha256) {
        $before = @{}; $after = @{}
        foreach ($file in $Baseline.files) { $before["$($file.group)/$($file.path)"] = $file.sha256 }
        foreach ($file in $Snapshot.files) { $after["$($file.group)/$($file.path)"] = $file.sha256 }
        $added = @($after.Keys | Where-Object { -not $before.ContainsKey($_) }).Count
        $removed = @($before.Keys | Where-Object { -not $after.ContainsKey($_) }).Count
        $changed = @($after.Keys | Where-Object { $before.ContainsKey($_) -and $before[$_] -ne $after[$_] }).Count
        throw "Input baseline mismatch: $added added, $removed removed, $changed changed. Use an explicitly approved new baseline; verify never refreshes it."
    }
}

function Write-JsonFile([string]$Root, [string]$Path, $Value, [switch]$CreateOnly) {
    $full = Assert-ContainedPath $Root $Path -AllowMissing
    $parent = Split-Path -Parent $full
    $null = New-Item -ItemType Directory -Path $parent -Force
    $null = Assert-ContainedPath $Root $parent
    $bytes = [Text.Encoding]::UTF8.GetBytes(($Value | ConvertTo-Json -Depth 30) + "`n")
    $fileMode = if ($CreateOnly) { [IO.FileMode]::CreateNew } else { [IO.FileMode]::Create }
    $stream = [IO.File]::Open($full, $fileMode, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $stream.Write($bytes, 0, $bytes.Length) } finally { $stream.Dispose() }
}

function Invoke-FixtureTests([string]$OutputRoot) {
    $fixture = Join-Path $OutputRoot ('fixture-' + [Guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $fixture
    $qi = Join-Path $fixture 'qi'; $shared = Join-Path $fixture 'shared'
    $null = New-Item -ItemType Directory -Path $qi,$shared
    $utf8 = [Text.UTF8Encoding]::new($false)
    $write = { param($path,$text) $null = New-Item -ItemType Directory -Path (Split-Path -Parent $path) -Force; [IO.File]::WriteAllText($path,$text,$utf8) }
    $checks = [Collections.Generic.List[object]]::new()
    $junction = $null
    try {
        & $write (Join-Path $shared 'Cargo.toml') "[workspace]`nmembers = [`"crates/*`"]`nresolver = `"2`"`n"
        $sharedLock = "version = 4`n"
        foreach ($name in $script:seedCrates) {
            & $write (Join-Path $shared "crates/$name/Cargo.toml") "[package]`nname = `"$name`"`nversion = `"0.1.0`"`nedition = `"2021`"`n"
            & $write (Join-Path $shared "crates/$name/src/lib.rs") "pub const ID: &str = `"$name`";`n"
            $sharedLock += "`n[[package]]`nname = `"$name`"`nversion = `"0.1.0`"`n"
        }
        & $write (Join-Path $shared 'Cargo.lock') $sharedLock
        & $write (Join-Path $qi 'Cargo.toml') "[package]`nname = `"qi_fixture`"`nversion = `"0.1.0`"`nedition = `"2021`"`n[dependencies]`nlyi_vm = { path = `"../shared/crates/lyi_vm`" }`n[workspace]`n"
        & $write (Join-Path $qi 'src/lib.rs') "pub fn producer() {}`n"
        & $write (Join-Path $qi 'Cargo.lock') "version = 4`n`n[[package]]`nname = `"lyi_vm`"`nversion = `"0.1.0`"`n`n[[package]]`nname = `"qi_fixture`"`nversion = `"0.1.0`"`ndependencies = [`"lyi_vm`"]`n"
        $resource = Join-Path $shared 'crates/lyi_build/untracked.bin'
        & $write $resource "untracked resource`n"
        & $write (Join-Path $shared 'crates/lyi_build/src/lib.rs') "pub const BYTES: &[u8] = include_bytes!(`"../untracked.bin`");`n"
        $unused = Join-Path $shared 'crates/lyi_vm/src/unused.rs'
        & $write $unused "pub fn unused() {}`n"
        $baseline = Get-StableSnapshot $qi $shared
        Assert-Baseline $baseline (Get-StableSnapshot $qi $shared)
        $checks.Add(@{name='unchanged-inputs-and-untracked-include';passed=$true})
        if (-not @($baseline.files | Where-Object path -eq 'crates/lyi_build/untracked.bin')) { throw 'Untracked include was omitted' }
        $expectFailure = {
            param([string]$name,[scriptblock]$action,[string]$fragment)
            $failed = $false
            try { & $action } catch { if ($_.Exception.Message -notlike "*$fragment*") { throw }; $failed = $true }
            if (-not $failed) { throw "Negative case was incorrectly accepted: $name" }
            $checks.Add(@{name=$name;passed=$true})
        }
        $source = Join-Path $shared 'crates/lyi_vm/src/lib.rs'
        $original = [IO.File]::ReadAllBytes($source)
        & $write $source "pub fn changed() {}`n"
        & $expectFailure 'modified-source' { Assert-Baseline $baseline (Get-StableSnapshot $qi $shared) } 'baseline mismatch'
        [IO.File]::WriteAllBytes($source,$original)
        Remove-Item -LiteralPath $unused
        & $expectFailure 'deleted-rust-input' { Assert-Baseline $baseline (Get-StableSnapshot $qi $shared) } 'baseline mismatch'
        & $write $unused "pub fn unused() {}`n"
        $added = Join-Path $shared 'crates/lyi_vm/src/new_untracked.rs'
        & $write $added "pub fn added() {}`n"
        & $expectFailure 'new-untracked-rust-file' { Assert-Baseline $baseline (Get-StableSnapshot $qi $shared) } 'baseline mismatch'
        Remove-Item -LiteralPath $added
        $resourceBytes = [IO.File]::ReadAllBytes($resource)
        Remove-Item -LiteralPath $resource
        & $expectFailure 'missing-include-resource' { Get-StableSnapshot $qi $shared } 'missing'
        [IO.File]::WriteAllBytes($resource,$resourceBytes)
        & $write $resource 'modified untracked resource'
        & $expectFailure 'modified-untracked-include' { Assert-Baseline $baseline (Get-StableSnapshot $qi $shared) } 'baseline mismatch'
        [IO.File]::WriteAllBytes($resource,$resourceBytes)
        $missingModule = Join-Path $shared 'crates/lyi_vm/src/lib.rs'
        & $write $missingModule "mod missing;`n"
        & $expectFailure 'missing-module-reference' { Get-StableSnapshot $qi $shared } 'Missing or ambiguous Rust module'
        [IO.File]::WriteAllBytes($source,$original)
        $buildScript = Join-Path $shared 'crates/lyi_vm/build.rs'
        & $write $buildScript "fn main() {}`n"
        & $expectFailure 'new-build-script-requires-input-review' { Get-StableSnapshot $qi $shared } 'Build script requires'
        Remove-Item -LiteralPath $buildScript
        & $expectFailure 'between-read-input-drift' { Get-StableSnapshot $qi $shared { & $write $source "pub fn drifted() {}`n" } } 'Input drift'
        [IO.File]::WriteAllBytes($source,$original)
        & $write $source "pub const BAD: &str = include_str!(`"../../../../outside.txt`");`n"
        & $write (Join-Path $fixture 'outside.txt') 'outside declared workspace'
        & $expectFailure 'include-outside-workspace' { Get-StableSnapshot $qi $shared } 'escapes its declared workspace'
        [IO.File]::WriteAllBytes($source,$original)
        & $write $source 'include!(concat!(env!("OUT_DIR"), "/generated.rs"));'
        & $expectFailure 'dynamic-include-fails-closed' { Get-StableSnapshot $qi $shared } 'Dynamic include'
        [IO.File]::WriteAllBytes($source,$original)
        $outside = Join-Path $fixture 'linked-target'; $null = New-Item -ItemType Directory -Path $outside
        $junction = Join-Path $shared 'crates/lyi_vm/src/linked'
        $null = New-Item -ItemType Junction -Path $junction -Target $outside
        & $expectFailure 'reparse-point-rejected' { Get-StableSnapshot $qi $shared } 'Reparse points'
        Remove-Item -LiteralPath $junction -Force; $junction = $null
        $baselineFile = Join-Path $qi 'baseline.json'
        Write-JsonFile $qi $baselineFile $baseline -CreateOnly
        $recordedHash = (Get-FileHash -LiteralPath $baselineFile).Hash
        & $expectFailure 'record-refuses-overwrite' { Write-JsonFile $qi $baselineFile $baseline -CreateOnly } 'already exists'
        if ((Get-FileHash -LiteralPath $baselineFile).Hash -ne $recordedHash) { throw 'Failed record changed its baseline' }
        Assert-Baseline (Get-Content -LiteralPath $baselineFile -Raw | ConvertFrom-Json) (Get-StableSnapshot $qi $shared)
        if ((Get-FileHash -LiteralPath $baselineFile).Hash -ne $recordedHash) { throw 'Verify changed its baseline' }
        $checks.Add(@{name='verify-does-not-refresh-baseline';passed=$true})
        return [ordered]@{schema='qi-shared-inputs-self-test-v1';passed=$checks.Count;failed=0;cases=@($checks);fixture_path=$fixture;fixture_retained=$true}
    } finally {
        if ($junction -and (Test-Path -LiteralPath $junction)) { Remove-Item -LiteralPath $junction -Force }
        # Keep isolated files for inspection. Only the junction itself is removed,
        # never its target; no recursive cleanup follows a reparse point.
    }
}

$ProjectRoot = Get-SafeRoot $ProjectRoot
if (-not $SharedRoot) { $SharedRoot = Join-Path (Split-Path -Parent $ProjectRoot) 'lianyi编程语言' }
$SharedRoot = Get-SafeRoot $SharedRoot
if ($ProjectRoot -eq $SharedRoot -or $ProjectRoot.StartsWith($SharedRoot + '\', [StringComparison]::OrdinalIgnoreCase) -or $SharedRoot.StartsWith($ProjectRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Qi and shared workspaces must be separate roots.' }
$script:cargoExe = (Get-Command $CargoPath -CommandType Application -ErrorAction Stop).Source
$rustcExe = (Get-Command $RustcPath -CommandType Application -ErrorAction Stop).Source
$outputRoot = Join-Path $ProjectRoot 'target/verification/shared-inputs'
$null = Assert-ContainedPath $ProjectRoot $outputRoot -AllowMissing
$null = New-Item -ItemType Directory -Path $outputRoot -Force
$null = Assert-ContainedPath $ProjectRoot $outputRoot
$lockPath = Join-Path $outputRoot 'fingerprint.lock'
$lock = $null
try {
    # FileShare.None fails immediately when another instance holds the lock.
    $lock = [IO.File]::Open($lockPath, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    if ($Mode -eq 'self-test') {
        $result = Invoke-FixtureTests $outputRoot
        Write-JsonFile $ProjectRoot (Join-Path $outputRoot 'self-test-result.json') $result
        $result | ConvertTo-Json -Depth 10
        exit 0
    }
    if (-not [IO.Path]::IsPathRooted($BaselinePath)) { $BaselinePath = Join-Path $ProjectRoot $BaselinePath }
    $BaselinePath = Assert-ContainedPath $ProjectRoot $BaselinePath -AllowMissing
    $snapshot = Get-StableSnapshot $ProjectRoot $SharedRoot
    $rustcVersion = (& $rustcExe --version) -join ''
    if ($LASTEXITCODE -ne 0) { throw 'Could not record Rust compiler identity' }
    $cargoVersion = (& $script:cargoExe --version) -join ''
    if ($LASTEXITCODE -ne 0) { throw 'Could not record Cargo identity' }
    if ($Mode -eq 'record') {
        $snapshot | Add-Member NoteProperty recorded_at_utc ([DateTime]::UtcNow.ToString('o'))
        $snapshot | Add-Member NoteProperty provenance ([ordered]@{
            qi_root=$ProjectRoot;shared_root=$SharedRoot
            qi_git=Get-GitIdentity $ProjectRoot;shared_git=Get-GitIdentity $SharedRoot
            rustc=$rustcVersion;cargo=$cargoVersion;os=[Environment]::OSVersion.VersionString
            process_architecture=[Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()
            metadata_mode='no-deps offline locked; local dependency paths conservatively union all manifest features/targets/dev/build kinds; no build/test invoked'
            inventory_policy='All local dependency Rust files and src resources, declared targets, literal include/path/module references; links, outside paths, dynamic includes, and unreviewed build scripts fail closed.'
            identity_limit='Fingerprints identify source bytes, not immutable snapshots or proof of successful compilation. Cargo.lock does not lock path dependency contents.'
        })
        Write-JsonFile $ProjectRoot $BaselinePath $snapshot -CreateOnly
    } else {
        $null = Assert-ContainedPath $ProjectRoot $BaselinePath
        $baseline = Get-Content -LiteralPath $BaselinePath -Raw | ConvertFrom-Json
        Assert-Baseline $baseline $snapshot
        if ($baseline.provenance.rustc -ne $rustcVersion -or $baseline.provenance.cargo -ne $cargoVersion) { throw 'Toolchain identity differs from the recorded baseline.' }
    }
    $result = [ordered]@{schema='qi-shared-inputs-result-v1';mode=$Mode;ok=$true;file_count=$snapshot.files.Count;shared_file_count=@($snapshot.files | Where-Object group -eq 'shared').Count;sha256=$snapshot.sha256;shared_sha256=$snapshot.shared_sha256;qi_producer_sha256=$snapshot.qi_producer_sha256;baseline=[IO.Path]::GetRelativePath($ProjectRoot,$BaselinePath).Replace('\','/');baseline_refreshed=($Mode -eq 'record');checked_at_utc=[DateTime]::UtcNow.ToString('o')}
    Write-JsonFile $ProjectRoot (Join-Path $outputRoot "$Mode-result.json") $result
    $result | ConvertTo-Json -Depth 10
} finally {
    if ($lock) { $lock.Dispose() }
}
