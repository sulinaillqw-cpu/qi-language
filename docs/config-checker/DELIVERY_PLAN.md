# 配置检查器实施切片与验收映射

本轮状态（**301 ready**）：List V1推荐设计及报告预检B已采纳设计；已完成[28路径实施登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)、[精确授权/argv与预检细则](LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)、[资源测算](LIST_V1_RESOURCE_BUDGET.md)。本轮仅设计登记，新API细节与实验额度为工程建议；源码未实施，产品34项验收全部未执行。[后续顺序](POST_V3B_DELIVERY_ORDER.md)已同步。

最近源码交付：需求 **277 ready**。最新进展（277）：已按[V3b十九路径登记](V3B_IMPLEMENTATION_REGISTRY.md)完成[真实Qi聚合源码链路](V3B_RESULT.md)，包括struct/enum/具名构造/字段/语句match及原CLI有限checked路径。共享348与原Qi70，共418独立测试通过、0失败；真实源码两run输出5。清单/锁保持。List、系统I/O、通用runner、codec/reader、完整C1与本产品业务仍待完成，34项产品验收和独立机未执行。

产品行为以[独立产品 SPEC](SPEC.md)为准；系统接口以[待确认契约](../../QI_SYSTEM_CONTRACT_DRAFT.md)为准，部署边界以[架构和依赖稿](ARCHITECTURE.md)为准。本计划不重复定义接口签名或另选一套类型/数值。[PT-01–34](../../PRACTICAL_TOOL_ACCEPTANCE.md)是既有验收编号；候选旧稿中的“未执行”继续成立，不能用采纳产品替代执行证据。

## 1. 总体依赖与里程碑

推荐依赖顺序：

~~~text
S0 产品规格 + 系统/C1登记/范围确认
  -> S1 共享类型、受检值、最小序列和执行验证
       -> S2 Qi 源码级类型/集合/系统接口接线
       -> S3 通用能力宿主与应用运行器
S2 + S3 -> S4 全 Qi 业务 -> S5 专属端到端/限额验收
                                  -> S6 嵌入源候选交付 -> S7 独立机器验收

SC：既有 C1e codec + C1f 消费者/完整验收一直保留。
默认按现有 C1 链推进；提前拆分 S1/S2 的执行子集必须另行确认。
~~~

| 里程碑 | 可验收的结果 | 明确不能声称 |
| --- | --- | --- |
| M0 / S0 | 已采纳产品 SPEC；系统契约、C1 登记、数值和首批 owner 范围一并确认 | “选了产品”已等于同意所有新 API 或共享编辑 |
| M1 / S1 | 新类型/值/序列经受检构造和 verifier，执行前错误无 I/O；资源及旧标量兼容证据成立 | 手工 HIR 可跑已代表 Qi 源码能写；执行验证可用结构校验替代 |
| M2 / S2–S3 | Qi 源码可表达所需通用能力；宿主只做通用 I/O/执行，成功/失败可区分 | 宿主向 Qi 调函数已代表 Qi 可任意调用宿主；Rust 可包办业务 |
| M3 / S4–S5 | 外部规则与文件由 Qi 处理，完整/partial/运行失败及新报告发布均有真实证据 | 内嵌字符串/stdin 演示、旧 76 项测试或游戏窗口等于产品完成 |
| M4 / S6 | 指定来源的 Qi 源码随通用运行器打入候选交付，不依赖开发绝对路径 | 已有通用 qi build/pack 命令或新 artifact reader |
| M5 / S7 | 第二台独立 Windows 机器或独立干净 VM 的实际验收 | 同机新建空目录等于独立机器 |
| MC / SC | C1e 新旧 codec/legacy 和 C1f 消费者、资源及兼容矩阵完整通过 | 源码嵌入可取消既有 codec 工作或把 C1 标为已全部完成 |

既有[C1 实施链](../../DATACORE_C1_IMPLEMENTATION_PLAN.md)的 REG→a/b/c→d→e→f 保持。[C1-REG 草稿](../../DATACORE_C1_REGISTRY_DRAFT.md)的协议/资源/API/接受集合仍未正式确认；本轮产品采纳和未来新系统契约确认均不自动分配其中的候选号。若未来批准提前拆出执行子集，必须列明依赖、接受集合、源入口和版本影响；产品只消费已验证的内存模型，不接受未经校验的 bytecode，不暂时关闭 verifier，不改旧黄金“修绿”。提前拆分不自动将 C1e/f 改为可选项，也不凭产品交付宣布整个 C1 完成。

