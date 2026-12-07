#Requires -Version 7.0
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'preview-core.ps1')
$outputRoot = Join-Path $projectRoot ('target/verification/snapshot-preview/run-' + [Guid]::NewGuid().ToString('N'))
$null = Assert-PreviewContainedPath (Join-Path $projectRoot 'target/verification') $outputRoot -AllowMissing
$null = [IO.Directory]::CreateDirectory($outputRoot)
$qi = Join-Path $outputRoot 'qi'
$shared = Join-Path $outputRoot 'shared'
$utf8 = [Text.UTF8Encoding]::new($false)
$checks = [Collections.Generic.List[object]]::new()

function Assert-Test([bool]$Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Write-Fixture([string]$Path, [string]$Text) {
    $full = Assert-PreviewContainedPath $outputRoot $Path -AllowMissing
    $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $full))
    [IO.File]::WriteAllText($full,$Text,$utf8)
}
function Git-Fixture([string]$Root, [string[]]$Arguments) {
    $result = Invoke-PreviewGit $Root $Arguments
    Assert-Test ($result.exit_code -eq 0) 'Fixture Git command failed.'
}
function Check([string]$Name, [scriptblock]$Action) {
    $null = & $Action
    $checks.Add([ordered]@{name=$Name;passed=$true})
}
function Reject([string]$Name, [scriptblock]$Action) {
    $rejected=$false
    try { $null = & $Action } catch { $rejected=$true }
    Assert-Test $rejected ('Negative case accepted: ' + $Name)
    $checks.Add([ordered]@{name=$Name;passed=$true})
}
function Preview { Get-LocalSourcePreview @(@{group='qi';root=$qi},@{group='shared';root=$shared}) }

foreach ($root in @($qi,$shared)) {
    Write-Fixture (Join-Path $root 'Cargo.toml') "[workspace]`nmembers = []`n"
    Write-Fixture (Join-Path $root 'safe.txt') "base`n"
    Write-Fixture (Join-Path $root 'delete-me.txt') "delete`n"
    Write-Fixture (Join-Path $root 'rename-old.txt') "rename`n"
    Write-Fixture (Join-Path $root '.gitignore') "*.ignored`n"
    & $script:previewGitExe init --quiet $root 2>$null
    Assert-Test ($LASTEXITCODE -eq 0) 'Fixture initialization failed.'
    Git-Fixture $root @('add','--all')
    Git-Fixture $root @('-c','user.name=Preview Fixture','-c','user.email=preview.invalid@example.invalid','commit','--quiet','-m','fixture')
}
$indexBefore = (Get-FileHash -LiteralPath (Join-Path $qi '.git/index') -Algorithm SHA256).Hash
$gitHeadBefore = (Get-FileHash -LiteralPath (Join-Path $qi '.git/HEAD') -Algorithm SHA256).Hash
$base = Preview
Check 'stable-two-root-preview-does-not-save-payload' {
    Assert-Test ($base.observation_stable -and -not $base.complete_snapshot -and -not $base.atomic -and -not $base.source_payload_written -and -not $base.restore_executed) 'Preview claimed a snapshot or was unstable.'
    Assert-Test ($base.workspaces.Count -eq 2 -and $base.worktree_candidate_count -eq 10 -and $base.index_candidate_version_count -eq 10) 'Initial inventory incomplete.'
}
Check 'preview-preserves-index-and-head' {
    Assert-Test ((Get-FileHash -LiteralPath (Join-Path $qi '.git/index') -Algorithm SHA256).Hash -eq $indexBefore) 'Preview changed the original index.'
    Assert-Test ((Get-FileHash -LiteralPath (Join-Path $qi '.git/HEAD') -Algorithm SHA256).Hash -eq $gitHeadBefore) 'Preview changed HEAD.'
}
Write-Fixture (Join-Path $qi 'safe.txt') "staged`n"
Git-Fixture $qi @('add','safe.txt')
Write-Fixture (Join-Path $qi 'safe.txt') "unstaged`n"
Write-Fixture (Join-Path $qi 'new.qi') "fun main() {}`n"
Write-Fixture (Join-Path $qi 'input.ignored') "source resource`n"
Remove-Item -LiteralPath (Join-Path $qi 'delete-me.txt')
Git-Fixture $qi @('mv','rename-old.txt','rename-new.txt')
$changed = Preview
Check 'partial-staging-retains-distinct-worktree-and-index-candidates' {
    $worktree = @($changed.workspaces[0].worktree | Where-Object path -eq 'safe.txt')[0]
    $index = @($changed.workspaces[0].git.index_versions | Where-Object path -eq 'safe.txt')[0]
    Assert-Test ($worktree.sha256 -ne $index.sha256) 'Partial staged content collapsed into worktree.'
    Assert-Test (@($changed.workspaces[0].git.state | Where-Object { $_.path -eq 'safe.txt' -and $_.index_and_worktree_changed }).Count -eq 1) 'Partial staging metadata missing.'
}
Check 'untracked-and-ignored-source-candidates-are-inventoried' {
    Assert-Test (@($changed.workspaces[0].worktree | Where-Object { $_.path -eq 'new.qi' -and $_.origin -eq 'untracked' }).Count -eq 1) 'Untracked source missing.'
    Assert-Test (@($changed.workspaces[0].worktree | Where-Object path -eq 'input.ignored').Count -eq 1) 'Ignored source lost.'
}
Check 'deleted-tombstone-and-rename-provenance-are-kept' {
    Assert-Test (@($changed.workspaces[0].git.state | Where-Object { $_.path -eq 'delete-me.txt' -and $_.deleted }).Count -eq 1) 'Tombstone missing.'
    Assert-Test (@($changed.workspaces[0].git.state | Where-Object { $_.path -eq 'rename-new.txt' -and $_.old_path -eq 'rename-old.txt' }).Count -eq 1) 'Rename provenance missing.'
}

