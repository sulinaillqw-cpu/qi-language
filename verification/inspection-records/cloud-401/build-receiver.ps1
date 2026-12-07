#Requires -Version 7.0
[CmdletBinding()]
param([string]$OutputArchive = '')

$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
if ([string]::IsNullOrWhiteSpace($OutputArchive)) { $OutputArchive = Join-Path $root 'dist/qi-cloud-receiver-401.zip' }
$archive = [IO.Path]::GetFullPath($OutputArchive)
if (Test-Path -LiteralPath $archive) { throw 'The receiver archive already exists. Choose a new output path.' }
$sources = @(
    'dist/qi-inspection-394.zip',
    'dist/qi-inspection-394.package-receipt.json',
    'verification/releases/394/verify-windows-candidate.ps1',
    'verification/releases/394/verify-candidate-cli.py',
    'verification/inspection-records/windows-check-388.ps1',
    'verification/inspection-records/windows-rules-check.ps1',
    'verification/inspection-records/windows-acceptance/android-export-379.json'
)
$files = [Collections.Generic.List[object]]::new()
foreach ($relative in $sources) {
    $source = Join-Path $root $relative
    $destination = Join-Path $PSScriptRoot ('harness/' + $relative)
    $hash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
    if (-not (Test-Path -LiteralPath $destination)) {
        New-Item -ItemType Directory -Path (Split-Path -Parent $destination) -Force | Out-Null
        Copy-Item -LiteralPath $source -Destination $destination
    }
    if ((Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash.ToLowerInvariant() -cne $hash) { throw ('Existing harness input differs ' + $relative) }
    $files.Add([ordered]@{ package_path = 'harness/' + $relative; source_project_path = $relative; origin = 'preserved_existing_file'; bytes = (Get-Item -LiteralPath $source).Length; sha256 = $hash })
}
foreach ($name in @('receiver.ps1', 'README.md')) {
    $source = Join-Path $PSScriptRoot $name
    $files.Add([ordered]@{ package_path = $name; source_project_path = 'verification/inspection-records/cloud-401/' + $name; origin = 'created_for_requirement_401'; bytes = (Get-Item -LiteralPath $source).Length; sha256 = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant() })
}
$manifestPath = Join-Path $PSScriptRoot 'source-manifest.json'
if (Test-Path -LiteralPath $manifestPath) { throw 'The source manifest already exists. Preserve the frozen package and use a new version for changes.' }
$manifest = [ordered]@{ requirements_version = 401; candidate_requirements_version = 394; created_utc = [DateTime]::UtcNow.ToString('o'); files = $files.ToArray() }
[IO.File]::WriteAllText($manifestPath, ($manifest | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
$zip = [IO.Compression.ZipFile]::Open($archive, [IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($entry in $files) {
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $PSScriptRoot $entry.package_path), $entry.package_path, [IO.Compression.CompressionLevel]::Optimal) | Out-Null
    }
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $manifestPath, 'source-manifest.json', [IO.Compression.CompressionLevel]::Optimal) | Out-Null
} finally { $zip.Dispose() }
[ordered]@{ status = 'packaged'; requirements_version = 401; candidate_requirements_version = 394; path = $archive; bytes = (Get-Item -LiteralPath $archive).Length; sha256 = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant(); entries = $files.Count + 1 } | ConvertTo-Json
