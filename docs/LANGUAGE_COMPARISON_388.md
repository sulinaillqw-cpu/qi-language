# Qi 与成熟语言的选型比较

需求 388，变更事件 386。整理日期与官方资料访问日均为 2026-11-15。Qi 的事实基线采用当前源码、385 验收与语言参考，Map 性能演进另标明被冻结的 382 CLI 身份。下述选型建议依据工程职责和已有验证范围推导。

## 为什么选择 Qi

当一个软件确实需要把业务规则放进嵌入式语言，并要求宿主统一检查参数形状、来源诊断、指令与值操作额度、取消以及返回值身份时，Qi 已有一条可以实际接入的执行链。业务函数和返回的闭包可以跨同一 Program 的多次调用使用，宿主可在规则配置失败时保留原闭包。巡检样例已把新增、编辑、导入校验放在 Qi，共享 Rust core 再接 Windows 和 Android 界面。这种组合适合规则相对小、接口稳定、团队愿意长期维护前端和 VM 的应用。[宿主 SDK](F:/qi语言/docs/host-sdk/README.md) [函数值契约](F:/qi语言/docs/language-reference/FUNCTION_VALUES.md) [实际规则回调](F:/qi语言/docs/inspection-records/RULE_CALLBACKS_385.md)

采用 Qi 需要把语言、运行时、工具、兼容策略和平台宿主的维护成本纳入项目。跨平台业务复用、模块化和自主修改源码，在其他语言中同样可以做到。Qi 当前有依据的选择理由是项目已经提供的整合方式，以及团队是否需要并愿意维护这条受检边界。现有业务对照没有记录可比较的人工作业时数，语言间开发效率和总体成本尚无量化结论。[Go/C# 业务与 SQLite 收据](F:/qi语言/target/verification/continuation-385-sqlite-comparison-first/result.json)

如果目标主要是尽快交付常规 Windows 数据录入、列表、报表和文件操作，C#/.NET 的 WPF 控件、数据绑定与现成部署方式更直接。网络服务或独立命令行优先考虑 Go，已有 JVM 团队和 Java 组件的业务系统优先考虑 Java。需要明确内存布局、底层设备接口或原生库集成时，优先评估 C 或 Rust。每个选择仍需结合团队现有代码、目标平台和依赖。[WPF](https://learn.microsoft.com/en-us/dotnet/desktop/wpf/overview/) [Go 工具](https://pkg.go.dev/cmd/go) [Java 打包](https://docs.oracle.com/en/java/javase/25/jpackage/packaging-overview.html) [Rust ownership](https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html)

## 相同标准下的比较

C# 是语言，.NET 提供运行时、基础库和部署工具。下面将两者合写为一个工程选择，并保留语言和平台职责的区别。[C# 与 .NET](https://learn.microsoft.com/en-us/dotnet/csharp/tour-of-csharp/overview)

| 标准 | Qi 当前实现与边界 | C | Rust | Go | Java | C# / .NET |
| --- | --- | --- | --- | --- | --- | --- |
| 学习与表达 | 类型、函数、名义 struct/enum、match、泛型、List/Map、按值捕获函数值和模块可用。语法面较小，调用受支持类型和有限推断约束，宿主集成仍需 Rust/平台知识 | 核心语言与 ABI 接口直接，指针、生命周期和库约定增加工程负担 | enum、match、泛型、trait 与 ownership 表达丰富，借用和生命周期需要学习 | 显式错误返回、接口、泛型与统一工具适合服务和 CLI，桌面控件需额外选择 | 泛型、类库、JDBC 与 JVM 工具体系适合既有业务栈，平台和构建体系也需要学习 | 语言、LINQ、async 与 .NET 框架可覆盖业务应用，具体 UI 框架决定平台范围 |
| 执行与性能 | 当前 Qi 前端降低到受检字节码，由共享 VM 执行。没有本仓库 C/Rust/Go/Java/C# 同业务的完整性能排名 | 常见实现编译为原生代码，C 标准本身不指定完整编译及调用流程 | 常见工具链产出原生程序，具体性能取决于数据结构、优化和依赖 | `go build` 产出可执行文件，运行时承担 GC 与调度 | HotSpot 具有解释和分层编译机制，运行特征需要结合预热、GC 与负载 | .NET 有 JIT 和 Native AOT 部署方式，AOT 有反射、动态加载等约束 |
| 内存与资源控制 | schema/Program 身份、受检值和指令、引用复制、深度等额度约束嵌入执行。取消和 deadline 在实际控制点检查，启动源码分析属于受信输入边界 | 手动分配释放、指针与外部资源管理通常由程序及库负责 | safe Rust 的 ownership/借用由编译器检查，unsafe/FFI 仍需满足契约 | 自动内存管理，文件、数据库资源及并发数据访问仍需显式协议 | JVM 自动管理堆，原生调用、资源释放、数据一致性仍有独立责任 | CLR GC 管理托管堆，非托管资源按 Dispose/句柄等机制管理 |
| 并发 | Qi 源语言当前没有已交付的 async/spawn 接口。巡检并发由宿主 worker、session、取消和 SQLite 事务实现 | 线程与同步受语言版本、系统和库实现约束 | 线程、channel、Mutex、Send/Sync 等可组合，仍需设计锁与业务一致性 | goroutine、channel 和同步原语直接可用，共享可变数据必须遵守内存模型 | 线程和并发库可用，现代 JDK 另有虚拟线程。388 样本使用 JDK 17 | .NET 提供 Task 与 async/await，UI 线程、取消与资源一致性需要设计 |
| 桌面与移动 | Windows 原生宿主和 Android JNI/Kotlin 宿主已实际验收。Qi 负责业务，控件、文件 picker、生命周期与打包由宿主承担 | 需选择系统 API 或 UI 库并建立平台集成 | 可接原生系统与第三方 UI，框架及平台能力需按项目验证 | 服务/CLI 工具完善，GUI/移动需要选库和平台适配 | JavaFX 与 jpackage 可用于桌面。Android 使用 ART/DEX 与 Android 平台 API | WPF 面向 Windows，MAUI 覆盖规定的桌面/移动平台，iOS 构建需要 Mac |
| 生态与部署 | `build/test/fmt/pack`、LSP、DAP 和本地 path 库可用。尚未交付 registry 依赖解析及公开 SDK 包，当前 Rust SDK 使用相邻仓库路径 | 标准库之外的构建、包、UI 和部署由选定工具链组织 | Cargo 清单、锁文件和包工具已具备系统化依赖管理 | go.mod/go.sum 与 build/test/fmt 等工具集成 | JDK 工具、构建/依赖工具和 JDBC 组件需组合，jpackage 可携带裁剪运行时 | .NET SDK、包和发布工具可组合，框架依赖、自包含、Native AOT 分别评估 |

表中成熟语言行为采用官方材料核对。C 的标准范围与释放规则、Rust 的 ownership/并发/unsafe、Go 的语言/GC/内存模型/模块、Java 的运行时与平台、.NET 的 GC/AOT/UI 分别见文末来源。学习成本和适用场景属于基于这些职责的判断，尚无本项目的受控生产率实验。

## Qi 的安全属性应如何理解

Rust ownership 主要处理程序内存访问及相关类型契约，Java 和 .NET 的托管运行时承担堆内存管理。Qi 的额度、schema 身份和来源错误处理嵌入调用中的值契约与资源消耗。软件可以同时使用这些机制，例如当前 Qi 宿主和共享运行时由 Rust 实现，再给业务函数施加受检额度。它们需要分别验证，不能由“Rust 写成”或“有指令额度”推出整个应用的安全结论。[Rust ownership](https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html) [Rust unsafe](https://doc.rust-lang.org/book/ch20-01-unsafe-rust.html) [JVM GC](https://docs.oracle.com/en/java/javase/25/gctuning/introduction-garbage-collection-tuning.html) [.NET GC](https://learn.microsoft.com/en-us/dotnet/standard/garbage-collection/fundamentals) [SDK 控制边界](F:/qi语言/docs/host-sdk/README.md)

当前受检路径提供协作取消与有限资源 profile。普通 Typed 源码启动分析没有硬抢占契约，宿主能力所执行的文件、网络和数据库操作需要各自的超时、权限及事务控制。若产品以后接收不受信任源码，需要单独验收编译阶段和宿主隔离边界。[编译入口](F:/qi语言/crates/qi_host_sdk/src/program.rs:101) [调用额度](F:/qi语言/crates/qi_host_sdk/src/limits.rs:9) [系统能力接口](F:/qi语言/docs/host-sdk/APPLICATION_EXTENSIONS.md)

## 本仓库已经实际验证的范围

| 证据 | 实际范围 | 可以支持的结论 |
| --- | --- | --- |
| 385 Qi 七包回归 | 317 passed，0 failed，9 ignored | 该冻结源码和实际执行测试覆盖的行为通过，未执行的 ignored 项继续保留身份 |
| Windows 385 | 规则 UIA 8 项、本机中文路径 12 步、Win10 云电脑通用入口 12 步，导出逐字段核对和 SQLite 只读 quick_check | 现有 Windows 样例和这些环境中的业务入口可用 |
| Windows 一键入口 388-r2 | 本机默认无参数 Shell 关联启动通过 12+8 项，可见窗口显式 Python 经 adapter 启动另通过 12+8 项。产品 payload 版本 385 | 最终 r2 入口在当前本机环境通过，默认入口与显式入口各有实际收据，独立云环境证据属于 385 轮 |
| Android 385 | API 35、x86_64 模拟器 9 阶段，安装 APK 与 native payload 身份核对、两个 ABI 的静态 16 KiB 对齐检查 | 模拟器 UI/生命周期和当前 APK 的构建身份通过，物理手机由用户暂缓 |
| Go/C# 385 SQLite 对照 | 同一份 74 个业务快照、4 组共 25 步操作与存储用例，两个实现各 3 轮，合计 618 个业务/存储检查及 6 次独立进程重开 | 这些业务和存储需求也能用 Go、C# 实现，结果可按共同夹具核对 |
| Java 388 SQLite 对照 | 同一份 74 个业务快照、25 步操作及 4 个 SQLite 专项，每轮 103 项，3 轮合计 309 passed，0 failed，3 次独立 JVM 重开 | Java 实现通过这份业务/存储夹具，Python 只读核对 234 个原始期望数据库及 12 个专项数据库 |

上述证据各自保留其环境和执行范围。[七包摘要](F:/qi语言/target/verification/continuation-385-qi-test-summary-final.json) [Windows 规则](F:/qi语言/target/verification/windows-rules-385-strict-final/result.json) [本机中文路径独立复核](F:/qi语言/target/verification/continuation-385-unicode-local-independent-audit.json) [385 云电脑独立复核](F:/qi语言/target/verification/continuation-385-cloud-final-independent-audit.json) [388-r2 默认入口](F:/qi语言/target/verification/oneclick-388-r2-default-return/result.json) [388-r2 可见窗口显式入口](<F:/qi语言/target/verification/一键验收 388 r2 可见窗口/result.json>) [Android UI](F:/qi语言/target/verification/android-ui-385-final/result.json) [Android 构建身份](F:/qi语言/dist/qi-inspection-android-385.build.json) [Go/C# SQLite](F:/qi语言/target/verification/continuation-385-sqlite-comparison-first/result.json) [Java SQLite](F:/qi语言/target/verification/continuation-388-java-sqlite-first/result.json) [Java 数据库独核](F:/qi语言/target/verification/continuation-388-java-sqlite-first/independent-database-audit.json)

固定实测版本用于复现这些样本。Go 为 1.27.4，C# 对照使用 .NET SDK 9.0.311，Java 为 Microsoft OpenJDK 17.0.14+7、Xerial SQLite JDBC 3.50.3.0，实际 SQLite 3.50.3，JSON 使用 Jackson-core 2.18.2。版本选择沿用本机试验环境，本文没有进行生产支持周期或安全维护版本选型。Java 样本范围为业务和 SQLite，Java UI、Android、虚拟线程、生产 V1 request/rules 协议以及进程强杀恢复尚未在这份 Java 收据中验证。[Go/C# 版本记录](F:/qi语言/target/verification/continuation-385-sqlite-comparison-first/result.json) [Java 版本与范围](F:/qi语言/target/verification/continuation-388-java-sqlite-first/result.json)

### 一键入口的最终身份与兼容范围

最终入口包为 `qi-inspection-windows-acceptance-388-r2.zip`，6758144 字节，SHA256 `37277b436b394743091d903baf7c37c2eef3723edc2a62caff7dedb4b0fb6a86`。49 个文件、48 个 manifest payload 均已核对，其中 40 个产品文件与 385 逐字节一致。当前两次 r2 成功运行均来自本机 Windows NT 10.0.26300、System32 启动目录，独立云机的 12+8 证据继续对应 385 轮。[r2 包独核](F:/qi语言/target/verification/continuation-388-oneclick-r2-package-audit.json) [r2 默认入口独核](F:/qi语言/target/verification/continuation-388-oneclick-r2-default-audit.json) [r2 显式入口独核](F:/qi语言/target/verification/continuation-388-oneclick-r2-explicit-audit.json) [r2 最终汇总](F:/qi语言/target/verification/continuation-388-oneclick-r2-final-audit.json)

历史结果继续保留。首 388 显式 Python 运行曾通过 20 项，随后默认启动完成 9 项通用和 8 项规则后在 native-import-preview 失败。r2 的管道启动显式 Python 运行完成 8+8 项后失败，可见窗口启动的实际运行另通过 12+8 项。这些收据分别登记各次启动形态和结果，失败原因按原始错误保留。[首 388 显式成功](<F:/qi语言/target/verification/一键验收 388 实测/result.json>) [首 388 默认失败](F:/qi语言/target/verification/continuation-388-default-first-failure.json) [r2 管道启动失败](<F:/qi语言/target/verification/一键验收 388 r2 实测/result.json>)

r2 增加 owned Win32 `Button`/ID 1 缺少 UIA InvokePattern 时的受控调用兼容，窗口 PID、控件类、ID 和句柄仍需核验。验收依赖交互式桌面及可激活的 owned 原生对话框，其他系统版本、对话框形状和启动形态仍按实际环境验收。[r2 默认入口独核](F:/qi语言/target/verification/continuation-388-oneclick-r2-default-audit.json)

### 性能数据能回答什么

原 CLI 固定 100000 指令、1000 ms profile 下，同一 Int Map 样本在当前实现中 10/100/1000 条均成功，分别消耗 499/4189/41089 指令。旧样本的 100/1000 条耗尽指令额度。发布轮端到端耗时包含启动、加载、编译和执行，结果支持这次 Map 实现改进，语言间速度比较还需要共同业务、相同输入、部署条件和重复采样。[Map 发布轮证据与 profile](F:/qi语言/docs/language-reference/MAP_MEASUREMENTS.md)

复合键继续采用 Qi 深相等，基础键原生查找仍线性扫描，Map 更新保持不可变语义并复制相应 List。385 的 813 个实际进程样本记录了复合键和长字符串在固定额度下的成功及预算失败。不同键形状和操作会在远低于 1000 条时达到额度，具体数字属于完整样本工作量的观测区间。接入时应使用自己的业务源和 profile 测量容量。[Map 键与预算边界](F:/qi语言/docs/language-reference/MAP_KEY_BOUNDARIES.md) [完整测量](F:/qi语言/target/verification/continuation-385-map-complete/result.json)

## 具体软件选择

| 软件需求 | 当前优先选择 | 选择 Qi 时应有的实际需求 |
| --- | --- | --- |
| 单平台 Windows 离线巡检、台账、常规表单报表 | C#/.NET，结合 WPF 等 Windows UI 方案 | 需要在宿主里持续维护一套受检规则，并愿意承担 Qi 工具链与宿主成本 |
| 网络 API、后台同步、自动化 CLI | Go，或团队已有的 Java/.NET 栈 | 服务需要执行带明确数据契约和额度的业务函数，宿主仍负责连接、认证和并发 |
| 已有 JVM 数据系统与 JDBC 组件 | Java | Qi 被嵌入已有宿主的收益足以覆盖新增语言/VM 集成。当前没有 Java 宿主 SDK 交付证据 |
| 设备协议、原生库、精细内存布局或底层组件 | Rust 或 C，按既有 ABI 与约束选定 | Qi 只承接上层受限业务规则，底层能力由宿主封装 |
| Windows 与 Android 共享同一业务规则 | 当前 Qi 样例已证明这条路径可行，也应比较成熟语言的共享 core 方案 | 可接受 Rust core、Windows UI、JNI/Kotlin 和平台构建分别维护 |
| 面向大众的多平台移动应用 | 按平台要求选择原生工具或合适的跨平台 UI 框架 | Qi 作为业务层嵌入，目标手机、系统、权限和上架流程另行验收 |

## 宿主仍需交付的内容

- 界面与平台生命周期，包括 Windows 控件、Android Activity、文件 picker、旋转/进程恢复和可访问性。
- 持久化与外部能力，包括 SQLite 事务、revision 冲突、导入预览、失败恢复、文件权限、HTTP 和超时。
- 执行组织，包括 Program 编译和绑定、值转换、worker、取消传播、错误展示、规则版本切换与对象有效期。
- 发布与维护，包括各架构构建、包身份、签名密钥、升级/回滚、依赖漏洞修复和兼容测试。

当前巡检规则界面配置捕获的布尔规则，SDK 提供受信源码的编译和调用接口。任意终端用户脚本编辑、授权发布和热更新治理需要相应产品工作。规则配置失败保留旧闭包、成功清除旧预览以及历史快照读取已在本轮契约中明确。[规则回调](F:/qi语言/docs/inspection-records/RULE_CALLBACKS_385.md) [engine 配置](F:/qi语言/crates/qi_inspection_core/src/engine.rs:121) [session 预览失效](F:/qi语言/crates/qi_inspection_core/src/session.rs:469)

## 官方来源

以下均为 2026-11-15 实际访问的官方原始资料。版本化 Java 文档说明该版本能力，实际 Java 对照使用的 JDK 版本另按执行收据登记。

| 主题 | 官方资料 |
| --- | --- |
| C 标准范围 | [ISO/IEC 9899:2024](https://www.iso.org/standard/82075.html) |
| C 分配释放 | [GNU C Library，Freeing after Malloc](https://sourceware.org/glibc/manual/latest/html_node/Freeing-after-Malloc.html) |
| Rust ownership | [The Rust Programming Language，Ownership](https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html) |
| Rust 并发 | [The Rust Programming Language，Concurrency](https://doc.rust-lang.org/book/ch16-00-concurrency.html) |
| Rust unsafe/FFI | [The Rust Programming Language，Unsafe Rust](https://doc.rust-lang.org/book/ch20-01-unsafe-rust.html) |
| Cargo 依赖身份 | [Cargo.toml and Cargo.lock](https://doc.rust-lang.org/cargo/guide/cargo-toml-vs-cargo-lock.html) |
| Go 语言 | [Go specification](https://go.dev/ref/spec) |
| Go 自动内存管理 | [Go GC guide](https://go.dev/doc/gc-guide) |
| Go 并发访问 | [Go memory model](https://go.dev/ref/mem) |
| Go 模块 | [Go modules reference](https://go.dev/ref/mod) |
| Go 工具 | [cmd/go](https://pkg.go.dev/cmd/go) |
| Java 执行机制 | [HotSpot tiered compilation](https://docs.oracle.com/en/java/javase/25/vm/java-hotspot-virtual-machine-performance-enhancements.html) |
| Java GC | [HotSpot GC introduction](https://docs.oracle.com/en/java/javase/25/gctuning/introduction-garbage-collection-tuning.html) |
| Java 并发 | [Virtual threads](https://docs.oracle.com/en/java/javase/25/core/virtual-threads.html) |
| Java 桌面打包 | [jpackage overview](https://docs.oracle.com/en/java/javase/25/jpackage/packaging-overview.html) |
| JavaFX | [OpenJFX documentation](https://openjfx.io/openjfx-docs/) |
| Android Java 平台 | [Android Runtime](https://source.android.com/docs/core/runtime) |
| C# 与平台 | [C# overview](https://learn.microsoft.com/en-us/dotnet/csharp/tour-of-csharp/overview) |
| .NET GC | [GC fundamentals](https://learn.microsoft.com/en-us/dotnet/standard/garbage-collection/fundamentals) |
| .NET 并发 | [Task-based asynchronous programming](https://learn.microsoft.com/en-us/dotnet/standard/parallel-programming/task-based-asynchronous-programming) |
| .NET 原生部署 | [Native AOT](https://learn.microsoft.com/en-us/dotnet/core/deploying/native-aot/) |
| Windows UI | [WPF overview](https://learn.microsoft.com/en-us/dotnet/desktop/wpf/overview/) |
| 多平台 UI | [.NET MAUI supported platforms](https://learn.microsoft.com/en-us/dotnet/maui/supported-platforms?view=net-maui-10.0) |

稳定发布还需完成的工作见[发布缺口与验收目标](F:/qi语言/docs/STABLE_RELEASE_GAPS_388.md)。
