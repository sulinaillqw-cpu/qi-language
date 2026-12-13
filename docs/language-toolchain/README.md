# Qi 项目工具链 (`qi` CLI, v1.9.0)

CLI 直接使用 Qi 前端（`qi_frontend`，含可达函数 Tree-Shaking DCE 与进程级 AST 解析缓存）、共享 HIR、受检准备器、版本化制品编解码器（`v10–v16`，最新 `v16`）、`qi_jit` 原生机器码后端与共享 `lyi_vm`。入口二进制名为 `qi`，现已统一覆盖单文件与工程级全套命令：`new`、`check [--json]`、`run [--bounded|--profile|--trace|--no-cache|--no-dce|--daemon]`、`eval`、`repl`、`playground`、`build [--out|--no-dce|--native]`、`bindgen`、`run-artifact`、`run-native`、`test [--filter|--jobs|--metrics|--coverage|--no-cache|--json]`、`fuzz`、`replay`、`audit`、`bench`、`daemon start|status|stop`、`cartridge`、`hub serve`、`deps`、`fmt`、`fix`、`spec --ai`、`mcp`、`pack`、`debug`、`explain`、`editor`、`lsp`、`dap`。

> **v2.0-M1 零胶水宿主桥、`.qicart` v2 与 AI-to-Qi 闭环**：
> - `qi bindgen FILE.qi --lang rust-bridge` 生成 `#![forbid(unsafe_code)]` 全类型 Rust 宿主桥（覆盖 `QI_BIN_ABI_V1` + `QI_JIN_POD_ABI_V1` + `.qicart` v2 限额钳制）；`--lang jin-bridge` 生成纯 Jin 进程内 W^X x86-64 JIT / ARM64 VM 类型化 `.lyi` 桥接。
> - `qi cartridge pack | inspect | verify` 统一 `.qicart` v2 商业卡带标准（Ed25519 确定性二进制待签字节流、最小权限 `permissions`、防回滚 `version_seq`、吊销 `revoked_key_ids`），并完整透出至 `qi_host_sdk::cartridge_v2` 与 `qi_runtime_capi`。
>
> **v1.9.0 运行限额与冷启动策略**：
> - 默认 `qi run` 统一执行 **50,000,000 指令 / 10 秒**上限（支持 `--max-instructions N` / `--timeout-ms M` 自由调节）；严格沙箱 `qi run --bounded` 默认 **100,000 指令 / 1 秒**。
> - 默认开启内容寻址 SHA-256 磁盘缓存 `.qi-cache`（位于系统本地缓存目录，不污染工作区；`--no-cache` 或 `QI_NO_CACHE=1` 可关闭）与可达函数 Tree-Shaking DCE（`--no-dce` 或 `QI_NO_DCE=1` 可关闭）。
> - `qi daemon` **默认关闭**，仅在用户显式运行 `qi daemon start` 或传入 `--daemon` 时启用，默认空闲 **300 秒（5 分钟）**自动退出（0% 空闲 CPU）。传输层全面采用源自 Jin 的 **`JQN1` 24 字节二进制协议（IEEE CRC-32 强校验 + 256 位常量时间令牌鉴权）**，同步提供 **UDP 6G 零握手数据报**（0 次 TCP 3 次握手、0 `TIME_WAIT` 端口耗尽，超大响应 `> 60 KiB` 自动无感回退流通道）、**Keep-Alive 持久二进制流**（Unix 同步启用零 `unsafe` `AF_UNIX` 域套接字）与兼容旧版 JSON 入口，并结合 Jin `jind` 风格 **Wave-Particle 内存波粒热槽缓存**（含 50 ms `racy-clean` SHA-256 防竞态校验，文件改动立即失效重建），全链路保持 `qi_cli` 100% `#![forbid(unsafe_code)]`。

## 项目与本地依赖

```toml
[project]
name = "inspection_rules"

[dependencies]
math = { path = "../math_library" }
```