$fakeValue = 'fixture-' + [Guid]::NewGuid().ToString('N')
Write-Fixture (Join-Path $qi '.env') ('TOKEN=' + $fakeValue)
Write-Fixture (Join-Path $qi 'mixed.cfg') ('password = "' + $fakeValue + '"')
Write-Fixture (Join-Path $qi 'staged-secret.cfg') ('api_key = "' + $fakeValue + '"')
Git-Fixture $qi @('add','staged-secret.cfg')
Write-Fixture (Join-Path $qi 'staged-secret.cfg') "safe = true`n"
Write-Fixture (Join-Path $qi 'worktree-secret.cfg') "safe = true`n"
Git-Fixture $qi @('add','worktree-secret.cfg')
Write-Fixture (Join-Path $qi 'worktree-secret.cfg') ('client_secret = "' + $fakeValue + '"')
Write-Fixture (Join-Path $qi 'EXECUTION_BRIEF.en.md') ('token = "' + $fakeValue + '"')
Write-Fixture (Join-Path $qi 'target/do-not-open.txt') ('token = "' + $fakeValue + '"')
Write-Fixture (Join-Path $shared 'bootstrap/out/do-not-open.txt') ('token = "' + $fakeValue + '"')
$secretPreview = Preview
Check 'secret-paths-and-contract-are-excluded-before-reading' {
    foreach ($path in @('.env','EXECUTION_BRIEF.en.md','target')) {
        $entry = @($secretPreview.workspaces[0].exclusions | Where-Object path -eq $path)[0]
        Assert-Test ($entry.keys.Count -eq 0 -and -not $entry.Contains('sha256') -and -not $entry.Contains('bytes')) 'Path exclusion read content or recorded identity.'
    }
    Assert-Test (@($secretPreview.workspaces[1].exclusions | Where-Object path -eq 'bootstrap/out').Count -eq 1) 'Bootstrap output not pruned.'
}
Check 'mixed-secret-file-is-wholly-excluded-with-key-only' {
    $entry = @($secretPreview.workspaces[0].exclusions | Where-Object path -eq 'mixed.cfg')[0]
    Assert-Test ($entry.reason -eq 'secret-content-key-or-format' -and 'password' -in $entry.keys) 'Content key not detected.'
    Assert-Test (@($secretPreview.workspaces[0].worktree | Where-Object path -eq 'mixed.cfg').Count -eq 0) 'Secret worktree retained.'
}
Check 'secret-in-either-layer-excludes-every-version' {
    foreach ($path in @('staged-secret.cfg','worktree-secret.cfg')) {
        Assert-Test (@($secretPreview.workspaces[0].worktree | Where-Object path -eq $path).Count -eq 0) 'Secret worktree version retained.'
        Assert-Test (@($secretPreview.workspaces[0].git.index_versions | Where-Object path -eq $path).Count -eq 0) 'Secret index version retained.'
        Assert-Test (@($secretPreview.workspaces[0].git.state | Where-Object path -eq $path).Count -eq 0) 'Secret Git state retained.'
    }
}
Check 'report-never-contains-secret-values-object-ids-or-patches' {
    $json = $secretPreview | ConvertTo-Json -Depth 24
    Assert-Test (-not $json.Contains($fakeValue) -and $json -notmatch '"oid"|"patch"|"blob"') 'Report leaked secret value or Git object content identity.'
}

