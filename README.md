# Qi Language（奇语言）

**Qi Language（奇语言，奇怪的奇）** 是一门面向企业级宿主与跨平台应用的**确定性受控业务规则与策略卡带引擎（Deterministic Sandboxed Policy & Business Cartridge Engine）**：使用 `.qi` 源文件，拥有独立手写前端、多语言 C ABI / JNI / Node-API 运行时与开发工具链，复用相邻 `../lianyi编程语言` 工程的共享 Typed IR、受检字节码（v10–v13）与受检虚拟机（类比 Kotlin 之于 JVM）。

```text
src/*.qi ──► qi_frontend（词法 / 语法 / 语义 / 模块 / 泛型单态化 / 导航）
                │
                ▼
          lyi_hir::TypedProgram（共享 Typed IR）
                │
                ▼
          lyi_bytecode::VerifiedProgram（v10–v13 受检字节码）
                │
                ▼
          lyi_vm（受检虚拟机：内联标量 / 32路持久化分块 List / 扁平调用栈 / 协作额度控制）
                │
        ┌───────┼──────────────────┬──────────────────┬──────────────────┐
        ▼       ▼                  ▼                  ▼                  ▼
     qi_cli  qi_host_sdk    qi_runtime_capi / jni  qi_app_runner  qi_inspection_core
    (LSP/DAP (多租户治理      (Python / C# / Java   (Windows/Unix  (SQLite v1/v2迁移)
     replay   Schema JSON     / Go 通用 C ABI)       安全本地I/O)        │
     Registry 计量与热切)                                           ┌────┼────┐
     Release)                                                      Win  And Apple
```

---

## 核心特性与当前能力

- **语言能力**（[语言参考](docs/language-reference/REFERENCE.md)）：`Int`（受检 `i64`）、`Float`（有限 `f64`）、`Bool`、`String`（UTF-8 Unicode scalar）、`Unit`、名义 `struct`/`enum`、穷尽 `match`、不可变结构共享 `List<T>` 与 `Map<K, V>`、字面量 `[a, b, c]` / `Map { k: v }`、列表下标 `xs[i]`、复合赋值 `+=`/`-=`/`*=`/`/=`、`module`/`import`、泛型单态化、一等函数值与按值捕获闭包、短路逻辑与结构相等。
- **受控与可计量执行及多租户治理**（[宿主 SDK](docs/host-sdk/README.md)）：`qi_host_sdk` 对输入构造、VM 运行与输出解码分阶段记账，支持指令/工作量/槽位/深度预算、取消 token 与绝对 deadline，失败时不泄露部分输出且保留旧状态；内置 JSON ↔ Qi 强类型 Schema 编解码器与 `MultiTenantRuleRegistry`（Ed25519 签名源码与 `.lybc` 预编译制品零编译部署、`Arc` 原子热切换、一键回滚与连续故障自动健康回滚、**隔离预算影子双跑 Shadow Dual-Run 与字段级 diff / 一键 Promote**、结构化审计队列与 Prometheus 指标导出）。
- **通用 C ABI / JNI / Node-API 与多语言宿主 SDK**：`qi_runtime_capi`（63-bit 代际检查句柄隔离、`#![forbid(unsafe_code)]` 核心不变、`unsafe` 仅收敛于 C 边界）、`qi_runtime_jni`（零 `unsafe` 块）与 `qi_runtime_napi`（零外部依赖 N-API v6+ 原生模块）已为 **Python (`ctypes` + `QiToolGuard` + 免 Rust 预编译 `.whl`)、Node.js/TypeScript (`N-API` + `QiToolGuard` + 预编译 `.tgz`)、Go (`cgo` 含完整多租户/Shadow/网关样板，Linux & macOS CI 实测)、C# / .NET 9 (`P/Invoke`)、Java (`JNI`)** 提供全功能绑定与零泄漏验证。
- **企业规则标准库（`libraries/qi_std`）与官方安全策略包（`policies/`）**：
  - `qi_std.decimal`：受检定点数（scale `0..=12`、五种显式舍入模式、防溢出与除零保护）；
  - `qi_std.pattern`：Thompson NFA 线性时间正则匹配（`O(|states|*|text|)`，防 ReDoS，支持内联 `(?i)`/`(?-i)`/`(?i:...)`/`(?:...)` 标志组与 `prepare` / `compile_icase` / `batch_is_match` / `compile_set` 编译态 NFA 复用）；
  - `qi_std.text`：纯 Qi 字符串工具集（ASCII 大小写归一化、空白修剪、`contains` / `contains_icase_ascii`、`index_of`、`split`、`replace_all`、前后缀裁剪等）；
  - `qi_std.net`：纯 Qi URL / IPv4 / CIDR / 混淆 IP（十六进制、八进制、十进制整数、简写点分、IPv6 loopback/ULA/link-local/mapped-v4）识别与 SSRF 出站防护模块；
  - `qi_std.datetime`：无隐式时钟依赖的纯逻辑 RFC3339 / 工作日 / 有效期 / 变更窗口计算；
  - `policies/ai_agent_security_pack.qi` 与 `policies/packs/`：开箱即用 AI Agent 六大安全域护栏卡带（SQL / DLP / Shell / SSRF / Finance / CMDB，26 条黄金与对抗回放用例）及 4 个可独立组合的模块化策略包。