`qi.toml` 通过 TOML 解析器读取。项目名采用 ASCII 字母、数字、下划线和短横线，首字符允许字母、下划线和短横线。依赖 alias 使用 ASCII 标识符。路径声明支持非空 `path`，路径以声明所在包的目录为基准，也允许绝对路径和相邻包路径。依赖包同样具有 `qi.toml`，库入口为 `src/lib.qi`。417新增本地目录catalog的语义版本约束、`qi.lock`、带SHA256的安装快照及离线包接收，路径依赖也可声明版本要求。[依赖安装说明](PACKAGES_417.md)

工具递归发现各包 `src` 下的 `.qi` 文件，采用稳定路径排序，再按顺序分配 SourceId。根包逻辑源名为 `src/main.qi` 或 `src/utility/counter.qi`，依赖逻辑源名为 `deps/math/src/lib.qi`。错误、受检指令和制品中的来源信息使用同一组 SourceId 与源名。

本地依赖会检查路径存在、清单有效性、依赖循环、alias 冲突与库入口。来源目录和文件的规范路径必须落在各自声明的包根内，源目录循环和越界符号链接会得到诊断。全图相同 alias 对应同一个包，相同包可以绑定不同 alias。库中的 `src/main.qi` 会得到明确错误，依赖中的 `main` 函数由前端隔离在依赖 namespace 内。

旧工程中根 `src` 目录的无 module 文件继续共用平坦声明空间。显式 module、子目录来源和依赖来源具有 namespace。以下根包源码调用相邻 math 库。

```text
import math.lib as math

fun main() {
    assert(math.twice(6) == 12)
}
```

对应库的 `src/lib.qi` 可以包含以下内容。

```text
module lib

fun twice(value: Int) -> Int {
    return value * 2
}
```

`module utility.counter` 与 `import utility.counter as counter` 用于包内模块。限定函数使用 `counter.value()`，限定类型使用 `counter.Point`，枚举成员使用 `counter.Event::Value(...)`。一个文件中的 import 只作用于该文件。前端负责缺失模块、重复逻辑模块、alias 冲突和不可用成员的来源诊断。

## 编译与制品执行

```powershell
qi check
qi build
qi build --out 'release-one.lybc'
qi run-artifact 'release-one.lybc'
qi run --bounded --metrics
```

build 对真实 Qi 源码（支持 `qi build [FILE.qi] [--out FILE] [--no-dce]` 单文件或工程）执行分析、保留类型元数据的降低、受检准备和共享 latest 编码（当前最新生产 **`v16`**，向下兼容读取 `v10–v16`），完整保存有限 Float、函数签名、按值捕获、间接调用、受检位运算/密码学原语、原生 `Option`/`Result`、SWAR AC DFA 与批量 List/Map 操作；默认开启可达函数 Tree-Shaking DCE，使携带 `qi_std` 的 `.lybc` 产物缩小 60%–70%。默认输出 `target/qi/<项目名>-<源码身份摘要前16位>.lybc` 与同名 `.qi.json`，相同内容再次构建时逐字节核验并复用缓存。显式 `--out` 使用新文件路径，已存在的文件会产生错误；`qi build --native` 则导出 SHA-256 封装的原生 `.qiaot` 机器码。

`.lybc` 是共享运行时制品，`.qi.json` 保存工具链版本、制品 SHA256、各来源名称、源码全文与各源码 SHA256，并保留根包及依赖清单的原文与摘要。制品中的类型声明当前使用 unknown 声明 span，指令来源仍保留真实源码 span。

run-artifact 通过共享解码器读取 **`v10–v16`**，重新核验字节码、schema 和受检签名，再执行制品入口。存在 `.qi.json` 时会核对身份与 envelope 版本、制品摘要、源名、字节长度和源码摘要，并用于运行时来源诊断。仅有 `.lybc` 时可以执行，源码片段需要旁车提供。Application profile 制品需要应用 capability 宿主，通用运行命令会给出明确诊断。

