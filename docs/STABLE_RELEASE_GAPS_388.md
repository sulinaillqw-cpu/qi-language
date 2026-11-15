# Qi 稳定发布缺口与验收目标

需求 388，变更事件 386。核对日期 2026-11-15。状态采用当前代码、语言/工具参考和 385 实测收据，Java 业务/SQLite 对照采用 388 收据。下面的优先级与验收目标是本次发布规划建议。最终发布范围、支持平台及兼容承诺需要纳入版本计划。

当前依据支持受检业务语言和巡检样例在指定环境可用。长期生产运行、外部使用者升级与完整支持矩阵的证据仍需积累。手机真机验收保留为用户暂缓项。

## 状态口径

| 状态 | 本文含义 |
| --- | --- |
| 已实现 | 存在真实源码入口，并有本轮或明确标注轮次的实际验证 |
| 部分 | 已交付可用子集，接口范围、自动化或目标环境仍有具体差距 |
| 缺失 | 当前交付中尚无对应能力或发布机制，按计划决定是否纳入支持范围 |
| 用户暂缓 | 用户明确暂停该项验收，已完成部分及接口继续保留 |

## 当前已经交付的基础

| 项目 | 状态与范围 | 证据 |
| --- | --- | --- |
| 语言表达 | 已实现静态类型、有限 Float、短路 Bool、名义 struct/enum、match、List、Map、泛型、模块/import 和完整函数值。闭包可返回、传参及存入 struct/enum/List/Map，保存按值捕获快照 | [语言参考](F:/qi语言/docs/language-reference/REFERENCE.md) [函数值](F:/qi语言/docs/language-reference/FUNCTION_VALUES.md) |
| 编译执行和制品 | 已实现前端、共享 typed HIR、受检准备、VM、build/run-artifact。当前生成 v13，读取兼容 v10/v11/v12/v13，指令保留来源 span | [工具链](F:/qi语言/docs/language-toolchain/README.md) [385 七包结果](F:/qi语言/target/verification/continuation-385-qi-test-summary-final.json) |
| 工程工具 | 已实现真实源码 test、token-preserving 缩进 fmt、本地 path 依赖、pack、基础 LSP/DAP、VS Code 扩展。编辑器语义范围继续见缺口表 | [工具范围与验收](F:/qi语言/docs/language-toolchain/README.md) |
| SDK 与宿主能力 | 已实现 Rust Program 编译/绑定/调用、schema 值转换、取消与额度、文件/JSON/HTTP/SQLite/时钟等服务接入。Program 身份约束函数值跨调用有效性 | [SDK](F:/qi语言/docs/host-sdk/README.md) [系统服务](F:/qi语言/docs/host-sdk/APPLICATION_EXTENSIONS.md) |
| 巡检业务与存储 | 已实现业务状态、严格 JSON 形状、SQLite revision、规则闭包、失败保留旧配置和成功清预览。385 七包 317 passed，0 failed，9 ignored | [规则契约](F:/qi语言/docs/inspection-records/RULE_CALLBACKS_385.md) [实际测试摘要](F:/qi语言/target/verification/continuation-385-qi-test-summary-final.json) [形状问题复核关闭](F:/qi语言/target/verification/continuation-385-callback-review-recheck.json) |
| Windows 业务入口 | 已实际完成本机中文路径 12 步与云 Win10 12 步，另有规则 UIA 8 项。导出逐字段、数据库只读核验已记录 | [中文路径独核](F:/qi语言/target/verification/continuation-385-unicode-local-independent-audit.json) [云环境独核](F:/qi语言/target/verification/continuation-385-cloud-final-independent-audit.json) [规则 UIA](F:/qi语言/target/verification/windows-rules-385-strict-final/result.json) |
| Windows 一键入口 388-r2 | 默认无参数 Shell 关联启动与可见窗口显式 Python adapter 启动各实际完成 12+8。entry 388-r2 与 product payload 385 分列，当前环境为本机 Windows NT 10.0.26300，独立云验收对应 385 入口 | [r2 默认入口](F:/qi语言/target/verification/oneclick-388-r2-default-return/result.json) [r2 可见窗口显式入口](<F:/qi语言/target/verification/一键验收 388 r2 可见窗口/result.json>) |
| Android 样例 | API 35 x86_64 模拟器 9 阶段通过，包含文件 picker 旋转/进程重建等生命周期。两个 ABI 已打包并做静态 16 KiB 检查，APK 使用 Debug 签名 | [UI 结果](F:/qi语言/target/verification/android-ui-385-final/result.json) [385 metadata](F:/qi语言/dist/qi-inspection-android-385.build.json) |
| Map 改进与边界 | 原 CLI profile 中 Int 1000 条已成功。复合键和长字符串另有 813 个进程样本及重复观测区间，预算失败按真实结果保留 | [发布轮 Map](F:/qi语言/docs/language-reference/MAP_MEASUREMENTS.md) [键边界](F:/qi语言/docs/language-reference/MAP_KEY_BOUNDARIES.md) [385 独立审计](F:/qi语言/target/verification/continuation-385-map-complete/audit.json) |
| 成熟语言业务对照 | Go/C# 各 3 轮共 618 项，Java 3 轮 309 项业务/SQLite 检查通过。采用共同原始夹具，Java 范围为业务与存储 | [Go/C#](F:/qi语言/target/verification/continuation-385-sqlite-comparison-first/result.json) [Java](F:/qi语言/target/verification/continuation-388-java-sqlite-first/result.json) [Java 数据库独核](F:/qi语言/target/verification/continuation-388-java-sqlite-first/independent-database-audit.json) |

