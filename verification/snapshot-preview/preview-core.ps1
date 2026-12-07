# Internal read-only inventory seam; the supported CLI fixes both real roots.
# Fixture tests call this seam with their isolated roots, never via a CLI bypass.
Set-StrictMode -Version Latest
$script:previewUtf8 = [Text.UTF8Encoding]::new($false, $true)
$script:previewGitExe = (Get-Command git -CommandType Application -ErrorAction Stop).Source
$script:previewMaxBytes = 16MB

function Assert-PreviewContainedPath([string]$Root, [string]$Path, [switch]$AllowMissing) {
    $rootPath = [IO.Path]::GetFullPath($Root).TrimEnd('\', '/')
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
    if ($full -ne $rootPath -and -not $full.StartsWith($rootPath + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'Path escapes its declared preview boundary.' }
    $cursor = $full
    while ($cursor) {
        if (Test-Path -LiteralPath $cursor) {
            if (((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Reparse paths are excluded from preview.' }
        } elseif (-not $AllowMissing) { throw 'A preview input is missing.' }
        $parent = [IO.Path]::GetDirectoryName($cursor)
        if ($parent -eq $cursor) { break }
        $cursor = $parent
    }
    return $full
}

function Assert-PreviewRelativePath([string]$Path) {
    if (-not $Path -or $Path -match '[\x00-\x1F\x7F:\\]' -or $Path.StartsWith('/') -or [IO.Path]::IsPathRooted($Path)) { throw 'Invalid relative preview path.' }
    foreach ($part in $Path.Split('/')) {
        if (-not $part -or $part -in @('.', '..') -or $part -match '[ .]$|[<>"|?*]' -or $part -match '^(?i:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|$)') { throw 'Unsafe Windows path component.' }
    }
    return $Path
}

function Get-PreviewPathPolicy([string]$RelativePath, [bool]$IsDirectory) {
    $parts = $RelativePath.Split('/')
    $name = $parts[-1]
    if ($parts[0] -eq '.git') { return 'git-database-not-source' }
    if ($parts -contains 'target' -or $parts -contains 'node_modules' -or $parts -contains '__pycache__' -or $RelativePath -match '^(?i:bootstrap/out)(?:/|$)') { return 'build-or-cache' }
    if ($parts -contains '.codexfa' -or $parts -contains '.codex-sidecar' -or $parts -contains '.venv') { return 'session-or-environment' }
    if ($name -ieq 'EXECUTION_BRIEF.en.md') { return 'same-session-execution-contract' }
    if ($parts -match '^(?i:\.ssh|\.gnupg|\.aws|\.azure|secrets?|credentials?)$' -or $name -match '^(?i:\.env(?:\..*)?|\.npmrc|\.netrc|_netrc|credentials(?:\..*)?|tokens?(?:\..*)?|secrets?(?:\..*)?|id_rsa|id_ed25519)$' -or $name -match '\.(?i:pem|key|p12|pfx|kdbx)$') { return 'secret-path' }
    if (-not $IsDirectory -and $name -match '\.(?i:exe|dll|pdb|obj|rlib|rmeta|log|tmp|bak|zip|7z|tar|gz)$') { return 'generated-output-or-archive' }
    return ''
}

function Get-PreviewContentPolicy([byte[]]$Bytes, [string]$RelativePath) {
    $keys = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $text = $null
    try {
        if ([Array]::IndexOf[byte]($Bytes, 0) -ge 0) { throw 'Binary content requires an explicit resource policy.' }
        $text = $script:previewUtf8.GetString($Bytes)
    } catch {
        if ([IO.Path]::GetExtension($RelativePath) -notmatch '^\.(?i:png|jpg|jpeg|gif|ico|lybc)$') { return [ordered]@{reason='unknown-binary-review';keys=@();absolute_references=@()} }
        $text = [Text.Encoding]::Latin1.GetString($Bytes)
    }
    if ($text -match '-----BEGIN (?:[A-Z ]+ )?PRIVATE KEY-----') { $null = $keys.Add('PRIVATE_KEY') }
    if ($text -match '\bAKIA[A-Z0-9]{16}\b') { $null = $keys.Add('AWS_ACCESS_KEY_ID') }
    if ($text -match '\b(?:sk-[A-Za-z0-9_-]{24,}|gh[pousr]_[A-Za-z0-9]{24,})\b') { $null = $keys.Add('TOKEN_FORMAT') }
    if ($text -match '(?i)\b[a-z][a-z0-9+.-]{1,15}://[^\s/:@]+:[^\s/@]+@') { $null = $keys.Add('CREDENTIAL_URL') }
    $pattern = '(?im)^\s*(?:(?:export|const|let|var)\s+)?["'']?(?<key>[A-Za-z_][A-Za-z0-9_.-]*)(?:["''])?\s*(?::[A-Za-z0-9_<>\[\]&? ]{1,32})?\s*[:=]\s*(?<value>[^\r\n]+)'
    foreach ($match in [regex]::Matches($text, $pattern)) {
        $key = $match.Groups['key'].Value
        if ($key -match '(?i)(?:^|[_.-])(?:password|passwd|secret|token|api_?key|access_?key|private_?key|client_?secret|credential)(?:$|[_.-])') {
            $value = $match.Groups['value'].Value.Trim()
            if ($value -notmatch '^(?:["'']{2}|null|None|false|#.*)?\s*[,;]?\s*$') { $null = $keys.Add($key) }
        }
    }
    # JSON may put several quoted properties on one line.
    foreach ($match in [regex]::Matches($text, '["''](?<key>[A-Za-z_][A-Za-z0-9_.-]*)["'']\s*:\s*(?<value>[^,}\r\n]+)')) {
        $key = $match.Groups['key'].Value
        if ($key -match '(?i)(?:^|[_.-])(?:password|passwd|secret|token|api_?key|access_?key|private_?key|client_?secret|credential)(?:$|[_.-])' -and $match.Groups['value'].Value.Trim() -notmatch '^(?:["'']{2}|null|false)\s*$') { $null = $keys.Add($key) }
    }
    if ($keys.Count) { return [ordered]@{reason='secret-content-key-or-format';keys=@($keys | Sort-Object);absolute_references=@()} }
    # Report locations and categories only, never absolute path text from content.
    $references = @()
    if ($text -match '(?i)(?:[A-Z]:[\\/]|\\\\[A-Za-z0-9])') { $references = @('literal-absolute-path-review') }
    return [ordered]@{reason='';keys=@();absolute_references=$references}
}

function Get-PreviewHash([byte[]]$Bytes) { return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)) }

function Read-PreviewFileBytes([string]$Path) {
    $stream = [IO.FileStream]::new($Path,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete)
    $memory = [IO.MemoryStream]::new()
    try {
        $buffer = [byte[]]::new(65536)
        while (($read = $stream.Read($buffer,0,$buffer.Length)) -gt 0) {
            if ($memory.Length + $read -gt $script:previewMaxBytes) { throw 'A source grew past the preview size limit.' }
            $memory.Write($buffer,0,$read)
        }
        return ,$memory.ToArray()
    } finally { $stream.Dispose(); $memory.Dispose() }
}

function Write-LocalPreviewReport([string]$ProjectRoot, [string]$Path, [string]$Json) {
    $reportRoot = Join-Path $ProjectRoot 'target/verification'
    $candidate = if ([IO.Path]::IsPathRooted($Path)) { $Path } else { Join-Path $ProjectRoot $Path }
    $reportPath = Assert-PreviewContainedPath $reportRoot $candidate -AllowMissing
    if ([IO.Path]::GetExtension($reportPath) -ne '.json') { throw 'Preview reports must use a new JSON file.' }
    $null = Assert-PreviewContainedPath $reportRoot (Split-Path -Parent $reportPath)
    $stream = [IO.FileStream]::new($reportPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try { $bytes = [Text.UTF8Encoding]::new($false).GetBytes($Json + [char]10); $stream.Write($bytes,0,$bytes.Length) } finally { $stream.Dispose() }
}

function Invoke-PreviewGit([string]$Root, [string[]]$Arguments, [switch]$AllowFailure) {
    $psi = [Diagnostics.ProcessStartInfo]::new($script:previewGitExe)
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    foreach ($key in @($psi.Environment.Keys)) { if ($key -like 'GIT_*') { $null = $psi.Environment.Remove($key) } }
    $psi.Environment['GIT_CONFIG_NOSYSTEM'] = '1'
    $psi.Environment['GIT_CONFIG_SYSTEM'] = 'NUL'
    $psi.Environment['GIT_CONFIG_GLOBAL'] = 'NUL'
    $psi.Environment['GIT_OPTIONAL_LOCKS'] = '0'
    $psi.Environment['GIT_NO_LAZY_FETCH'] = '1'
    foreach ($arg in @('--no-optional-locks',('--git-dir=' + (Join-Path $Root '.git')),('--work-tree=' + $Root),'-c','core.fsmonitor=false','-c','core.untrackedCache=false','-c','core.attributesFile=NUL','-c','core.excludesFile=NUL','-c','status.renames=true') + $Arguments) { $psi.ArgumentList.Add($arg) }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $psi
    $memory = [IO.MemoryStream]::new()
    try {
        $null = $process.Start()
        $copyTask = $process.StandardOutput.BaseStream.CopyToAsync($memory)
        $errorTask = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(15000)) { $process.Kill($true); throw 'Git preview query exceeded its time limit.' }
        $null = $copyTask.GetAwaiter().GetResult()
        $null = $errorTask.GetAwaiter().GetResult()
        if ($memory.Length -gt 64MB) { throw 'Git preview query exceeded its size limit.' }
        if ($process.ExitCode -ne 0 -and -not $AllowFailure) { throw 'Git metadata query failed; native output was suppressed.' }
        return @{bytes=$memory.ToArray();exit_code=$process.ExitCode}
    } finally { $memory.Dispose(); $process.Dispose() }
}

function Test-PreviewGitBoundary([string]$Root) {
    $gitRoot = Join-Path $Root '.git'
    if (-not (Test-Path -LiteralPath $gitRoot -PathType Container)) { return 'missing-or-external-gitdir' }
    if (((Get-Item -LiteralPath $gitRoot -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { return 'git-metadata-reparse' }
    foreach ($relative in @('commondir','gitdir','config.worktree','objects/info/alternates','objects/info/http-alternates')) { if (Test-Path -LiteralPath (Join-Path $gitRoot $relative)) { return 'external-or-special-git-layout' } }
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($gitRoot)
    $count = 0
    while ($pending.Count) {
        $directory = $pending.Pop()
        $null = Assert-PreviewContainedPath $Root $directory
        foreach ($item in Get-ChildItem -LiteralPath $directory -Force) {
            $count++
            if ($count -gt 200000) { return 'git-metadata-inventory-limit' }
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { return 'git-metadata-reparse' }
            if ($item.PSIsContainer) { $pending.Push($item.FullName) }
        }
    }
    $config = Invoke-PreviewGit $Root @('config','--local','--no-includes','--name-only','--list')
    $names = $script:previewUtf8.GetString($config.bytes) -split '\r?\n'
    if (@($names | Where-Object { $_ -match '^(?i:include\.|includeif\.|extensions\.|core\.worktree$|filter\.)' }).Count) { return 'git-config-external-or-filter-policy' }
    return ''
}

function Get-PreviewGitState([string]$Root) {
    $problem = Test-PreviewGitBoundary $Root
    if ($problem) { return @{available=$false;gap=$problem;head='';branch='';status=@{};index=@()} }
    $head = Invoke-PreviewGit $Root @('rev-parse','--verify','HEAD') -AllowFailure
    $branch = Invoke-PreviewGit $Root @('symbolic-ref','--short','-q','HEAD') -AllowFailure
    $raw = Invoke-PreviewGit $Root @('status','--porcelain=v1','-z','--untracked-files=all','--renames')
    $records = $script:previewUtf8.GetString($raw.bytes).Split([char]0)
    $status = @{}
    for ($i = 0; $i -lt $records.Count; $i++) {
        $record = $records[$i]
        if (-not $record) { continue }
        if ($record.Length -lt 4) { throw 'Malformed Git status metadata.' }
        $code = $record.Substring(0,2)
        $path = Assert-PreviewRelativePath $record.Substring(3)
        $old = ''
        if ($code -match '[RC]') { $i++; if ($i -ge $records.Count) { throw 'Malformed Git rename metadata.' }; $old = Assert-PreviewRelativePath $records[$i] }
        $status[$path] = @{code=$code;old_path=$old}
    }
    $rawIndex = Invoke-PreviewGit $Root @('ls-files','--stage','-z')
    $index = [Collections.Generic.List[object]]::new()
    foreach ($record in $script:previewUtf8.GetString($rawIndex.bytes).Split([char]0)) {
        if (-not $record) { continue }
        if ($record -notmatch '^(?<mode>[0-7]{6}) (?<oid>[a-fA-F0-9]{40,64}) (?<stage>[0-3])\t(?<path>.+)$') { throw 'Malformed Git index metadata.' }
        $index.Add(@{path=(Assert-PreviewRelativePath $Matches.path);mode=$Matches.mode;stage=[int]$Matches.stage;oid=$Matches.oid})
    }
    return @{available=$true;gap='';head=$script:previewUtf8.GetString($head.bytes).Trim();branch=$script:previewUtf8.GetString($branch.bytes).Trim();status=$status;index=@($index)}
}

function Get-PreviewWorkspace([string]$Group, [string]$Root) {
    $rootPath = Assert-PreviewContainedPath $Root $Root
    if ([IO.Path]::GetPathRoot($rootPath).TrimEnd('\') -eq $rootPath -or $rootPath -eq [Environment]::GetFolderPath('UserProfile') -or $rootPath -match '(?i)\\(?:Windows|System32|AppData|Desktop|\.codex)$') { throw 'Broad or protected directories are not preview projects.' }
    if (-not (Test-Path -LiteralPath (Join-Path $rootPath 'Cargo.toml') -PathType Leaf)) { throw 'Preview source root lacks its workspace marker.' }
    $git = @{available=$false;gap='';head='';branch='';status=@{};index=@()}
    $files = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::OrdinalIgnoreCase)
    $pathNames = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
    $exclusions = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::OrdinalIgnoreCase)
    $gaps = [Collections.Generic.List[object]]::new()
    $references = [Collections.Generic.List[object]]::new()
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($rootPath)
    $count = 0
    while ($pending.Count) {
        $directory = $pending.Pop()
        $null = Assert-PreviewContainedPath $rootPath $directory
        foreach ($item in Get-ChildItem -LiteralPath $directory -Force) {
            $relative = Assert-PreviewRelativePath ([IO.Path]::GetRelativePath($rootPath, $item.FullName).Replace('\','/'))
            if ($pathNames.ContainsKey($relative) -and $pathNames[$relative] -cne $relative) { throw 'Windows case-colliding source paths cannot be previewed.' }
            $pathNames[$relative] = $relative
            $count++
            if ($count -gt 30000) { throw 'Source inventory exceeded its item limit.' }
            $reason = Get-PreviewPathPolicy $relative $item.PSIsContainer
            if ($reason) { $exclusions[$relative] = [ordered]@{path=$relative;reason=$reason;keys=@()}; continue }
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { $exclusions[$relative] = [ordered]@{path=$relative;reason='source-reparse';keys=@()}; $gaps.Add(@{path=$relative;reason='source-reparse'}); continue }
            if ($item.PSIsContainer) { $pending.Push($item.FullName); continue }
            if ($item.Length -gt $script:previewMaxBytes) { $exclusions[$relative] = [ordered]@{path=$relative;reason='file-size-review';keys=@()}; continue }
            $null = Assert-PreviewContainedPath $rootPath $item.FullName
            $bytes = Read-PreviewFileBytes $item.FullName
            $policy = Get-PreviewContentPolicy $bytes $relative
            if ($policy.reason) { $exclusions[$relative] = [ordered]@{path=$relative;reason=$policy.reason;keys=@($policy.keys)}; continue }
            $status = if ($git.status.ContainsKey($relative)) { $git.status[$relative].code } else { '' }
            $files[$relative] = [ordered]@{path=$relative;bytes=$bytes.Length;sha256=(Get-PreviewHash $bytes);git_status=$status;origin=if ($status -eq '??') {'untracked'} elseif($git.available) {'tracked-or-ignored'} else {'git-unavailable'}}
            foreach ($reference in $policy.absolute_references) { $references.Add(@{path=$relative;reason=$reference}) }
        }
    }
    # A status query may walk tracked/untracked paths itself. Never invoke it
    # when our prior source traversal encountered a link that could escape.
    if (@($gaps | Where-Object reason -eq 'source-reparse').Count) {
        $git.gap = 'source-reparse-blocks-git-query'
    } else { $git = Get-PreviewGitState $rootPath }
    foreach ($file in $files.Values) {
        $status = if ($git.status.ContainsKey($file.path)) { $git.status[$file.path].code } else { '' }
        $file.git_status = $status
        $file.origin = if ($status -eq '??') {'untracked'} elseif($git.available) {'tracked-or-ignored'} else {'git-unavailable'}
    }
    $indexes = [Collections.Generic.List[object]]::new()
    foreach ($entry in $git.index) {
        $path = $entry.path
        if ($pathNames.ContainsKey($path) -and $pathNames[$path] -cne $path) { throw 'Windows case-colliding index paths cannot be previewed.' }
        $pathNames[$path] = $path
        $pathPolicy = Get-PreviewPathPolicy $path $false
        if ($exclusions.ContainsKey($path) -or $pathPolicy) {
            if (-not $exclusions.ContainsKey($path)) { $exclusions[$path] = [ordered]@{path=$path;reason=$pathPolicy;keys=@()} }
            continue
        }
        if ($entry.mode -notin @('100644','100755')) { $exclusions[$path] = [ordered]@{path=$path;reason='index-symlink-or-submodule';keys=@()}; $null = $files.Remove($path); continue }
        $blobSize = Invoke-PreviewGit $rootPath @('cat-file','-s',$entry.oid)
        $length = [long]::Parse($script:previewUtf8.GetString($blobSize.bytes).Trim())
        if ($length -gt $script:previewMaxBytes) { $exclusions[$path] = [ordered]@{path=$path;reason='index-size-review';keys=@()}; $null = $files.Remove($path); continue }
        $blob = Invoke-PreviewGit $rootPath @('cat-file','blob',$entry.oid)
        $policy = Get-PreviewContentPolicy $blob.bytes $path
        if ($policy.reason) { $exclusions[$path] = [ordered]@{path=$path;reason=$policy.reason;keys=@($policy.keys)}; $null = $files.Remove($path); continue }
        $indexes.Add([ordered]@{path=$path;mode=$entry.mode;stage=$entry.stage;bytes=$blob.bytes.Length;sha256=(Get-PreviewHash $blob.bytes)})
    }
    # A secret in any index stage excludes every version, including worktree.
    $indexOutput = @($indexes | Where-Object { -not $exclusions.ContainsKey($_.path) } | Sort-Object path,stage)
    $statusOutput = [Collections.Generic.List[object]]::new()
    foreach ($path in @($git.status.Keys | Sort-Object)) {
        $state = $git.status[$path]
        if ((Get-PreviewPathPolicy $path $false) -or $exclusions.ContainsKey($path)) { continue }
        if ($state.old_path -and ((Get-PreviewPathPolicy $state.old_path $false) -or $exclusions.ContainsKey($state.old_path))) { $gaps.Add(@{path=$path;reason='rename-origin-excluded'}); continue }
        $statusOutput.Add([ordered]@{path=$path;status=$state.code;old_path=$state.old_path;deleted=($state.code -match 'D');untracked=($state.code -eq '??');index_and_worktree_changed=($state.code[0] -ne ' ' -and $state.code[1] -ne ' ' -and $state.code -ne '??')})
    }
    if (-not $git.available) { $gaps.Add(@{path='.git';reason=$git.gap}) }
    foreach ($entry in $exclusions.Values) { if ($entry.reason -notin @('build-or-cache','git-database-not-source','session-or-environment','generated-output-or-archive','same-session-execution-contract')) { $gaps.Add(@{path=$entry.path;reason=$entry.reason}) } }
    return [ordered]@{
        group=$Group;root=$rootPath
        git=[ordered]@{available=$git.available;head=$git.head;branch=$git.branch;state=@($statusOutput);index_versions=@($indexOutput);history_saved=$false;staging_restored=$false}
        worktree=@($files.Values | Sort-Object path)
        exclusions=@($exclusions.Values | Sort-Object path)
        gaps=@($gaps | Sort-Object path,reason)
        absolute_reference_reviews=@($references | Where-Object { -not $exclusions.ContainsKey($_.path) } | Sort-Object path)
    }
}

function Get-LocalSourcePreview([object[]]$Roots, [scriptblock]$BetweenSamples) {
    if ($Roots.Count -ne 2 -or $Roots[0].group -ne 'qi' -or $Roots[1].group -ne 'shared') { throw 'Preview requires one explicit Qi/shared root pair.' }
    $rootA = [IO.Path]::GetFullPath($Roots[0].root).TrimEnd('\')
    $rootB = [IO.Path]::GetFullPath($Roots[1].root).TrimEnd('\')
    if ($rootA -eq $rootB -or $rootA.StartsWith($rootB + '\',[StringComparison]::OrdinalIgnoreCase) -or $rootB.StartsWith($rootA + '\',[StringComparison]::OrdinalIgnoreCase)) { throw 'Preview source roots must be distinct and disjoint.' }
    $started = [DateTime]::UtcNow.ToString('o')
    $first = @($Roots | ForEach-Object { Get-PreviewWorkspace $_.group $_.root })
    if ($BetweenSamples) { $null = & $BetweenSamples }
    $second = @($Roots | ForEach-Object { Get-PreviewWorkspace $_.group $_.root })
    # Compare only publishable non-secret metadata; excluded secret bytes are
    # intentionally not hashed and their concurrent changes cannot be detected.
    $stable = (($first | ConvertTo-Json -Depth 24 -Compress) -ceq ($second | ConvertTo-Json -Depth 24 -Compress))
    $worktreeCount = @($second | ForEach-Object { $_.worktree }).Count
    $indexCount = @($second | ForEach-Object { $_.git.index_versions }).Count
    $gapCount = @($second | ForEach-Object { $_.gaps }).Count
    return [ordered]@{
        schema='qi-local-source-preview-v1';mode='preview-only';policy_version=1
        started_at_utc=$started;finished_at_utc=[DateTime]::UtcNow.ToString('o')
        observation_stable=$stable;atomic=$false;complete_snapshot=$false;source_payload_written=$false;index_payload_written=$false;restore_executed=$false
        worktree_candidate_count=$worktreeCount;index_candidate_version_count=$indexCount;gap_count=$gapCount
        workspaces=$second
        limitations=@('No source or index bytes were saved; this report cannot restore files.','Secret paths are excluded before reading; detected secret-bearing content excludes every version of that path.','Only selected key names and token patterns are detected; this is not an exhaustive secret scanner.','Secret/excluded bytes are not hashed, and changes inside them are outside drift detection.','Two equal inventories are an observation, not an atomic snapshot or a freeze of other writers.','Git history, staging restoration, machine environment, ACLs and ADS are not preserved.','Literal absolute path warnings require manual relocation review; the tool does not execute dependency or build validation.','Ignored source candidates are inventoried by direct traversal; generated/archive and unknown/oversized inputs require explicit review.')
    }
}
