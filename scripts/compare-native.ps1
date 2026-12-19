#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [string]$Candidate = "$PSScriptRoot/../native_bootstrap/out/qi-native.exe",
    [ValidateRange(3,100)][int]$Samples = 7,
    [ValidateRange(1,10000)][int]$Repeats = 1000
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = @((Resolve-Path $Baseline).Path,(Resolve-Path $Candidate).Path)
$dir = Join-Path ([IO.Path]::GetTempPath()) ("qi-compare-" + [guid]::NewGuid())
[IO.Directory]::CreateDirectory($dir) | Out-Null
function Get-Median($Values) {
    $ordered = @($Values | Sort-Object)
    $mid = [int][Math]::Floor($ordered.Count / 2)
    if ($ordered.Count % 2) {return $ordered[$mid]}
    ($ordered[$mid-1] + $ordered[$mid]) / 2
}
function Measure-QiPair($Case,[string[]]$Arguments,[int]$Rows) {
    $values = @([Collections.Generic.List[double]]::new(),[Collections.Generic.List[double]]::new())
    $execution = @([Collections.Generic.List[double]]::new(),[Collections.Generic.List[double]]::new())
    $workers = @([Collections.Generic.List[int]]::new(),[Collections.Generic.List[int]]::new())
    for ($round=0; $round -le $Samples; $round++) {
        foreach ($index in @(($round % 2),(1 - $round % 2))) {
            $timer = [Diagnostics.Stopwatch]::StartNew()
            $message = & $exe[$index] @Arguments
            $timer.Stop()
            if ($LASTEXITCODE) {throw "Failed $Case $($exe[$index]) $message"}
            if ($Rows) {
                $report = $message | ConvertFrom-Json
                if (!$report.ok -or $report.passed -ne $Rows -or $report.failed -ne 0 -or $report.rows -ne $Rows) {throw "Incomplete replay $message"}
                $rate = [Math]::Round($Rows / $timer.Elapsed.TotalSeconds)
                if ($round) {
                    $execution[$index].Add([double]$report.rps)
                    $workers[$index].Add([int]$report.jobs)
                }
            } else {
                if ("$message" -notmatch 'parity_3way=73/73' -or "$message" -notmatch 'avx512_simd=(\d+)M_RPS') {throw "Unexpected PCC result $message"}
                $rate = [double]$Matches[1]
            }
            if ($round) { $values[$index].Add($rate) }
        }
    }
    $before = Get-Median $values[0]
    $after = Get-Median $values[1]
    [pscustomobject]@{
        case=$Case; baseline=$before; candidate=$after
        change_pct=[math]::Round(100 * ($after/$before - 1),1)
        baseline_jobs=$workers[0]; candidate_jobs=$workers[1]
        baseline_exec_rps=$execution[0]; candidate_exec_rps=$execution[1]
        baseline_samples=$values[0]; candidate_samples=$values[1]
    }
}
try {
    $policy = "$root/policies/ai_agent_security_pack.qi"
    $bc = "$dir/policy.lybc"
    & $exe[0] build --no-cache $policy -o $bc | Out-Null
    if ($LASTEXITCODE) {throw 'Baseline policy build failed'}
    $gold = [IO.File]::ReadAllLines("$root/policies/golden_ai_agent_security_pack.jsonl")
    $total = $gold.Count * $Repeats
    $template = $gold[0].Replace('FROM invoices LIMIT 10','FROM invoices WHERE id = ROW_ID LIMIT 10')
    if (!$template.Contains('ROW_ID') -or !$gold[0].Contains('"id":"')) { throw 'Update benchmark templates to match the golden dataset' }
    foreach ($kind in 'batch','unique','distinct') {
        $data = "$dir/$kind.jsonl"
        $writer = [IO.StreamWriter]::new($data,$false,[Text.UTF8Encoding]::new($false))
        try {
            $writer.NewLine = [char]10
            for ($i=0; $i -lt $total; $i++) {
                $row = $gold[$i % $gold.Count]
                if ($kind -eq 'unique') { $row = $row.Replace('"id":"',('"id":"{0:D5}-' -f $i)) }
                if ($kind -eq 'distinct') { $row = $template.Replace('ROW_ID',"$i") }
                $writer.WriteLine($row)
            }
        } finally { $writer.Dispose() }
        foreach ($jobs in 1,4,'auto') {
            Measure-QiPair "$kind jobs=$jobs rows/s" @('replay','--artifact',$bc,'--dataset',$data,'--jobs',"$jobs",'--json') $total
        }
    }
    Measure-QiPair 'transition_task_state SIMD M items/s' @('pcc-bench',"$root/libraries/qi_ext/agent_core/src/lib.qi",'--fn','transition_task_state','--items','8192') 0
} finally {
    if ((Split-Path $dir -Leaf) -match '^qi-compare-[a-f0-9-]{36}$') {Remove-Item -LiteralPath $dir -Recurse -Force}
}