这些能力应作为后续发布计划的现有基础。当前仍没有同输入、同部署条件的六语言总体性能或生产率证据，业务夹具通过不能量化维护一门语言的长期收益。[选型比较](F:/qi语言/docs/LANGUAGE_COMPARISON_388.md)

一键入口最终包使用 388-r2，SHA256 `37277b436b394743091d903baf7c37c2eef3723edc2a62caff7dedb4b0fb6a86`，6758144 字节。40 个产品文件与 385 逐字节一致，新增入口兼容补丁处理已核验 owned Win32 Button/ID 1 缺少 InvokePattern 的形状。交互桌面、原生对话框激活及其他目标环境继续保留兼容边界。首 388 默认入口 9+8 后失败、r2 管道显式启动 8+8 后失败的原始结果保留，当前成功依据为 r2 默认 12+8 与可见窗口显式 12+8。[r2 包独核](F:/qi语言/target/verification/continuation-388-oneclick-r2-package-audit.json) [r2 默认独核](F:/qi语言/target/verification/continuation-388-oneclick-r2-default-audit.json) [r2 显式独核](F:/qi语言/target/verification/continuation-388-oneclick-r2-explicit-audit.json) [r2 最终汇总](F:/qi语言/target/verification/continuation-388-oneclick-r2-final-audit.json) [首 388 默认失败](F:/qi语言/target/verification/continuation-388-default-first-failure.json) [r2 管道失败](<F:/qi语言/target/verification/一键验收 388 r2 实测/result.json>)

## 按总开发成本安排的缺口

排序优先减少重复人工验证、升级破坏和交付环境成本，再按实际软件需求扩展语言和平台。P0 面向计划承诺的核心发布范围，P1 面向持续使用体验，P2 按具体产品需求选择。每项验收目标都需要记录版本、输入、环境和实际执行收据。