## 2. 文件所有权与并行规则

Qi根为F:\qi语言，共享根为F:\lianyi编程语言。S1a、225、238、253已完成；266本批唯一源码边界为[V3登记](V3_IMPLEMENTATION_REGISTRY.md)的共享VM八文件与Qi Cargo.lock一行，共九路径，4既有变化+5新增。其他59个源码/清单输入、旧VM/control、HIR、bytecode、指令变体与Qi源码保持；没有改共享锁或新引依赖包。下表完整产品owner仍为未来分期，不能据其扩大本批授权。后续切片须按实际依赖重新列准确路径与接口，同一文件顺序交接。

| owner | 现有责任路径 | 拟新增责任路径 | 约束 |
| --- | --- | --- | --- |
| 产品规格 owner | [产品 SPEC](SPEC.md)、[产品候选和样例](../../PRACTICAL_TOOL_PROPOSAL.md)、[验收清单](../../PRACTICAL_TOOL_ACCEPTANCE.md) | `docs/config-checker/DECISIONS.md` | 只将已确认差异写入；不能在业务实现中悄悄改格式 |
| 契约/共享类型 owner | shared [lyi_hir/src/lib.rs](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs)；后续模型接线另列 [lyi_bytecode/src/model.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs)、[lyi_diagnostics/src/catalog.rs](../../../lianyi编程语言/crates/lyi_diagnostics/src/catalog.rs) | `F:\lianyi编程语言\crates\lyi_hir\src\schema.rs`、`F:\lianyi编程语言\crates\lyi_hir\tests\config_tool_types.rs` | 首批仅独立 schema 模块和测试，lib.rs 只加模块导出；不改既有 Type/Value/Instruction/model/catalog，不触发消费者适配；后续接线须另列完整范围，不使用草稿号作常量 |
| 降级/verifier owner | shared [lyi_bytecode/src/lowering.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs)、[src/lib.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/lib.rs)，与类型 owner 顺序交接 model.rs | `F:\lianyi编程语言\crates\lyi_bytecode\src\verifier.rs`、`tests\config_tool_validation.rs` | 实际新模块名在登记中确认；执行前检查不能推迟到应用 |
| VM/资源 owner | shared [lyi_vm/src/vm.rs](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs)、[control.rs](../../../lianyi编程语言/crates/lyi_vm/src/control.rs)、[lib.rs](../../../lianyi编程语言/crates/lyi_vm/src/lib.rs)、[lyi_stdlib/src/lib.rs](../../../lianyi编程语言/crates/lyi_stdlib/src/lib.rs) | `F:\lianyi编程语言\crates\lyi_vm\tests\config_tool_systems.rs` | 通用序列/调用/内部工作计费；无配置规则、去重或报告业务 |
| C1 codec owner | shared [lyi_build/src/lib.rs](../../../lianyi编程语言/crates/lyi_build/src/lib.rs)；新 decoder/writer 模块待 C1 正式登记确定 | 按 C1-REG 确定的新测试/模块路径 | C1e/f 全验收保留；与产品源嵌入分发分开记录 |
| Qi 前端 owner | [ast.rs](../../crates/qi_frontend/src/ast.rs)、[lexer.rs](../../crates/qi_frontend/src/lexer.rs)、[parser.rs](../../crates/qi_frontend/src/parser.rs)、[sema.rs](../../crates/qi_frontend/src/sema.rs)、[lib.rs](../../crates/qi_frontend/src/lib.rs) | `crates/qi_frontend/tests/config_tool_surface.rs` | 仅接已确认的最小类型/集合/系统能力；不顺带实现全部 C2/C3 |
| 通用运行器 owner | 根 [Cargo.toml](../../Cargo.toml)、[Cargo.lock](../../Cargo.lock)仅在引入新 crate/明确依赖时单列授权；旧 [qi_cli/src/main.rs](../../crates/qi_cli/src/main.rs)默认保持 | `crates/qi_app_runner/Cargo.toml`、`src/main.rs`、`src/host_io.rs`、`src/app_result.rs`、`src/embedded_app.rs`、`tests/host_io.rs`、`tests/runner_contracts.rs` | 不按产品键名或 KV_* 生成业务结果；旧 CLI 若需迁移再单列文件/行为差异 |
| Qi 应用 owner | 没有已存在的该产品源码 | `apps/config-checker/qi.toml`、`src/main.qi`、`src/rules.qi`、`src/parse.qi`、`src/validate.qi`、`src/report.qi` | Qi 全局函数空间下使用明确前缀；不得把新增模块/import 当作既有能力 |
| 产品验收 owner | [既有 CLI 回归](../../crates/qi_cli/tests/cli_regressions.rs)、[前端回归](../../crates/qi_frontend/tests/regressions.rs)仅作兼容证据 | `crates/qi_app_runner/tests/config_checker.rs`、`scripts/ci-config-checker.ps1`、`verification/config-checker/fixtures/`、`expected/`、`README.md` | 专属非游戏入口；业务期望由审阅过的 fixture 固定，不用 Rust 重算业务答案 |
| 交付/独立机 owner | 不更新游戏程序或既有游戏发布资料 | `verification/config-checker/releases/<ID>/`、`independent-machine/<ID>/` | 来源、实际依赖、运行与未验项完整记录；禁止假称跨平台 |

