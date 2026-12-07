# Qi 当前能力与实际软件开发边界审查

日期：2026-11-12。需求确认版本：**178**。本轮为只读源码审查与候选需求规划；没有修改产品、共享源码或 SPEC，没有运行 Cargo、探针、游戏或用户数据。本文件的源码结论与历史执行结果分别列出，尚未实现的设计不计作现有能力。

## 1. 结论与实际可做范围

当前 Qi 可以表达固定字段的文本校验、整数计算、分支分类、循环统计等小型 CLI 业务，也可作为宿主调用的规则语言。这个判断来自现有类型、函数、控制流和字符串操作；它不等于已经完成首个非游戏实用工具的需求及验收，更不证明完整桌面、网络服务或数据应用的开发链已具备。

首个实际用途的候选见 [PRACTICAL_TOOL_PROPOSAL.md](PRACTICAL_TOOL_PROPOSAL.md)，输入、输出及拒绝条件先见 [PRACTICAL_TOOL_ACCEPTANCE.md](PRACTICAL_TOOL_ACCEPTANCE.md)；能力建设的取舍见 [QI_PRACTICAL_ROADMAP.md](QI_PRACTICAL_ROADMAP.md)。这些文件是本轮规划，不是新增语言能力或已经通过的应用测试。

## 2. 源码能力审查表