Check 'safe-content-drift-is-reported-without-retry' {
    $drift = Get-LocalSourcePreview @(@{group='qi';root=$qi},@{group='shared';root=$shared}) -BetweenSamples { Write-Fixture (Join-Path $shared 'new-between-samples.qi') "fun main() {}`n" }
    Assert-Test (-not $drift.observation_stable -and -not $drift.complete_snapshot) 'Source additions between samples were accepted as stable.'
}
Reject 'relative-path-traversal' { Assert-PreviewRelativePath '../outside.rs' }
Reject 'relative-path-ads' { Assert-PreviewRelativePath 'safe.txt:stream' }
Reject 'relative-path-device-name' { Assert-PreviewRelativePath 'NUL.txt' }
Reject 'relative-path-control-character' { Assert-PreviewRelativePath "bad`nname" }
Reject 'root-escape' { Assert-PreviewContainedPath $qi (Join-Path $shared 'safe.txt') }
Reject 'nested-source-roots' { Get-LocalSourcePreview @(@{group='qi';root=$qi},@{group='shared';root=(Join-Path $qi 'nested')}) }

$linkPath = Join-Path $qi 'linked-source'
$null = New-Item -ItemType Junction -Path $linkPath -Target $shared
Check 'source-junction-is-not-followed' {
    $linked = Preview
    Assert-Test (@($linked.workspaces[0].exclusions | Where-Object { $_.path -eq 'linked-source' -and $_.reason -eq 'source-reparse' }).Count -eq 1) 'Source junction was not excluded.'
    Assert-Test (@($linked.workspaces[0].worktree | Where-Object path -like 'linked-source/*').Count -eq 0) 'Source junction was followed.'
}
Reject 'reparse-path-open' { Assert-PreviewContainedPath $qi (Join-Path $linkPath 'safe.txt') }
Write-Fixture (Join-Path $shared '.git/objects/info/alternates') 'not-read'
Check 'external-git-object-layout-disables-git-layer' {
    $external = Preview
    Assert-Test (-not $external.workspaces[1].git.available -and $external.workspaces[1].git.index_versions.Count -eq 0) 'External Git layout followed.'
    Assert-Test ($external.workspaces[1].worktree.Count -gt 0) 'Non-Git source preview was needlessly discarded.'
}
Remove-Item -LiteralPath (Join-Path $shared '.git/objects/info/alternates')
Git-Fixture $shared @('config','filter.fixture.clean','external-command-not-executed')
Check 'configured-clean-filter-disables-git-layer' {
    $filtered = Preview
    Assert-Test (-not $filtered.workspaces[1].git.available -and @($filtered.workspaces[1].gaps | Where-Object reason -eq 'git-config-external-or-filter-policy').Count -eq 1) 'Unsafe Git filter config was accepted.'
}
Git-Fixture $shared @('config','--remove-section','filter.fixture')
Write-Fixture (Join-Path $qi 'path-note.txt') 'F:\old-project\crates'
Check 'absolute-references-reported-without-content' {
    $absolute = Preview
    Assert-Test (@($absolute.workspaces[0].absolute_reference_reviews | Where-Object path -eq 'path-note.txt').Count -eq 1) 'Absolute reference warning missing.'
    Assert-Test (($absolute | ConvertTo-Json -Depth 24) -notmatch 'old-project') 'Absolute content leaked.'
}

