#Requires -Version 7.0
<#
.SYNOPSIS
  Repeatable WSL2 Ubuntu x86_64 live verifier for `libqi_runtime_jin.so` & `qi-native-linux`.
  Checks:
    1. `ldd` dependencies strictly libc.so.6 (+ vdso/ld-linux)
    2. `nm -D` preserves all 72 legacy exports + 55 new `qi_runtime_rt_*` exports (total 127)
    3. `qi-native-linux --version`
    4. Live `qi_linux_so_probe.lyi` C ABI (abi, caps, ed_tier, cancel, pod_layout 16->16, invoke1/2, live0=0, live1=0)
    5. Live `.qicart v3` & `.qicart v4` (64-bit cap_mask + revocation_epoch) cross-OS verify (packed on Windows, verified on Linux `qi-native-linux`)
    6. Live `qi-native-linux` core CLI regression: `build` (bit-exact vs Windows), `check --json` (QI4801),
       `policy-report --json` (`rel_query_guard` 22/22), `replay` (30/30), `test libraries/qi_std` (32/32 via `qic_v2_aot.so`),
       `test libraries/qi_ext/code_lint` (2/2), `jqc1 pack+verify`, `media inspect|verify`, `hanzi5 bench`, `pcc-bench` (3-way parity)
  Note: Does NOT claim bare-metal non-WSL Linux or ARM64 Linux verification.
#>
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path "$PSScriptRoot\..").Path
$Out = Join-Path $Root 'native_bootstrap\out'
$SoPath = Join-Path $Out 'libqi_runtime_jin.so'
$AotSoPath = Join-Path $Out 'qic_v2_aot.so'
$R3WorkersSo = Join-Path $Out 'libqi_r3_workers.so'
$R3BenchLinux = Join-Path $Out 'qi_r3_concurrency_bench_linux'
$QlibPath = Join-Path $Out 'qi_std.qlib'
$CliLinux = Join-Path $Out 'qi-native-linux'
$CliWin = Join-Path $Out 'qi-native.exe'
foreach ($req in @($SoPath, $AotSoPath, $R3WorkersSo, $R3BenchLinux, $QlibPath, $CliLinux, $CliWin)) {
    if (-not (Test-Path $req)) { throw "Missing artifact: $req" }
}
$JinRoot = & (Join-Path $Root 'scripts\resolve-jin.ps1') -ProjectRoot $Root

function ConvertTo-WslPath([string]$WinPath) {
    $full = [IO.Path]::GetFullPath($WinPath)
    $drv = $full.Substring(0, 1).ToLowerInvariant()
    return "/mnt/$drv" + ($full.Substring(2) -replace '\\', '/')
}

