# Qi Language

**Qi Language（Qi 语言）** 是一门面向嵌入式业务规则与跨平台应用的静态强类型高级语言：使用 `.qi` 源文件，拥有独立手写前端与开发工具链，复用相邻 `F:\lianyi编程语言` 工程的共享 Typed IR、受检字节码（v10–v13）与受检虚拟机（类比 Kotlin 之于 JVM）。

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
        ┌───────┼───────────────┬─────────────────────┐
        ▼       ▼               ▼                     ▼
     qi_cli  qi_host_sdk   qi_app_runner     qi_inspection_core
   (LSP/DAP  (嵌入式规则     (Windows & Unix    (SQLite v1/v2迁移)
    Registry  计量与宿主      安全本地I/O)             │
    Release)   服务)                        ┌─────────┼─────────┐
                                            ▼         ▼         ▼
                                         Windows   Android    Apple
                                         eframe   JNI/Kotlin  C ABI/Swift
```

---

## 核心特性与当前能力

- **语言能力**（[语言参考](docs/language-reference/REFERENCE.md)）：`Int`（受检 `i64`）、`Float`（有限 `f64`）、`Bool`、`String`（UTF-8 Unicode scalar）、`Unit`、名义 `struct`/`enum`、穷尽 `match`、不可变结构共享 `List<T>` 与 `Map<K, V>`、`module`/`import`、泛型单态化、一等函数值与按值捕获闭包、短路逻辑与结构相等。
- **受控与可计量执行**（[宿主 SDK](docs/host-sdk/README.md)）：`qi_host_sdk` 对输入构造、VM 运行与输出解码分阶段记账，支持指令/工作量/槽位/深度预算、取消 token 与绝对 deadline，失败时不泄露部分输出且保留旧状态。
- **完整工具链与编辑器**（[工具指南](docs/language-toolchain/README.md)）：
  - `qi` CLI：`new`、`check`、`run`、`run --bounded [--metrics]`、`build`、`run-artifact`、`test`、`fmt`、`pack`、`debug`、`explain`、`editor`、`lsp`、`dap`。
  - 包管理与签名分发：`qi deps lock|update|bundle|publish|serve|fetch|install|keygen|publisher init|rotate|revoke|renew|export`；支持本地/自建 HTTP 签名 Registry、Ed25519 根签 `keys.json` 自动密钥轮换、防回滚与撤销清单。
  - 发布校验与更新检查：`qi release sign|verify` 与 `qi self-update --check`（Ed25519 根信任校验、防降级版本下限与工件 SHA-256 校验）。
  - VS Code 扩展 `0.1.432`（`editors/vscode-qi`）：语法高亮、异步分析、精确跳转、语义引用查找、跨文件重命名与 DAP 调试。
- **跨端共享业务示例（巡检记录）**：同一份 Qi 业务源码（[apps/inspection-records/src/main.qi](apps/inspection-records/src/main.qi)）经 Rust `qi_inspection_core`（SQLite `DELETE`/`FULL` 安全模式 + 事务化 v1→v2 迁移与冷备份回滚）接入 Windows 桌面、Android（JNI/Kotlin）与 Apple（C ABI + Swift Package）。

---

## 工作区结构

| 目录 / Crate | 说明 |
| --- | --- |
| `crates/qi_frontend` | 词法、语法、语义分析、模块、泛型单态化、闭包/函数值、List/Map 与声明级导航 |
| `crates/qi_cli` | `qi` CLI、LSP、DAP、格式化、制品运行、签名依赖/HTTP Registry 与 Release 自更新检查（`#![forbid(unsafe_code)]`） |
| `crates/qi_host_sdk` | 嵌入式宿主 SDK（可复用编译、分阶段资源控制、文件/时间/JSON/HTTP/SQLite 服务） |
| `crates/qi_app_runner` | 能力受限本地应用运行器（Windows NTFS + Unix/macOS POSIX `O_NOFOLLOW`/原子无覆盖发布后端） |
| `crates/qi_inspection_core` | 巡检记录共享核心：Qi 业务调用编排、严格 JSON 编解码、SQLite 持久化与 v1→v2 迁移引擎（`#![forbid(unsafe_code)]`） |
| `crates/qi_inspection_desktop` | 巡检记录 Windows 桌面端（`eframe` + `rfd`） |
| `crates/qi_inspection_android` & `platforms/inspection-android` | 巡检记录 Android 端（JNI `cdylib`、Kotlin/Gradle、Release 签名与 ProGuard 配置） |
| `crates/qi_inspection_apple` & `platforms/inspection-apple` | 巡检记录 Apple（macOS / iOS / iPadOS）C ABI 桥接层、头文件、Swift Package 与 XCFramework 构建脚本 |
| `crates/qi_gomoku_app` & `gomoku/` | 早期里程碑五子棋应用（Rust 外壳 + 纯 Qi 规则） |
| `apps/` & `libraries/qi_std/` | 真实业务应用（`inspection-records`、`config-checker`）、标准库 `qi_std` 及 `demo/` |
| `editors/vscode-qi/` | VS Code 语言与调试扩展（v0.1.432） |

