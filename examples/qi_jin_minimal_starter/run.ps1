#Requires -Version 7.0
$ErrorActionPreference = "Stop"

$StarterDir = $PSScriptRoot
$RepoRoot   = (Resolve-Path "$StarterDir\..\..").Path
$QiNative   = Join-Path $RepoRoot "native_bootstrap\out\qi-native.exe"
$JinRoot    = & (Join-Path $RepoRoot "scripts\resolve-jin.ps1") -ProjectRoot $RepoRoot -JinRoot $env:JIN_ROOT
$LyiExe     = Join-Path $JinRoot "bin\lyi.exe"

$Work = Join-Path ([System.IO.Path]::GetTempPath()) ("qi_jin_starter-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path $Work | Out-Null

try {
    $PolicyQi = Join-Path $StarterDir "policy.qi"
    $HostLyi  = Join-Path $Work "host.lyi"
    $Bridge   = Join-Path $Work "policy_bridge.lyi"
    $Manifest = Join-Path $Work "policy.manifest.json"
    $Priv     = Join-Path $Work "policy.priv"
    $Pub      = Join-Path $Work "policy.pub"
    $Cart     = Join-Path $Work "policy.qicart"
    $HostExe  = Join-Path $Work "host.exe"

    Write-Host "[1/5] Run Qi self-tests (Result/?, String.upper, Set<String>, interface dispatch)..."
    & $QiNative run --no-cache $PolicyQi
    if ($LASTEXITCODE -ne 0) { throw "policy.qi self-test failed ($LASTEXITCODE)" }

    Write-Host "[2/5] Pack & verify Ed25519 .qicart v3 cartridge..."
    & $QiNative cartridge keygen --private $Priv --public $Pub --force | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "cartridge keygen failed" }
    & $QiNative cartridge pack --source $PolicyQi --sign-key $Priv --id starter-policy --version 1.0.0 --version-seq 1 --format v3 --force --out $Cart | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "cartridge pack failed" }
    & $QiNative cartridge verify --envelope $Cart --public-key $Pub --min-version-seq 1 --json
    if ($LASTEXITCODE -ne 0) { throw "cartridge verify failed" }

    Write-Host "[3/5] Emit Jin bridge & qi.manifest/1..."
    & $QiNative bindgen $PolicyQi --lang jin-bridge -o $Bridge
    if ($LASTEXITCODE -ne 0) { throw "bindgen jin-bridge failed" }
    & $QiNative bindgen $PolicyQi --lang manifest-json --policy-version "starter-1.0" -o $Manifest
    if ($LASTEXITCODE -ne 0) { throw "bindgen manifest-json failed" }

    Write-Host "[4/5] Verify DLUT1 + per-arm witness parity..."
    $pccOut = (& $QiNative pcc-bench $PolicyQi --fn decide_request --items 8192 2>&1 | Out-String)
    Write-Host $pccOut.TrimEnd()
    if ($LASTEXITCODE -ne 0 -or $pccOut -notmatch "DLUT1_PCC_OK" -or $pccOut -notmatch "witness_arms=4/4") {
        throw "pcc-bench witness check failed!"
    }

    Write-Host "[5/5] Compile & run Jin 0.58.0 strict-unsafe host..."
    Copy-Item (Join-Path $StarterDir "host.lyi") $HostLyi -Force
    Push-Location $JinRoot
    try {
        & $LyiExe build --opt=2 $HostLyi -o $HostExe
        if ($LASTEXITCODE -ne 0) { throw "Jin host compile failed ($LASTEXITCODE)" }
    } finally {
        Pop-Location
    }
    Push-Location $Work
    try {
        & $HostExe
        if ($LASTEXITCODE -ne 0) { throw "Jin host run failed ($LASTEXITCODE)" }
    } finally {
        Pop-Location
    }
    Write-Host "STARTER_E2E_OK"
} finally {
    Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
}
