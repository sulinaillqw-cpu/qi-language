<#
.SYNOPSIS
Packages a clean, self-contained Windows x64 Qi Language enterprise bundle
into `target/release-bundle/` (leaving historical `dist/` untouched), with
a deterministic `SHA256SUMS.txt` manifest and zip archive.
#>
param(
    [string]$Version = "0.6.0",
    [switch]$Offline,
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$UserCargoBin = if ($env:USERPROFILE) { Join-Path $env:USERPROFILE ".cargo\bin" } else { "" }
if ($UserCargoBin -and (Test-Path $UserCargoBin)) {
    $env:PATH = "$UserCargoBin;" + $env:PATH
}
$CargoMode = if ($Offline) { "--offline" } else { "--locked" }

if (-not $SkipBuild) {
    Push-Location $RepoRoot
    try {
        $prevRustflags = $env:RUSTFLAGS
        $env:RUSTFLAGS = "-C target-feature=+crt-static"
        try {
            cargo build --release -j 2 -p qi_cli -p qi_runtime_capi -p qi_runtime_jni -p qi_runtime_napi $CargoMode
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        } finally {
            $env:RUSTFLAGS = $prevRustflags
        }
    } finally {
        Pop-Location
    }
}

$BundleName = "qi-enterprise-$Version-windows-x64"
$OutRoot = Join-Path $RepoRoot "target\release-bundle"
$StageDir = Join-Path $OutRoot $BundleName
$ZipPath = Join-Path $OutRoot "$BundleName.zip"

if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "bin") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "native") | Out-Null

function Copy-RequiredFile([string]$Src, [string]$DstDir) {
    if (-not (Test-Path $Src)) {
        throw "Missing required release artifact: $Src"
    }
    New-Item -ItemType Directory -Force -Path $DstDir | Out-Null
    Copy-Item -Path $Src -Destination $DstDir -Force
}

function Copy-FilteredTree([string]$SrcDir, [string]$DstDir) {
    $excludedDirs = @("bin", "obj", "out", "__pycache__", "node_modules", ".git")
    $srcFull = (Resolve-Path $SrcDir).Path
    Get-ChildItem -Path $srcFull -Recurse -File | ForEach-Object {
        $rel = $_.FullName.Substring($srcFull.Length + 1)
        $segments = $rel.Split([IO.Path]::DirectorySeparatorChar)
        foreach ($seg in $segments[0..([Math]::Max(0, $segments.Length - 2))]) {
            if ($excludedDirs -contains $seg) { return }
        }
        if ($_.Extension -eq ".pyc") { return }
        $target = Join-Path $DstDir $rel
        New-Item -ItemType Directory -Force -Path (Split-Path $target -Parent) | Out-Null
        Copy-Item -Path $_.FullName -Destination $target -Force
    }
}

Copy-RequiredFile (Join-Path $RepoRoot "target\release\qi.exe") (Join-Path $StageDir "bin")
Copy-RequiredFile (Join-Path $RepoRoot "target\release\qi_runtime_capi.dll") (Join-Path $StageDir "native")
Copy-RequiredFile (Join-Path $RepoRoot "target\release\qi_runtime_jni.dll") (Join-Path $StageDir "native")
Copy-RequiredFile (Join-Path $RepoRoot "target\release\qi_runtime_napi.dll") (Join-Path $StageDir "native")
Copy-RequiredFile (Join-Path $RepoRoot "crates\qi_runtime_capi\include\qi_runtime_capi.h") (Join-Path $StageDir "native")

Copy-FilteredTree (Join-Path $RepoRoot "libraries\qi_std") (Join-Path $StageDir "libraries\qi_std")
Copy-FilteredTree (Join-Path $RepoRoot "policies") (Join-Path $StageDir "policies")
Copy-FilteredTree (Join-Path $RepoRoot "sdk") (Join-Path $StageDir "sdk")
Copy-FilteredTree (Join-Path $RepoRoot "examples") (Join-Path $StageDir "examples")
Copy-FilteredTree (Join-Path $RepoRoot "editors\vscode-qi") (Join-Path $StageDir "editors\vscode-qi")

Copy-RequiredFile (Join-Path $RepoRoot "README.md") $StageDir
if (Test-Path (Join-Path $RepoRoot "LICENSE")) {
    Copy-RequiredFile (Join-Path $RepoRoot "LICENSE") $StageDir
}
Copy-RequiredFile (Join-Path $RepoRoot "docs\QUICKSTART.md") (Join-Path $StageDir "docs")
Copy-RequiredFile (Join-Path $RepoRoot "docs\QI_NEXT_STAGE_GOALS_20261207.md") (Join-Path $StageDir "docs")
Copy-RequiredFile (Join-Path $RepoRoot "docs\LANGUAGE_STRATEGY_AND_SELECTION_GUIDE_20261207.md") (Join-Path $StageDir "docs")

# Compute deterministic SHA256SUMS.txt over all staged files (sorted ordinal by relative POSIX path)
$stageFull = (Resolve-Path $StageDir).Path
$files = Get-ChildItem -Path $stageFull -Recurse -File | Sort-Object { $_.FullName.Substring($stageFull.Length + 1).Replace('\', '/') }
$sumLines = [System.Collections.Generic.List[string]]::new()
foreach ($f in $files) {
    $hash = (Get-FileHash -Path $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $relPosix = $f.FullName.Substring($stageFull.Length + 1).Replace('\', '/')
    $sumLines.Add("$hash  $relPosix")
}
$sumsPath = Join-Path $StageDir "SHA256SUMS.txt"
Set-Content -Path $sumsPath -Value ($sumLines -join "`n") -Encoding utf8NoBOM

Compress-Archive -Path $StageDir -DestinationPath $ZipPath -CompressionLevel Optimal
$zipHash = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
$zipSize = (Get-Item $ZipPath).Length

Write-Host "ENTERPRISE_BUNDLE_OK files=$($files.Count) zip=$ZipPath bytes=$zipSize sha256=$zipHash" -ForegroundColor Green