表内同一行的新子路径均从该行显式前缀展开；例如运行器的 src/host_io.rs 指 `F:\qi语言\crates\qi_app_runner\src\host_io.rs`。若系统契约最终选用不同模块组织，应先更新本表和首批范围，再编码，不能靠“相关模块”扩大授权。

## 3. 切片的通过与拒绝条件

### S0：规格、系统契约和登记

产品已选定，完成独立 SPEC 不再重新投票。待确认内容仅为系统模型/资源/接口/编码影响/实现范围；由契约 owner 将[系统契约草稿](../../QI_SYSTEM_CONTRACT_DRAFT.md)与 C1-REG 交叉核对。旧 C1-REG 与新系统契约分项确认，不能以“同意新系统契约”推定接受旧草稿所有号码。通过条件是当前切片采用的符号、资源数字、入口兼容及 owner 范围均有确认记录；不需要的旧协议项仍保持未确认。仍有冲突或新值无验证/编码策略时拒绝进入相关切片。

### S1：共享受检基础与最小序列

按已确认 C1/系统契约逐步实现 schema/类型、受检值、序列、降级、verifier 和内部资源计费。首批 S1a 仅新增独立 schema 模块及测试，由现有 lib.rs 导出；覆盖已采纳的名义 ID、声明验证、引用归属和无环约束，不连接既有 Type/Value/Instruction，不改版本/opcode/诊断目录或任何消费者。首批采用项已具体列入末节最小 REG 表，可随 C-02a 一次确认，不需再次提交空白 API/上限登记。S1a 的确切三文件见 C-04。

S1a 通过例为合法声明、前向引用和独立名义身份；拒绝例为重复/缺失声明、跨 schema 引用、直接或间接环，以及已确认上限的 N+1，均用显式 schema 输入测试，无需 Qi 解析或 VM 执行。后续模型接线、值/序列、降级和 verifier/执行分别列完整迁移清单再授权；模型文件同一时段只由一个 owner 修改，不能先开放未经检查的系统调用。

通过例：合法同类型序列、受检构造/复制/索引、旧标量调用正常，应用所需类型经源码/宿主两边校验。拒绝例：错误元素类型、越界、跨 schema、无效栈/控制流、伪造已验证对象、准备/内部工作超限；失败发生在 I/O 之前。具体接受集合和错误归属遵守契约，不在本计划造新 API。

### S2：Qi 源码接线

接入应用实际需要的类型、集合与系统调用表，并维护来源位置与旧语义。通过例须从真实 .qi 分析/降级进入 VM；只手工创建 HIR 不算。拒绝例包括错误参数/元素类型、非法索引或受限能力，以及未实现语法。不要为方便业务引入 import、Map、数据库或通用任意 Rust 回调。

### S3：通用宿主和运行器

