#Requires -Version 7.0
# Review guards only: no default scanner exemptions and no real source copy.
$ErrorActionPreference = 'Stop'
$projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'preview-core.ps1')
$checks = [Collections.Generic.List[object]]::new()
function Check-Review([string]$Name,[bool]$Condition) {
    if (-not $Condition) { throw ('Gap review guard failed: ' + $Name) }
    $checks.Add([ordered]@{name=$Name;passed=$true})
}
$utf8 = [Text.UTF8Encoding]::new($false)
$syntax = Get-PreviewContentPolicy ($utf8.GetBytes('token: TokenKind,')) 'syntax.rs'
Check-Review 'syntax-token-review-does-not-auto-exempt-source' ($syntax.reason -eq 'secret-content-key-or-format' -and 'token' -in $syntax.keys)
$cancel = Get-PreviewContentPolicy ($utf8.GetBytes('token: CancellationToken,')) 'control.rs'
Check-Review 'cancellation-token-review-does-not-auto-exempt-source' ($cancel.reason -eq 'secret-content-key-or-format' -and 'token' -in $cancel.keys)
$workflow = Get-PreviewContentPolicy ($utf8.GetBytes('token: $' + '{' + '{ secrets.FIXTURE_READ_TOKEN || github.token }}')) 'workflow.yml'
Check-Review 'credential-expression-review-does-not-auto-exempt-source' ($workflow.reason -eq 'secret-content-key-or-format' -and 'token' -in $workflow.keys)
$synthetic = 'fixture-' + [Guid]::NewGuid().ToString('N')
$fixture = Get-PreviewContentPolicy ($utf8.GetBytes('{"api_key":"' + $synthetic + '"}')) 'fixture.ps1'
Check-Review 'synthetic-key-review-does-not-auto-exempt-source' ($fixture.reason -eq 'secret-content-key-or-format' -and 'api_key' -in $fixture.keys)
$binary = Get-PreviewContentPolicy ([byte[]]@(0,128,255,0,128,255,0)) 'input.bin'
Check-Review 'known-purpose-binary-remains-review-only' ($binary.reason -eq 'unknown-binary-review')
$ambiguous = [byte[]]@(128,78,255,78,128,78,255,78)
$decoded = [Text.UnicodeEncoding]::new($false,$false,$true).GetString($ambiguous)
$looksPrintable = @($decoded.ToCharArray() | Where-Object { [char]::IsControl($_) }).Count -eq 0
$ambiguousPolicy = Get-PreviewContentPolicy $ambiguous 'eight.bin'
Check-Review 'printable-utf16-decode-is-not-an-automatic-binary-exemption' ($looksPrintable -and $ambiguousPolicy.reason -eq 'unknown-binary-review')
$utf16 = [Text.UnicodeEncoding]::new($false,$true,$true)
$encodedText = [byte[]]($utf16.GetPreamble() + $utf16.GetBytes('api_key=' + $synthetic))
$utf16Policy = Get-PreviewContentPolicy $encodedText 'text.bin'
Check-Review 'utf16-encoded-content-stays-excluded-pending-encoding-review' ($utf16Policy.reason -eq 'unknown-binary-review')
$policies = @($syntax,$cancel,$workflow,$fixture,$binary,$ambiguousPolicy,$utf16Policy) | ConvertTo-Json -Depth 6
Check-Review 'policy-output-contains-no-synthetic-value-or-content-identity' (-not $policies.Contains($synthetic) -and $policies -notmatch '"(?:sha256|bytes|oid|blob|patch)"')
$relative = 'target/verification/snapshot-preview/gap-review-' + [Guid]::NewGuid().ToString('N') + '.json'
$result = [ordered]@{schema='qi-gap-review-guard-v1';passed=$checks.Count;failed=0;checks=@($checks);scanner_policy_changed=$false;real_gap_files_read=$false;real_snapshot_created=$false;result_path=$relative}
$json = $result | ConvertTo-Json -Depth 7
Write-LocalPreviewReport $projectRoot $relative $json
$json