Check 'unknown-binary-is-review-only-and-known-resource-remains-candidate' {
    $unknown = Get-PreviewContentPolicy ([byte[]]@(0,1,2)) 'unknown.bin'
    $known = Get-PreviewContentPolicy ([byte[]]@(0,1,2)) 'golden.lybc'
    Assert-Test ($unknown.reason -eq 'unknown-binary-review' -and -not $known.reason) 'Binary source policy failed.'
}
Check 'single-line-json-and-credential-url-detect-key-only' {
    $jsonPolicy = Get-PreviewContentPolicy ($utf8.GetBytes('{"api_key":"' + $fakeValue + '"}')) 'compact.json'
    $urlPolicy = Get-PreviewContentPolicy ($utf8.GetBytes('DATABASE_URL=postgres://fixture:' + $fakeValue + '@localhost/db')) 'database.cfg'
    Assert-Test ('api_key' -in $jsonPolicy.keys -and 'CREDENTIAL_URL' -in $urlPolicy.keys) 'Compact JSON or credential URL was missed.'
    Assert-Test (($jsonPolicy | ConvertTo-Json -Depth 4) -notmatch [regex]::Escape($fakeValue)) 'Content policy exposed a value.'
}
$externalRoot = Join-Path $outputRoot 'external-layout'
Write-Fixture (Join-Path $externalRoot 'Cargo.toml') '[workspace]'
Write-Fixture (Join-Path $externalRoot '.git') ('gitdir: ' + (Join-Path $shared '.git'))
Check 'external-gitdir-file-is-not-opened' {
    $external = Get-PreviewWorkspace 'qi' $externalRoot
    Assert-Test (-not $external.git.available -and @($external.gaps | Where-Object reason -eq 'missing-or-external-gitdir').Count -eq 1) 'External gitdir was followed.'
}

$reportDirectory = Join-Path $qi 'target/verification'
$null = [IO.Directory]::CreateDirectory($reportDirectory)
$reportPath = Join-Path $reportDirectory 'preview.json'
Check 'new-report-is-metadata-only' {
    Write-LocalPreviewReport $qi $reportPath '{"mode":"fixture-preview-only"}'
    Assert-Test ((Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json).mode -eq 'fixture-preview-only') 'Metadata report was not written.'
}
Reject 'report-cannot-overwrite-existing-file' { Write-LocalPreviewReport $qi $reportPath '{}' }
Reject 'report-cannot-escape-target-verification' { Write-LocalPreviewReport $qi (Join-Path $shared 'escaped.json') '{}' }
$reportLink = Join-Path $reportDirectory 'linked-report-directory'
$null = New-Item -ItemType Junction -Path $reportLink -Target $shared
Reject 'report-cannot-write-through-junction' { Write-LocalPreviewReport $qi (Join-Path $reportLink 'escaped.json') '{}' }
Assert-Test (-not (Test-Path -LiteralPath (Join-Path $shared 'escaped.json'))) 'Rejected report created an external file.'

# A real merge conflict gives stage 1/2/3 without inventing index records.
$branch = $script:previewUtf8.GetString((Invoke-PreviewGit $shared @('symbolic-ref','--short','HEAD')).bytes).Trim()
Git-Fixture $shared @('branch','preview-side')
Write-Fixture (Join-Path $shared 'safe.txt') 'main branch'
Git-Fixture $shared @('add','safe.txt')
Git-Fixture $shared @('-c','user.name=Preview Fixture','-c','user.email=preview.invalid@example.invalid','commit','--quiet','-m','main side')
Git-Fixture $shared @('checkout','--quiet','preview-side')
Write-Fixture (Join-Path $shared 'safe.txt') 'other branch'
Git-Fixture $shared @('add','safe.txt')
Git-Fixture $shared @('-c','user.name=Preview Fixture','-c','user.email=preview.invalid@example.invalid','commit','--quiet','-m','other side')
$merge = Invoke-PreviewGit $shared @('-c','user.name=Preview Fixture','-c','user.email=preview.invalid@example.invalid','merge','--no-edit',$branch) -AllowFailure
Assert-Test ($merge.exit_code -eq 1) 'Fixture merge did not create a conflict.'
Check 'unmerged-index-stages-remain-separate' {
    $conflicted = Get-PreviewWorkspace 'shared' $shared
    $stages = @($conflicted.git.index_versions | Where-Object path -eq 'safe.txt' | ForEach-Object stage)
    Assert-Test ($stages.Count -eq 3 -and 1 -in $stages -and 2 -in $stages -and 3 -in $stages) 'Unmerged index stages collapsed or disappeared.'
}

$result = [ordered]@{schema='qi-snapshot-preview-self-test-v1';passed=$checks.Count;failed=0;checks=@($checks);fixture_root=$outputRoot;real_source_payload_written=$false;real_snapshot_created=$false;fixture_retained=$true}
$result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $outputRoot 'result.json') -Encoding utf8
$result | ConvertTo-Json -Depth 8
