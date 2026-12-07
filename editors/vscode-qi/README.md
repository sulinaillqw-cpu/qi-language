# Qi Language for VS Code

扩展提供 `.qi` 文件识别、TextMate 高亮、声明与断言片段，并通过纯 JavaScript 客户端连接 `qi lsp`。诊断、补全、悬浮信息、定义跳转、引用查询和重命名直接调用本机 Qi 工具链。

## 安装

1. 使用包含 `qi lsp` 的工具链二进制。
2. 在 VS Code 执行 `Developer Install Extension from Location` 并选择本目录。也可以把本目录完整复制到用户扩展目录，例如 Windows 的 `%USERPROFILE%\.vscode\extensions\qi-local.qi-language-0.1.0`，随后执行 `Developer Reload Window`。
3. 打开包含 `qi.toml` 的工程目录，在设置中把 `qi.executablePath` 指向实际 `qi.exe` 或 `qi`。默认值通过 PATH 查找。
4. 打开 `.qi` 文件，通过 Problems 面板查看诊断，通过补全、Hover 和 Go to Definition 使用语言服务。

需求431的Windows工具链包包含可直接安装的 `qi-language-0.1.432.vsix`。在 VS Code 的扩展视图执行 Install from VSIX，或使用以下命令。

```powershell
code --install-extension '.\dist\qi-toolchain-431-r3\qi-language-0.1.432.vsix'
```

历史379包由官方 `@vscode/vsce@4.1.1` 打包，并在独立 VS Code 1.146.0 profile 中实际安装成功，安装清单确认 `qi-local.qi-language@0.1.0`。该历史证据位于 `target/verification/vscode-qi-smoke/install-20261114-379-first`。417包采用标准VSIX容器组装当前扩展源码，文件身份记录在417发行收据中。

本地目录安装和用户扩展目录加载方式可参照 VS Code 官方说明。[本地目录安装](https://code.visualstudio.com/updates/v1_74), [扩展目录加载](https://code.visualstudio.com/api/working-with-extensions/publishing-extension)。

可在工作区设置中配置工具路径。

```json
{
  "qi.executablePath": "/path/to/qi",
  "qi.traceServer": false
}
```

路径修改后会重新启动服务，也可执行 `Qi Restart Language Server`。启动错误和协议日志显示在 `Qi Language Server` 输出频道。扩展没有 npm 运行依赖，直接由 VS Code 的 Node extension host 运行。

## 支持范围

语言服务同时支持含 `qi.toml` 的工程工作区与无 `qi.toml` 的独立 `.qi` 单文件（自动挂载内置 `qi_std` 符号用于补全与诊断），未保存的已打开文件通过内存 overlay 参与分析，并支持 `textDocument/formatting` 文档格式化。位置采用 UTF-16。源码诊断复用真实 Qi 前端。

补全与 Hover 提供已解析的顶层函数、类型、import 限定成员和一组常用内建函数的签名说明。定义跳转还支持局部变量、赋值目标、函数与闭包参数、捕获变量、for 变量、match 载荷绑定及结构体字段。字段按编译器推导的所属类型定位，泛型字段定位到模板声明。未保存修改参与分析，返回位置采用 UTF-16，依赖定义返回实际包路径的 file URI。关闭文档后重新使用磁盘文本。

帧体上限为 8 MiB，header 上限为 8 KiB。分析在后台执行，编辑、取消和关闭请求由协议线程处理。查询队列限制为64项和1 MiB参数，已被新版本取代的结果会失效。服务当前采用单根工作区和 full-document 同步。

通过 Shift+F12 查询引用，通过 F2 重命名。跨文件编辑依据声明身份生成，已打开文件绑定文档版本。冲突、依赖缓存编辑和字段所属类型仍未解析的情况会返回错误。详情及可验证边界见[需求431重命名说明](../../docs/language-toolchain/RENAME_431.md)。

扩展提供 `Qi` 调试类型。通过 Run and Debug 创建 `Debug Qi project` 配置，`project` 指向含 qi.toml 的目录，`stopOnEntry` 默认为 true。适配器使用配置的工具路径执行 `qi dap`，支持源码断点、单步、继续、暂停、调用栈与变量展开。参数和局部以准确的运行时 slot 名称显示为 `param[序号]`、`local[序号]`，后续可以补充源变量名映射。

```json
{
  "version": "0.2.0",
  "configurations": [{
    "type": "qi",
    "request": "launch",
    "name": "Debug Qi project",
    "project": "${workspaceFolder}",
    "stopOnEntry": true
  }]
}
```

`qi debug` 提供静态受检指令与源码位置检查。DAP 通过共享 VM 的 pre-instruction observer 执行真实暂停与单步，独立检查预算用于只读变量预览。调试 profile 的 deadline=None，原有指令和值预算保持显式限制。

## 客户端协议回归

测试通过小型 VS Code API 替身加载真实 extension.js，并启动实际 qi lsp 子进程，覆盖未保存文本诊断、UTF-16、编辑清错、补全、Hover、定义跳转和磁盘内容保持。

```powershell
$env:QI_TEST_BIN = (Resolve-Path '.\target\release\qi.exe').Path
node --test '.\editors\vscode-qi\test\protocol.test.cjs' '.\editors\vscode-qi\test\commands.test.cjs'
```

QI_TEST_BIN 需要指向本轮工具链。未提供该变量时，测试明确报告 skip。需求431的客户端协议回归包含4项，实际 VS Code 宿主验收结果由本轮发行收据记录。

## 真实扩展宿主 smoke

`test/vscode-smoke.cjs` 导出 `run`，供 VS Code 的 `--extensionTestsPath` 加载。它在真实 extension host 中调用 vscode API，验证语言识别、未保存诊断、UTF-16、补全、Hover、定义跳转，以及实际 DAP 启动、stepIn、参数值和输出终止。它使用 Node 标准库与内置 vscode API。

运行时使用独立 workspace、user-data-dir 和 extensions-dir，并通过 `--extensionDevelopmentPath` 指向本目录。测试工作区需准备 qi.toml、配置正确 qi.executablePath 的 .vscode/settings.json，以及以下 src/main.qi。

```text
fun helper(value: Int) -> Int {
    return value + 1
}
fun main() {
    println(helper(4))
}
```

QI_VSCODE_SMOKE_RESULT 可指定结果 JSON 路径。测试完成后宿主自动退出，日志与结果记录实际通过或失败状态。启动参数约定见[VS Code 扩展测试文档](https://code.visualstudio.com/api/working-with-extensions/testing-extension)。

Windows 可使用 `test/run-vscode-smoke.ps1`，传入 CodePath、QiPath 和一个新的 OutputDirectory。脚本创建完整隔离环境，以 Hidden 方式启动独立测试实例，并保留 stdout.log、stderr.log 和 result.json。已有用户编辑器的配置与扩展目录由其自身实例使用。

2026-11-14 在官方便携版 VS Code 1.146.0 中实际执行通过，11 项检查全部完成，进程退出 0，耗时 2364 毫秒。结果文件为项目根目录下 `target/verification/vscode-qi-smoke/run-20261114-379-first/result.json`，同目录保留原始宿主日志。测试使用实际 vscode API 与实际 qi lsp/qi dap 子进程，覆盖了本说明中的编辑和调试入口。
