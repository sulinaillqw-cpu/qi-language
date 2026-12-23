#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$JinRoot = $env:JIN_ROOT,
    [string]$Out = "$PSScriptRoot/out",
    [switch]$RefreshCompiler,
    [switch]$CompilerOnly,
    [switch]$RuntimeOnly,
    [switch]$Verify
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {throw 'This native build targets Windows x64.'}
$root = Split-Path -Parent $PSScriptRoot
$JinRoot = & "$root/scripts/resolve-jin.ps1" -ProjectRoot $root -JinRoot $JinRoot
$lyi = (Resolve-Path -LiteralPath "$JinRoot/bin/lyi.exe").Path
$stdlib = (Resolve-Path -LiteralPath "$JinRoot/bin/stdlib.jlib").Path
$Out = [IO.Path]::GetFullPath($Out)
if ($CompilerOnly -and $RuntimeOnly) {throw 'Choose one build mode'}
if ($Verify -and $Out -ne [IO.Path]::GetFullPath("$PSScriptRoot/out")) {throw 'Verification uses native_bootstrap/out'}
$jr = "$PSScriptRoot/jin_runtime"
$bench = "$PSScriptRoot/bench"
$stage = Join-Path $root ("target/native-build-" + [guid]::NewGuid())
$dest = "$stage/out"
[IO.Directory]::CreateDirectory($dest) | Out-Null
function Invoke-NativeTool([string]$Tool, [string[]]$Arguments) {
    & $Tool @Arguments
    if ($LASTEXITCODE -ne 0) {throw "$Tool $Arguments failed ($LASTEXITCODE)"}
}
function Build-JinFile($Source, $Output, [string[]]$Extra=@()) {
    $mode = if ($Output.EndsWith('.dll') -or $Output.EndsWith('.so')) {'library'} else {'build'}
    Invoke-NativeTool $lyi (@($mode,$Source,'--opt=2','-o',$Output) + $Extra)
}
Push-Location $JinRoot
try {
    Invoke-NativeTool $lyi @('--version')
    Write-Host "Jin SHA256 $((Get-FileHash $lyi).Hash) stdlib $((Get-FileHash $stdlib).Hash)"
    if (!$RuntimeOnly) {
        $merged = "$stage/qic_v2.qi"
        $pieces = Get-ChildItem "$PSScriptRoot/qi_compiler/src/*.qi" | Sort-Object Name
        $text = ($pieces | ForEach-Object { [IO.File]::ReadAllText($_.FullName) }) -join [char]10
        [IO.File]::WriteAllText($merged, $text, [Text.UTF8Encoding]::new($false))
        Build-JinFile "$jr/qi_bootstrap_runner.lyi" "$dest/qi_bootstrap_runner.exe" @('--arena-cap-mb','4096')
        Build-JinFile "$jr/qi_lybc_aot_to_jin.lyi" "$dest/qi_lybc_aot_to_jin.exe"
        Build-JinFile "$jr/qi_native_cli_v2.lyi" "$stage/qi-native.exe"
        Build-JinFile "$jr/qic_v2_native_aot.lyi" "$stage/qic_v2_aot.dll"
        Invoke-NativeTool "$stage/qi-native.exe" @('build','--no-cache','--no-qlib',$merged,'-o',"$stage/c1.lybc")
        $runner = "$dest/qi_bootstrap_runner.exe"
        Invoke-NativeTool $runner @('compile',"$stage/c1.lybc",$merged,"$stage/c2.lybc")
        Invoke-NativeTool $runner @('compile',"$stage/c2.lybc",$merged,"$dest/qic_v2.lybc")
        $sha = (Get-FileHash "$dest/qic_v2.lybc").Hash
        if ($sha -ne (Get-FileHash "$stage/c2.lybc").Hash) {throw 'C2 != C3'}
        Write-Host "BOOTSTRAP_OK C2=C3 SHA256=$sha"
        $generation = & "$dest/qi_lybc_aot_to_jin.exe" "$dest/qic_v2.lybc" "$stage/qic_v2_native_aot.lyi" 2>&1
        if ($LASTEXITCODE -ne 0 -or "$generation" -match 'ERR:' -or "$generation" -notmatch 'AOT_GEN_OK') {throw "$generation"}
        Write-Host "$generation"
        Copy-Item "$jr/qi_aot_runtime_slim.lyi" $stage
        Build-JinFile "$stage/qic_v2_native_aot.lyi" "$dest/qic_v2_aot.dll"
        Build-JinFile "$stage/qic_v2_native_aot.lyi" "$dest/qic_v2_aot.so" @('--target','linux-x64')
        foreach ($pair in @(@($merged, "$PSScriptRoot/qi_compiler/qic_v2.qi"),@("$stage/qic_v2_native_aot.lyi", "$jr/qic_v2_native_aot.lyi"))) {
            if ($RefreshCompiler) { Copy-Item -LiteralPath $pair[0] -Destination $pair[1] -Force }
            elseif ((Get-FileHash $pair[0]).Hash -ne (Get-FileHash $pair[1]).Hash) {throw "Generated source differs from $($pair[1]). Rebuild with -RefreshCompiler."}
        }
        if (!$CompilerOnly) { Copy-Item "$stage/qi-native.exe" $dest }
    } else {
        Build-JinFile "$jr/qi_native_cli_v2.lyi" "$dest/qi-native.exe"
    }
    if (!$CompilerOnly) {
        Build-JinFile "$jr/qi_runtime_jin_v2.lyi" "$dest/qi_runtime_jin.dll"
        Build-JinFile "$jr/qi_runtime_jin_v2.lyi" "$dest/libqi_runtime_jin.so" @('--target','linux-x64')
        Build-JinFile "$jr/qi_native_cli_v2.lyi" "$dest/qi-native-linux" @('--target','linux-x64')
        Build-JinFile "$bench/qi_verify_native.lyi" "$dest/qi_verify_native.exe"
        Build-JinFile "$bench/bench_capi_head2head.lyi" "$dest/bench_capi_head2head.exe"
        Build-JinFile "$bench/qi_harness_workers.lyi" "$dest/qi_harness_workers.dll"
        Build-JinFile "$root/libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.lyi" "$dest/qi_build_hanzi5.exe"
    }
    [IO.Directory]::CreateDirectory($Out) | Out-Null
    Get-ChildItem $dest -File | Copy-Item -Destination $Out -Force
    $rtHdrSrc = "$jr/qi_runtime_jin_rt.h"
    $hdrOut = "$Out/qi_runtime_jin.h"
    if (!$CompilerOnly -and (Test-Path -LiteralPath $rtHdrSrc) -and (Test-Path -LiteralPath $hdrOut)) {
        $hdrText = [IO.File]::ReadAllText($hdrOut, [Text.UTF8Encoding]::new($false))
        if ($hdrText -notmatch 'qi_runtime_rt_sha256_tier_raw') {
            $rtDecls = [IO.File]::ReadAllText($rtHdrSrc, [Text.UTF8Encoding]::new($false))
            $hdrText = $hdrText -replace '(?s)(#ifdef __cplusplus\r?\n\}\r?\n#endif\r?\n#endif\s*)$', ($rtDecls.TrimEnd() + "`n`$1")
            [IO.File]::WriteAllText($hdrOut, $hdrText, [Text.UTF8Encoding]::new($false))
        }
    }
    if (!$CompilerOnly) {
        Push-Location $root
        try {
            Invoke-NativeTool "$Out/qi-native.exe" @('build-qlib','-o',"$Out/qi_std.qlib")
        } finally { Pop-Location }
    } elseif (Test-Path -LiteralPath "$Out/qi-native.exe" -PathType Leaf) {
        Push-Location $root
        try {
            Invoke-NativeTool "$Out/qi-native.exe" @('build-qlib','-o',"$Out/qi_std.qlib")
        } finally { Pop-Location }
    } elseif (Test-Path -LiteralPath "$Out/qi_std.qlib" -PathType Leaf) {
        Remove-Item -LiteralPath "$Out/qi_std.qlib" -Force
    }
} finally {
    Pop-Location
    if ((Split-Path -Leaf $stage) -match '^native-build-[a-f0-9-]{36}$') {Remove-Item -LiteralPath $stage -Recurse -Force}
}
if ($Verify) {
    Push-Location $root
    try {
        Invoke-NativeTool pwsh @('-NoProfile','-File',"$PSScriptRoot/verify_zero_rust_v20.ps1")
        Invoke-NativeTool pwsh @('-NoProfile','-File',"$PSScriptRoot/verify_correctness.ps1")
    } finally { Pop-Location }
}
