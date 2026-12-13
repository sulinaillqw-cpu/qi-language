param(
    [switch]$Offline = $true
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$jinRoot = Join-Path (Split-Path -Parent $repoRoot) 'lianyi编程语言'
$lyiExe = Join-Path $jinRoot 'bin\lyi.exe'
$jinStd = Join-Path $jinRoot 'stdlib'

if (-not (Test-Path $lyiExe)) {
    throw "Jin compiler not found at $lyiExe"
}

$stage = Join-Path ([IO.Path]::GetTempPath()) ('jin_tier2_build_' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force -Path $stage | Out-Null

try {
    foreach ($f in @('math.lyi', 'pga3d.lyi', 'spectral_ops.lyi', 'tensor_net.lyi', 'symplectic_lie.lyi', 'ball_linalg.lyi')) {
        Copy-Item (Join-Path $jinStd $f) (Join-Path $stage $f) -Force
    }
    $bridgeSrc = Join-Path $repoRoot 'examples\jin_tier2_math_bridge\jin_tier2_math_bridge.lyi'
    Copy-Item $bridgeSrc (Join-Path $stage 'jin_tier2_math_bridge.lyi') -Force

    $outDll = Join-Path $repoRoot 'target\jin_tier2_math.dll'
    $outHdr = Join-Path $repoRoot 'target\jin_tier2_math.h'
    Remove-Item -Force -ErrorAction SilentlyContinue $outDll, $outHdr

    Write-Host '[1/2] Compiling native Jin v30.1 Tier-2 Math DLL (5 libraries) via lyi.exe library...'
    & $lyiExe header (Join-Path $stage 'jin_tier2_math_bridge.lyi') -o $outHdr
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $lyiExe library (Join-Path $stage 'jin_tier2_math_bridge.lyi') -o $outDll
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $hdrText = Get-Content -Path $outHdr -Raw
    if ($hdrText -notmatch 'JIN_LIBRARY_CONTRACT_SHA256\s+"([0-9a-fA-F]{64})"') {
        throw "Failed to extract JIN_LIBRARY_CONTRACT_SHA256 from $outHdr"
    }
    $expectedSha = $Matches[1]
    Write-Host "      Built $outDll ($((Get-Item $outDll).Length) bytes, sha256=$expectedSha)"

    Write-Host '[2/2] Running live Qi <-> Jin 5 Tier-2 zero-JSON interop & offline SHA-256 replay...'
    $cargoArgs = @('run', '--release', '-j', '2', '-p', 'qi_runtime_capi', '--example', 'verify_jin_tier2_live')
    if ($Offline) { $cargoArgs += '--offline' }
    $cargoArgs += @('--', $outDll, $expectedSha)
    Push-Location $repoRoot
    try {
        & cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally { Pop-Location }
} finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $stage
}