- **完整工具链与编辑器**（[工具指南](docs/language-toolchain/README.md)）：
  - `qi` CLI：支持**免 `qi.toml` 单文件执行与即时求值**（`qi check/run/fmt <FILE.qi>`、`qi eval <EXPR>`，自动挂载内置 `qi_std`）及**零外部依赖本地交互式 Web Playground（`qi playground`）**；工程命令涵盖 `new [--template crm|cmdb|guardrail]`、`check`、`run --bounded [--metrics]`、`build`、`run-artifact`、`test`、`replay`（历史单据 JSONL 黄金回归录制与字段级 Diff 对比）、`cartridge keygen|sign|verify`（支持 Ed25519 单钥及 `keys.json` 根信任轮换）、`hub serve`（零 `unsafe` 多租户签名卡带控制面：Ed25519 根信任轮换、吊销清单、Shadow Diff 导出、SIEM JSONL/Webhook 审计、Prometheus `/metrics` 与 Web 运维台）、`fmt`、`pack`、`debug`、`explain`、`editor`、`lsp`、`dap`。
  - 包管理与签名分发：`qi deps lock|update|bundle|publish|serve|fetch|install|keygen|publisher init|rotate|revoke|renew|export`；支持本地/自建 HTTP 签名 Registry、Ed25519 根签 `keys.json` 自动密钥轮换、防回滚与撤销清单。
  - 发布校验与更新检查：`qi release sign|verify` 与 `qi self-update --check`（Ed25519 根信任校验、防降级版本下限与工件 SHA-256 校验）。
  - VS Code 扩展 `0.1.432`（`editors/vscode-qi`）：语法高亮、独立单文件与工程级异步分析、内置 `qi_std` 符号补全、文档格式化（`textDocument/formatting`）、精确跳转、语义引用查找、跨文件重命名、DAP 调试、`qi_std` 企业规则片段及一键 `Qi: Replay Golden Dataset` / `Qi: Verify Signed Cartridge` 命令。
- **跨端共享业务示例（巡检记录）**：同一份 Qi 业务源码（[apps/inspection-records/src/main.qi](apps/inspection-records/src/main.qi)）经 Rust `qi_inspection_core`（SQLite `DELETE`/`FULL` 安全模式 + 事务化 v1→v2 迁移与冷备份回滚）接入 Windows 桌面、Android（JNI/Kotlin）与 Apple（C ABI + Swift Package）。

---

## 工作区结构

