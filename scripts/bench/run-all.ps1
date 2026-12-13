param(
    [switch]$Offline = $true
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $repoRoot

$cargoArgs = @()
if ($Offline) { $cargoArgs += "--offline" }

Write-Host "================================================================"
Write-Host "  Qi v1.6.1 Reproducible Benchmark Suite (Dual Methodology)"
Write-Host "  Part A: In-Process Resident (zero spawn / zero cold compile)"
Write-Host "  Part B: CLI End-to-End (includes OS process startup & I/O)"
Write-Host "================================================================"

Write-Host "`n[1/4] Building Release binaries (qi, bench_repro, bench_capi_pod)..."
& cargo build --release -p qi_cli --bin qi @cargoArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`n[2/4] Part A1 — In-Process Resident Core / JIT / POD / AC / DecisionTree / NodeVault:"
& cargo run --release -p qi_host_sdk --example bench_repro @cargoArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`n[3/4] Part A2 — In-Process C ABI POD & Multi-Tenant RCU Registry:"
& cargo run --release -p qi_runtime_capi --example bench_capi_pod @cargoArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`n[4/4] Part B — CLI End-to-End (includes process cold-start):"
$qiExe = Join-Path $repoRoot "target\release\qi.exe"
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("qi_bench_cli_" + [System.Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
try {
    # B1. qi bench scalar JIT (lcg_10k)
    $lcgFile = Join-Path $tmp "lcg_10k.qi"
    Set-Content -Path $lcgFile -Encoding UTF8 -Value @'
pub fun lcg_10k(seed: Int) -> Int {
    let x: Int = seed
    let i: Int = 0
    while i < 10000 {
        x = (x * 1103515245 + 12345) & 2147483647
        i += 1
    }
    return x
}
fun main() { println(lcg_10k(42)) }
'@
    $dsFile = Join-Path $tmp "lcg.jsonl"
    Set-Content -Path $dsFile -Encoding UTF8 -Value '{"id":"c1","function":"lcg_10k","args":[42]}'
    Write-Host "  -> qi bench (lcg_10k, 500 iterations):"
    & $qiExe bench --source $lcgFile --dataset $dsFile --iterations 500 --warmup 20

    # B2a. qi replay 10,010 rows — Official 6-Domain AI Agent Security Pack (precompiled artifact, auto threads)
    $secSrc = Join-Path $repoRoot "policies\ai_agent_security_pack.qi"
    $secGolden = Join-Path $repoRoot "policies\golden_ai_agent_security_pack.jsonl"
    if ((Test-Path $secSrc) -and (Test-Path $secGolden)) {
        $secArt = Join-Path $tmp "ai_sec_pack.lybc"
        & $qiExe build $secSrc --out $secArt | Out-Null
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        $goldenLines = Get-Content -Path $secGolden -Encoding UTF8 | Where-Object { $_.Trim().Length -gt 0 }
        $sec10k = Join-Path $tmp "ai_sec_10k.jsonl"
        $sbSec = [System.Text.StringBuilder]::new(5000000)
        $repeat = [int][math]::Ceiling(10000.0 / $goldenLines.Count)
        $totalRows = $repeat * $goldenLines.Count
        for ($r = 0; $r -lt $repeat; $r++) {
            foreach ($line in $goldenLines) {
                [void]$sbSec.AppendLine($line)
            }
        }
        [System.IO.File]::WriteAllText($sec10k, $sbSec.ToString(), [System.Text.UTF8Encoding]::new($false))
        $swSec = [System.Diagnostics.Stopwatch]::StartNew()
        $secOut = & $qiExe replay --artifact $secArt --dataset $sec10k --jobs auto
        $swSec.Stop()
        if ($LASTEXITCODE -ne 0) { throw "qi replay (6-domain) failed: $secOut" }
        $secRps = [math]::Round($totalRows / $swSec.Elapsed.TotalSeconds, 0)
        Write-Host ("  -> qi replay {0} rows — 6-domain AI Security Pack (--artifact --jobs auto, CLI wall clock): {1:F1} ms ({2} RPS)" -f $totalRows, $swSec.Elapsed.TotalMilliseconds, $secRps)
        foreach ($line in ($secOut | Select-Object -First 2)) { Write-Host "     $line" }
    }

    # B2b. qi replay 10,000 rows — Lightweight string guardrail (precompiled artifact, auto threads)
    $guardFile = Join-Path $tmp "guard.qi"
    $guardArt = Join-Path $tmp "guard.lybc"
    Set-Content -Path $guardFile -Encoding UTF8 -Value @'
pub fun check_req(text: String) -> Int {
    let u: String = text.upper()
    if u.contains("DROP TABLE") || u.contains("UNION SELECT") { return -201 }
    if u.contains("IGNORE PREVIOUS") { return -301 }
    if u.contains("169.254.169.254") { return -403 }
    return 0
}
fun main() {}
'@
    & $qiExe build $guardFile --out $guardArt | Out-Null
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $rowsFile = Join-Path $tmp "rows_10k.jsonl"
    $sb = [System.Text.StringBuilder]::new(900000)
    for ($i = 0; $i -lt 10000; $i++) {
        if ($i % 10 -eq 0) {
            [void]$sb.AppendLine("{`"id`":`"r$i`",`"function`":`"check_req`",`"args`":[`"DROP TABLE orders`"],`"expected`":-201}")
        } else {
            [void]$sb.AppendLine("{`"id`":`"r$i`",`"function`":`"check_req`",`"args`":[`"SELECT id FROM orders LIMIT 5`"],`"expected`":0}")
        }
    }
    [System.IO.File]::WriteAllText($rowsFile, $sb.ToString(), [System.Text.UTF8Encoding]::new($false))
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $gOut = & $qiExe replay --artifact $guardArt --dataset $rowsFile --jobs auto
    $sw.Stop()
    if ($LASTEXITCODE -ne 0) { throw "qi replay (lightweight) failed: $gOut" }
    $rps = [math]::Round(10000.0 / $sw.Elapsed.TotalSeconds, 0)
    Write-Host ("  -> qi replay 10,000 rows — Lightweight Guardrail (--artifact --jobs auto, CLI wall clock): {0:F1} ms ({1} RPS)" -f $sw.Elapsed.TotalMilliseconds, $rps)

    # B3. Pure-Jin Zero-Rust VM (if built)
    $jinExe = Join-Path $repoRoot "native_bootstrap\out\qi-native.exe"
    if (Test-Path $jinExe) {
        $lcgArt = Join-Path $tmp "lcg_10k.lybc"
        & $qiExe build $lcgFile --out $lcgArt | Out-Null
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        Write-Host "  -> Pure-Jin Zero-Rust VM (qi-native.exe bench-lybc lcg_10k 500 42):"
        & $jinExe bench-lybc $lcgArt lcg_10k 500 42
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
} finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $tmp
}
Write-Host "`nBENCH_SUITE_DONE"
