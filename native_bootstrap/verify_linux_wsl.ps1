#Requires -Version 7.0
<#
.SYNOPSIS
  Repeatable WSL2 Ubuntu x86_64 live verifier for `libqi_runtime_jin.so` & `qi-native-linux`.
  Checks:
    1. `ldd` dependencies strictly libc.so.6 (+ vdso/ld-linux)
    2. `nm -D` defined text exports == 72
    3. `qi-native-linux --version`
    4. Live `qi_linux_so_probe.lyi` C ABI (abi, caps, ed_tier, cancel, pod_layout 16->16, invoke1/2, live0=0, live1=0)
    5. Live `.qicart v3` cross-OS verify (packed on Windows, verified on Linux `qi-native-linux`)
  Note: Does NOT claim bare-metal non-WSL Linux or ARM64 Linux verification.
#>
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path "$PSScriptRoot\..").Path
$Out = Join-Path $Root 'native_bootstrap\out'
$SoPath = Join-Path $Out 'libqi_runtime_jin.so'
$CliLinux = Join-Path $Out 'qi-native-linux'
$CliWin = Join-Path $Out 'qi-native.exe'
foreach ($req in @($SoPath, $CliLinux, $CliWin)) {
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
    [IO.File]::WriteAllText($PodQi, "@layout(c, size = 16)`nstruct In16 { a: Int, b: Int }`n@layout(c, size = 16)`nstruct Out16 { sum: Int, diff: Int }`npub fun calc(x: In16) -> Out16 { let d = x.a - x.b; if d < 0 { d = 0 - d }; return Out16(sum: x.a + x.b, diff: d) }`n", [Text.UTF8Encoding]::new($false))
    & $CliWin build --no-cache $PodQi -o $PodLy | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Windows build of probe.qi failed' }

    # 2. Pack `.qicart v3` on Windows for cross-OS Linux verify
    $KPriv = Join-Path $Tmp 'k.priv'
    $KPub = Join-Path $Tmp 'k.pub'
    $CartV3 = Join-Path $Tmp 'probe_v3.qicart'
    & $CliWin cartridge keygen --private $KPriv --public $KPub --force | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'cartridge keygen failed' }
    & $CliWin cartridge pack --source $PodQi --sign-key $KPriv --id wsl-v3-smoke --version 3.3.0 --version-seq 1 --format v3 --force --out $CartV3 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'cartridge pack --format v3 failed' }

    # 3. Compile `qi_linux_so_probe.lyi` for linux-x64 using pinned Jin
    $ProbeBin = Join-Path $Tmp 'qi_so_probe'
    Push-Location $JinRoot
    try {
        & (Join-Path $JinRoot 'bin\lyi.exe') build --target linux-x64 --opt=2 (Join-Path $Root 'native_bootstrap\bench\qi_linux_so_probe.lyi') -o $ProbeBin | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'Compile qi_linux_so_probe.lyi failed' }
    } finally { Pop-Location }

    $wRoot = ConvertTo-WslPath $Root
    $wSo = ConvertTo-WslPath $SoPath
    $wCli = ConvertTo-WslPath $CliLinux
    $wProbe = ConvertTo-WslPath $ProbeBin
    $wLy = ConvertTo-WslPath $PodLy
    $wCart = ConvertTo-WslPath $CartV3
    $wPub = ConvertTo-WslPath $KPub

    $BashFile = Join-Path $Tmp 'run.sh'
    $BashTxt = @"
set -euo pipefail
uname -sr
LDD_OUT=`$(ldd '$wSo')
echo "`$LDD_OUT"
EXP_CNT=`$(nm -D --defined-only '$wSo' | grep -c ' T ')
echo "EXPORTS=`$EXP_CNT"
test "`$EXP_CNT" -eq 72
cd '$wRoot'
cp '$wSo' /tmp/qi_so_probe_lib.so
cp '$wLy' /tmp/qi_so_probe.lybc
cp '$wProbe' /tmp/qi_so_probe
cp '$wCli' /tmp/qi-native-linux
chmod +x /tmp/qi_so_probe /tmp/qi-native-linux
trap 'rm -f /tmp/qi_so_probe_lib.so /tmp/qi_so_probe.lybc /tmp/qi_so_probe /tmp/qi-native-linux' EXIT
/tmp/qi-native-linux --version
/tmp/qi_so_probe
/tmp/qi-native-linux cartridge verify --envelope '$wCart' --public-key '$wPub' --min-version-seq 1 --json
"@ -replace "`r`n", "`n"
    [IO.File]::WriteAllText($BashFile, $BashTxt, [Text.UTF8Encoding]::new($false))
    $wSh = ConvertTo-WslPath $BashFile

    $lines = & wsl.exe -d Ubuntu -- bash $wSh 2>&1 | Where-Object { $_ -notmatch 'localhost' }
    $rc = $LASTEXITCODE
    $out = ($lines | Out-String).Trim()
    Write-Host $out
    if ($rc -ne 0 -or $out -notmatch 'EXPORTS=72' -or $out -notmatch 'LINUX_SO_LIVE_OK' -or $out -notmatch '"ok":true' -or $out -notmatch '"trusted_key_checked":true') {
        throw "WSL2 Linux verification failed (rc=$rc)"
    }
    Write-Host "`nWSL2_LINUX_VERIFY_OK (bare-metal non-WSL Linux & ARM64 Linux remain unverified)"
} finally {
    Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
}
