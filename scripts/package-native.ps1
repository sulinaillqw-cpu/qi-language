#Requires -Version 7.0
param([string]$Destination = "$PSScriptRoot/../target/release-native")
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$out = "$root/native_bootstrap/out"
$jin = & "$PSScriptRoot/resolve-jin.ps1"
$banner = & "$out/qi-native.exe" --version
if ($LASTEXITCODE -or $banner -notmatch '^qi (\d+\.\d+\.\d+-native) ') {throw 'Cannot determine Qi native version'}
$version = $Matches[1]
if ($env:GITHUB_REF_TYPE -eq 'tag' -and $env:GITHUB_REF_NAME -ne "v$version") {throw 'Tag differs from CLI version'}
$name = "qi-enterprise-$version-windows-x64"
$Destination = [IO.Path]::GetFullPath($Destination)
$stage = Join-Path $root ("target/package-" + [guid]::NewGuid())
$pkg = "$stage/$name"
foreach ($d in @($Destination,"$pkg/bin","$pkg/examples","$pkg/docs","$pkg/native_bootstrap/jin_runtime","$pkg/sdk/python","$pkg/jin")) {
    [IO.Directory]::CreateDirectory($d) | Out-Null
}
try {
    Copy-Item -LiteralPath "$out/qi-native.exe" -Destination "$pkg/bin/qi.exe"
    foreach ($f in 'qi_runtime_jin.dll','qic_v2.lybc','qic_v2_aot.dll','qi_lybc_aot_to_jin.exe') {
        Copy-Item -LiteralPath "$out/$f" -Destination "$pkg/bin"
    }
    Copy-Item -LiteralPath "$root/native_bootstrap/jin_runtime/qi_aot_runtime_slim.lyi" -Destination "$pkg/native_bootstrap/jin_runtime"
    Copy-Item -LiteralPath "$root/LICENSE" -Destination $pkg
    $intro = ((Get-Content "$root/README.md" -Raw) -split '## 运行和构建',2)[0]
    ($intro + '在解压目录运行 `./bin/qi.exe run examples/中文购物.qi`。更多用法见 [快速入门](docs/QUICKSTART.md)。') | Set-Content "$pkg/README.md" -Encoding utf8NoBOM
    Copy-Item -LiteralPath "$jin/NOTICE","$jin/LICENSE" -Destination "$pkg/jin"
    Copy-Item -LiteralPath "$root/examples/中文购物.qi" -Destination "$pkg/examples"
    ((Get-Content "$root/docs/QUICKSTART.md" -Raw) -split '<details>',2)[0] | Set-Content "$pkg/docs/QUICKSTART.md" -Encoding utf8NoBOM
    Copy-Item -LiteralPath "$root/docs/HZDOC.md","$root/docs/JIN_QI_TWINS.md" -Destination "$pkg/docs"
    Copy-Item -LiteralPath "$root/libraries","$root/policies" -Recurse -Destination $pkg
    Copy-Item -LiteralPath "$root/sdk/python/qi_runtime","$root/sdk/python/test_native.py","$root/sdk/python/README.md","$root/sdk/python/pyproject.toml" -Recurse -Destination "$pkg/sdk/python" -Exclude '__pycache__','*.pyc'
    $components = [ordered]@{}
    Get-ChildItem "$pkg/bin" -File | ForEach-Object { $components[$_.Name]=(Get-FileHash $_.FullName).Hash }
    $manifest = [ordered]@{version=$version; target='windows-x64'; sha256=$components; jin=(Get-Content "$root/native_bootstrap/toolchain.lock.json" -Raw | ConvertFrom-Json)}
    $manifest | ConvertTo-Json -Depth 6 | Set-Content "$pkg/RELEASE_MANIFEST.json" -Encoding utf8NoBOM
    $zip = "$Destination/$name.zip"
    [IO.Compression.ZipFile]::CreateFromDirectory($pkg, "$stage/$name.zip", 'Optimal', $true)
    [IO.Compression.ZipFile]::ExtractToDirectory("$stage/$name.zip","$stage/check")
    $installed = "$stage/check/$name"
    Push-Location $stage
    try {
        $cli = "$installed/bin/qi.exe"
        $result = & $cli run --no-cache "$installed/examples/中文购物.qi"
        if ($LASTEXITCODE -or "$result" -ne '免运费，应付金额为105元') { throw "Installed CLI error $result" }
        $replay = & $cli replay --source "$installed/policies/ai_agent_security_pack.qi" --dataset "$installed/policies/golden_ai_agent_security_pack.jsonl" --jobs 4 --json --no-cache
        if ($LASTEXITCODE -or ($replay | ConvertFrom-Json).passed -ne 26) {throw "Installed replay error $replay"}
        & $cli hzdoc encode "$installed/examples/中文购物.qi" "$stage/购物.hzdoc" --soa
        if ($LASTEXITCODE) {throw 'Installed .hzdoc encoder failed'}
        $typed = & $cli run --no-cache "$stage/购物.hzdoc"
        if ($LASTEXITCODE -or "$typed" -ne "$result") {throw 'Installed .hzdoc compiler failed'}
        [IO.File]::WriteAllText("$stage/terms.txt",'行人到银行')
        $hits = & $cli hzdoc find "$stage/terms.txt" yin2hang2
        if ($LASTEXITCODE -or ($hits | ConvertFrom-Json).candidates[0].text -ne '银行') {throw "Installed dictionary error $hits"}
        $ime = & $cli hzdoc ime yínháng
        if ($LASTEXITCODE -or ($ime | ConvertFrom-Json).candidates[0].text -ne '银行') {throw "Installed IME error $ime"}
        & $cli hanzi5 lookup 银行
        if ($LASTEXITCODE) {throw 'Installed Hanzi lookup failed'}
    } finally {Pop-Location}
    Copy-Item -LiteralPath "$stage/$name.zip" -Destination $zip -Force
    "$((Get-FileHash $zip).Hash.ToLowerInvariant())  $name.zip" | Set-Content "$Destination/SHA256SUMS.txt" -Encoding ascii
    Write-Host "PACKAGE_OK $zip"
} finally {
    if ((Split-Path -Leaf $stage) -match '^package-[a-f0-9-]{36}$') {Remove-Item -LiteralPath $stage -Recurse -Force}
}