实现参数/程序结果通道、整体有界严格 UTF-8 读入、能力范围和新文件发布；规则和报告业务留在 Qi。契约候选用读入结果区分成功与 I/O 错误，空文件是成功空 String，不新增流式 EOF variant。报告由 Qi 生成 List<String> chunks，运行器完整验证程序结果后延迟发布一个文件；单 String 与累计报告上限分别登记，不拼单个巨大 String，也不自动补换行。通用 I/O 测试只断言字节、错误类别、路径身份、预算和无覆盖行为。

通过例：精确参数边界、合法 UTF-8、空文件、完整新文件发布、程序结果正确传递。拒绝例：坏 UTF-8、权限/缺文件、输入/规则身份冲突、已有目标、不允许链接、临时写入后发布失败，以及发布授权门限前运行/取消/预算失败却发布报告。门限后的 late cancel 按真实 Published/Failed/PublicationUnknown 记录；只有 NotPublished 才断言最终目标不存在，不能因超时或取消谎报未发布。不能让 Rust 修正 Qi 业务结果。

### S4：全 Qi 应用

在拟新增 .qi 文件中实现规则解析、配置解析、已见键集合、必需/未知/重复处理、类型/范围、Unicode 位置、顺序、汇总和 JSONL。外部规则变化必须改变结果，产品 SPEC 中 unknown 优先、首次值存在性及缺失位置 null 等规则不可在 Rust 中补做。

通过例：原三文件 5 条问题；只将 retries 上界 10 改 12 后为 4 条问题、仍 1 通过/2 失败、退出 1。拒绝例：空行当 EOF、重复未知键多报 duplicate、值泄露、整数溢出 panic、给缺失键伪造源码位置或处理完路径就声称完整校验。

### S5：专属产品集成与规模

固定公开合成 fixtures、期望 JSONL、计数关系及 fault injection，运行 PT-01–30。执行记录区分配置失败、partial、运行失败和发布失败。按最终确认 profile 做单位与上限 ±1，测量真实数据结构成本。记录耗时/内存/输入/限额；当前接口无实际指令耗用计数时不编造。

通过条件是业务断言、失败行为、通用 I/O、职责审阅、资源边界均成立。仅增加测试数量、通过旧 CLI/游戏 CI、源码编译通过或一次 stdout 示例，均不能代替本片。

### S6–S7：候选交付和独立机器

S6 构建通用运行器与明确版本的嵌入 Qi 源码，核对启动编译链、资源、来源和实际系统依赖；旧游戏 exe 不作为交付。S7 在第二台独立 Windows 机器或独立干净 VM 执行 PT-31–34 及其中要求的功能子集。

交付不得回读 F:\qi语言、相邻共享源码、开发 target/Cargo/Git/缓存，或隐式下载依赖。依赖缺失时明确失败。没有独立环境就保留“独立机器未验”，同机空目录只能是搬移检查，不能宣布 M5。

## 4. PT-01–34 的实施和证据归属

以下每项都未执行。主切片承担行为实现，验收 owner 在 S5/S7 收集独立证据；同项列多个切片不重复计算成多个产品用例。

