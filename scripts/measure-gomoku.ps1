#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$RustcPath = 'rustc',
    [string]$BaselinePath = 'verification/shared-inputs/baseline-desktop-verified.json'
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$projectRoot = [IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$outputBase = Join-Path $projectRoot 'target/verification/gomoku-budget'
$outputRoot = Join-Path $outputBase ('run-' + [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffZ') + '-' + [Guid]::NewGuid().ToString('N'))
$source = Join-Path $projectRoot 'verification/gomoku-budget/measure.rs'
$rules = Join-Path $projectRoot 'crates/qi_gomoku_app/src/game.qi'
$dependencies = Join-Path $projectRoot 'target/debug/deps'
$rustc = (Get-Command $RustcPath -CommandType Application -ErrorAction Stop).Source
function Assert-LocalPlainPath([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    if ($full -ne $projectRoot -and -not $full.StartsWith($projectRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Measurement path is outside the Qi project'
    }
    $cursor = $full
    while ($true) {
        if (Test-Path -LiteralPath $cursor) {
            $item = Get-Item -LiteralPath $cursor -Force
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "Measurement refuses reparse path: $cursor" }
        }
        if ($cursor -eq $projectRoot) { break }
        $cursor = [IO.Path]::GetDirectoryName($cursor)
        if ([string]::IsNullOrEmpty($cursor)) { throw 'Measurement path has no project ancestor' }
    }
}
$inputVerifier = Join-Path $projectRoot 'scripts/shared-inputs.ps1'
foreach ($path in @($outputRoot, $source, $rules, $dependencies, $inputVerifier)) { Assert-LocalPlainPath $path }
& $inputVerifier verify -ProjectRoot $projectRoot -BaselinePath $BaselinePath
if ($LASTEXITCODE -ne 0) { throw 'Shared/producer input verification failed before measurement' }
$null = New-Item -ItemType Directory -Path $outputRoot
$inputPaths = @($source, $rules)
$externs = @()
foreach ($crate in @('qi_frontend','lyi_bytecode','lyi_diagnostics','lyi_vm','lyi_hir','lyi_stdlib')) {
    $matches = @(Get-ChildItem -LiteralPath $dependencies -Filter "lib$crate-*.rlib" -File)
    if ($matches.Count -ne 1) { throw "Expected one current $crate rlib; build the Qi workspace first and resolve ambiguous inputs." }
    Assert-LocalPlainPath $matches[0].FullName
    $inputPaths += $matches[0].FullName
    if ($crate -notin @('lyi_hir','lyi_stdlib')) { $externs += @('--extern', "$crate=$($matches[0].FullName)") }
}
function Input-Hashes {
    @($inputPaths | ForEach-Object { Get-FileHash -LiteralPath $_ -Algorithm SHA256 | Select-Object Path,Hash })
}
$before = Input-Hashes
$referencePath = Join-Path $projectRoot 'verification/gomoku-budget/measurement-inputs.json'
Assert-LocalPlainPath $referencePath
$reference = Get-Content -LiteralPath $referencePath -Raw | ConvertFrom-Json
foreach ($current in $before) {
    $name = [IO.Path]::GetFileName($current.Path)
    $expected = @($reference.input_hashes | Where-Object { [IO.Path]::GetFileName($_.Path) -eq $name })
    if ($expected.Count -ne 1 -or $expected[0].Hash -ne $current.Hash) {
        throw "Measurement producer/input differs from the recorded baseline: $name. Rebuild and review the new input identity before recording new measurements."
    }
}
$executable = Join-Path $outputRoot 'measure.exe'
Assert-LocalPlainPath $executable
& $rustc --edition=2021 -O $source -L "dependency=$dependencies" @externs -o $executable
if ($LASTEXITCODE -ne 0) { throw "Measurement tool compile failed: $LASTEXITCODE" }
$resultPath = Join-Path $outputRoot 'results.json'
Assert-LocalPlainPath $resultPath
& $executable $rules $resultPath
if ($LASTEXITCODE -ne 0) { throw "Measurement failed: $LASTEXITCODE" }
$after = Input-Hashes
if (Compare-Object $before $after -Property Path,Hash) { throw 'Measurement inputs changed during execution' }
& $inputVerifier verify -ProjectRoot $projectRoot -BaselinePath $BaselinePath
if ($LASTEXITCODE -ne 0) { throw 'Shared/producer input verification failed after measurement' }
$result = Get-Content -LiteralPath $resultPath -Raw | ConvertFrom-Json
$provenance = [ordered]@{
    schema='qi-gomoku-budget-inputs-v1'
    rustc=((& $rustc --version) -join "`n")
    library_profile='existing Qi debug dependency rlibs; measurement harness optimized'
    input_hashes=$before
    inputs_unchanged=$true
    recorded_inputs_matched=$true
    result_sha256=(Get-FileHash -LiteralPath $resultPath -Algorithm SHA256).Hash
}
$provenancePath = Join-Path $outputRoot 'provenance.json'
Assert-LocalPlainPath $provenancePath
$provenance | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $provenancePath -Encoding utf8NoBOM
[pscustomobject]@{case_count=$result.case_count;functions=$result.functions;all_checked=$result.all_results_and_boundaries_checked;result_path=$resultPath} | ConvertTo-Json -Depth 5
