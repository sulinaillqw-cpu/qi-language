# 需求394 Windows 候选交付脚本

包装使用 Python 3.11 及以上版本，验收使用 Windows x64 上的 PowerShell 7。`PythonPath` 显式指定带 sqlite3 的 Python 3 程序，本机验证使用 `D:\新建文件夹\python.exe`。

## 包装

先取得本轮构建的两个程序和最终源码清单，在 PowerShell 中设置 `$sourceInventory` 为该清单的完整路径，再执行下列命令。输出目录、同名 ZIP 及外部收据均须使用新路径。

```powershell
$python = 'D:\新建文件夹\python.exe'
$project = 'F:\qi语言'
$bundle = Join-Path $project 'dist/qi-inspection-394'
& $python -B -X utf8 (Join-Path $project 'verification/releases/394/package-windows-candidate.py') `
    --build-directory (Join-Path $project 'target/verification/continuation-394-build-windows-second/build/x86_64-pc-windows-msvc/release') `
    --output-directory $bundle `
    --editor-template (Join-Path $project 'dist/qi-inspection-382/qi-language-0.1.0-382.vsix') `
    --source-inventory $sourceInventory `
    --toolchain-receipt (Join-Path $project 'target/verification/continuation-394-build-windows-second/toolchain-receipt.json')
if ($LASTEXITCODE -ne 0) { throw '候选包装失败，请查看保留的输出与错误' }
```

程序复制、文档、标准库、规则说明、391 兼容与存储政策、v10 至 v13 制品和对应源码、四个冻结 caller 均进入逐文件清单。兼容制品、源码与 caller 先核对 policy 所记录的冻结摘要。VSIX 采用 382 包的容器元数据，扩展文件全部来自当前 `editors/vscode-qi/package.json` 的显式 files 集合。包内 Markdown 调整为可随包访问的相对链接，VSIX 中的扩展文件保持当前源码字节。

包装同时生成候选目录、`<候选目录>.zip` 与 `<候选目录>.package-receipt.json`。`BUILD_INFO.json` 包含负载大小与 SHA256，外部收据记录该清单与 ZIP 的摘要。

CRT 默认为 `unverified`。只有传入的 394 成功工具链收据明确提供 PE 导入检查，两程序的大小与 SHA256 均匹配，逐程序记录 `dynamic_crt_detected=false`，且导入清单通过动态 CRT 名称检查，才记录 `static`。`requested_crt_linkage=static` 单项仍保持 `unverified`。PE 导入检查范围见随包工具链收据，独立 Windows 运行验收另行记录。

## 预检

将 ZIP 解压到全新可写中文路径后，将 `$receivedBundle` 设置为包含 `BUILD_INFO.json` 的目录，将 `$packageReceipt` 设置为本次外部收据的完整路径。在上述变量和 `$project`、`$python` 已设置的 PowerShell 7 终端中执行下列命令。

```powershell
& (Join-Path $project 'verification/releases/394/verify-windows-candidate.ps1') `
    -BundleDirectory $receivedBundle `
    -OutputDirectory (Join-Path $project 'target/verification/候选394 预检') `
    -PythonPath $python `
    -PackageReceipt $packageReceipt `
    -TargetRelation development_machine `
    -Preflight
if ($LASTEXITCODE -ne 0) { throw '候选预检失败，请查看 result.json' }
```

预检核对负载精确文件集合、大小与 SHA256，验证外部收据指向的清单，并核对冻结 UI helper、规则脚本与交换夹具。预检只启动 Python 探针，结果为 `status=preflight_passed`、`preflight_passed=true`、`passed=false`、`ui_status=not_run`、`passed_stages=0`。

## 实际20阶段验收

在已解锁的交互桌面与可见 PowerShell 7 终端中执行下列命令。验收输出继续使用全新路径，本机 fresh 目录运行的关系标为 `development_machine`。

```powershell
& (Join-Path $project 'verification/releases/394/verify-windows-candidate.ps1') `
    -BundleDirectory $receivedBundle `
    -OutputDirectory (Join-Path $project 'target/verification/候选394 实际20阶段') `
    -PythonPath $python `
    -PackageReceipt $packageReceipt `
    -TargetRelation development_machine
if ($LASTEXITCODE -ne 0) { throw '实际验收失败，请查看 result.json 与原生日志' }
```

适配器按固定 SHA256 继承 388 helper 的12个通用阶段及 385 规则脚本的8个阶段，通过独立子进程执行。Python 适配仅在该子进程的 PATH 中生效。只有20阶段名称、顺序、成功状态、程序摘要和最终负载核对全部满足，结果才为 `passed=true`。

## 本轮控制证据

证据位于 `target/verification/continuation-394-package-controls-20261115-194118-829a7909/result.json`。两组正常预检通过，缺失文件、多余文件、文件篡改、外部收据锚定失败、冻结 caller 变更、冻结制品变更及必要条目缺失共七组被拒绝。另有错误构建收据拒绝检查、ZIP 内容与包目录逐字节比较、逐文件摘要检查、VSIX 当前源码检查，以及显式 Python 适配器的中文参数检查。控制运行全部停留在预检范围，实际产品与 UI 执行另行登记。