| PT | 主切片/owner | 通过证据与关键拒绝例 | 状态 |
| --- | --- | --- | --- |
| PT-01 | S4 应用 + S5 验收 | 原三文件 1 通过/2 失败/5 诊断、位置和 JSONL 一致；数量错即失败 | 未执行 |
| PT-02 | S4 + S5 | 全合法、完整成功和退出 0；漏查不能算通过 | 未执行 |
| PT-03 | S4 + S5 | 上界 10→12 后诊断 5→4、仍 1/2 文件分布/退出 1；Rust 不改 | 未执行 |
| PT-04 | S4 | 首次错误保留、后续 duplicate，不覆盖或补 missing | 未执行 |
| PT-05 | S4 | 必需/optional/未知优先；未知每行一次，不参与去重 | 未执行 |
| PT-06 | S4 | 第一 =、整行注释、语法错误后继续；不误处理值内 =/# | 未执行 |
| PT-07 | S3 读入 + S4 | 空文件/空白不是结束哨兵，后续行及 missing 完整 | 未执行 |
| PT-08 | S3 + S4 | LF/CRLF/无末换行逻辑结果一致，不漏末行 | 未执行 |
| PT-09 | S3 + S4 | BOM/裸 CR 按 SPEC 处理，不能把重编码当修复 | 未执行 |
| PT-10 | S3 + S4 + S5 | 坏 UTF-8 是读取失败、其余继续且 partial/退出 2，不当空串 | 未执行 |
| PT-11 | S4 | 中文/补充字符/组合字符/Tab 的 scalar 位置，非 byte/display 列 | 未执行 |
| PT-12 | S4 | String/空值上下界与行末后一列，无值泄露 | 未执行 |
| PT-13 | S4 | Bool/Int 文法矩阵，不隐式转换 | 未执行 |
| PT-14 | S1 数值基础 + S4 | i64 极值、语法/溢出/规则范围分开；panic 或误接受拒绝 | 未执行 |
| PT-15 | S4 + S3 发布 | 无效规则先失败，输入业务不开始、不发布报告 | 未执行 |
| PT-16 | S3 + S4 | 读取失败继续策略及 unreadable，完整/partial 不混淆 | 未执行 |
| PT-17 | S4 | 文件/扫描/缺失键顺序与 summary 最后 | 未执行 |
| PT-18 | S3 + S4 参数解释 | 实际输入身份和参数边界，不执行配置/文件名 | 未执行 |
| PT-19 | S3 字节发布 + S4 序列化 | UTF-8 无 BOM、LF、严格 JSONL、发布成功后才称保存 | 未执行 |
| PT-20 | S3 | 旧报告/输入/规则身份冲突拒绝，原字节不变 | 未执行 |
| PT-21 | S3 + S5 注入 | 权限/路径/链接/写入失败，无成功报告或 Rust 业务替代 | 未执行 |
| PT-22 | S3 + S5 注入 | 临时完成但发布失败，目标不覆盖，未完成证据保留 | 未执行 |
| PT-23 | S1 执行 + S3/S5 | 发布授权门限前运行/取消/预算/期限失败不发布；门限后记录真实 Published/Failed/PublicationUnknown，仅 NotPublished 断言目标不存在 | 未执行 |
| PT-24 | S4 + S5 | 合成敏感值在报告/终端均不回显，证据只存检查状态 | 未执行 |
| PT-25 | S4 + S5 | requested=processed+unreadable+not_checked，processed=passed+failed | 未执行 |
| PT-26 | S1 资源 + S3/S4/S5 | 文件/字节/规则边界 ±1，单位明确、不过量默许 | 未执行 |
| PT-27 | S1 + S3/S4/S5 | scalar/诊断/报告边界，截断只能 partial，不能 complete | 未执行 |
| PT-28 | S5 | 最终确认 profile 的代表批次、release 耗时/内存；不预填性能通过 | 未执行 |
| PT-29 | S1/S2/S3/S4 各 owner + 独立审阅 | Qi 业务完整调用链，Rust 无规则/去重/汇总/报告业务 | 未执行 |
| PT-30 | S4/S5 + 独立审阅 | Qi 故障暴露验收失败，宿主不重新算业务答案 | 未执行 |
| PT-31 | S6 + S7 | 独立机完成指定功能子集，无开发环境依赖 | 未执行 |
| PT-32 | S6 + S7 | 缺依赖/不支持环境明确失败，不回读或下载后假成功 | 未执行 |
| PT-33 | S6 + S7 | 同机搬移只作补充，未替代独立机标签 | 未执行 |
| PT-34 | S6 + S7 | 交付来源/嵌入源/依赖/实际运行身份可对应，无私有资料 | 未执行 |

## 5. 未来拟执行命令

**下面所有命令均未执行。** 新 crate、目标、脚本、fixtures 及参数都是拟新增名称，须在切片确认与实现后核对存在性再用；当前不能复制命令就当已有产品。

共享基础/契约（只在共享编辑明确授权后执行）：

~~~powershell
Set-Location 'F:\qi语言'
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test --manifest-path '..\lianyi编程语言\Cargo.toml' -p lyi_diagnostics -p lyi_hir -p lyi_bytecode -p lyi_vm -p lyi_stdlib -p lyi_build --locked
~~~

现有 Qi 兼容及拟新增表面/通用宿主用例：