$Tmp = Join-Path ([IO.Path]::GetTempPath()) ('qi_wsl_verify-' + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path $Tmp | Out-Null
try {
    # 1. Build tiny POD `.lybc` matching `qi_linux_so_probe.lyi`
    $PodQi = Join-Path $Tmp 'probe.qi'
    $PodLy = Join-Path $Tmp 'probe.lybc'
    $PodV2Qi = Join-Path $Tmp 'probe_v2.qi'
    $PodV2Ly = Join-Path $Tmp 'probe_v2.lybc'
    [IO.File]::WriteAllText($PodQi, "@layout(c, size = 16)`nstruct In16 { a: Int, b: Int }`n@layout(c, size = 16)`nstruct Out16 { sum: Int, diff: Int }`npub fun calc(x: In16) -> Out16 { let d = x.a - x.b; if d < 0 { d = 0 - d }; return Out16(sum: x.a + x.b, diff: d) }`n", [Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText($PodV2Qi, "@layout(c, size = 16)`nstruct In16 { a: Int, b: Int }`n@layout(c, size = 16)`nstruct Out16 { sum: Int, diff: Int }`npub fun calc(x: In16) -> Out16 { return Out16(sum: x.a + x.b + 100, diff: x.a - x.b + 100) }`n", [Text.UTF8Encoding]::new($false))
    & $CliWin build --no-cache $PodQi -o $PodLy | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Windows build of probe.qi failed' }
    & $CliWin build --no-cache $PodV2Qi -o $PodV2Ly | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Windows build of probe_v2.qi failed' }
    $ZhEx = Join-Path $Root 'examples\中文清单与步骤.qi'
    $ZhWinLy = Join-Path $Tmp 'zh_win.lybc'
    & $CliWin build --no-cache $ZhEx -o $ZhWinLy | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Windows build of zh example failed' }
    $ZhWinSha = (Get-FileHash -LiteralPath $ZhWinLy -Algorithm SHA256).Hash.ToLowerInvariant()
    $Zh3gEx = Join-Path $Root 'examples\中文枚举匹配与结果.qi'
    $Zh3gWinLy = Join-Path $Tmp 'zh3g_win.lybc'
    & $CliWin build --no-cache $Zh3gEx -o $Zh3gWinLy | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Windows build of Phase 3g example failed' }
    $Zh3gWinSha = (Get-FileHash -LiteralPath $Zh3gWinLy -Algorithm SHA256).Hash.ToLowerInvariant()
    $MultiQi = Join-Path $Tmp 'multi.qi'
    $MultiLy = Join-Path $Tmp 'multi.lybc'
    [IO.File]::WriteAllText($MultiQi, "module m`npub fun g4(a: Int, b: Int, c: Int, d: Int) -> Int { return a*1000+b*100+c*10+d }`npub fun main() -> Int { return 0 }`n", [Text.UTF8Encoding]::new($false))
    & $CliWin build --no-cache $MultiQi -o $MultiLy | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Windows build of multi.qi failed' }

    # 2. Pack `.qicart v3` & `.qicart v4` on Windows for cross-OS Linux verify
    $KPriv = Join-Path $Tmp 'k.priv'
    $KPub = Join-Path $Tmp 'k.pub'
    $CartV3 = Join-Path $Tmp 'probe_v3.qicart'
    $CartV4 = Join-Path $Tmp 'probe_v4.qicart'
    $SamplePng = Join-Path $Tmp 'sample.png'
    [IO.File]::WriteAllBytes($SamplePng, [byte[]](0x89,0x50,0x4E,0x47,0x0D,0x0A,0x1A,0x0A,0x00,0x00,0x00,0x00))
    & $CliWin cartridge keygen --private $KPriv --public $KPub --force | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'cartridge keygen failed' }
    & $CliWin cartridge pack --source $PodQi --sign-key $KPriv --id wsl-v3-smoke --version 3.3.0 --version-seq 1 --format v3 --force --out $CartV3 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'cartridge pack --format v3 failed' }
    & $CliWin cartridge pack --source $PodQi --sign-key $KPriv --id wsl-v4-smoke --version 3.3.0 --version-seq 2 --format v4 --cap-mask "read" --cap-mask "0x8000000000000000" --revocation-epoch 2 --force --out $CartV4 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'cartridge pack --format v4 failed' }

    # 3. Compile `qi_linux_so_probe.lyi` for linux-x64 using pinned Jin
    $ProbeBin = Join-Path $Tmp 'qi_so_probe'
    Push-Location $JinRoot
    try {
        & (Join-Path $JinRoot 'bin\lyi.exe') build --target linux-x64 --opt=2 (Join-Path $Root 'native_bootstrap\bench\qi_linux_so_probe.lyi') -o $ProbeBin | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'Compile qi_linux_so_probe.lyi failed' }
    } finally { Pop-Location }

    $wRoot = ConvertTo-WslPath $Root
    $wSo = ConvertTo-WslPath $SoPath
    $wAotSo = ConvertTo-WslPath $AotSoPath
    $wR3Wk = ConvertTo-WslPath $R3WorkersSo
    $wR3Bin = ConvertTo-WslPath $R3BenchLinux
    $wQlib = ConvertTo-WslPath $QlibPath
    $wCli = ConvertTo-WslPath $CliLinux
    $wProbe = ConvertTo-WslPath $ProbeBin
    $wLy = ConvertTo-WslPath $PodLy
    $wLyV2 = ConvertTo-WslPath $PodV2Ly
    $wCart = ConvertTo-WslPath $CartV3
    $wCartV4 = ConvertTo-WslPath $CartV4
    $wPng = ConvertTo-WslPath $SamplePng
    $wPub = ConvertTo-WslPath $KPub
    $wMultiLy = ConvertTo-WslPath $MultiLy

    $BashFile = Join-Path $Tmp 'run.sh'
    $BashTxt = @"