build 和 run-artifact 采用有限开发配置。受检执行限制为 100000 条指令、1000 毫秒协作 deadline，stdout 和单字符串各 65536 字节，受检值和 List 另有显式额度。受检入口禁止 stdin。普通 `qi run` 中已有交互式标量执行方式继续可用。编译、codec 和 VM 的额度覆盖各自实际计量范围。

`run --bounded --metrics` 复用受检执行路径，以 version 1 JSON 记录 stdout、执行结果与真实 instructions、work、workspace、frame/slot 峰值及 ValueUsage。执行成功写 stdout，运行失败写 stderr 并返回 1，失败记录保留已消耗用量。前端与准备失败继续使用对应阶段的来源诊断。

## Qi 源码测试

```powershell
qi test
```

`tests` 下每个 `.qi` 文件都是独立测试入口，声明零参数 Unit `main`，使用 `assert(...)` 验证结果。命令逐个编译并实际执行这些 Qi 程序，分别报告 PASS 或 FAIL，出现编译错误、断言错误或额度错误时最终退出码为 1。每个测试使用全新的受检调用与运行额度。

```text
fun main() {
    assert(double(3) == 6)
}
```

项目源码中的根 `main` 声明按 parser 提供的完整 span 临时替换为空白，行数和字节位置保留，同文件中的 helper 声明继续参与测试。每个测试的逻辑源名为根目录内保留的 `src/__qi_test_<序号>.qi`，诊断源名仍为真实 `tests/...` 相对路径。应用文件中的 import 和 module 继续参与分析。工程文件保持原内容。

## 缩进格式化

```powershell
qi fmt --check
qi fmt
```

fmt 是 token-preserving 缩进格式器。它使用实际 Qi lexer 识别代码括号，按四个空格调整每行缩进，保留词法 token 的原始拼写、字符串、注释正文、行末空白和原有换行。表达式内部的空格、单行结构和语句布局保持原样。

写入前会完成所有目标文件的词法检查，验证格式化前后 token 原文及类型一致，并再次格式化确认幂等。检测到词法错误时返回失败。`--check` 发现需要修改时退出 1，文件只读。目标为本工程 `src` 与 `tests`，依赖库通过其自己的工程入口格式化。

## 独立运行包

```powershell
qi pack --out 'dist/inspection-one'
```

pack 要求新目标目录，生成真实编译的 `program.lybc`、`program.qi.json`、当前平台的 `qi-runner` 或 `qi-runner.exe`、含运行器与制品 SHA256 的 `package.json` 和启动脚本。把整个目录移到开发目录之外后，在 Windows 执行 `run.cmd`，Unix 执行 `run.sh`，脚本以自身目录定位运行器和制品。运行器也接受显式 `run-artifact` 路径。

包面向当前 CLI 的操作系统与架构，具体身份记录于 package.json。打包失败会报告不完整包的实际位置。当前包携带完整 CLI 运行器及诊断用源码身份，包内来源全文可供接收方查看。

## 编辑器与调试入口

```powershell
qi check --json
qi editor
qi debug
qi explain QI4101
qi explain LYI5021
qi lsp
qi dap
```

`check --json` 输出 version 1 诊断对象。成功对象写 stdout，失败对象写 stderr 并返回 1。每条诊断包含 severity、code、message、labels、notes，label 包含逻辑 path、start_byte、end_byte、一基 line 与 column，以及 primary 或 secondary 样式。字节偏移采用 UTF-8，列坐标采用共享 SourceMap 的 Unicode scalar 计数。

`qi editor` 为当前工程创建 `.vscode/tasks.json`，配置 check、test、build、run 四个 process task，以及匹配源码诊断的 problem matcher。已存在的 tasks.json 会产生错误，方便保留用户已有任务。编辑器任务环境需要能在 PATH 中找到 qi。依赖逻辑路径通过 manifest 的 alias 与 path 映射回实际源码文件。

