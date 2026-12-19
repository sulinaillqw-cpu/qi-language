#Requires -Version 7.0
# Optional Windows measurement host. Time DLL calls and whole CLI processes independently of the internal kernel counters.
param(
    [string]$Bin = "$PSScriptRoot/../native_bootstrap/out",
    [ValidateRange(3,51)][int]$Samples = 9
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$Bin = (Resolve-Path $Bin).Path
$cli = "$Bin/qi-native.exe"
$source = "$root/native_bootstrap/bench/latency.qi"
$art = Join-Path ([IO.Path]::GetTempPath()) ("qi-timing-" + [guid]::NewGuid() + ".lybc")
function Measure-CommandSeries($Name, $Pattern, [string[]]$Arguments) {
    $series = for ($i=0; $i -le $Samples; $i++) {
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $output = & $cli @Arguments
        $clock.Stop()
        if ($LASTEXITCODE -or "$output" -notmatch $Pattern) {throw "Unexpected result $Name $output"}
        if ($i) { [pscustomobject]@{wall_ms=$clock.Elapsed.TotalMilliseconds; output="$output"} }
    }
    [pscustomobject]@{name=$Name; samples=$series}
}
Push-Location $root
try {
    & $cli build --no-cache $source -o $art | Out-Null
    if ($LASTEXITCODE) {throw 'Qi build failed'}
    if (!('QiTiming' -as [type])) {
        Add-Type -Path "$PSScriptRoot/QiTiming.cs" -CompilerOptions '/unsafe','/optimize'
    }
    $measurements = [QiTiming]::Run("$Bin/qi_runtime_jin.dll", $art, $Samples)
    $commands = @(
        Measure-CommandSeries 'artifact' '^50$' @('run-artifact',$art)
        Measure-CommandSeries 'source' '^50$' @('run','--no-cache',$source)
        Measure-CommandSeries 'jit' 'mode=WX_JIT .*last_val=50' @('bench',$art,'--fn','shipping','--iters','2000000','--arg0','42')
        Measure-CommandSeries 'vm' 'mode=PURE_VM .*last_val=50' @('bench',$art,'--fn','shipping','--iters','200000','--arg0','42','--vm')
        Measure-CommandSeries 'hanzi' 'encoded=65536 .*q1_hits=8192 .*q2_hits=8192 .*sha256_ok=1' @('hanzi5','bench')
        Measure-CommandSeries 'intent' 'cases=6/6' @('intent-bench')
        Measure-CommandSeries 'policy' 'tamper_3of3=PASS parity_3way=73/73' @('pcc-bench',"$root/libraries/qi_ext/agent_core/src/lib.qi",'--fn','transition_task_state','--items','8192')
    )
    [pscustomobject]@{
        dll=(Get-FileHash "$Bin/qi_runtime_jin.dll").Hash
        cli=(Get-FileHash $cli).Hash
        clock_hz=[Diagnostics.Stopwatch]::Frequency
        native=$measurements
        commands=$commands
    }
} finally {
    Pop-Location
    if (Test-Path $art) { Remove-Item -LiteralPath $art -Force }
}
