#Requires -Version 7.0
# Shared by the formal golden gate and its isolated policy tests. This file
# never reads source bytes, records baselines, or relaxes the full-source gate.
function Get-CanonicalInputFingerprint([object[]]$Files) {
    if ($Files.Count -eq 0) { throw 'An input manifest must contain files.' }
    $entries = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
    foreach ($entry in $Files) {
        if ($entry.group -cnotin @('qi', 'shared') -or [string]::IsNullOrWhiteSpace($entry.path) -or
            $entry.path -match '[\\\t\r\n]' -or $entry.path.StartsWith('/') -or
            $entry.path -match '(^|/)(\.\.?|)(/|$)' -or [IO.Path]::IsPathRooted($entry.path) -or
            $entry.sha256 -cnotmatch '^[0-9A-F]{64}$' -or [long]$entry.bytes -lt 0) {
            throw 'Malformed input manifest entry.'
        }
        $key = "$($entry.group)/$($entry.path)"
        if ($entries.ContainsKey($key)) { throw "Duplicate input manifest entry: $key" }
        $entries.Add($key, $entry)
    }
    $keys = [Collections.Generic.List[string]]::new()
    foreach ($key in $entries.Keys) { $keys.Add($key) }
    $keys.Sort([StringComparer]::Ordinal)
    $lines = @(
        foreach ($key in $keys) {
            $entry = $entries[$key]
            "$($entry.group)`t$($entry.path)`t$([long]$entry.bytes)`t$($entry.sha256)"
        }
    )
    $bytes = [Text.Encoding]::UTF8.GetBytes(($lines -join "`n") + "`n")
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
}

function Assert-GoldenSourceScope($Initial, $Current, [string]$SealedInitialSha256, [string]$VerifiedCurrentSha256) {
    if ($Initial.schema -cne 'qi-shared-inputs-v1' -or $Current.schema -cne 'qi-shared-inputs-v1') { throw 'Unrecognized input manifest schema.' }
    $initialHash = Get-CanonicalInputFingerprint @($Initial.files)
    $currentHash = Get-CanonicalInputFingerprint @($Current.files)
    if ($initialHash -cne $Initial.sha256 -or $initialHash -cne $SealedInitialSha256) {
        throw 'Initial source manifest does not match the sealed golden producer fingerprint.'
    }
    if ($currentHash -cne $Current.sha256 -or $currentHash -cne $VerifiedCurrentSha256) {
        throw 'Current source manifest does not match the verified approved full-source fingerprint.'
    }
    $before = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
    $after = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
    foreach ($entry in $Initial.files) { $before.Add("$($entry.group)/$($entry.path)", $entry) }
    foreach ($entry in $Current.files) { $after.Add("$($entry.group)/$($entry.path)", $entry) }
    $allKeys = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    foreach ($key in $before.Keys) { $null = $allKeys.Add($key) }
    foreach ($key in $after.Keys) { $null = $allKeys.Add($key) }
    $allowed = [Collections.Generic.List[object]]::new()
    $protected = [Collections.Generic.List[object]]::new()
    foreach ($key in $allKeys) {
        $old = if ($before.ContainsKey($key)) { $before[$key] } else { $null }
        $new = if ($after.ContainsKey($key)) { $after[$key] } else { $null }
        $same = $old -and $new -and $old.sha256 -ceq $new.sha256 -and [long]$old.bytes -eq [long]$new.bytes
        # Only Rust host/test files are exempt from the old producer comparison.
        # game.qi, all manifests, root inputs, CLI, frontend and every shared
        # file remain subject to exact set AND content comparisons.
        $guiHost = $key -cmatch '^qi/crates/qi_gomoku_app/(src|tests)/.+\.rs$'
        if (-not $guiHost) {
            if (-not $same) { throw "Golden producer input set or content differs outside GUI Rust host files: $key" }
            $protected.Add($new)
        } elseif (-not $same) {
            $allowed.Add([ordered]@{
                path=$key
                change=if(-not $old){'added'}elseif(-not $new){'removed'}else{'changed'}
                old_sha256=if($old){$old.sha256}else{$null}
                new_sha256=if($new){$new.sha256}else{$null}
            })
        }
    }
    return [ordered]@{
        initial_full_sha256=$initialHash;current_full_sha256=$currentHash
        protected_input_sha256=Get-CanonicalInputFingerprint @($protected)
        protected_file_count=$protected.Count;gui_host_differences=@($allowed)
        policy='Only qi/crates/qi_gomoku_app/src|tests/**/*.rs may differ from the sealed initial source manifest; all other file sets, lengths and hashes must match.'
    }
}