| 项目 | 当前真实能力与边界 | 源码证据 |
| --- | --- | --- |
| 标量、函数与流程 | String、Bool、检查过的 i64 整数；函数参数、可标注返回类型、递归、固定类型局部重赋、if/else、while、for、break/continue、带值 return。没有浮点类型；裸 return 不可用 | [TypeName](crates/qi_frontend/src/ast.rs#L53)、[语句](crates/qi_frontend/src/ast.rs#L75)、[返回/参数 AST](crates/qi_frontend/src/ast.rs#L25) |
| 文本与固定容器 | 拼接、包含、Unicode 字符访问/替换、整数解析和格式化；预导入固定 OptionInt/ResultInt 的构造、判断和取值函数。后两者不等于泛型 Option/Result，也不能写作任意源码类型注解 | [预导入枚举](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L335)、[运行时值](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L66)、[类型解析](crates/qi_frontend/src/parser.rs#L196) |
| 数组/List/Map | 源码类型、表达式与运行时值模型中没有可用的数组/列表/Map、集合字面量或通用索引操作。编译器自己使用的 Rust Vec/HashMap 不构成 Qi 用户能力；字符串字符访问也不是数组 API | [类型](crates/qi_frontend/src/ast.rs#L53)、[完整表达式形状](crates/qi_frontend/src/ast.rs#L209)、[VM Value](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L66) |
| struct/enum/match | 尚无用户自定义记录、变体或匹配语法。顶层只解析 fun，语句模型没有 match；共享层既有固定 OptionInt/ResultInt 不能替代用户定义类型。C1 九项设计已采纳，登记细节仍为草稿 | [顶层解析](crates/qi_frontend/src/parser.rs#L132)、[语句](crates/qi_frontend/src/ast.rs#L75)、[C1 登记草稿状态](DATACORE_C1_REGISTRY_DRAFT.md#L3) |
| 多文件与模块 | 顶层 src/*.qi 排序后共同分析，跨文件函数调用可用；函数名全局唯一。已有 HIR 模块身份，但源码没有 import、命名空间、访问控制、包解析或嵌套目录模块加载。不能简写成“完全不支持多文件”，也不能称完整模块系统 | [文件加载](crates/qi_cli/src/main.rs#L207)、[全局函数登记](crates/qi_frontend/src/sema.rs#L120)、[名称调用解析](crates/qi_frontend/src/sema.rs#L941) |
| 项目清单 | qi.toml 存在性检查可用，没有清单解析与依赖解析；源码发现规则仍是当前 src 顶层 | [存在性与目录读取](crates/qi_cli/src/main.rs#L208) |
| 文件/系统 I/O | Qi 没有公开的文件打开/读写/遍历 API，也没有网络、数据库、进程启动 API。CLI Rust 使用文件系统加载源码和建项目，这些操作不是业务 Qi 程序可调用的接口。path_is_absolute 只做词法路径分类 | [封闭预导入名称解析](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L390)、[路径函数](../lianyi编程语言/crates/lyi_stdlib/src/lib.rs#L65)、[CLI 加载](crates/qi_cli/src/main.rs#L233) |
| stdin、stdout | 普通 run 有 read_line、print/println；输入仅返回 String，输出是执行成功后才交付的缓冲。bounded 执行拒绝 stdin，具体问题见下一节 | [输入指令](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L996)、[Print/Println](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L1141)、[CLI 运行链](crates/qi_cli/src/main.rs#L289) |
| 宿主 API 扩展 | Rust 可以通过 run_function/limited 入口调用 Qi 函数、传递已有 Value。这是宿主→语言方向；没有 Qi→任意动态宿主回调的公开注册接口。调用目标是封闭的项目函数/builtin/stdlib，新增能力需要明确 API/指令/验证接入 | [宿主调用](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L521)、[VM 配置](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L457)、[CallTarget](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L627)、[未知函数拒绝](crates/qi_frontend/src/sema.rs#L947) |
| CLI 命令与分发 | 实现 new/check/run、run --bounded、help/version；没有 CLI build/pack/test/fmt。共享 Rust write_artifact 能写 v10，但 CLI 未接入完整构建/reader/独立运行与分发链，不能把 writer 存在当作已经打包 | [实际分派](crates/qi_cli/src/main.rs#L89)、[共享 writer](../lianyi编程语言/crates/lyi_build/src/lib.rs#L73)、[现有黄金 reader 边界](scripts/verify-artifact-v10.ps1#L238) |

表中的“不支持”来自当前封闭 AST、预导入、调用和命令分派的源码审查。本轮没有执行数组、Map、struct/enum/match、import、文件 API 或 build/pack 的新拒绝用例，不能把静态核对写成新负例测试通过。

## 3. 批量文本工具必须先说清的 I/O 与进程契约

### 3.1 输入不提供独立 EOF/错误结果

InputLine 使用 `stdin().read_line(&mut line)`，忽略其 Result，再移除尾部 CR/LF，向 Qi 只交付 String。正常 EOF 与空行都可能得到空串；读取失败没有独立可恢复的错误值。不能把它描述为已有 `Option<String>` 或 `Result<String, IoError>`，也不能承诺任意二进制输入或原样保留文件换行。[实际实现](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L996)。

普通 run 可读取进程 stdin；带 limits 的 VM 入口在读取前报 CapabilityDenied，CLI bounded 因而不能直接采用当前 read_line 做交互或流式输入。[拒绝位置](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L997)、[CLI 模式分流](crates/qi_cli/src/main.rs#L298)。首个工具应先约定记录数/结束条件、空行和提前 EOF 的含义，不默认“读到空串就是 EOF”。

### 3.2 print 不是即时终端输出

Print/Println 追加 VM 内部 stdout String；成功完成后 VmExecution 才返回该缓冲，CLI 随后打印。因此在 read_line 前调用 print 不会即时显示提示，也没有语言级 flush、流式输出或业务 stderr 接口。[缓冲追加](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L1141)、[成功返回](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L1186)、[CLI 输出](crates/qi_cli/src/main.rs#L74)。

运行失败返回 RuntimeError，没有把此前 stdout 缓冲一起交付的接口；不能假定先输出校验报告、再 assert(false)，最终还能取得该报告。CLI 在成功路径还用 println 打印整个 VM stdout，额外追加一次换行；如果 Qi 已用 println 结束报告，会再多一个末尾换行。精确输出验收须明确这一行为，不能以 trim_end 比较冒充逐字节相同。[运行错误传播与 stdout](crates/qi_cli/src/main.rs#L289)、[CLI println](crates/qi_cli/src/main.rs#L78)。

### 3.3 业务退出码尚不能由 Qi 自主设置

main 必须零参数并返回 Unit，没有 argv、exit(status) 或 stderr 的预导入入口。CLI 自身成功退出 0；仅 Usage 错误退出 2，布局/已存在目标/前端/运行错误均退出 1。布局错误不是 2。[入口约束](crates/qi_frontend/src/sema.rs#L182)、[CLI 错误映射](crates/qi_cli/src/main.rs#L46)、[成功/失败输出](crates/qi_cli/src/main.rs#L74)。

因此“校验有错但完整输出报告并返回约定非零业务码”不是当前已有的完整契约。首版候选验收必须在报告内容和退出行为之间明确取舍；若要求新增通道或业务状态 API，需要另行登记，不能由隐藏的 Rust 校验代码替代 Qi 业务。

## 4. Rust 运行时与 Rust 业务替代的区别

Rust 实现词法/解析/语义分析、字节码降级、VM 和标准库原语，是语言的实现方式，不构成 Qi 不能开发软件的理由。系统调用最终由宿主实现也很正常；只要 Qi 有明确可调用的语言 API，这仍是 Qi 的可用能力，例如现有 read_line。

应用审查应逐项记录业务在哪里执行：字段拆解、校验规则、分类、计算、统计和报告生成若由 Qi 源码完成，既有 CLI/VM 仅负责编译、执行和输送约定数据，可形成纯 Qi 业务逻辑工具的验收。若这些业务转移到 Rust 再只让 Qi 调用结果，必须写成 Rust 业务实现或混合应用，不能据此声称 Qi 已覆盖对应业务能力。

Rust 宿主管理文件、窗口、线程或外部连接时，还应单独列出 Qi 暂无的系统入口、部署依赖和宿主责任。当前实用工具的需求规划不自动授权增加宿主插件或系统权限，也不以继续游戏测试证明一般软件能力。

## 5. 已执行证据与本轮未执行项

版本 128 留存的最终 CI 日志中，前端 **24 passed**、CLI **33 passed**；这是既有 57 项语言/CLI 回归，本轮未重新执行。原日志还有桌面测试，其计数不作为本审查的非游戏实用软件验收。[前端结果](target/verification/desktop-ci-final.log#L45)、[CLI 结果](target/verification/desktop-ci-final.log#L87)。

| 历史真实执行范围 | 已有证据 | 不能扩大为 |
| --- | --- | --- |
| 跨文件解析、直接/互递归、文本/Unicode | [前端用例](crates/qi_frontend/tests/regressions.rs#L84)、[日志](target/verification/desktop-ci-final.log#L28)、[跨文件 CLI 日志](target/verification/desktop-ci-final.log#L79) | import/包机制、任意真实数据规模都已验证 |
| 循环、重赋、比较真值与 Unicode | [循环日志](target/verification/desktop-ci-final.log#L64)、[比较日志](target/verification/desktop-ci-final.log#L72) | 集合、用户类型或一般业务应用已经验收 |
| 普通 stdin 与 bounded 拒绝读取 | [测试源码](crates/qi_cli/tests/cli_regressions.rs#L566)、[普通读取源码](crates/qi_cli/tests/cli_regressions.rs#L583)、[读取日志](target/verification/desktop-ci-final.log#L66) | EOF/空行/全部 I/O 错误有可区分结果，或 bounded 已支持输入 |
| bounded 运行失败与缓冲输出丢弃 | [测试源码](crates/qi_cli/tests/cli_regressions.rs#L686)、[执行日志](target/verification/desktop-ci-final.log#L62) | 业务报告和非零退出能同时按任意约定返回 |
| 现有 producer 的六套 v10 黄金 | [黄金验证说明](verification/artifact-v10/README.md) | reader、磁盘加载、跨版本互操作或可独立分发包已通过；本轮也未复跑黄金 |

本轮没有新程序、用户数据处理、文件 API、artifact reader、CLI build/pack 或纯 Qi 批量工具的执行结果。C0/C1 的已采纳设计、候选资源值和 API 草稿也不是已实现或已通过的测试。[C1 状态](DATACORE_C1_REGISTRY_DRAFT.md#L3)。

## 6. 对真实用途最重要的五类缺口

以下是需求审查的优先项，最终顺序由首个工具的输入输出与功能验收决定，不作为新实施授权：

1. **可辨认的输入/文件 I/O 与业务输出契约。** EOF、空行、读取错误、编码、文件权限、报告保留、stderr 与业务退出码需明确；先确认首版是否只用既有 stdin/stdout。
2. **可增长集合。** 数组/List/Map 将支持任意数量记录、去重、分组、索引和批量结果；首个固定字段流式工具不应被迫等待所有集合能力才开始验收设计。
3. **结构化业务数据和错误。** struct/enum/match 可避免把多字段、可选值与错误状态全部编码为字符串或额外变量；C1 当前只提供后续设计基础，不能跳过实现。
4. **模块、库与受检宿主扩展边界。** 需要可组织复用的工程结构和明确语言→宿主能力接入；保留跨文件调用事实，避免把所有宿主能力继续硬编码成隐藏业务。
5. **构建与分发闭环。** 明确 build 产物、验证后的 reader/运行入口、运行时依赖及 pack 的用户安装体验；已有 writer 只是其中一环。

本审查供[工具候选](PRACTICAL_TOOL_PROPOSAL.md)、[输入输出验收](PRACTICAL_TOOL_ACCEPTANCE.md)和[优先级路线](QI_PRACTICAL_ROADMAP.md)引用；不改变 SPEC，不继续游戏工作，也不把四项规划自动提升为产品实现。