| 优先级 | 当前状态与具体差距 | 建议验收目标 | 当前依据 |
| --- | --- | --- | --- |
| P0 兼容与版本策略 | 部分。制品已有版本与兼容读取，SDK、源码语义、schema 值身份、JSON/storage 版本和错误码尚需形成一份对外支持承诺 | 给出支持版本表及升级/回滚策略。旧制品、旧 caller、旧快照在承诺范围逐项成功，新特性被旧入口受检拒绝。把 9 ignored 项逐项归属或解释 | [制品兼容](F:/qi语言/docs/language-toolchain/README.md) [函数值 Program 身份](F:/qi语言/docs/language-reference/FUNCTION_VALUES.md) [七包摘要](F:/qi语言/target/verification/continuation-385-qi-test-summary-final.json) |
| P0 完整回归接入 CI | 部分。存在 Windows 工作流和 pinned shared revision，但脚本当前仅执行三个明确 target、v10 gate 与 source gate，385 的七包、SDK 新能力及平台验收没有全部出现在该脚本 | 在已存在流水线追加当前语言/CLI/SDK/core/session/codec 等支持范围，保留旧 gate。为需要 GUI/Android 的项目建立明确独立 job，产出机器可读实际数量并拒绝零测试假绿。保存真实 hosted run 收据 | [workflow Windows job](F:/qi语言/.github/workflows/qi-regressions.yml:18) [pinned shared revision](F:/qi语言/.github/workflows/qi-regressions.yml:37) [ci 三个 target](F:/qi语言/scripts/ci.ps1:124) |
| P0 可复现源码和依赖交付 | 部分。Qi SDK 使用相邻 Lyi 仓库 path 依赖，SDK crate 标记 publish=false。本机产物哈希和打包验收已具备，独立接收者仍需正确 materialize 两套源码及工具链 | 对计划发布的 SDK/CLI 给出同一版本的 Qi 与 shared commit、锁文件、工具版本及来源清单。干净目录按清单构建和执行一个独立消费者，断网场景仅在计划承诺时验收缓存完整性 | [SDK 清单](F:/qi语言/crates/qi_host_sdk/Cargo.toml:5) [共享依赖](F:/qi语言/crates/qi_host_sdk/Cargo.toml:9) [CI 两仓库配置](F:/qi语言/.github/workflows/qi-regressions.yml:26) |
| P0 执行与输入信任契约 | 部分。调用、降低和 VM 具有额度，Typed 启动源码分析属于受信输入边界，协作取消依赖实际控制点 | 公布 compile/prepare/invoke/encode/decode/外部服务各阶段的计量和取消范围。对承诺输入保存大值、深度、预算失败及取消后复用的回归。若支持不受信任源码，再补编译阶段额度或进程隔离的实际验证 | [compile 入口](F:/qi语言/crates/qi_host_sdk/src/program.rs:101) [降低限额](F:/qi语言/crates/qi_host_sdk/src/program.rs:149) [operation limits](F:/qi语言/crates/qi_host_sdk/src/limits.rs:9) |
| P1 业务容量 profile | 部分。Int Map 千级成功，复合键和长字符串仍可能较早耗尽额度，更新保留不可变复制成本。巡检本身有 1000 条产品限制 | 用计划支持的真实记录长度和键形状声明完整业务容量。固定同一 profile 运行插入/查询/更新/删除成功样本及重复失败邻界，错误可诊断且取消/失败后状态一致。按实测再决定索引或持久化查询方案 | [Map 边界](F:/qi语言/docs/language-reference/MAP_KEY_BOUNDARIES.md) [巡检产品上限](F:/qi语言/apps/inspection-records/src/main.qi:124) |
| P1 包管理与 SDK 分发 | 部分。本地包和 path 依赖可用，registry 下载、语义版本约束解析和公开 SDK 包缺失，version 字段目前不提供依赖求解 | 先交付可复现本地库与独立接收流程。若计划支持公共包生态，再设计来源、锁定、完整性、版本冲突和离线错误契约，补清晰正负回归 | [manifest 路径解析](F:/qi语言/crates/qi_cli/src/project.rs:166) [本地库与工具链](F:/qi语言/docs/language-toolchain/README.md) [SDK publish 状态](F:/qi语言/crates/qi_host_sdk/Cargo.toml:5) |
| P1 编辑器精确语义与调试信息 | 部分。LSP 提供顶层及限定成员查询，局部/参数/字段/match 绑定精确索引待扩展，分析同步。DAP 当前按 slot 展示变量，fmt 只调整缩进 | 对发布声明的编辑器功能逐项明确范围。优先补真实局部绑定和未保存源码跳转，覆盖遮蔽、UTF-16、过时结果与依赖 URI。若承诺源变量名或 rename/references，再提供端到端验收 | [LSP/DAP/fmt 范围](F:/qi语言/docs/language-toolchain/README.md) [服务 capability](F:/qi语言/crates/qi_cli/src/language_server.rs:574) |
| P1 平台发布与运行矩阵 | 部分。Windows 本机/云机与 Android x86_64 模拟器已验收，arm64 native 已构建和静态检查。其他 OS/架构的产品运行尚无本轮证据 | 先公布已支持 OS/架构。对每个拟承诺环境验证启动、存储、权限、文件选择器、生命周期、取消及升级后的旧数据。iOS/Linux/macOS 如纳入范围再建立实际构建与运行收据 | [Windows 云机](F:/qi语言/target/verification/continuation-385-cloud-final-independent-audit.json) [Android metadata](F:/qi语言/dist/qi-inspection-android-385.build.json) |
| P1 应用发行与数据演进 | 部分。当前具备包身份、导入导出、SQLite revision 和实际失败处理，Android 385 是 Debug 签名。公开发行密钥、自动更新与长期迁移支持需按渠道建立 | 为选定渠道使用受控签名和可验证包身份，完成升级/回滚、旧数据库、备份恢复及失败中止验证。磁盘满、强杀及权限故障按真实支持环境设计验证，并记录数据一致性 | [Android 签名身份](F:/qi语言/dist/qi-inspection-android-385.build.json:114) [规则与历史快照](F:/qi语言/docs/inspection-records/RULE_CALLBACKS_385.md) |
| P2 语言边界扩展 | 部分/缺失。现有泛型有限推断和单态化预算可用。直接嵌套 List、部分固定容器元素、函数相等和 Qi 源语言 async/spawn 未交付。通用任意外部 C ABI 导入语法也没有本轮交付 | 根据实际软件的失败用例逐项选择，保留现有宿主并发和 SDK/JNI 接口。每项扩展需定义类型、求值、预算、制品兼容及错误语义，再增加真实源码和消费者回归 | [现有函数与容器语义](F:/qi语言/docs/language-reference/REFERENCE.md) [泛型实例限额](F:/qi语言/crates/qi_frontend/src/generics.rs:8) [AST 类型与表达式](F:/qi语言/crates/qi_frontend/src/ast.rs:108) |
| P2 长期外部使用证据 | 部分。已有多个内部消费者和真实跨平台样例，长期负载、外部团队维护成本及生产运维结果尚未由这些收据覆盖 | 在所选发布范围安排外部独立接入与版本升级试用，记录问题率、诊断耗时、维护工时及兼容结果，再调整支持承诺 | [宿主 SDK](F:/qi语言/docs/host-sdk/README.md) [业务比较与未计量工时](F:/qi语言/target/verification/continuation-385-sqlite-comparison-first/result.json) |