`qi debug` 编译并静态准备源码，打印函数、指令、每条指令对应的源名与行列，以及源码摘要，便于定位降低结果。运行时错误同样利用共享来源 span 渲染。`qi explain` 查询 Qi 诊断说明及共享 LYI 诊断目录，未知 code 返回用法错误。

## Stdio 语言服务

`qi lsp` 启动长驻 stdio JSON-RPC 服务，stdout 只写 Content-Length 帧，服务错误写 stderr。它支持 initialize、initialized、shutdown、exit、didOpen、didChange、didClose、publishDiagnostics、completion、hover 与 definition。基础 framing 和生命周期遵循 LSP 的对应消息约定。[LSP 规范](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/)。

单帧 body 最大 8 MiB，header 总量最大 8 KiB，Content-Length 按 UTF-8 字节计数且必须唯一。未知方法返回 JSON-RPC -32601，未初始化的查询返回 -32002，非法参数返回 -32602。损坏 JSON 帧返回 -32700 后可以继续接收下一帧，非法 framing 会结束服务。shutdown 后 exit 返回 0，未 shutdown 的 exit 返回 1。

initialize 选择 rootUri 或第一个 workspaceFolder，也可以使用启动目录。服务复用现有 TOML 清单、本地依赖加载与 Qi 前端。打开和修改的文档保存在内存中，分析时覆盖对应来源，关闭文档后恢复读取磁盘内容。已有工程内的新 `src/*.qi` 文档也可作为内存来源参与分析。服务接受单调递增的文档版本，并以 UTF-16 位置发布诊断。增量 range 变更同样使用 UTF-16，切开代理对的非法位置保持上一份有效文档版本。

补全与悬浮信息覆盖已解析的顶层函数、类型、import 限定成员和常用内建函数。定义跳转还支持局部变量、赋值目标、函数与闭包参数、捕获变量、for 变量、match 载荷绑定以及结构体字段。该索引由编译器实际作用域与类型解析生成，字段按所属类型定位，泛型字段跳回模板声明，位置按当前内存来源转换为 UTF-16。依赖定义通过 manifest 解析的实际包路径返回 file URI。每次修改重新建立局部与字段索引，语义失败时保留本次失败前已检查的解析结果。语法未完成时，顶层补全沿用上一份已解析声明并解析当前 module/import header。前端分析同步完成，当前查询取消由客户端丢弃过时结果。

VS Code 扩展位于 `editors/vscode-qi`，包含语言识别、高亮、片段和直接连接 qi lsp 的纯 JavaScript 客户端。它通过 `qi.executablePath` 配置工具位置，按 full-document 同步更新未保存内容。安装步骤见[扩展说明](../../editors/vscode-qi/README.md)。

本地 VSIX 位于 `dist/qi-language-0.1.0-379.vsix`，由官方 `@vscode/vsce@4.1.1` 打包，SHA256 为 `0b4d0d91f5618ea055a6f7cbe9a00a2f858a7fe59882238b0a1c97b78520f213`。独立 VS Code 1.146.0 profile 的 `--install-extension` 已实际成功，`--list-extensions --show-versions` 返回 `qi-local.qi-language@0.1.0`。安装证据位于 `target/verification/vscode-qi-smoke/install-20261114-379-first/result.json`，同目录保留 install.log 与 list.log。

## DAP 源码调试

`qi dap` 提供有界 stdio DAP 服务，支持 initialize、launch、setBreakpoints、configurationDone、threads、stackTrace、scopes、variables、continue、next、stepIn、stepOut、pause、disconnect 与 terminate。事件包括 initialized、stopped、continued、output、exited 和 terminated。initialize 使用一基行列与文件系统路径。