| 目录 / Crate | 说明 |
| --- | --- |
| `crates/qi_frontend` | 词法、语法、语义分析、模块、泛型单态化、闭包/函数值、List/Map 与声明级导航 |
| `crates/qi_cli` | `qi` CLI（含 `qi replay` 黄金回归）、LSP、DAP、格式化、制品运行、签名依赖/HTTP Registry 与 Release 自更新检查（`#![forbid(unsafe_code)]`） |
| `crates/qi_host_sdk` | 嵌入式宿主 SDK（可复用编译、内置 `qi_std`、JSON Schema 编解码、多租户签名热切与可观测性、分阶段资源控制、`#![forbid(unsafe_code)]`） |
| `crates/qi_runtime_capi` | 通用多语言 C ABI 动态/静态库与头文件 `qi_runtime_capi.h`（63-bit 代际句柄隔离，支持编译/制品加载/限额熔断/取消/多租户热切） |
| `crates/qi_runtime_jni` | 通用 Java JNI 动态库桥接层（零 `unsafe` 块，透传 `qi_runtime_capi::api`） |
| `crates/qi_runtime_napi` | 零外部依赖 Node-API（N-API v6+）原生模块桥接层，直接支持 Node.js 18–24+ / TypeScript |
| `sdk/` | 多语言宿主标准 SDK：`python`（`pyproject.toml` + `QiToolGuard`）、`node`（`@qi-lang/runtime` + `.d.ts` + `QiToolGuard`）、`dotnet`（.NET 9 NuGet 元数据）、`java`（Maven `pom.xml` + JNI）、`go`（cgo 源码） |
| `examples/` | 端到端旗舰样板：`mcp_guardrail_proxy`（零依赖 Stdio MCP 安全护栏代理 + Streamable HTTP/SSE MCP 网关，支持签名 `.lybc` 热更新/影子双跑/自动回滚）、`go_crm_cmdb_gateway`（Go 高并发多租户 CRM/CMDB HTTP 网关）、`python_ai_agent_guardrail` 与 `python_crm_cmdb_gateway` |
| `policies/` | 官方开箱即用企业安全策略包（`ai_agent_security_pack.qi`：SQL/DLP/Shell/SSRF/Finance/CMDB）与 `qi replay` 黄金用例集 |
| `scripts/verify-enterprise-suite.ps1` | 一键离线全量企业回归门禁（Rust 全工作区 + `qi_inspection_core --release` + Release 构建 + `qi_std` + Python/Node/.NET/Java 四语言 + 旗舰样板 + Stdio/HTTP MCP 网关 + 官方策略包回放 + 预编译 wheel 独立验包 + VS Code 扩展 + 1 万条 replay/4 万次压测） |
| `scripts/stage-release-archive.py` | 跨平台发版打包脚本（Windows/Linux/macOS 自包含归档、PEP 427 免 Rust Python `.whl` 与 `@qi-lang/runtime` 预编译 `.tgz`，配套 `.github/workflows/qi-release.yml` 自动发版） |
| `.github/workflows/qi-enterprise-sdk.yml` | 跨平台多语言 CI 工作流（Windows + Ubuntu + macOS arm64，覆盖 Go cgo 网关、macOS Swift/XCFramework 桥接实测与预编译 wheel 独立验包） |
| `crates/qi_app_runner` | 能力受限本地应用运行器（Windows NTFS + Unix/macOS POSIX `O_NOFOLLOW`/原子无覆盖发布后端） |
| `crates/qi_inspection_core` | 巡检记录共享核心：Qi 业务调用编排、严格 JSON 编解码、SQLite 持久化与 v1→v2 迁移引擎（`#![forbid(unsafe_code)]`） |
| `crates/qi_inspection_desktop` | 巡检记录 Windows 桌面端（`eframe` + `rfd`） |
| `crates/qi_inspection_android` & `platforms/inspection-android` | 巡检记录 Android 端（JNI `cdylib`、Kotlin/Gradle、Release 签名与 ProGuard 配置） |
| `crates/qi_inspection_apple` & `platforms/inspection-apple` | 巡检记录 Apple（macOS / iOS / iPadOS）C ABI 桥接层、头文件、Swift Package 与 XCFramework 构建脚本 |
| `crates/qi_gomoku_app` & `gomoku/` | 早期里程碑五子棋应用（Rust 外壳 + 纯 Qi 规则） |
| `apps/` & `libraries/qi_std/` | 真实业务应用（`inspection-records`、`config-checker`）、标准库 `qi_std` 及 `demo/` |
| `editors/vscode-qi/` | VS Code 语言与调试扩展（v0.1.432） |

---

## 快速开始（[免 Rust 3 分钟上手指南](docs/QUICKSTART.md) · Windows PowerShell 源码构建）

需保证相邻共享运行时目录 `../lianyi编程语言` 位于同级路径。

