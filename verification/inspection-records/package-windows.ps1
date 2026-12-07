param(
    [string]$BuildDirectory,
    [string]$OutputDirectory,
    [int]$RequirementsVersion = 382,
    [string]$EditorPackage
)
$ErrorActionPreference = 'Stop'
$project = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
if (!$BuildDirectory) { $BuildDirectory = Join-Path $project "target\verification\inspection-release$RequirementsVersion\x86_64-pc-windows-msvc\release" }
if (!$OutputDirectory) { $OutputDirectory = Join-Path $project "dist\qi-inspection-$RequirementsVersion" }
if (!$EditorPackage) { $EditorPackage = Join-Path $project "dist\qi-language-0.1.0-$RequirementsVersion.vsix" }
$editorFileName = [IO.Path]::GetFileName($EditorPackage)
$OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
$archive = $OutputDirectory + '.zip'
if ((Test-Path -LiteralPath $OutputDirectory) -or (Test-Path -LiteralPath $archive)) {
    throw 'Choose a new output path for this build.'
}
$desktop = Join-Path $BuildDirectory 'qi-inspection.exe'
$compiler = Join-Path $BuildDirectory 'qi.exe'
foreach ($file in @($desktop, $compiler, $EditorPackage)) {
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Required executable is missing: $file" }
}
New-Item -ItemType Directory -Path $OutputDirectory | Out-Null
Copy-Item -LiteralPath $desktop -Destination (Join-Path $OutputDirectory 'Qi巡检记录.exe')
Copy-Item -LiteralPath $compiler -Destination (Join-Path $OutputDirectory 'qi.exe')
Copy-Item -LiteralPath $EditorPackage -Destination $OutputDirectory
foreach ($relative in @('docs\language-toolchain', 'docs\language-reference', 'docs\host-sdk', 'libraries\qi_std', 'editors\vscode-qi')) {
    $source = Join-Path $project $relative
    if (!(Test-Path -LiteralPath $source -PathType Container)) { throw "Required documentation or library is missing: $relative" }
    $destination = Join-Path $OutputDirectory $relative
    New-Item -ItemType Directory -Path (Split-Path $destination -Parent) -Force | Out-Null
    Copy-Item -LiteralPath $source -Destination $destination -Recurse
}
$rulesGuide = Join-Path $project "docs\inspection-records\RULE_CALLBACKS_$RequirementsVersion.md"
if (Test-Path -LiteralPath $rulesGuide -PathType Leaf) {
    $rulesGuideDestination = Join-Path $OutputDirectory 'docs\inspection-records'
    New-Item -ItemType Directory -Path $rulesGuideDestination -Force | Out-Null
    Copy-Item -LiteralPath $rulesGuide -Destination $rulesGuideDestination
}
foreach ($markdown in Get-ChildItem -LiteralPath $OutputDirectory -Recurse -File -Filter '*.md') {
    $content = Get-Content -LiteralPath $markdown.FullName -Raw -Encoding utf8
    $content = [regex]::Replace($content, '\[([^\]]+)\]\(F:/qi语言/([^)]+)\)', {
        param($match)
        $target = Join-Path $OutputDirectory $match.Groups[2].Value
        if (Test-Path -LiteralPath $target) {
            $relative = [IO.Path]::GetRelativePath($markdown.DirectoryName, $target).Replace('\','/')
            return '[' + $match.Groups[1].Value + '](' + $relative + ')'
        }
        return $match.Groups[1].Value + '（源码目录 ' + $match.Groups[2].Value + '）'
    })
    $content | Set-Content -LiteralPath $markdown.FullName -Encoding utf8NoBOM -NoNewline
}
$sample = Join-Path $OutputDirectory 'examples\hello'
New-Item -ItemType Directory -Path (Join-Path $sample 'src') -Force | Out-Null
@'
[project]
name = "hello"
version = "0.1.0"
'@ | Set-Content -LiteralPath (Join-Path $sample 'qi.toml') -Encoding utf8NoBOM
@'
fun make_offset(base: Int) -> fun(Int)->Int {
    return fun(value: Int) -> Int { return base + value }
}

fun main() {
    let count = 3
    let values = list_append(List<Float>(), 1.5)
    assert(list_get(values, 0) == 1.5)
    let callback = make_offset(40)
    assert(callback(2) == 42)
    println("你好，Qi")
    println(count)
}
'@ | Set-Content -LiteralPath (Join-Path $sample 'src\main.qi') -Encoding utf8NoBOM
@'
# Qi 巡检记录与开发工具

打开 Qi巡检记录.exe，新增、编辑和筛选记录。软件在当前用户的
%LOCALAPPDATA%\Qi\Inspection 中保存 inspection.sqlite3。
需要独立数据目录时，运行 Qi巡检记录.exe --data-dir "D:\我的巡检数据"。

导出生成 format_version=1 的 JSON 文件。恢复替换先校验、再确认，
确认后替换本机全部记录。跨设备交换使用导出的 JSON。
窗口关闭后重新打开，会从 SQLite 载入已提交数据。

可选择“已处理记录必须填写备注（本次会话）”。默认关闭，启用后
将记录改为已处理或导入已处理记录时需要填写备注。切换规则后
需重新预览导入文件。关闭软件后该设置恢复默认，历史记录仍可读取。

本包为 Windows x64 便携式程序。解压至普通用户可写目录后启动。
移除程序目录即可卸载程序。用户数据目录由用户自行保留或移除。

开发工具为同目录下的 qi.exe，源码扩展名为 .qi。
在 PowerShell 中进入 examples\hello，运行 ..\..\qi.exe check 和
..\..\qi.exe run --bounded。文档在 docs，VS Code 扩展在 editors。
编译和运行已打包程序所需的执行器包含在本包中。
VS Code 中使用“从 VSIX 安装”选择本包的 __EDITOR_PACKAGE__。
将 qi.executablePath 设置为本包 qi.exe 的完整路径。

本地构建身份和每个文件的 SHA256 记录在 BUILD_INFO.json。
'@.Replace('__EDITOR_PACKAGE__', $editorFileName) | Set-Content -LiteralPath (Join-Path $OutputDirectory '使用说明.md') -Encoding utf8NoBOM
$hashes = Get-ChildItem -LiteralPath $OutputDirectory -Recurse -File | Sort-Object FullName | ForEach-Object {
    [ordered]@{
        path = [IO.Path]::GetRelativePath($OutputDirectory, $_.FullName).Replace('\','/')
        bytes = $_.Length
        sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash
    }
}
[ordered]@{
    requirements_version = $RequirementsVersion
    created_utc = [DateTime]::UtcNow.ToString('o')
    target = 'x86_64-pc-windows-msvc'
    crt_linkage = 'static'
    artifact_reader_versions = @(10,11,12,13)
    artifact_writer_version = 13
    business_source_sha256 = (Get-FileHash -LiteralPath (Join-Path $project 'apps\inspection-records\src\main.qi') -Algorithm SHA256).Hash
    files = @($hashes)
} | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $OutputDirectory 'BUILD_INFO.json') -Encoding utf8NoBOM
Compress-Archive -LiteralPath $OutputDirectory -DestinationPath $archive -CompressionLevel Optimal
Get-Item -LiteralPath $OutputDirectory,$archive | Select-Object FullName,Length