launch 的 `project` 指向含 qi.toml 的工程目录，`stopOnEntry` 默认为 true。工程通过真实前端、降低和准备后执行。configurationDone 启动 worker，协议控制线程继续接收请求。断点按真实指令 span 映射到源码行，没有可执行指令的请求行返回 unverified。next 按源码位置与调用深度步过，stepIn 进入下一来源位置或调用帧，stepOut 等待返回上层帧。

执行通过共享 `run_checked_function_with_observer` 连接只读 DebugState。observer 在 pc 推进和当前指令执行前处理断点与控制请求。暂停期间保持同一程序、frame、ValueContext 和累计执行额度，并检查原取消 token 与 deadline。调试 profile 显式使用 deadline=None，其余指令、值和 List 额度继续生效。正常运行入口保留原配置。

调用栈展示真实 FunctionId 对应名称及源码位置。参数使用 `param[序号]`，局部使用 `local[序号]`，未初始化槽明确显示 `<uninitialized>`。这些名称准确对应运行时 slot，编译制品当前尚未保存源变量名映射。每次暂停的 frame 与变量句柄在继续后失效。

变量读取使用独立的有限 ValueContext，单次返回最多 100 个 children，字符串预览最多 256 个 Unicode scalar，暂停期间最多登记 4096 个检查句柄，检查 work 上限 500000。支持 scalar、Float、固定 OptionInt/ResultInt、struct、enum payload 与 List 展开。检查操作采用该独立预算，程序执行预算保持原计量。程序 stdout 在 VM 成功结束时作为 output 事件发出，运行失败输出来源诊断。

VS Code 扩展注册 `qi` debug adapter，通过配置的 qi 工具路径执行 `qi dap`，提供 `Debug Qi project` launch 配置。当前 `qi debug` 继续提供静态受检指令与来源检查。源变量名、词法作用域名称与可编辑值的语义元数据仍可继续扩展。

## 实现验证

`crates/qi_cli/tests/toolchain_cli.rs` 使用真实 Qi 程序覆盖共享 latest 制品构建与独立消费、受检 List 制品、身份篡改拒绝、可移动包运行、测试通过与失败、幂等缩进、格式化失败保持、相邻包依赖、依赖错误、模块调用、编辑器 JSON、指令来源、短路布尔表达式及聚合结构相等。

`crates/qi_cli/tests/lsp_cli.rs` 使用真实 qi lsp 子进程验证有界 framing、初始化与关闭、损坏 JSON 恢复、内存覆盖、UTF-16 诊断和增量变更、陈旧版本拒绝、补全、Hover、实际依赖 URI 跳转，以及未完成源码中的限定成员补全。VS Code 扩展的 JavaScript 已通过 Node 语法检查，JSON 配置与片段文件已通过解析检查。

`crates/qi_cli/tests/dap_cli.rs` 使用真实 qi dap 子进程验证源码断点、stepIn、next、stepOut、调用栈、slot 值、失效句柄、List/struct 展开、Float 检查、超过一秒的人工暂停、pause 与 disconnect。Map 增长用例输出 `QI_MAP_SAMPLE` 原始 JSON，记录 10、100、1000 条规模的端到端耗时与成功或真实资源拒绝结果。耗时包含进程启动、项目加载、编译与执行，单次样本用于本次原始记录。

测试执行记录由本轮集成验证补充。开发中的具体命令、失败和修复结果应以根任务保留的日志为准。

2026-11-14 的真实 VS Code 1.146.0 扩展宿主 smoke 已通过 11 项检查，独立进程退出码为 0，测试耗时 2364 毫秒。范围包含语言识别、未保存源码诊断、UTF-16、补全、Hover、定义跳转，以及实际 DAP 注册、entry 暂停、stepIn、参数值和输出终止。证据位于 `target/verification/vscode-qi-smoke/run-20261114-379-first/result.json`，同目录保留 stdout.log 与 stderr.log。Node 真实客户端协议回归另行通过 1 项。
