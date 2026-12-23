#Requires -Version 7.0
<#
.SYNOPSIS
    License-safe fetcher for open-source Chinese dictionaries feeding Jin/Qi HZ5P2 `.hz5p` side-tables.
    Never modifies `hanzi5_full.hz5` (103,575 hot columns) and writes only into gitignored `target/hz5p-sources/`.

.DESCRIPTION
    Default (MIT only):
      1. pwxcoo/chinese-xinhua (MIT)  - word.json, ci.json, idiom.json, xiehouyu.json
      2. thunlp/THUOCL         (MIT)  - 11 industry domain lexicons (~2.5 MB total)

    Explicit opt-in only (license / size review required):
      -IncludeGplIds      : cjkvi/cjkvi-ids (ids.txt is CHISE-derived / GPLv2; NEVER bundle into closed-source Jin!)
      -IncludeOpenHowNet  : OpenHowNet resources.zip (74.7 MB OSS archive; review bundled third-party terms first)
      -QuickSample        : Skip large word.json/ci.json; fetch only THUOCL + xiehouyu.json + idiom.json
#>
[CmdletBinding()]
param(
    [string]$OutDir = "",
    [switch]$QuickSample,
    [switch]$IncludeGplIds,
    [switch]$IncludeOpenHowNet
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $PSScriptRoot)))
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $root "target/hz5p-sources"
}
[IO.Directory]::CreateDirectory($OutDir) | Out-Null

function Fetch-VerifiedFile([string]$Url, [string]$Dest, [string]$LicenseTag) {
    $parent = Split-Path -Parent $Dest
    [IO.Directory]::CreateDirectory($parent) | Out-Null
    Write-Host "FETCH [$LicenseTag] $Url -> $Dest"
    Invoke-WebRequest -Uri $Url -OutFile $Dest -Headers @{ 'User-Agent' = 'qi-hz5p-fetcher/1.0' } -TimeoutSec 120 -UseBasicParsing
    $fi = Get-Item -LiteralPath $Dest
    $sha = (Get-FileHash -LiteralPath $Dest -Algorithm SHA256).Hash
    Write-Host "  OK bytes=$($fi.Length) sha256=$sha"
    return [pscustomobject]@{
        url     = $Url
        path    = $Dest
        license = $LicenseTag
        bytes   = $fi.Length
        sha256  = $sha
    }
}

$manifest = [System.Collections.Generic.List[object]]::new()

# 1. thunlp/THUOCL (MIT, ~2.5 MB total)
$thuoclFiles = @(
    'THUOCL_IT.txt', 'THUOCL_animal.txt', 'THUOCL_caijing.txt', 'THUOCL_car.txt',
    'THUOCL_chengyu.txt', 'THUOCL_diming.txt', 'THUOCL_food.txt', 'THUOCL_law.txt',
    'THUOCL_lishimingren.txt', 'THUOCL_medical.txt', 'THUOCL_poem.txt'
)
foreach ($f in $thuoclFiles) {
    $url = "https://raw.githubusercontent.com/thunlp/THUOCL/master/data/$f"
    $dest = Join-Path $OutDir "thuocl/$f"
    $manifest.Add((Fetch-VerifiedFile $url $dest 'MIT (thunlp/THUOCL)'))
}

# 2. pwxcoo/chinese-xinhua (MIT)
$xinhuaFiles = if ($QuickSample) {
    @('xiehouyu.json', 'idiom.json')
} else {
    @('xiehouyu.json', 'idiom.json', 'ci.json', 'word.json')
}
foreach ($f in $xinhuaFiles) {
    $url = "https://raw.githubusercontent.com/pwxcoo/chinese-xinhua/master/data/$f"
    $dest = Join-Path $OutDir "chinese-xinhua/$f"
    $manifest.Add((Fetch-VerifiedFile $url $dest 'MIT (pwxcoo/chinese-xinhua)'))
}

# 3. cjkvi/cjkvi-ids (GPLv2 / CHISE — strict opt-in!)
if ($IncludeGplIds) {
    Write-Warning "cjkvi/cjkvi-ids ids.txt is CHISE-derived and README states GPLv2 for repository data. Keep strictly as optional external read-only side-table; DO NOT embed into closed-source Jin binaries!"
    $manifest.Add((Fetch-VerifiedFile `
        'https://raw.githubusercontent.com/cjkvi/cjkvi-ids/master/ids.txt' `
        (Join-Path $OutDir 'cjkvi-ids/ids.txt') `
        'GPLv2/CHISE-OPT-IN (cjkvi/cjkvi-ids)'))
} else {
    Write-Host "SKIP [GPLv2/CHISE] cjkvi/cjkvi-ids (pass -IncludeGplIds for optional external side-table)"
}

# 4. thunlp/OpenHowNet (code MIT; external 74.7 MB resources.zip — strict opt-in!)
if ($IncludeOpenHowNet) {
    Write-Warning "OpenHowNet resources.zip (~74.7 MB) is hosted externally; review bundled data/BabelNet licenses before redistribution."
    $zipDest = Join-Path $OutDir 'openhownet/resources.zip'
    $manifest.Add((Fetch-VerifiedFile `
        'https://thunlp.oss-cn-qingdao.aliyuncs.com/OpenHowNet/resources.zip' `
        $zipDest `
        'MIT-repo/REVIEW-DATA (thunlp/OpenHowNet)'))
    Expand-Archive -LiteralPath $zipDest -DestinationPath (Join-Path $OutDir 'openhownet/extracted') -Force
} else {
    Write-Host "SKIP [74.7 MB OSS] thunlp/OpenHowNet (pass -IncludeOpenHowNet to download & extract)"
}

$manifestPath = Join-Path $OutDir 'SHA256_MANIFEST.json'
$manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $manifestPath -Encoding UTF8
Write-Host "MANIFEST_OK count=$($manifest.Count) path=$manifestPath"
