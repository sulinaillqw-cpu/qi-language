<#
.SYNOPSIS
    One-line zero-dependency installer for Qi (鳍) on Windows x64.
.DESCRIPTION
    Downloads the official zero-dependency Qi enterprise bundle from GitHub Releases,
    verifies its SHA-256 integrity against SHA256SUMS.txt, extracts it to
    $env:LOCALAPPDATA\Qi, and adds bin\ to the current user PATH.
.EXAMPLE
    irm https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.ps1 | iex
.EXAMPLE
    .\install.ps1 -Version 0.6.0 -InstallDir "$env:LOCALAPPDATA\Qi"
#>
[CmdletBinding()]
param(
    [string]$Version = $env:QI_VERSION,
    [string]$InstallDir = $(if ($env:QI_INSTALL_DIR) { $env:QI_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "Qi" }),
    [string]$Repo = $(if ($env:QI_REPO) { $env:QI_REPO } else { "sulinaillqw-cpu/qi-language" }),
    [switch]$NoModifyPath
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

if (-not [Environment]::Is64BitOperatingSystem) {
    throw "Qi Windows installer requires a 64-bit (x64) Windows OS."
}

$headers = @{ "User-Agent" = "qi-installer/0.7" }

if ([string]::IsNullOrWhiteSpace($Version) -or $Version -eq "latest") {
    Write-Host "Resolving latest Qi release from https://github.com/$Repo ..."
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -Headers $headers
    $tag = [string]$release.tag_name
    if ([string]::IsNullOrWhiteSpace($tag)) {
        throw "Could not determine latest release tag from GitHub API."
    }
} else {
    $tag = if ($Version.StartsWith("v")) { $Version } else { "v$Version" }
}

$cleanVersion = $tag.TrimStart("v")
$bundleName = "qi-enterprise-$cleanVersion-windows-x64"
$archiveName = "$bundleName.zip"
$baseUrl = "https://github.com/$Repo/releases/download/$tag"
$archiveUrl = "$baseUrl/$archiveName"
$sumsUrl = "$baseUrl/SHA256SUMS.txt"

$tmpDir = Join-Path ([IO.Path]::GetTempPath()) ("qi-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null

try {
    $archivePath = Join-Path $tmpDir $archiveName
    $sumsPath = Join-Path $tmpDir "SHA256SUMS.txt"

    Write-Host "Downloading $archiveName ($tag)..."
    Invoke-WebRequest -Uri $archiveUrl -OutFile $archivePath -Headers $headers -UseBasicParsing
    Write-Host "Downloading SHA256SUMS.txt..."
    Invoke-WebRequest -Uri $sumsUrl -OutFile $sumsPath -Headers $headers -UseBasicParsing

    $expectedHash = $null
    foreach ($line in Get-Content -LiteralPath $sumsPath) {
        if ($line -match '^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$') {
            $name = $Matches[2].Trim()
            if ($name -eq $archiveName) {
                $expectedHash = $Matches[1].ToLowerInvariant()
                break
            }
        }
    }
    if (-not $expectedHash) {
        throw "Checksum entry for '$archiveName' was not found in SHA256SUMS.txt. Aborting install."
    }

    $actualHash = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "SHA-256 verification FAILED for $archiveName! Expected $expectedHash, got $actualHash."
    }
    Write-Host "SHA-256 verified: $actualHash"

    $extractDir = Join-Path $tmpDir "extract"
    Expand-Archive -LiteralPath $archivePath -DestinationPath $extractDir -Force

    $sourceRoot = Join-Path $extractDir $bundleName
    if (-not (Test-Path -LiteralPath (Join-Path $sourceRoot "bin\qi.exe"))) {
        throw "Archive layout unexpected: missing $bundleName\bin\qi.exe"
    }

    if (Test-Path -LiteralPath $InstallDir) {
        Remove-Item -LiteralPath $InstallDir -Recurse -Force
    }
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    Copy-Item -Path (Join-Path $sourceRoot "*") -Destination $InstallDir -Recurse -Force

    $binDir = Join-Path $InstallDir "bin"
    $qiExe = Join-Path $binDir "qi.exe"

    if (-not $NoModifyPath) {
        $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
        $entries = @()
        if ($userPath) {
            $entries = $userPath -split ';' | Where-Object { $_ -and $_.Trim() -ne "" }
        }
        $alreadyInPath = $entries | Where-Object { $_.TrimEnd('\') -ieq $binDir.TrimEnd('\') }
        if (-not $alreadyInPath) {
            $newUserPath = (@($binDir) + $entries) -join ';'
            [Environment]::SetEnvironmentVariable("Path", $newUserPath, "User")
            Write-Host "Added '$binDir' to your User PATH."
        }
        if (-not (($env:PATH -split ';') | Where-Object { $_.TrimEnd('\') -ieq $binDir.TrimEnd('\') })) {
            $env:PATH = "$binDir;$env:PATH"
        }
    }

    $verOutput = & $qiExe --version
    Write-Host ""
    Write-Host "Qi (鳍) installed successfully!"
    Write-Host "  Version : $verOutput"
    Write-Host "  Binary  : $qiExe"
    Write-Host "  Home    : $InstallDir"
    Write-Host ""
    Write-Host "Quick start:"
    Write-Host "  qi repl                     # Start interactive REPL"
    Write-Host "  qi spec --ai --json         # Print machine-readable AI spec card"
    Write-Host "  qi eval 'println(1 + 2)'    # Run an inline snippet"
    Write-Host ""
    Write-Host "Open a new terminal if 'qi' is not yet recognized in existing shells."
} finally {
    if (Test-Path -LiteralPath $tmpDir) {
        Remove-Item -LiteralPath $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
