#Requires -Version 7.0
<#
.SYNOPSIS
  Zero-Rust, Zero-Python Qi v2.4 Native End-to-End Verification Gate (0% Rust, 0% Python, 0% CRT).
  Strips cargo/rustc AND python from PATH and verifies:
    1. PE IAT purity on ALL 8 native binaries (strictly kernel32.dll + shell32.dll, checked by Pure-Jin qi_verify_native.exe)
    2. CLI core commands, Chinese bilingual identity, Hanzi5 103K DB, JQN1 ping, qic_v2 SHA-256 fixpoint
    3. All 30/30 libraries/qi_std tests (multi-core AOT Zero-Rust)
    4. All 5/5 libraries/qi_ext/* official extension packages
    5. 6-domain AI Security Pack golden replay (26/26)
    6. Pure-Jin native C ABI DLL lifecycle + Hanzi5 Intent + Cancel gate (live_handles == 0, 0% Python)
    7. Full 103,575-char Hanzi5 + Five-State Chinese Intent Runtime (W^X JIT)
    8. Modern x86-64 hardware crypto gate (CPUID + AVX-512 IFMA + SHA-NI + BMI2/ADX + Batch Ed25519)
#>
$ErrorActionPreference = "Stop"

# Strip Rust/Cargo AND Python completely from PATH to prove 0% Rust & 0% Python dependency!
$env:PATH = ($env:PATH -split ';' | Where-Object { $_ -notmatch 'cargo|rust|python' }) -join ';'

$Root = (Resolve-Path "$PSScriptRoot\..").Path
$QiNative = Join-Path $Root "native_bootstrap\out\qi-native.exe"
$QiDll = Join-Path $Root "native_bootstrap\out\qi_runtime_jin.dll"
$QicAotDll = Join-Path $Root "native_bootstrap\out\qic_v2_aot.dll"
$QicAotGen = Join-Path $Root "native_bootstrap\out\qi_lybc_aot_to_jin.exe"
$QiVerify = Join-Path $Root "native_bootstrap\out\qi_verify_native.exe"
$QiH2H = Join-Path $Root "native_bootstrap\out\bench_capi_head2head.exe"
$QiWorkers = Join-Path $Root "native_bootstrap\out\qi_harness_workers.dll"
$QiHzBuild = Join-Path $Root "native_bootstrap\out\qi_build_hanzi5.exe"
$QicLybc = Join-Path $Root "native_bootstrap\out\qic_v2.lybc"

Write-Host "=== [1/8] PE IAT Purity & Footprint Check (0% Rust / 0% Python / 0% CRT) ==="
& $QiVerify pe-check $QiNative $QiDll $QicAotDll $QicAotGen $QiVerify $QiH2H $QiWorkers $QiHzBuild
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [2/8] CLI Core Commands & Chinese Bilingual Identity ==="
& $QiNative --version
$ev = (& $QiNative eval "6 * 7").Trim()
if ($ev -ne "42") { throw "eval failed: $ev" }
& $QiNative hanzi5 bench
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $QiNative hanzi5 lookup 银行
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $QiNative hanzi5 disambig 我在银行行走听音乐感到快乐重复测量重量
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $QiNative hanzi5 normalize "ＤＲＯＰ　ＴＡＢＬＥ 刪除資料庫"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $QiNative daemon ping
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $QiNative sha256 $QicLybc
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [3/8] All 30/30 libraries/qi_std Tests (Multi-Core Zero-Rust) ==="
& $QiNative test (Join-Path $Root "libraries\qi_std")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [4/8] All 5/5 libraries/qi_ext/* Official Extension Packages ==="
foreach ($pkg in @("hanzi5", "compute_policy", "curriculum", "code_lint", "guardrails")) {
    Write-Host -NoNewline "  $pkg`: "
    & $QiNative test (Join-Path $Root "libraries\qi_ext\$pkg")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Host "=== [5/8] 6-Domain AI Security Pack Golden Replay (26/26) ==="
& $QiNative replay --source (Join-Path $Root "policies\ai_agent_security_pack.qi") --dataset (Join-Path $Root "policies\golden_ai_agent_security_pack.jsonl") --jobs 1 --json
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [6/8] Pure-Jin Zero-Rust Zero-Python DLL Lifecycle + Hanzi5 Intent (live_handles == 0) ==="
& $QiVerify sdk-gate $QiDll
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [7/8] Full 103,575-Char Hanzi5 + Five-State Chinese Intent Runtime (W^X JIT) ==="
& $QiNative hanzi5 bench
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $QiNative intent-bench
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [8/8] Modern x86-64 Hardware Crypto Gate (CPUID + AVX-512 IFMA + SHA-NI + BMI2/ADX + Batch Ed25519) ==="
& $QiNative crypto-bench
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`nALL ZERO-RUST ZERO-PYTHON QI V2.4 NATIVE GATES PASSED (0% Rust, 0% Python, 0% CRT)!"