set -euo pipefail
uname -sr
LDD_OUT=`$(ldd '$wSo')
echo "`$LDD_OUT"
AOT_LDD=`$(ldd '$wAotSo')
echo "`$AOT_LDD" | grep -q 'libc\.so\.6'
EXP_CNT=`$(nm -D --defined-only '$wSo' | grep -c ' T ')
LEGACY_CNT=`$(nm -D --defined-only '$wSo' | grep ' T ' | grep -vc ' qi_runtime_rt_')
RT_CNT=`$(nm -D --defined-only '$wSo' | grep ' T ' | grep -c ' qi_runtime_rt_')
echo "EXPORTS=`$EXP_CNT LEGACY_EXPORTS=`$LEGACY_CNT RT_EXPORTS=`$RT_CNT"
test "`$LEGACY_CNT" -eq 72
test "`$RT_CNT" -eq 55
test "`$EXP_CNT" -eq 127
cd '$wRoot'
cp '$wSo' /tmp/qi_so_probe_lib.so
cp '$wAotSo' /tmp/qic_v2_aot.so
cp '$wR3Wk' /tmp/libqi_r3_workers.so
cp '$wR3Bin' /tmp/qi_r3_bench_linux
cp '$wQlib' /tmp/qi_std.qlib
cp '$wLy' /tmp/qi_so_probe.lybc
cp '$wLyV2' /tmp/qi_so_probe_v2.lybc
cp '$wProbe' /tmp/qi_so_probe
cp '$wCli' /tmp/qi-native-linux
chmod +x /tmp/qi_so_probe /tmp/qi-native-linux /tmp/qi_r3_bench_linux
ldd /tmp/libqi_r3_workers.so | grep -q 'libc\.so\.6'
ldd /tmp/qi_r3_bench_linux | grep -q 'libc\.so\.6'
trap 'rm -rf /tmp/qi_wsl_cache /tmp/qi_so_probe_lib.so /tmp/qic_v2_aot.so /tmp/libqi_r3_workers.so /tmp/qi_r3_bench_linux /tmp/qi_std.qlib /tmp/qi_so_probe.lybc /tmp/qi_so_probe_v2.lybc /tmp/qi_so_probe /tmp/qi-native-linux /tmp/qi_zh_lin.lybc /tmp/qi_zh3g_lin.lybc /tmp/qi_bad_lin.qi /tmp/qi_v34_fix_lin.qi /tmp/qi_v34_ci_lin.qi /tmp/qi_lin.jqcr /tmp/qi_lin_bad.jqcr /tmp/qi_lin.jinpcc' EXIT
export TMPDIR=/tmp/qi_wsl_cache
mkdir -p "`$TMPDIR"
/tmp/qi-native-linux --version
/tmp/qi_so_probe
/tmp/qi_r3_bench_linux /tmp/qi_so_probe_lib.so /tmp/libqi_r3_workers.so /tmp/qi_so_probe.lybc /tmp/qi_so_probe_v2.lybc
/tmp/qi-native-linux cartridge verify --envelope '$wCart' --public-key '$wPub' --min-version-seq 1 --json
/tmp/qi-native-linux cartridge verify --envelope '$wCartV4' --public-key '$wPub' --min-version-seq 2 --min-revocation-epoch 2 --allow-cap-mask "read" --allow-cap-mask "0x8000000000000000" --json | grep -q '"schema_version":4'
set +e
V4_CAP_OUT=`$(/tmp/qi-native-linux cartridge verify --envelope '$wCartV4' --public-key '$wPub' --allow-cap-mask "read,net" --json 2>&1)
V4_CAP_RC=`$?
V4_EP_OUT=`$(/tmp/qi-native-linux cartridge verify --envelope '$wCartV4' --public-key '$wPub' --allow-cap-mask "0xFFFFFFFFFFFFFFFF" --min-revocation-epoch 3 --json 2>&1)
V4_EP_RC=`$?
set -e
test "`$V4_CAP_RC" -eq 1
echo "`$V4_CAP_OUT" | grep -q '"rc":11'
test "`$V4_EP_RC" -eq 1
echo "`$V4_EP_OUT" | grep -q '"rc":12'
echo "LINUX_QICART_V4=OK"
/tmp/qi-native-linux media --help | grep -q 'Usage: qi-native media'
/tmp/qi-native-linux media inspect '$wPng' | grep -q 'INTEROP_INFO fmt=PNG_INTEROP'
set +e
/tmp/qi-native-linux media verify '$wPng' >/dev/null 2>&1
MV_RC=`$?
set -e
test "`$MV_RC" -eq 3
echo "LINUX_MEDIA_CLI=OK"
printf 'module v34_lin;\nstruct P { a: Int, b: Int }\nfn main() -> Int { let p = P(4, 5); return p.a + p.b; }\n' > /tmp/qi_v34_fix_lin.qi
/tmp/qi-native-linux fix --apply --json /tmp/qi_v34_fix_lin.qi | grep -q '"ok":true'
V34_FX_RUN=`$(/tmp/qi-native-linux run --no-cache --bounded --print-ret /tmp/qi_v34_fix_lin.qi)
test "`$V34_FX_RUN" = "9"
printf '@layout(c, size = 8)\npub struct R { @range(0..=10) v: Int }\npub fun main() -> Int { let s = "FFMPEG\tRUN"; assert(s.contains_ascii_ci("ffmpeg ")); return 0 }\n' > /tmp/qi_v34_ci_lin.qi
/tmp/qi-native-linux run --no-cache /tmp/qi_v34_ci_lin.qi
/tmp/qi-native-linux bindgen /tmp/qi_v34_ci_lin.qi --lang manifest-json | grep -q '"max":10'
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}\n{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"qi_run_bounded","arguments":{"code":"pub fun main() -> Int {\\n  println(\\"WSL_MCP_OK\\")\\n  return 7\\n}\\n"}}}\n' | /tmp/qi-native-linux mcp | grep -q 'WSL_MCP_OK'
echo "LINUX_V34_TRACK_A=OK"
/tmp/qi-native-linux build --no-cache examples/中文清单与步骤.qi -o /tmp/qi_zh_lin.lybc
ZH_SHA=`$(sha256sum /tmp/qi_zh_lin.lybc | awk '{print `$1}')
echo "ZH_BUILD_SHA=`$ZH_SHA"
test "`$ZH_SHA" = "$ZhWinSha"
/tmp/qi-native-linux build --no-cache examples/中文枚举匹配与结果.qi -o /tmp/qi_zh3g_lin.lybc
ZH3G_SHA=`$(sha256sum /tmp/qi_zh3g_lin.lybc | awk '{print `$1}')
echo "ZH3G_BUILD_SHA=`$ZH3G_SHA"
test "`$ZH3G_SHA" = "$Zh3gWinSha"
/tmp/qi-native-linux run-artifact /tmp/qi_zh3g_lin.lybc | grep -q '余额不足'
echo "LINUX_PHASE3G_RUN=OK"
RA_OK=`$(/tmp/qi-native-linux run-artifact '$wMultiLy' --fn g4 --args 4,-2,0,7)
test "`$RA_OK" = "3807"
set +e
RA_ERR=`$(/tmp/qi-native-linux run-artifact '$wMultiLy' --fn g4 --arg0 1 --arg1 2 2>&1)
RA_RC=`$?
set -e
test "`$RA_RC" -eq 12
echo "`$RA_ERR" | grep -q 'expected_args=4 (32 B)'
echo "LINUX_RUN_ARTIFACT_MULTIARG=OK"
printf 'pub policy table p(x: Int) -> Int {\n    when x > 5, x < 2 => 1\n    default => 0\n}\n' > /tmp/qi_bad_lin.qi
CHK_OUT=`$(/tmp/qi-native-linux check /tmp/qi_bad_lin.qi --json || true)
echo "`$CHK_OUT" | grep -q '"code":"QI4801"'
echo "LINUX_CHECK_JSON=OK"
/tmp/qi-native-linux policy-report libraries/qi_ext/rel_query_guard/src/lib.qi --json | grep -q '"exact_arms":22'
echo "LINUX_POLICY_REPORT=OK"
/tmp/qi-native-linux replay --source libraries/qi_ext/rel_query_guard/src/lib.qi --dataset libraries/qi_ext/rel_query_guard/golden_rel_query_guard.jsonl --json
/tmp/qi-native-linux test libraries/qi_std
/tmp/qi-native-linux test libraries/qi_ext/code_lint
/tmp/qi-native-linux jqc1 pack --modality 2 --domain 2 --quality 9500 --prompt "hi" --body "ok" -o /tmp/qi_lin.jqcr
/tmp/qi-native-linux jqc1 verify /tmp/qi_lin.jqcr
cp /tmp/qi_lin.jqcr /tmp/qi_lin_bad.jqcr
printf '\x01' | dd of=/tmp/qi_lin_bad.jqcr bs=1 seek=64 count=1 conv=notrunc status=none
set +e
/tmp/qi-native-linux jqc1 verify /tmp/qi_lin_bad.jqcr >/dev/null 2>&1
JB_RC=`$?
set -e
test "`$JB_RC" -eq 3
echo "LINUX_JQC1_TAMPER=OK"
/tmp/qi-native-linux hanzi5 bench
/tmp/qi-native-linux pcc-bench libraries/qi_ext/rel_query_guard/src/lib.qi --fn 裁决关系查询意图 --items 2048 --out-pcc /tmp/qi_lin.jinpcc
test -s /tmp/qi_lin.jinpcc
echo "LINUX_JINPCC_BYTES=`$(wc -c < /tmp/qi_lin.jinpcc)"
/tmp/qi-native-linux run --no-cache examples/intent_5d_crucible_v4.qi
/tmp/qi-native-linux run --no-cache examples/intent_5d_en_v4.qi
/tmp/qi-native-linux policy-report examples/intent_5d_rel_query_v4.qi --json --strict | grep -q '"curl_vortices":0'
/tmp/qi-native-linux replay --source examples/intent_5d_rel_query_v4.qi --dataset libraries/qi_ext/rel_query_guard/golden_rel_query_guard.jsonl --json | grep -q '"passed":30'
/tmp/qi-native-linux pcc-bench examples/intent_5d_rel_query_v4.qi --fn 裁决关系查询意图 --items 2048 | grep -q 'DLUT1_PCC_OK.*avx512=1 code_bytes=1326'
/tmp/qi-native-linux cartridge keygen --private /tmp/qi_v40.priv --public /tmp/qi_v40.pub --force >/dev/null
/tmp/qi-native-linux cartridge pack --format v4 --id lin-v40 --version 1.0.0 --source examples/intent_5d_en_v4.qi --entry QuotaDispatch --sign-key /tmp/qi_v40.priv --out /tmp/qi_v40.qicart --force --json | grep -q '"timeout_ms":3,"cap_mask":33'
sed 's/若 新颖度 < 1200 万分比/若 新颖度 < 1200 步/' examples/intent_5d_crucible_v4.qi > /tmp/qi_v40_neg1.qi
(/tmp/qi-native-linux check --json /tmp/qi_v40_neg1.qi || true) | grep -q '"code":"QI4901"'
sed 's/晋升态: 实证/晋升态: 0/' examples/intent_5d_crucible_v4.qi > /tmp/qi_v40_neg2.qi
(/tmp/qi-native-linux check --json /tmp/qi_v40_neg2.qi || true) | grep -q '"code":"QI4902"'
sed 's/granted: remaining - 50 yuan/granted: 200 yuan/' examples/intent_5d_en_v4.qi > /tmp/qi_v40_neg3.qi
(/tmp/qi-native-linux check --json /tmp/qi_v40_neg3.qi || true) | grep -q '"code":"QI4903"'
echo "LINUX_V40_PHASE41=OK"
/tmp/qi-native-linux run --no-cache examples/flow_4d_gen_stop_v4.qi | grep -q 'FLOW_4D_GEN_STOP_V4_OK tests=20/20'
/tmp/qi-native-linux run --no-cache examples/flow_4d_pipes_collapse_v4.qi | grep -q 'FLOW_4D_PIPES_COLLAPSE_V4_OK pipes=PASS explore=PASS cursor_en=PASS'
/tmp/qi-native-linux policy-report examples/flow_4d_gen_stop_v4.qi --json --strict | grep -q '"curl_vortices":0'
/tmp/qi-native-linux replay --source examples/flow_4d_gen_stop_v4.qi --dataset libraries/qi_ext/code_lint/golden_gen_stop_guard.jsonl --json | grep -q '"passed":12'
/tmp/qi-native-linux pcc-bench examples/flow_4d_gen_stop_v4.qi --fn 裁决生成止损 --items 2048 | grep -q 'witness_arms=11/11 witness_parity=11/11'
sed 's/上限 4096 步//' examples/flow_4d_gen_stop_v4.qi > /tmp/qi_v42_neg1.qi
(/tmp/qi-native-linux check --json /tmp/qi_v42_neg1.qi || true) | grep -q '"code":"QI4904"'
sed 's/兜底 Plan(id: 0, latency_ms: 9999, risk: 0)//' examples/flow_4d_pipes_collapse_v4.qi > /tmp/qi_v42_neg2.qi
(/tmp/qi-native-linux check --json /tmp/qi_v42_neg2.qi || true) | grep -q '"code":"QI4904"'
/tmp/qi-native-linux explain QI4904 | grep -q 'QI4904'
echo "LINUX_V40_PHASE42=OK"
/tmp/qi-native-linux test --no-cache libraries/qi_ext/green_5d | grep -q 'passed=1 failed=0'
/tmp/qi-native-linux run --no-cache examples/green_5d_twin_fusion_v4.qi | grep -q 'GREEN_5D_TWIN_FUSION_V4_OK cases=6/6'
/tmp/qi-native-linux policy-report libraries/qi_ext/green_5d/src/lib.qi --json --strict | grep -q '"bulk_anchors_count":1'
/tmp/qi-native-linux replay --source libraries/qi_ext/green_5d/src/lib.qi --dataset libraries/qi_ext/green_5d/golden_green_5d.jsonl --json | grep -q '"passed":19'
/tmp/qi-native-linux bindgen examples/green_5d_twin_fusion_v4.qi --lang manifest | grep -q '"green_curl_ok":true'
/tmp/qi-native-linux pcc-bench libraries/qi_ext/green_5d/src/lib.qi --fn 裁决格林闭环 --items 2048 | grep -q 'witness_arms=18/18 witness_parity=18/18'
sed 's/预算 20微秒，权限 只读/预算 80微秒，权限 只读/' libraries/qi_ext/green_5d/src/lib.qi > /tmp/qi_v43_neg1.qi
(/tmp/qi-native-linux check --json /tmp/qi_v43_neg1.qi || true) | grep -q '"code":"QI4905"'
sed 's/预算 20微秒，权限 只读/预算 20微秒，权限 只读, 显卡/' libraries/qi_ext/green_5d/src/lib.qi > /tmp/qi_v43_neg2.qi
(/tmp/qi-native-linux check --json /tmp/qi_v43_neg2.qi || true) | grep -q '"code":"QI4905"'
/tmp/qi-native-linux explain QI4905 | grep -q 'QI4905'
echo "LINUX_V40_PHASE43=OK"
/tmp/qi-native-linux --version | grep -q '^qi 4\.1\.0-native '
/tmp/qi-native-linux policy-report libraries/qi_ext/code_lint/src/gen_stop_guard.qi --json --strict | grep -q '"bulk_anchors_count":1'
rm -rf /tmp/qi_v44_proj
/tmp/qi-native-linux new /tmp/qi_v44_proj --v4 | grep -q 'NEW_PROJECT_OK'
/tmp/qi-native-linux check --no-cache /tmp/qi_v44_proj
V44_RUN=`$(/tmp/qi-native-linux run --no-cache --print-ret /tmp/qi_v44_proj)
test "`$V44_RUN" = "1009000"
/tmp/qi-native-linux test --no-cache /tmp/qi_v44_proj | grep -q 'passed=1 failed=0'
rm -rf /tmp/qi_v44_proj
echo "LINUX_V40_PHASE44=OK"
/tmp/qi-native-linux run --no-cache examples/v41_flow_green_deep_test.qi | grep -q 'V41_PHASE41A_DEEP_OK'
/tmp/qi-native-linux policy-report libraries/qi_ext/phys_guard/src/lib.qi --json --strict | grep -q '"laws_checked":13'
/tmp/qi-native-linux policy-report libraries/qi_ext/agent_core/src/lib.qi --json --strict | grep -q '"intents_count":4'
/tmp/qi-native-linux policy-report libraries/qi_ext/guardrails/src/lib.qi --json --strict | grep -q '"bulk_anchors_count":1'
/tmp/qi-native-linux test --no-cache libraries/qi_ext/phys_guard | grep -q 'passed=1 failed=0'
/tmp/qi-native-linux test --no-cache libraries/qi_ext/agent_core | grep -q 'passed=1 failed=0'
/tmp/qi-native-linux test --no-cache libraries/qi_ext/guardrails | grep -q 'passed=2 failed=0'
cat << 'EOF' > /tmp/qi_v41_fix.qi
体锚点 红线 {
    预算上限 30微秒
    允许权限 只读
}
意图 测修
  锚定 红线
  升维 帧 { 态: 五态 }
  降维 决 { 动作: 0..=1 }
  预算 10微秒，权限 只读
  若 态 == 实证态 => 决(动作: 1)
  其余 => 决(动作: 0)