```powershell
# 确保 Cargo 工具链在 PATH 中（默认位于用户目录 .cargo\bin）
$env:PATH = (Join-Path $env:USERPROFILE '.cargo\bin') + ';' + $env:PATH

# 构建 qi CLI，体验单文件执行 / 即时求值 / 本地 Web Playground
cargo build -p qi_cli --offline
.\target\debug\qi.exe eval "[10, 20, 30][1] + 22"
.\target\debug\qi.exe run policies\packs\sql_readonly.qi
# .\target\debug\qi.exe playground   # 浏览器访问 http://127.0.0.1:8788

# 运行 demo 工程
Push-Location demo
..\target\debug\qi.exe check
..\target\debug\qi.exe run --bounded
Pop-Location

# 运行共享 VM 全部测试 + Qi 全工作区测试
cargo test --manifest-path ..\lianyi编程语言\Cargo.toml --workspace --offline
cargo test --workspace -j 2 --offline

# 构建 Release CLI 与多语言 C ABI / JNI / N-API 动态库
cargo build --release -j 2 -p qi_cli -p qi_runtime_capi -p qi_runtime_jni -p qi_runtime_napi --offline

# 运行 qi_std 企业规则标准库全部测试（decimal / pattern / datetime / enterprise_rules 等）
Push-Location libraries\qi_std
..\..\target\release\qi.exe test
Pop-Location

# 多语言宿主 SDK 实测（正常执行 + 死循环/超时熔断 + 取消 + 零句柄泄漏）
python sdk\python\test_qi_runtime.py
node sdk\node\test_qi_runtime.mjs
dotnet run --project sdk\dotnet\QiRuntime\QiRuntime.csproj
javac -d sdk\java\out sdk\java\src\dev\qi\runtime\*.java; java -cp sdk\java\out dev.qi.runtime.QiSmokeTest

# 旗舰样板、MCP 安全代理、HTTP 签名 .lybc 自动回滚、审计回流 replay 与 1 万条压测
python examples\python_ai_agent_guardrail\demo_guardrail.py
python examples\python_ai_agent_guardrail\demo_middleware_replay.py
python examples\python_crm_cmdb_gateway\demo_gateway.py
python examples\python_crm_cmdb_gateway\demo_http_pull_hotswap.py
node examples\mcp_guardrail_proxy\test_mcp_proxy.mjs
python verification\benchmark_10k_soak.py
.\target\release\qi.exe replay --source examples/python_crm_cmdb_gateway/tenant_acme_v1.qi --dataset examples/python_crm_cmdb_gateway/golden_crm_quotes.jsonl

# 或一键执行全部离线企业回归门禁（生成 target\verification\enterprise-suite\result.json 回执）
.\scripts\verify-enterprise-suite.ps1

# 验证 Unix / macOS local_io 后端编译（通过已安装的 Unix 目标）
cargo check -p qi_app_runner --target x86_64-linux-android --offline
cargo check -p qi_app_runner --target aarch64-linux-android --offline

# 检查 Android APK 的 16 KiB ELF 对齐（离线）
python verification/inspection-records/android-device-16kib-check.py --apk dist/qi-inspection-android-431-r2.apk --offline-only
```

---

## 性能优化实测（同口径 445 巡检先导基准）

在保持既有受检资源契约、99 项共同业务用例与全量回归测试 100% 通过的前提下，共享 VM 完成四项核心优化：**标量内联免堆分配**（`Int`/`Bool`/`Float`/`OptionInt`/`ResultOkInt`）、**32 路结构共享持久化分块 `List`**、**扁平可复用调用帧槽位栈**、以及 **deadline 时钟检查节流（取消标志仍逐指令检查）**。

在 Windows x64 上使用与需求 445 相同的长驻基准控制器（3 进程 × 5 批 × 10 次调用）实测对比：

| 场景（批平均 p50，单位 µs） | 优化前（445 基线） | 优化后（446） | 加速比 |
| --- | ---: | ---: | ---: |
| `add-10` | 487.60 | **103.39** | **4.72×** |
| `edit-10` | 523.52 | **112.70** | **4.65×** |
| `filter-10` | 161.13 | **36.65** | **4.40×** |
| `import_replace-10` | 1,416.24 | **334.77** | **4.23×** |
| `add-100` | 4,348.51 | **1,038.22** | **4.19×** |
| `edit-100` | 4,797.09 | **1,130.33** | **4.24×** |
| `filter-100` | 1,570.13 | **368.25** | **4.26×** |
| `import_replace-100` | 16,570.68 | **4,052.51** | **4.09×** |
| 长驻整轮 CPU（`ready→done`） | 1,781–1,813 ms | **422–438 ms** | **~4.15×** |
| 长驻生命周期峰值内存 | 8.77 MiB | **8.98 MiB** | 持平 |

> 仍需客观说明：Qi 当前采用受检字节码解释执行，绝对延迟仍高于原生编译的 Go / .NET JIT；其核心取舍在于低内存占用（~9 MiB）与细粒度指令/工作量/取消控制。完整 445 基线与三语言说明见 [QI_COMPARISON_PILOT_20261117.md](docs/QI_COMPARISON_PILOT_20261117.md)。

---

## 平台验证矩阵（如实声明边界）

