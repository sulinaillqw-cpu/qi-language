#Requires -Version 7.0
[CmdletBinding()]
param([string]$OutputPath = '')

$ErrorActionPreference = 'Stop'
$projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..')).TrimEnd('\')
if ($projectRoot -ne 'F:\qi语言') { throw 'This preview CLI is bound to the explicitly authorized Qi workspace.' }
$corePath = Join-Path $projectRoot 'verification/snapshot-preview/preview-core.ps1'
$cursor = $corePath
while ($cursor) {
    if (((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Preview core and its ancestors must not be reparse points.' }
    $cursor = [IO.Path]::GetDirectoryName($cursor)
}
. $corePath

try {
    $roots = @([ordered]@{group='qi';root='F:\qi语言'}, [ordered]@{group='shared';root='F:\lianyi编程语言'})
    $preview = Get-LocalSourcePreview -Roots $roots
    $json = $preview | ConvertTo-Json -Depth 24
    if ($OutputPath) { Write-LocalPreviewReport $projectRoot $OutputPath $json }
    $json
    if (-not $preview.observation_stable) { exit 2 }
} catch {
    # Errors never echo native output, file contents, matched lines or values.
    [Console]::Error.WriteLine('Snapshot preview failed: ' + $_.Exception.Message)
    exit 1
}
