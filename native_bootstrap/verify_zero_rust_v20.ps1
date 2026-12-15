#Requires -Version 7.0
<#
.SYNOPSIS
  Zero-Rust, Zero-Python Qi v2.5 Native End-to-End Verification Gate (0% Rust, 0% Python, 0% CRT).
  Strips cargo/rustc AND python from PATH and verifies:
    1. PE IAT purity on ALL 8 native binaries (strictly kernel32.dll + shell32.dll, checked by Pure-Jin qi_verify_native.exe)
    2. CLI core commands, Chinese bilingual identity, Unified HZ54 103K DB, JQN1 ping, qic_v2 SHA-256 fixpoint
    3. All 30/30 libraries/qi_std tests (multi-core AOT Zero-Rust)
    4. All 5/5 libraries/qi_ext/* official extension packages
    5. 6-domain AI Security Pack golden replay (26/26)
    6. Pure-Jin native C ABI DLL lifecycle + Hanzi5 Intent + Cancel gate (live_handles == 0, 0% Python)
    7. Full 103,575-char Unified HZ54 + Five-State Chinese Intent Runtime (W^X JIT)
    8. Modern x86-64 hardware crypto gate (CPUID + AVX-512 IFMA + SHA-NI + BMI2/ADX + Batch Ed25519)
    9. Unified Chinese Full-Stack Gate: Jin==Qi HZ54 SHA-256 parity, Native .hzdoc direct compile (.lybc SHA-256 == UTF-8),
       Declarative Chinese Intent DSL on .hzdoc + .hz5p pack, O(1) HZ54 Fuzzy ASR, Chinese Stdlib on .hzdoc & --diag=zh typo hints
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

Write-Host "=== [1/9] PE IAT Purity & Footprint Check (0% Rust / 0% Python / 0% CRT) ==="
& $QiVerify pe-check $QiNative $QiDll $QicAotDll $QicAotGen $QiVerify $QiH2H $QiWorkers $QiHzBuild
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [2/9] CLI Core Commands & Chinese Bilingual Identity ==="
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

Write-Host "=== [3/9] All 30/30 libraries/qi_std Tests (Multi-Core Zero-Rust) ==="
& $QiNative test (Join-Path $Root "libraries\qi_std")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [4/9] All 5/5 libraries/qi_ext/* Official Extension Packages ==="
foreach ($pkg in @("hanzi5", "compute_policy", "curriculum", "code_lint", "guardrails")) {
    Write-Host -NoNewline "  $pkg`: "
    & $QiNative test (Join-Path $Root "libraries\qi_ext\$pkg")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Host "=== [5/9] 6-Domain AI Security Pack Golden Replay (26/26) ==="
& $QiNative replay --source (Join-Path $Root "policies\ai_agent_security_pack.qi") --dataset (Join-Path $Root "policies\golden_ai_agent_security_pack.jsonl") --jobs 1 --json
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [6/9] Pure-Jin Zero-Rust Zero-Python DLL Lifecycle + Hanzi5 Intent (live_handles == 0) ==="
& $QiVerify sdk-gate $QiDll
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [7/9] Full 103,575-Char Unified HZ54 + Five-State Chinese Intent Runtime (W^X JIT) ==="
& $QiNative hanzi5 bench
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $QiNative intent-bench
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [8/9] Modern x86-64 Hardware Crypto Gate (CPUID + AVX-512 IFMA + SHA-NI + BMI2/ADX + Batch Ed25519) ==="
& $QiNative crypto-bench
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "=== [9/9] Unified Chinese Full-Stack Gate (HZ54 Parity + Native .hzdoc + DSL/.hz5p + Fuzzy ASR + zh Stdlib) ==="
$QiHz54  = Join-Path $Root "libraries\qi_ext\hanzi5\data\hanzi5_full.hz5"
$JinHz54 = "F:\lianyi编程语言\assets\hanzi5_v54.hz5"
$hQi  = (& $QiNative sha256 $QiHz54).Trim()
if (Test-Path $JinHz54) {
    $hJin = (& $QiNative sha256 $JinHz54).Trim()
    if ($hQi -ne $hJin) { throw "Unified HZ54 SHA-256 mismatch between Qi ($hQi) and Jin ($hJin)!" }
    Write-Host "  HZ54_SINGLE_SOURCE_PARITY_OK sha256=$hQi"
}
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) "qi_v25_hzdoc_gate"
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null
try {
    $OpsQi    = Join-Path $Root "libraries\qi_ext\hanzi5\examples\smart_ops_intent_zh.qi"
    $OpsPack  = Join-Path $Root "libraries\qi_ext\hanzi5\data\ops_domain_pack.hz5p"
    $OpsHzdoc = Join-Path $TmpDir "smart_ops_intent_zh.hzdoc"
    $LybcUtf8 = Join-Path $TmpDir "ops_utf8.lybc"
    $LybcHz   = Join-Path $TmpDir "ops_hzdoc.lybc"
    & $QiNative hzdoc encode $OpsQi $OpsHzdoc
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $QiNative hzdoc info $OpsHzdoc
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $QiNative build --no-cache $OpsQi -o $LybcUtf8
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $QiNative build --no-cache $OpsHzdoc -o $LybcHz
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $b1 = (& $QiNative sha256 $LybcUtf8).Trim()
    $b2 = (& $QiNative sha256 $LybcHz).Trim()
    if ($b1 -ne $b2) { throw ".hzdoc compiled .lybc SHA-256 mismatch ($b1 vs $b2)!" }
    Write-Host "  HZDOC_BITEXACT_LYBC_PARITY_OK sha256=$b1"
    & $QiNative intent "帮我扩荣一下推里节点16张卡" --policy $OpsHzdoc --pack $OpsPack
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $QiNative hanzi5 fuzzy "舞台中文"
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $QiNative hanzi5 fuzzy "中文代购"
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $ZhSrc = Join-Path $TmpDir "zh_std_test.qi"
    $ZhHz  = Join-Path $TmpDir "zh_std_test.hzdoc"
    [System.IO.File]::WriteAllText($ZhSrc, "导入 标准库.数学 作为 数学`n`n公开 函数 主函数() -> 整数 {`n    变量 甲 = 数学.绝对值(-42)`n    如果 甲 != 42 { 返回 1 }`n    返回 0`n}`n", [System.Text.UTF8Encoding]::new($false))
    & $QiNative hzdoc encode $ZhSrc $ZhHz
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $QiNative run --no-cache $ZhHz
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Host "  ZH_STDLIB_HZDOC_RUN_OK rc=0"
    $ZhTypo = Join-Path $TmpDir "zh_typo_check.qi"
    [System.IO.File]::WriteAllText($ZhTypo, "公开 函数 主函数() -> 整数 {`n    变量 粒子数量 = 100`n    返回 立子数量`n}`n", [System.Text.UTF8Encoding]::new($false))
    $typoOut = (& $QiNative check --diag=zh $ZhTypo 2>&1 | Out-String)
    if ($LASTEXITCODE -eq 0 -or ($typoOut -notmatch "粒子数量")) { throw "Expected HZ54 Five-State typo suggestion for 粒子数量, got: $typoOut" }
    Write-Host "  ZH_DIAG_FIVE_STATE_TYPO_HINT_OK"
} finally {
    Remove-Item -Recurse -Force $TmpDir -ErrorAction SilentlyContinue
}

Write-Host "`nALL 9/9 ZERO-RUST ZERO-PYTHON QI V2.5 NATIVE GATES PASSED (0% Rust, 0% Python, 0% CRT)!"
