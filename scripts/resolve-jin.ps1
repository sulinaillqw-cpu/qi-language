#Requires -Version 7.0
param(
    [string]$ProjectRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$JinRoot = $env:JIN_ROOT
)
$ErrorActionPreference = 'Stop'
$lock = Get-Content "$ProjectRoot/native_bootstrap/toolchain.lock.json" -Raw | ConvertFrom-Json -AsHashtable
$cache = "$ProjectRoot/target/jin-$($lock.version)-$($lock.files['bin/lyi.exe'].Substring(0,12))-$($lock.files['bin/stdlib.jlib'].Substring(0,12))"
if (!$JinRoot) {
    $JinRoot = Join-Path (Split-Path -Parent $ProjectRoot) 'lianyi编程语言'
    if (Test-Path -LiteralPath "$cache/bin/lyi.exe" -PathType Leaf) { $JinRoot = $cache }
}
if ($env:JIN_TOOLCHAIN_URL -and ($JinRoot -eq $cache -or !(Test-Path -LiteralPath "$JinRoot/bin/lyi.exe"))) {
    if (([uri]$env:JIN_TOOLCHAIN_URL).Scheme -ne 'https') {throw 'Use HTTPS for JIN_TOOLCHAIN_URL'}
    $JinRoot = $cache
    if (@($lock.files.Keys | Where-Object { !(Test-Path -LiteralPath "$JinRoot/$_" -PathType Leaf) }).Count) {
        [IO.Directory]::CreateDirectory("$JinRoot/bin") | Out-Null
        $zip = "$JinRoot/toolchain.zip"
        Invoke-WebRequest -Uri $env:JIN_TOOLCHAIN_URL -OutFile $zip
        $archive = [IO.Compression.ZipFile]::OpenRead($zip)
        try {
            foreach ($name in @($lock.files.Keys) + @('NOTICE','LICENSE')) {
                $entry = $archive.GetEntry($name)
                if (!$entry -or $entry.Length -gt 128MB) {throw "Missing or oversized Jin file $name"}
                [IO.Directory]::CreateDirectory((Split-Path -Parent "$JinRoot/$name")) | Out-Null
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, "$JinRoot/$name", $true)
            }
        } finally { $archive.Dispose() }
    }
}
foreach ($name in $lock.files.Keys) {
    $file = Join-Path $JinRoot $name
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) {
        throw "Jin $($lock.version) required. Set JIN_ROOT to its directory or JIN_TOOLCHAIN_URL to an authorized toolchain ZIP. Missing $file"
    }
    if ((Get-FileHash -LiteralPath $file).Hash -ne $lock.files[$name]) { throw "Jin toolchain hash mismatch for $name" }
}
(Resolve-Path -LiteralPath $JinRoot).Path
