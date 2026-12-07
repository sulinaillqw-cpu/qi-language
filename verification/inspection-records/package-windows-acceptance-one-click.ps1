[CmdletBinding()]
param(
    [string]$BundleDirectory = '',
    [string]$OutputDirectory = ''
)

$ErrorActionPreference = 'Stop'
$project = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
if (-not $BundleDirectory) { $BundleDirectory = Join-Path $project 'dist\qi-inspection-385' }
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $project 'dist\qi-inspection-windows-acceptance-388-r2' }
$bundleRoot = (Resolve-Path -LiteralPath $BundleDirectory).Path
$outputRoot = [IO.Path]::GetFullPath($OutputDirectory)
$archivePath = $outputRoot + '.zip'
if (Test-Path -LiteralPath $outputRoot) { throw 'Choose a new package directory.' }
if (Test-Path -LiteralPath $archivePath) { throw 'Choose a new archive path.' }
if ($outputRoot.StartsWith($bundleRoot.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Place the package outside the input product bundle.' }
$buildInfo = Get-Content -LiteralPath (Join-Path $bundleRoot 'BUILD_INFO.json') -Raw -Encoding UTF8 | ConvertFrom-Json
if ($buildInfo.requirements_version -ne 385 -or @(Get-ChildItem -LiteralPath $bundleRoot -File -Recurse).Count -ne 40) { throw 'Use the preserved 385 product bundle containing 40 files.' }
$before = @(Get-ChildItem -LiteralPath $bundleRoot -File -Recurse | ForEach-Object {
    @{ path = [IO.Path]::GetRelativePath($bundleRoot, $_.FullName).Replace('\','/'); bytes = $_.Length; sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
})
[IO.Directory]::CreateDirectory($outputRoot) | Out-Null
Copy-Item -LiteralPath $bundleRoot -Destination (Join-Path $outputRoot 'bundle') -Recurse
foreach ($name in @('independent-windows-check.ps1','windows-check.ps1','windows-rules-check.ps1','windows-check-388.ps1','windows-acceptance-one-click.ps1','开始验收.cmd')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $outputRoot
}
$fixtureDirectory = Join-Path $outputRoot 'windows-acceptance'
[IO.Directory]::CreateDirectory($fixtureDirectory) | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'windows-acceptance\android-export-379.json') -Destination $fixtureDirectory
@'
# Windows一键验收

解压后双击“开始验收.cmd”。窗口先检查文件身份、Windows x64交互桌面、PowerShell7及Python3的sqlite3，再执行通用12步和规则回调8步。操作测试窗口期间保持桌面解锁，等待结果窗口显示最终状态。

产品bundle沿用需求385的40个文件。本次需求388增加一键入口。result.json会同时记录两者版本和实际子结果。

预检缺少工具时，结果窗口会列出官方安装页面与已有便携工具的放置方式。入口可以发现PATH中的工具、tools/pwsh/pwsh.exe、tools/python/python.exe，也可显式指定PowerShellPath和PythonPath。当前进程临时使用工具路径，验收结束后恢复。

证据默认保存在当前用户LocalAppData下的Qi/Acceptance/388，每次创建新GUID目录。结果窗口显示完整路径。result.json、launcher.log、子进程日志及UI证据可共同用于复核。

仅做预检时运行以下命令。Preflight成功的passed仍为false，ui_status为not_run。

```powershell
& '.\开始验收.cmd' -NoPause -Preflight
```

指定新的证据目录和目标标注可使用以下命令。NoPause应放在首位。

```powershell
& '.\开始验收.cmd' -NoPause -OutputDirectory 'D:\Qi-evidence-388' -TargetRelation independent_target -TargetLabel '验收目标'
```

SkipRules可仅运行通用12步。完整默认流程包含两组实际UI操作。程序会使用合成数据和新数据库，原有巡检数据目录保持独立。

PowerShell7安装说明 https://learn.microsoft.com/powershell/scripting/install/installing-powershell-on-windows

Python3安装页面 https://www.python.org/downloads/windows/
'@ | Set-Content -LiteralPath (Join-Path $outputRoot '一键验收说明.md') -Encoding utf8NoBOM
$files = @(Get-ChildItem -LiteralPath $outputRoot -File -Recurse | Sort-Object FullName | ForEach-Object {
    [ordered]@{ path = [IO.Path]::GetRelativePath($outputRoot,$_.FullName).Replace('\','/'); bytes = $_.Length; sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
})
if ($files.Count -ne 48) { throw 'Expected 48 payload files before the outer manifest.' }
[ordered]@{
    requirements_version = 388
    payload_requirements_version = $buildInfo.requirements_version
    created_utc = [DateTime]::UtcNow.ToString('o')
    default_ui_steps = @{ generic = 12; rules = 8 }
    files = $files
} | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $outputRoot 'MANIFEST.json') -Encoding utf8NoBOM
foreach ($entry in $before) {
    $original = Join-Path $bundleRoot $entry.path
    $copied = Join-Path $outputRoot ('bundle/' + $entry.path)
    if ((Get-FileHash -LiteralPath $original -Algorithm SHA256).Hash.ToLowerInvariant() -ne $entry.sha256 -or
        (Get-FileHash -LiteralPath $copied -Algorithm SHA256).Hash.ToLowerInvariant() -ne $entry.sha256) { throw ('Product bytes changed ' + $entry.path) }
}
Compress-Archive -Path (Join-Path $outputRoot '*') -DestinationPath $archivePath
Write-Output ('Acceptance package ' + $archivePath)
Write-Output ('SHA256 ' + (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant())