~~~powershell
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test -p qi_frontend --test regressions --locked
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test -p qi_cli --test cli_regressions --locked
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test -p qi_frontend --test config_tool_surface --locked
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test -p qi_app_runner --test host_io --test runner_contracts --test config_checker --locked
~~~

专属非游戏验收与候选 release：

~~~powershell
& .\scripts\ci-config-checker.ps1
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' build --release -p qi_app_runner --bin qi_app_runner --locked
~~~

拟新增专属入口默认只包含本产品/系统契约验证与必要旧前端/CLI 兼容，不启动游戏、测试游戏或使用游戏发布程序。现有 [scripts/ci.ps1](../../scripts/ci.ps1)含桌面游戏测试，不能不加区分直接充作产品入口。v10 黄金仍为必要编码兼容证据，但其旧固定 producer/输入基线与新源码候选须保留身份边界，不能刷新旧记录消除预期失配；新值/编码另按 SC 建立经审阅的新证据。

独立机命令按 ARCHITECTURE 确定的候选交付名，在该机运行新产品 SPEC 的真实文件操作；只向新临时验收目录写合成数据和新报告。不能在开发机运行一次便填充 PT-31–34。

## 6. 首批确认清单与未授权范围

以下保留分项确认边界。**C-02a/C-04在208完成；225/238完成HIR及受检值；253又完成C-05的V2九文件元数据/静态准备/新lowerer和旧路径拒绝。** C-01、C-02b、C-03、C-05其余受检执行/系统能力、C-06仍待确认，不因本批实现自动生效，也不再询问已经选定的产品。

**S1a 最小 REG 候选表（C-02a 的具体内容）**：只登记独立 Rust schema 模块的内存 API 和校验集合，不占协议版本、opcode、tag 或 QI/LYI 诊断号。确认 C-02a 即采纳下表；私有 helper 和私有存储布局由实现决定。

| 项 | 一次可采纳的首批建议 |
| --- | --- |
| 声明输入 | 模块局部 `RawType` 仅含 `String`、`Bool`、`Int`、`Named(u32)`；`RawDecl { id: u32, name: String, kind: RawDeclKind }`。`RawDeclKind` 为具名字段的 Struct 或具名变体的 Enum，变体载荷为有序 `Vec<RawType>`；空 struct/无载荷变体允许，空 enum 拒绝。List、Unit、OptionInt/ResultInt、值与指令均不纳入。原始 ID 可稀疏，引用允许前向，声明/字段/变体顺序保持，不靠拓扑排序重编号 |
| 公开 Rust API 形状 | `Schema::validate(raw: &[RawDecl], limits: &SchemaLimits) -> Result<Schema, SchemaError>`；`Schema::type_id(&self, raw_id: u32) -> Option<SchemaTypeId>`；`Schema::declaration(&self, id: &SchemaTypeId) -> Result<&RawDecl, SchemaError>`。模块由 `pub mod schema` 导出；相关输入、限额和错误类型公开，`Schema`/`SchemaTypeId` 内部字段私有，无未校验构造器或可变声明访问 |
| 名义身份与声明校验 | 已验证 schema 实例加表内原始 ID 构成身份；独立 validate 即使文字相同也不能互用 `SchemaTypeId`，同实例的内部共享不改变身份。拒绝重复类型 ID/类型名、重复字段/变体名、无效 ASCII 标识符/保留内建类型名、未声明 Named 引用、跨 schema ID 和直接/间接类型环；只有本批完整验证成功才产生 schema |
| 必传限额，无新默认 | `SchemaLimits` 所有字段都必须显式提供，不实现 Default：`max_declarations`、`max_fields_per_struct`、`max_variants_per_enum`、`max_payloads_per_variant`、`max_total_members`、`max_name_bytes`、`max_total_name_bytes`、`max_depth`（以上 usize）及 `max_validation_work`（u64）。members 累计字段、变体和载荷槽；名称按 UTF-8 字节累计；depth 为 Named 依赖路径上的声明数。只限制本模块验证及保存的结构，不声称控制调用者预先构造 raw 的内存 |
| 有界工作与错误 | 复制/分配前检查计数，所有累计用 checked arithmetic，图遍历用显式工作栈；声明、成员、引用边、名称字节、图遍历及名称比较的实际工作逐项扣 validation_work，不能只数声明或用无界递归。局部 `SchemaError` 类别为 `InvalidName`、`DuplicateTypeId`、`DuplicateTypeName`、`DuplicateField`、`DuplicateVariant`、`EmptyEnum`、`UnknownType`、`ForeignSchema`、`RecursiveType`、`LimitExceeded`（携限额维度）、`ArithmeticOverflow`；错误可带原始 ID/成员索引，不固定文案、不分配新全局诊断号 |
| 首批测试配置与边界 | 测试显式传入小限额，例如 declarations=8、fields/variants/payloads 各 8、total_members=32、name_bytes=32、total_name_bytes=256、depth=8、validation_work=10,000；这些仅为合成测试参数，不是生产 profile。各维度用专门 fixture 调整其余额度，证明 N 接受/N+1 拒绝；覆盖稀疏 ID/前向引用、同形不同身份、未知引用、直接/间接环、重复声明及上述错误类别，记录真实结果后才标通过 |

