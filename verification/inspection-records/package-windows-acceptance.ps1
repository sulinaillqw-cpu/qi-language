[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$BundleDirectory,
    [Parameter(Mandatory = $true)][string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$bundleRoot = (Resolve-Path -LiteralPath $BundleDirectory).Path
$outputRoot = [IO.Path]::GetFullPath($OutputDirectory)
$archive = $outputRoot + '.zip'
if ($outputRoot.StartsWith($bundleRoot.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'Place the acceptance package outside the source bundle.' }
if ((Test-Path -LiteralPath $outputRoot) -or (Test-Path -LiteralPath $archive)) { throw 'Choose a new acceptance package path.' }
$buildInfo = Get-Content -LiteralPath (Join-Path $bundleRoot 'BUILD_INFO.json') -Raw -Encoding utf8 | ConvertFrom-Json
[IO.Directory]::CreateDirectory($outputRoot) | Out-Null
Copy-Item -LiteralPath $bundleRoot -Destination (Join-Path $outputRoot 'bundle') -Recurse
foreach ($name in @('independent-windows-check.ps1', 'windows-check.ps1', 'windows-rules-check.ps1')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $outputRoot
}
$exchangeRoot = Join-Path $outputRoot 'windows-acceptance'
[IO.Directory]::CreateDirectory($exchangeRoot) | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'windows-acceptance\android-export-379.json') -Destination $exchangeRoot
@'
# Windows 独立机器验收

解压本包到普通用户可写目录。bundle中包含巡检软件与开发工具，另含实际Android导出、UI验收脚本和逐文件SHA256清单。目标需要Windows x64交互桌面、PowerShell7、Python3及py -3 launcher。无需Rust、Go、.NET SDK或项目源码。

先在本目录执行只读预检。每次选择新的证据目录。

```powershell
pwsh -NoProfile -File .\independent-windows-check.ps1 `
    -BundleDirectory .\bundle -OutputDirectory .\evidence-preflight `
    -TargetLabel '独立目标描述' -TargetRelation independent_target -Preflight
```

预检成功显示preflight_passed，ui_status为not_run，passed为false。完整验收使用新目录。

```powershell
pwsh -NoProfile -File .\independent-windows-check.ps1 `
    -BundleDirectory .\bundle -OutputDirectory .\evidence-ui `
    -TargetLabel '独立目标描述' -TargetRelation independent_target
```

执行时保持桌面解锁且处于交互会话。流程仅操作脚本启动的巡检进程和新GUID测试数据库，写入合成中文、emoji与CRLF记录，测试SQLite提交锁失败与释放重试，再完成编辑、筛选、重启、导出、Android文件恢复及再次导出。测试窗口会显示在桌面。

result.json记录目标环境、调用者提供的目标关系、包与脚本身份以及12步UI结果。target_relation为调用者标注，不自动证明这台机器独立于开发机。将完整evidence-ui目录交回，可核对result.json、原始日志、UI树、导出与SQLite文件。此入口的开发机验证与独立目标执行分别记录。

规则回调的可配置开关是本次会话设置，默认关闭。此通用12步流程沿用默认规则。需要执行回调专项时使用另一个新目录。

```powershell
pwsh -NoProfile -File .\windows-rules-check.ps1 `
    -ExePath '.\bundle\Qi巡检记录.exe' -OutputDirectory .\evidence-rules `
    -TargetRelation independent_target
```

专项覆盖开关确认、空备注拒绝、草稿与旧库保持、补备注保存、关闭允许空备注以及重开默认关闭。它也采用独立合成数据，结果与通用流程分开保存。
'@ | Set-Content -LiteralPath (Join-Path $outputRoot '验收说明.md') -Encoding utf8NoBOM
$files = @(Get-ChildItem -LiteralPath $outputRoot -File -Recurse | Sort-Object FullName | ForEach-Object {
    [ordered]@{
        path = [IO.Path]::GetRelativePath($outputRoot, $_.FullName).Replace('\', '/')
        bytes = $_.Length
        sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    }
})
[ordered]@{
    requirements_version = $buildInfo.requirements_version
    created_utc = [DateTime]::UtcNow.ToString('o')
    independent_windows_status = 'awaiting_target'
    files = $files
} | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $outputRoot 'MANIFEST.json') -Encoding utf8NoBOM
Compress-Archive -Path (Join-Path $outputRoot '*') -DestinationPath $archive
Write-Output ('Acceptance package ' + $archive)