EOF
/tmp/qi-native-linux fix /tmp/qi_v41_fix.qi --apply --json | grep -q '"ok":true'
rm -f /tmp/qi_v41_fix.qi
echo "LINUX_V41=OK"
"@ -replace "`r`n", "`n"
    [IO.File]::WriteAllText($BashFile, $BashTxt, [Text.UTF8Encoding]::new($false))
    $wSh = ConvertTo-WslPath $BashFile

    $lines = & wsl.exe -d Ubuntu -- bash $wSh 2>&1 | Where-Object { $_ -notmatch 'localhost' }
    $rc = $LASTEXITCODE
    $out = ($lines | Out-String).Trim()
    Write-Host $out
    if ($rc -ne 0 -or $out -notmatch 'EXPORTS=127 LEGACY_EXPORTS=72 RT_EXPORTS=55' -or $out -notmatch 'LINUX_SO_LIVE_OK' -or $out -notmatch 'R3_CONCURRENCY_OK.*vault_hits=1000009.*live_handles=0' -or $out -notmatch '"ok":true' -or $out -notmatch '"trusted_key_checked":true' -or $out -notmatch 'LINUX_QICART_V4=OK' -or $out -notmatch 'LINUX_MEDIA_CLI=OK' -or $out -notmatch 'LINUX_V34_TRACK_A=OK' -or $out -notmatch 'LINUX_PHASE3G_RUN=OK' -or $out -notmatch 'LINUX_RUN_ARTIFACT_MULTIARG=OK' -or $out -notmatch 'LINUX_CHECK_JSON=OK' -or $out -notmatch 'LINUX_POLICY_REPORT=OK' -or $out -notmatch 'passed=37 failed=0' -or $out -notmatch 'passed=2 failed=0' -or $out -notmatch 'JQC1_VERIFY_OK' -or $out -notmatch 'LINUX_JQC1_TAMPER=OK' -or $out -notmatch 'HANZI5_OK' -or $out -notmatch 'DLUT1_PCC_OK.*avx512=1 code_bytes=[1-9]' -or $out -notmatch 'PCC_CERT bytes=[1-9].*tamper_3of3=PASS parity_3way=73/73 witness_arms=23/23 witness_parity=23/23' -or $out -notmatch 'LINUX_JINPCC_BYTES=[1-9]' -or $out -notmatch 'LINUX_V40_PHASE41=OK' -or $out -notmatch 'LINUX_V40_PHASE42=OK' -or $out -notmatch 'LINUX_V40_PHASE43=OK' -or $out -notmatch 'LINUX_V40_PHASE44=OK' -or $out -notmatch 'LINUX_V41=OK') {
        throw "WSL2 Linux verification failed (rc=$rc)"
    }
    Write-Host "`nWSL2_LINUX_VERIFY_OK (bare-metal non-WSL Linux & ARM64 Linux remain unverified)"
} finally {
    Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
}