| 平台 / 目标 | 当前已实现内容 | 已验证范围 | 仍需目标硬件/外部环境的验收项 |
| --- | --- | --- | --- |
| **Windows x64** | 完整工具链（含单文件执行、`qi eval`、`qi playground`、`qi replay`、`qi hub`）、`qi_runtime_capi` / `qi_runtime_jni` / `qi_runtime_napi`、Python/Node/.NET 9/Java 宿主 SDK 与 AI Agent/CRM/MCP 样板、VS Code 扩展、桌面巡检应用、HTTP Registry & Release 验签、SQLite v1/v2 迁移 | 全工作区测试、`qi_std` 全套标准库与对抗边界测试、Python 3.12 / Node.js / .NET 9 / OpenJDK 8 实机熔断与零泄漏回归、AI 框架适配器与 MCP Stdio/HTTP 网关、官方安全策略包回放与预编译 `.whl` 独立验包、445/446 性能对比 | Go cgo 本地未装 Go（已由 Ubuntu x64 / macOS arm64 GitHub CI 实测）；商业 EV 代码签名 |
| **Linux x64 & macOS arm64** | 跨平台 CLI、C ABI / JNI / N-API 原生库、Go cgo SDK 与高并发网关、Python `.whl` / Node `.tgz` 预编译包、`qi_app_runner` POSIX 后端、`qi_inspection_apple` + Swift Package / XCFramework | GitHub Actions Ubuntu x64 & macOS arm64 CI：全量原生构建、`qi_std`、策略包回放、Python/Node/Java/Go cgo 网关、MCP 网关、预编译 wheel 独立验包、macOS `swift test` 与 `xcodebuild -create-xcframework` | iOS / iPadOS 真机签名与 SwiftUI 界面运行 |
| **Android** | JNI 桥接、Kotlin/Gradle 工程、16 KiB ELF 对齐、Release 签名与 ProGuard 配置、真机核验脚本 | API 35 x86_64 模拟器托管 CI 16 阶段 UI 验收（`dist/qi-inspection-android-431-r2.apk`）、离线双 ABI 16 KiB 对齐核验 | 物理 arm64 手机与真实 16 KiB 页设备实机运行、正式 Release Keystore 签名归档 |
| **公共生态** | 自建签名 HTTP Registry（`qi deps publish/serve`）、`qi release sign/verify`、`qi self-update --check`、SQLite v1→v2 迁移 | 本地真实 TCP/HTTP 端到端测试、防降级/防篡改测试、v1→v2 迁移与故障回滚测试 | 公网域名托管服务、外部团队长期生产运行数据 |

---

## 关键文档与历史阶段归档

- **演进战略与项目定位**：[下一阶段演进目标（2026–2027）](docs/QI_NEXT_STAGE_GOALS_20261207.md) · [多语言对比与选型准则](docs/LANGUAGE_STRATEGY_AND_SELECTION_GUIDE_20261207.md) · [一页项目介绍](docs/QI_PROJECT_INTRO_20261117.md) · [三条产品定位](docs/QI_POSITIONING_20261117.md) · [438 受控执行实证](docs/QI_ADVANTAGE_EVIDENCE_20261117.md) · [Qi/Lua/Wasmtime 对照](docs/QI_LUA_WASMTIME_COMPARISON_20261117.md) · [Qi/Go/C# 先导实测](docs/QI_COMPARISON_PILOT_20261117.md)
- **语言与工程规则**：[GEMINI.md](GEMINI.md) · [语言参考](docs/language-reference/REFERENCE.md) · [函数值与闭包](docs/language-reference/FUNCTION_VALUES.md) · [工具指南](docs/language-toolchain/README.md) · [宿主 SDK](docs/host-sdk/README.md) · [CI 入口说明](CI.md) · [版本兼容政策](docs/RELEASE_COMPATIBILITY_391.md) · [SQLite 恢复基线](docs/inspection-records/STORAGE_RECOVERY_391.md)
- **里程碑交付记录**：
  - [需求 431 交付结果](docs/CONTINUATION_431_RESULTS.md)（Windows 工具链 `dist/qi-toolchain-431-r3.zip`、VS Code 0.1.432、Android APK `dist/qi-inspection-android-431-r2.apk`）
  - [需求 424](docs/CONTINUATION_424_RESULTS.md) · [需求 417 & 缺口表](docs/STABLE_RELEASE_GAPS_417.md) · [需求 408](docs/CONTINUATION_408_RESULTS.md) · [需求 401](docs/CONTINUATION_401_RESULTS.md) · [需求 394](docs/CONTINUATION_394_RESULTS.md) · [需求 391](docs/CONTINUATION_391_RESULTS.md) · [需求 388](docs/LANGUAGE_COMPARISON_388.md) · [需求 385](docs/CONTINUATION_385_RESULTS.md)
  - 历史 v0.3 重建规格与早期的五子棋里程碑保留在 [SPEC.md](SPEC.md)、[SPEC_RECOVERY.md](SPEC_RECOVERY.md)、[CONSTRUCTION_LOG.md](CONSTRUCTION_LOG.md) 与 `crates/qi_gomoku_app/`。
