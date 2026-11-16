# Qi 431 Windows 工具链验收

`package-toolchain.py` 使用需求 431 的新 CLI、源码 inventory 与构建收据组装 Windows x64 工具链。收据必须为 passed，提供当前 qi.exe 的 SHA256 与目标平台。声明 static CRT 的收据还必须提供与同一程序绑定的 PE 导入检查。

```powershell
python verification/releases/431/package-toolchain.py `
  --qi-executable target/verification/continuation-431-build/qi.exe `
  --output-directory dist/qi-toolchain-431-r3 `
  --editor-template dist/qi-inspection-417-r2/qi-language-0.1.0-417.vsix `
  --source-inventory target/verification/continuation-431-core-ci/source-before.json `
  --toolchain-receipt target/verification/continuation-431-build/toolchain-receipt.json
```

实际构建路径由执行者传入。包内有 qi.exe、qi-language-0.1.432.vsix、标准库、语言及 SDK 说明、v10 至 v13 兼容制品和冻结调用者。外部 `.package-receipt.json` 的 `runtime_validation` 初始为 pending，后续运行结果保存在独立验收目录。

## 真实 VS Code

先使用真实 `code.cmd --install-extension` 将新 VSIX 安装到独立 extensions 目录，并为本次验收创建独立 user-data 目录和空工作区。工作区文件夹中可预建 `.vscode/settings.json` 指向包内 qi.exe。harness 会创建 qi.toml 和两个 Qi 源文件，已存在的同名文件必须与固定初始内容一致。

环境变量均使用绝对路径。

| 变量 | 内容 |
| --- | --- |
| `QI_VSCODE431_OUTPUT` | 新验收证据目录 |
| `QI_VSCODE431_WORKSPACE` | 本次唯一工作区根目录 |
| `QI_VSCODE431_EXTENSION` | VS Code 实际安装的 qi-local.qi-language-0.1.432 文件夹 |
| `QI_VSCODE431_CLI` | 包内 qi.exe |
| `QI_VSCODE431_PACKAGE_RECEIPT` | 新包的外部 package-receipt.json |
| `QI_VSCODE431_SCREENSHOT_SIGNAL` | 可选的新截图确认文件路径 |

启动时使用相同的 `--user-data-dir`、`--extensions-dir` 和工作区路径，增加以下参数。

```text
--disable-workspace-trust
--skip-welcome
--skip-release-notes
--extensionDevelopmentPath=<实际安装目录>
--extensionTestsPath=<本目录下vscode-acceptance.cjs的绝对路径>
```

harness 在真实 extension host 内调用 VS Code 命令和文档 API，逐文件核对已安装扩展与包内源码的摘要，并核对实际加载路径。VS Code 安装器会重排 package.json 并追加顶层 `__metadata`。该文件先核验包内原始字节摘要，再对已安装版本只移除这个安装器属性，严格比较完整 JSON 内容。原始与已安装文件的摘要及实际 metadata 均写入验收结果。其余源码继续核对字节数和 SHA256。

验收包含未保存的跨文件导航、UTF-16 诊断、查找引用、prepareRename、实际应用两文件三处修改、50,000 函数分析期间真实 `type` 输入及心跳，最后保存并执行包内 `qi.exe check`。

重命名协议的 documentChanges 版本绑定由 Rust 与协议回归检验。实际编辑器验收会记录请求前后文档版本和已应用的 WorkspaceEdit。

设置截图确认文件路径后，harness 完成断言会写 `ready-for-screenshot.json`，保留双栏窗口最多 600 秒。执行者取得真实窗口截图后创建该确认文件，harness 随即保存 `result.json`。失败也会保存包含异常和已完成阶段的 result，首次失败应保留在原目录。

本目录只包含打包与验收源码。实际安装、GUI 执行、截图和运行结果由主执行流程产生。