---

## 快速开始（Windows PowerShell）

需保证相邻共享运行时目录 `F:\lianyi编程语言` 位于同级路径。

```powershell
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH

# 构建 qi CLI 并运行 demo
cargo build -p qi_cli --offline
Push-Location demo
..\target\debug\qi.exe check
..\target\debug\qi.exe run --bounded
Pop-Location

# 运行共享 VM 全部测试 + Qi 全工作区测试
cargo test --manifest-path ..\lianyi编程语言\Cargo.toml --workspace --offline
cargo test --workspace --offline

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
| **Windows x64** | 完整工具链、VS Code 扩展、桌面巡检应用、HTTP Registry & Release 验签、SQLite v1/v2 迁移 | 全工作区测试、真实 VS Code 6 阶段与升级验收、巡检窗口 30 阶段、CLI 11 命令、445/446 性能对比 | 独立第二台 Windows 机器（此前云电脑计划已取消）；正式商业 EV 代码签名 |
| **Android** | JNI 桥接、Kotlin/Gradle 工程、16 KiB ELF 对齐、Release 签名与 ProGuard 配置、真机核验脚本 | API 35 x86_64 模拟器托管 CI 16 阶段 UI 验收（`dist/qi-inspection-android-431-r2.apk`）、离线双 ABI 16 KiB 对齐核验 | 物理 arm64 手机与真实 16 KiB 页设备实机运行、正式 Release Keystore 签名归档 |
| **macOS / iOS / iPadOS** | `qi_app_runner` Unix/POSIX `local_io` 后端、`qi_inspection_apple` C ABI 库与头文件、`platforms/inspection-apple` Swift Package 与 XCFramework 脚本 | `qi_app_runner` Unix 目标交叉编译检查（x86_64/aarch64）、POSIX 路径单测、Apple C ABI 全会话周期 Rust 集成测试 | macOS / Xcode 实机编译、SwiftUI 界面与真机签名运行 |
| **公共生态** | 自建签名 HTTP Registry（`qi deps publish/serve`）、`qi release sign/verify`、`qi self-update --check`、SQLite v1→v2 迁移 | 本地真实 TCP/HTTP 端到端测试、防降级/防篡改测试、v1→v2 迁移与故障回滚测试 | 公网域名托管服务、外部团队长期生产运行数据 |

---

## 关键文档与历史阶段归档

- **项目介绍与定位**：[一页项目介绍](docs/QI_PROJECT_INTRO_20261117.md) · [三条产品定位](docs/QI_POSITIONING_20261117.md) · [438 受控执行实证](docs/QI_ADVANTAGE_EVIDENCE_20261117.md) · [Qi/Lua/Wasmtime 对照](docs/QI_LUA_WASMTIME_COMPARISON_20261117.md) · [Qi/Go/C# 先导实测](docs/QI_COMPARISON_PILOT_20261117.md)
- **语言与工程规则**：[GEMINI.md](GEMINI.md) · [语言参考](docs/language-reference/REFERENCE.md) · [函数值与闭包](docs/language-reference/FUNCTION_VALUES.md) · [工具指南](docs/language-toolchain/README.md) · [宿主 SDK](docs/host-sdk/README.md) · [CI 入口说明](CI.md) · [版本兼容政策](docs/RELEASE_COMPATIBILITY_391.md) · [SQLite 恢复基线](docs/inspection-records/STORAGE_RECOVERY_391.md)
- **里程碑交付记录**：
  - [需求 431 交付结果](docs/CONTINUATION_431_RESULTS.md)（Windows 工具链 `dist/qi-toolchain-431-r3.zip`、VS Code 0.1.432、Android APK `dist/qi-inspection-android-431-r2.apk`）
  - [需求 424](docs/CONTINUATION_424_RESULTS.md) · [需求 417 & 缺口表](docs/STABLE_RELEASE_GAPS_417.md) · [需求 408](docs/CONTINUATION_408_RESULTS.md) · [需求 401](docs/CONTINUATION_401_RESULTS.md) · [需求 394](docs/CONTINUATION_394_RESULTS.md) · [需求 391](docs/CONTINUATION_391_RESULTS.md) · [需求 388](docs/LANGUAGE_COMPARISON_388.md) · [需求 385](docs/CONTINUATION_385_RESULTS.md)
  - 历史 v0.3 重建规格与早期的五子棋里程碑保留在 [SPEC.md](SPEC.md)、[SPEC_RECOVERY.md](SPEC_RECOVERY.md)、[CONSTRUCTION_LOG.md](CONSTRUCTION_LOG.md) 与 `crates/qi_gomoku_app/`。