此模块只做有界声明验证，无 I/O，不依赖 VM、AppControl 或产品程序；全链 deadline/cancel 接线留在后续切片，不能为首批引入 HIR→VM 依赖环。该表不改变既有 `Type`/`Value`/`Instruction`、模块归属或消费者 API；后续连接这些模型仍须完整登记迁移范围。

| 编号 | 需要确认的决定 | 推荐边界 |
| --- | --- | --- |
| C-01 | 采纳系统契约设计 | 确认 QI_SYSTEM_CONTRACT_DRAFT 的最小序列、错误模型、能力/入口/程序结果与通用 I/O 设计；不再确认“是否做配置工具” |
| C-02a | 首批最小 REG，208 已采纳 | 上方 S1a 最小 REG 表的原始声明/名义 ID、具体模块 API、局部错误、必传 SchemaLimits 和边界测试已实施验证；不需要的旧 envelope/internal/opcode/tag/诊断号继续未确认，不自动采用旧草稿全量候选号 |
| C-02b | 新系统 profile/API 及后续登记 | 新 List/系统入口/读入/分块报告、整批控制和独立资源单位/数值逐项确认；与旧 C1-REG 迁移差异对应，旧 bounded CLI/桌面限额不暗改。设计确认不自动授权这些后续源码 |
| C-03 | C1 顺序及是否提前拆分 | 默认保留现有完整链；如选提前执行子集，先登记依赖和接受集合，执行验证不能少，C1e/f 全验收不取消 |
| C-04 | 首批实现，208 已授权并完成 | 仅 S1a 独立 schema 基础，确切三文件为 shared `F:\lianyi编程语言\crates\lyi_hir\src\lib.rs`（只增模块导出）、`F:\lianyi编程语言\crates\lyi_hir\src\schema.rs`、`F:\lianyi编程语言\crates\lyi_hir\tests\config_tool_types.rs`，实际结果见 S1A_RESULT。不改 Type/Value/Instruction、model.rs/catalog.rs、版本/opcode、VM/CLI/清单/锁或其他消费者；不包含“必要适配”兜底范围 |
| C-05 | HIR、CheckedValue和V2已完成，其余后续范围待确认 | 253完成[九文件V2](V2_RESULT.md)，共享179及隔离Qi59项通过，原Qi锁问题/未应用补丁单列。旧Value/执行语义保持，旧VM与writer对新metadata早拒绝。[V3八文件](NEXT_CHECKED_EXECUTION_V3.md)只提案；受检执行、聚合操作和S2/S3须另列准确范围，不自动开放 |
| C-06 | 后续应用、验收和交付范围 | S4–S7、root Cargo/lock、新 runner/app、独立机环境和实际文件写出仍未授权；按后续批次明确，不能将一次设计确认当全工程任意改动许可 |

首批只形成可验证基础，不交付半成品伪装的实用软件。每批通过后提供真实源码/命令/结果/输入与产物身份/未验项，更新本计划的状态；没有执行证据的 PT 项继续保持未执行。共享中其他人的编辑与未跟踪内容必须保留，所有 worker 明确自身路径，不 reset/stash/回滚他人工作。
