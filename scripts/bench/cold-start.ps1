param(
    [string]$QiBin = "",
    [int]$Runs = 7
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if ([string]::IsNullOrWhiteSpace($QiBin)) {
    $QiBin = Join-Path $repoRoot 'target\release\qi.exe'
}
$qiNative = Join-Path $repoRoot 'native_bootstrap\out\qi-native.exe'
$tmp = Join-Path ([IO.Path]::GetTempPath()) ('qi_coldstart_v19_' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$cacheDir = Join-Path $tmp 'qi_cache'
$daemonState = Join-Path $tmp 'daemon.json'
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
New-Item -ItemType Directory -Force -Path $cacheDir | Out-Null

function Measure-Proc {
    param(
        [string]$Label,
        [string]$Exe,
        [string[]]$ArgsList,
        [string]$WorkDir = $repoRoot,
        [int]$Count = $Runs,
        [hashtable]$ExtraEnv = @{},
        [switch]$ClearCacheBeforeEach,
        [string[]]$CleanupPaths = @()
    )
    $times = @()
    for ($i = 0; $i -lt $Count; $i++) {
        if ($ClearCacheBeforeEach) {
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $cacheDir
            New-Item -ItemType Directory -Force -Path $cacheDir | Out-Null
        }
        foreach ($cp in $CleanupPaths) {
            Remove-Item -Force -ErrorAction SilentlyContinue $cp
        }
        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $Exe
        foreach ($a in $ArgsList) { [void]$psi.ArgumentList.Add($a) }
        $psi.WorkingDirectory = $WorkDir
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.CreateNoWindow = $true
        $psi.Environment['QI_CACHE_DIR'] = $cacheDir
        foreach ($k in $ExtraEnv.Keys) {
            $psi.Environment[$k] = $ExtraEnv[$k]
        }
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $p = [System.Diagnostics.Process]::Start($psi)
        $errTask = $p.StandardError.ReadToEndAsync()
        $out = $p.StandardOutput.ReadToEnd()
        $err = $errTask.GetAwaiter().GetResult()
        $p.WaitForExit()
        $sw.Stop()
        if ($p.ExitCode -ne 0) {
            throw "Command failed ($Label) exit=$($p.ExitCode): $err $out"
        }
        $times += $sw.Elapsed.TotalMilliseconds
    }
    $first = $times[0]
    $sorted = $times | Sort-Object
    $med = $sorted[[int][Math]::Floor($sorted.Count / 2)]
    $min = $sorted[0]
    $max = $sorted[$sorted.Count - 1]
    Write-Host ("{0,-58} | first={1,6:F1} ms | med={2,6:F1} ms | min={3,6:F1} ms | max={4,6:F1} ms" -f $Label, $first, $med, $min, $max)
}

try {
    $qiSize = (Get-Item $QiBin).Length
    $verStr = (& $QiBin --version).Trim()
    Write-Host "=== Qi Real OS-Process Cold-Start / Cache / Daemon Benchmark ($Runs runs each) ==="
    Write-Host "Binary : $verStr"
    Write-Host ("qi.exe size: {0:N0} bytes ({1:F2} MiB)" -f $qiSize, ($qiSize / 1MB))
    if (Test-Path $qiNative) {
        $qnSize = (Get-Item $qiNative).Length
        Write-Host ("qi-native.exe (0% Rust pure Jin) size: {0:N0} bytes ({1:F1} KiB)" -f $qnSize, ($qnSize / 1KB))
    }
    Write-Host ""

    # Prepare fixtures identical to v1.8.0 baseline
    $helloQi = Join-Path $tmp 'hello.qi'
    Set-Content -Path $helloQi -Encoding UTF8 -Value "fun main() { println(1 + 2) }`n"

    $decQi = Join-Path $tmp 'dec.qi'
    Set-Content -Path $decQi -Encoding UTF8 -Value "import qi_std.decimal as dec`nfun main() { let a = dec.Decimal(mantissa: 10, scale: 2)`nlet b = dec.Decimal(mantissa: 20, scale: 2)`nmatch dec.add(a, b) { dec.DecimalResult::Ok(d) => { println(d.mantissa) }`ndec.DecimalResult::Err(e) => { println(e) } } }`n"

    $mathQi = Join-Path $tmp 'math_only.qi'
    Set-Content -Path $mathQi -Encoding UTF8 -Value "import qi_std.math as m`nfun main() { let d = m.route_math_op(m.MathWorkloadFrame(workload_kind: 8, payload_bytes: 64, dim: 3, rank: 0, edge_density_permille: 0, device: 0, precision_mode: 0, flags: 0))`nprintln(d.engine_id) }`n"

    $lcgQi = Join-Path $tmp 'lcg.qi'
    Set-Content -Path $lcgQi -Encoding UTF8 -Value "pub fun lcg(seed: Int) -> Int { let x = seed`nlet i = 0`nwhile i < 10000 { x = (x * 1103515245 + 12345) & 2147483647`ni += 1 }`nreturn x }`nfun main() { println(lcg(42)) }`n"

    Push-Location $tmp
    try { & $QiBin new demo_guard --template guardrail | Out-Null } finally { Pop-Location }
    $guardDir = Join-Path $tmp 'demo_guard'

    # Precompile .lybc (both default DCE and --no-dce for size proof) and .qiaot
    $helloLybc = Join-Path $tmp 'hello.lybc'
    $decLybc = Join-Path $tmp 'dec.lybc'
    $decNoDceLybc = Join-Path $tmp 'dec_nodce.lybc'
    $secLybc = Join-Path $tmp 'ai_sec.lybc'
    $secNoDceLybc = Join-Path $tmp 'ai_sec_nodce.lybc'
    $lcgLybc = Join-Path $tmp 'lcg.lybc'
    $lcgAot = Join-Path $tmp 'lcg.qiaot'
    & $QiBin build $helloQi --out $helloLybc | Out-Null
    & $QiBin build $decQi --out $decLybc | Out-Null
    & $QiBin build $decQi --no-dce --out $decNoDceLybc | Out-Null
    & $QiBin build (Join-Path $repoRoot 'policies\ai_agent_security_pack.qi') --out $secLybc | Out-Null
    & $QiBin build (Join-Path $repoRoot 'policies\ai_agent_security_pack.qi') --no-dce --out $secNoDceLybc | Out-Null
    & $QiBin build $lcgQi --out $lcgLybc | Out-Null
    & $QiBin build --native $lcgQi --out $lcgAot | Out-Null

    Write-Host ("  Artifact sizes (DCE ON)  : hello={0:N0} B | dec={1:N0} B | ai_sec={2:N0} B | lcg.qiaot={3:N0} B" -f `
        (Get-Item $helloLybc).Length, (Get-Item $decLybc).Length, (Get-Item $secLybc).Length, (Get-Item $lcgAot).Length)
    Write-Host ("  Artifact sizes (--no-dce): dec={0:N0} B | ai_sec={1:N0} B" -f `
        (Get-Item $decNoDceLybc).Length, (Get-Item $secNoDceLybc).Length)
    Write-Host ""

    Write-Host "--- Part 1: Process Spawn Floor & Pure Cold (--no-cache) vs Default (.qi-cache) ---"
    Measure-Proc '1. qi --version (OS spawn + PE load floor)' $QiBin @('--version')
    if (Test-Path $qiNative) {
        Measure-Proc '1b. qi-native.exe bench-lybc 1x (0% Rust Jin!)' $qiNative @('bench-lybc', $lcgLybc, 'lcg', '1', '42')
    }
    Measure-Proc '2. qi eval "1 + 2" (inline eval)' $QiBin @('eval', '1 + 2')
    Measure-Proc '3. qi run hello.qi (0 qi_std imports)' $QiBin @('run', $helloQi)

    Measure-Proc '4a. qi run dec.qi (COLD --no-cache)' $QiBin @('run', '--no-cache', $decQi)
    Measure-Proc '4b. qi run dec.qi (DEFAULT .qi-cache)' $QiBin @('run', $decQi)

    Measure-Proc '5a. qi run math_only.qi (COLD --no-cache)' $QiBin @('run', '--no-cache', $mathQi)
    Measure-Proc '5b. qi run math_only.qi (DEFAULT .qi-cache)' $QiBin @('run', $mathQi)

    Measure-Proc '6a. qi run guardrail project (COLD --no-cache)' $QiBin @('run', '--no-cache') $guardDir
    Measure-Proc '6b. qi run guardrail project (DEFAULT .qi-cache)' $QiBin @('run') $guardDir

    Measure-Proc '7a. qi run ai_agent_security_pack (COLD --no-cache)' $QiBin @('run', '--no-cache', 'policies/ai_agent_security_pack.qi')
    Measure-Proc '7b. qi run ai_agent_security_pack (DEFAULT .qi-cache)' $QiBin @('run', 'policies/ai_agent_security_pack.qi')

    Write-Host ""
    Write-Host "--- Part 2: Precompiled Artifact, Native AOT, Check, Build, Audit, Replay, Test ---"
    Measure-Proc '8. qi run-artifact hello.lybc (precompiled)' $QiBin @('run-artifact', $helloLybc)
    Measure-Proc '9. qi run-artifact dec.lybc (precompiled+DCE)' $QiBin @('run-artifact', $decLybc)
    Measure-Proc '10. qi run-artifact ai_sec.lybc (6-domain+DCE)' $QiBin @('run-artifact', $secLybc)
    Measure-Proc '11. qi run-native lcg.qiaot (Native AOT)' $QiBin @('run-native', $lcgAot, '--function', 'lcg', '--arg', '42')

    Measure-Proc '12. qi check --json hello.qi (0 std)' $QiBin @('check', '--json', $helloQi)
    Measure-Proc '13. qi check --json dec.qi (with qi_std)' $QiBin @('check', '--json', $decQi)
    Measure-Proc '14. qi check --json ai_agent_security_pack.qi' $QiBin @('check', '--json', 'policies/ai_agent_security_pack.qi')
    $dec2Out = Join-Path $tmp 'dec2.lybc'
    $dec2Id = Join-Path $tmp 'dec2.qi.json'
    Measure-Proc '15. qi build dec.qi -> .lybc (DCE ON)' $QiBin @('build', $decQi, '--out', $dec2Out) $repoRoot $Runs @{} -CleanupPaths @($dec2Out, $dec2Id)
    Measure-Proc '16. qi audit ai_agent_security_pack.qi' $QiBin @('audit', 'policies/ai_agent_security_pack.qi', '--dataset', 'policies/golden_ai_agent_security_pack.jsonl') $repoRoot 3

    Measure-Proc '17a. qi replay 26 golden (--source COLD --no-cache)' $QiBin @('replay', '--no-cache', '--source', 'policies/ai_agent_security_pack.qi', '--dataset', 'policies/golden_ai_agent_security_pack.jsonl') $repoRoot 5
    Measure-Proc '17b. qi replay 26 golden (--source DEFAULT .qi-cache)' $QiBin @('replay', '--source', 'policies/ai_agent_security_pack.qi', '--dataset', 'policies/golden_ai_agent_security_pack.jsonl') $repoRoot 5
    Measure-Proc '18. qi replay 26 golden (--artifact cold)' $QiBin @('replay', '--artifact', $secLybc, '--dataset', 'policies/golden_ai_agent_security_pack.jsonl') $repoRoot 5

    Measure-Proc '19a. qi test libraries/qi_std (COLD --no-cache)' $QiBin @('test', '--no-cache') (Join-Path $repoRoot 'libraries\qi_std') 3
    Measure-Proc '19b. qi test libraries/qi_std (DEFAULT .qi-cache)' $QiBin @('test') (Join-Path $repoRoot 'libraries\qi_std') 3

    Write-Host ""
    Write-Host "--- Part 3: Opt-In Warm Worker (`qi daemon`, idle=300s default) ---"
    $daemonEnv = @{ 'QI_DAEMON_STATE' = $daemonState; 'QI_CACHE_DIR' = $cacheDir }
    $psiStart = [System.Diagnostics.ProcessStartInfo]::new()
    $psiStart.FileName = $QiBin
    foreach ($a in @('daemon', 'start', '--idle-secs', '60')) { [void]$psiStart.ArgumentList.Add($a) }
    $psiStart.WorkingDirectory = $repoRoot
    $psiStart.UseShellExecute = $false
    $psiStart.RedirectStandardOutput = $true
    $psiStart.RedirectStandardError = $true
    $psiStart.CreateNoWindow = $true
    $psiStart.Environment['QI_DAEMON_STATE'] = $daemonState
    $psiStart.Environment['QI_CACHE_DIR'] = $cacheDir
    $ps = [System.Diagnostics.Process]::Start($psiStart)
    $startOut = $ps.StandardOutput.ReadToEnd()
    $startErr = $ps.StandardError.ReadToEnd()
    $ps.WaitForExit()
    if ($ps.ExitCode -ne 0) { throw "daemon start failed: $startErr $startOut" }
    Write-Host "  $($startOut.Trim())"
    try {
        Measure-Proc '20a. qi --daemon run dec.qi (CLI->daemon)' $QiBin @('--daemon', 'run', $decQi) $repoRoot 5 $daemonEnv
        Measure-Proc '20b. qi --daemon run ai_sec_pack (CLI->daemon)' $QiBin @('--daemon', 'run', 'policies/ai_agent_security_pack.qi') $repoRoot 5 $daemonEnv
        Measure-Proc '20c. qi --daemon test qi_std (29 files)' $QiBin @('--daemon', 'test') (Join-Path $repoRoot 'libraries\qi_std') 3 $daemonEnv

        # Direct TCP protocol roundtrip (zero CLI process spawn, like LSP/IDE/CI client)
        if (Get-Command python -ErrorAction SilentlyContinue) {
            python -c @"
import json, socket, time, statistics
state = json.loads(open(r'$daemonState', encoding='utf-8').read())
port, token = int(state['port']), state['token']
def rpc(cwd, args):
    t0 = time.perf_counter()
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    s.connect(('127.0.0.1', port))
    req = json.dumps({'cmd': 'dispatch', 'token': token, 'cwd': cwd, 'args': args}) + '\n'
    s.sendall(req.encode('utf-8'))
    data = b''
    while not data.endswith(b'\n'):
        chunk = s.recv(65536)
        if not chunk:
            break
        data += chunk
    s.close()
    dt = (time.perf_counter() - t0) * 1000.0
    resp = json.loads(data.decode('utf-8'))
    assert resp.get('ok') is True, resp
    return dt
for label, cwd, args in [
    ('21a. daemon TCP direct: run dec.qi', r'$repoRoot', ['run', r'$decQi']),
    ('21b. daemon TCP direct: run ai_agent_security_pack.qi', r'$repoRoot', ['run', 'policies/ai_agent_security_pack.qi']),
    ('21c. daemon TCP direct: check --json dec.qi', r'$repoRoot', ['check', '--json', r'$decQi']),
    ('21d. daemon TCP direct: test qi_std (29 files)', r'$repoRoot\libraries\qi_std', ['test']),
]:
    _ = rpc(cwd, args) # warm
    ts = [rpc(cwd, args) for _ in range(11 if 'test' not in label else 5)]
    print(f'{label:<58} | first={ts[0]:6.2f} ms | med={statistics.median(ts):6.2f} ms | min={min(ts):6.2f} ms | max={max(ts):6.2f} ms')
"@
        }
    } finally {
        $psiStop = [System.Diagnostics.ProcessStartInfo]::new()
        $psiStop.FileName = $QiBin
        foreach ($a in @('daemon', 'stop')) { [void]$psiStop.ArgumentList.Add($a) }
        $psiStop.UseShellExecute = $false
        $psiStop.CreateNoWindow = $true
        $psiStop.Environment['QI_DAEMON_STATE'] = $daemonState
        $pstop = [System.Diagnostics.Process]::Start($psiStop)
        $pstop.WaitForExit()
    }

    Write-Host ""
    Write-Host "--- Part 4: Neutral Peer Baselines (Same Machine) ---"
    if (Get-Command python -ErrorAction SilentlyContinue) {
        Measure-Proc 'Ref: python -c "print(1+2)"' 'python' @('-c', 'print(1+2)')
    }
    if (Get-Command node -ErrorAction SilentlyContinue) {
        Measure-Proc 'Ref: node -e "console.log(1+2)"' 'node' @('-e', 'console.log(1+2)')
    }
} finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $tmp
}
