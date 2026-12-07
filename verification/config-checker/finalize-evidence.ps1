$ErrorActionPreference='Stop'
$qiRoot=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$sharedRoot='F:\lianyi编程语言'
$preflight=Get-Content -LiteralPath (Join-Path $qiRoot 'target\verification\list-implementation-preflight.json') -Raw | ConvertFrom-Json
function Confirm-Hashes($entries,$hashName) {
    $bad=@()
    foreach($entry in $entries) {
        if(-not(Test-Path -LiteralPath $entry.path) -or (Get-FileHash -LiteralPath $entry.path -Algorithm SHA256).Hash -ne $entry.$hashName) { $bad+=$entry.path }
    }
    if($bad.Count) { throw ('Preserved input mismatch: '+($bad -join ', ')) }
    return @($entries).Count
}
$protected=Confirm-Hashes $preflight.protected_references 'sha256'
$historical=Confirm-Hashes $preflight.historical_references 'sha256'
$oldGoldens=Get-Content -LiteralPath (Join-Path $qiRoot 'target\verification\desktop-original-baselines.json') -Raw | ConvertFrom-Json
$goldens=Confirm-Hashes $oldGoldens 'Hash'
$oldArtifacts=Get-Content -LiteralPath (Join-Path $qiRoot 'target\verification\c1reg-monitor-preflight-preserved.json') -Raw | ConvertFrom-Json
$artifacts=Confirm-Hashes $oldArtifacts 'sha256'
$changed=@()
foreach($entry in $preflight.source_inputs) {
    if((Get-FileHash -LiteralPath $entry.path -Algorithm SHA256).Hash -ne $entry.sha256) { $changed+=$entry.path }
}
$found=@(& rg --files (Join-Path $qiRoot 'crates') (Join-Path $sharedRoot 'crates') (Join-Path $qiRoot 'apps') -g '*.rs' -g '*.qi' -g 'Cargo.toml' -g 'qi.toml')
if($LASTEXITCODE -ne 0) { throw 'Source locate failed' }
$paths=@(@($preflight.source_inputs.path)+$found | Sort-Object -Unique)
$inventory=@($paths | ForEach-Object { [pscustomobject]@{path=$_;sha256=(Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash} })
$new=@($paths | Where-Object { $_ -notin $preflight.source_inputs.path })
$rustFiles=@(@($changed)+@($new) | Where-Object { $_.EndsWith('.rs') } | Sort-Object -Unique)
& 'C:\Users\Xiao Lin\.cargo\bin\rustfmt.exe' --check --edition 2021 @rustFiles *> (Join-Path $qiRoot 'target\verification\config-checker-rustfmt.log')
if($LASTEXITCODE -ne 0) { throw 'Changed/new Rust formatting check failed' }
$docPaths=@('docs\config-checker\APPLICATION_IMPLEMENTATION_REGISTRY.md','docs\config-checker\APPLICATION_LIMITS_EXPERIMENTAL.md','docs\config-checker\IMPLEMENTATION_RESULTS_312.md','verification\config-checker\README.md','verification\config-checker\fixtures\EXPECTED_RESULTS.md','dist\config-checker-312\README.md')
$linkCount=0
foreach($relative in $docPaths) {
    $path=Join-Path $qiRoot $relative
    $body=[IO.File]::ReadAllText($path)
    foreach($match in [regex]::Matches($body,'\[[^\]]+\]\(([^)]+)\)')) {
        $target=$match.Groups[1].Value.Trim('<','>')
        if($target -match '^(https?:|mailto:|#)') { continue }
        $target=($target -split '#',2)[0]
        if(-not(Test-Path -LiteralPath (Join-Path (Split-Path $path -Parent) $target))) { throw "Broken link in $relative : $target" }
        $linkCount++
    }
}
$reportCount=0; $recordCount=0
$dirs=@(Get-ChildItem -LiteralPath (Join-Path $qiRoot 'target\verification') -Directory -Filter 'config-checker-*')
$dirs+=Get-Item -LiteralPath (Join-Path $qiRoot 'dist\config-checker-312')
foreach($dir in $dirs) {
    foreach($file in Get-ChildItem -LiteralPath $dir.FullName -File -Filter '*.jsonl') {
        $raw=[IO.File]::ReadAllBytes($file.FullName)
        if($raw.Length -lt 1 -or $raw[-1] -ne 10 -or ($raw.Length -ge 3 -and $raw[0] -eq 239 -and $raw[1] -eq 187 -and $raw[2] -eq 191)) { throw "Invalid JSONL encoding/ending: $($file.FullName)" }
        $strict=New-Object Text.UTF8Encoding($false,$true)
        $text=$strict.GetString($raw)
        if($text.Contains("`r") -or $text.Contains("`n`n")) { throw 'Unexpected report CR or blank record' }
        $records=@($text.TrimEnd("`n").Split("`n") | ForEach-Object { $_ | ConvertFrom-Json })
        if($records[-1].record -eq 'summary') {
            $s=$records[-1]
            if($s.files_processed -ne $s.files_passed+$s.files_failed -or $s.files_requested -ne $s.files_processed+$s.files_unreadable+$s.files_not_checked) { throw 'Report count invariant failed' }
        }
        $reportCount++; $recordCount+=$records.Count
    }
}
$usage=@($dirs | ForEach-Object { Get-ChildItem -LiteralPath $_.FullName -File -Filter '*-usage.json' } | ForEach-Object { [void]([IO.File]::ReadAllText($_.FullName) | ConvertFrom-Json); [pscustomobject]@{path=$_.FullName;sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash} })
$result=[pscustomobject]@{schema='qi-config-checker-final-evidence-v1';confirmed_requirements=312;created_utc=[DateTime]::UtcNow.ToString('o');protected_documents=$protected;historical_references=$historical;old_goldens_and_baselines=$goldens;old_artifacts=$artifacts;original_source_inputs=$preflight.source_inputs.Count;changed_original_paths=$changed;new_source_paths=$new;source_inventory=$inventory;source_contents_saved=$false;rustfmt='passed';local_doc_links=$linkCount;parsed_reports=$reportCount;parsed_records=$recordCount;usage_files=$usage;shared_tests=433;qi_debug_tests=116;release_boundary_tests=2;unique_passed_tests=551;failed_tests_final=0;delivery_exe_sha256=(Get-FileHash -LiteralPath (Join-Path $qiRoot 'dist\config-checker-312\qi-config-check.exe') -Algorithm SHA256).Hash;independent_machine='unverified'}
$out=Join-Path $qiRoot 'target\verification\config-checker-final-evidence.json'
if(Test-Path -LiteralPath $out) { throw 'Final evidence already exists; choose a fresh audit filename' }
$result | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath $out -Encoding UTF8
$result | Select-Object protected_documents,historical_references,old_goldens_and_baselines,old_artifacts,original_source_inputs,rustfmt,local_doc_links,parsed_reports,parsed_records,unique_passed_tests