### 用户暂缓与待决定平台

| 项目 | 状态 | 保留的事实与后续条件 |
| --- | --- | --- |
| Android 物理手机 | 用户暂缓 | 已保留 APK、双 ABI 库、签名/对齐和模拟器证据。手机取得与真机操作等待用户恢复此项，当前规划继续推进软件和接口 |
| 实际 arm64/16 KiB 页设备运行 | 尚未验证 | 双 ABI ELF/ZIP 静态对齐已经核对。API 35 x86_64 模拟器的实际页大小为 4 KiB，目标设备运行需单独记录 |
| iOS、Linux/macOS 产品发行 | 当前范围缺少实际验收 | 是否纳入由软件目标决定，尚无依据把这些平台列入本轮已支持名单 |

Android 暂缓范围及实际环境按构建 metadata 和安装核验记录。[385 metadata](F:/qi语言/dist/qi-inspection-android-385.build.json) [模拟器与制品核对](F:/qi语言/target/verification/android-ui-385-final/identity-verification.json)

## 建议先完成的一个发布切片

以 Windows x64 巡检样例和 Rust 受检业务 SDK 为首个明确支持范围，复用已经通过的实际业务和 JSON/SQLite 证据。先完成兼容表、完整核心 CI、两仓库可复现交付及输入信任说明，再由实际消费者反馈决定包生态和语言扩展优先级。Android 继续保留已验收模拟器及构建接口，真机项等待用户恢复。

这项范围建议减少同时维护的平台、包生态与语言功能组合，需纳入最终发布计划后执行。Java 388 的 309 项业务/SQLite 通过可用于选型对照，Java UI、Android、生产 V1 request/rules 协议以及进程强杀恢复继续保留为该样本未验证范围。[Java 原始结果](F:/qi语言/target/verification/continuation-388-java-sqlite-first/result.json) [语言选择依据](F:/qi语言/docs/LANGUAGE_COMPARISON_388.md)
