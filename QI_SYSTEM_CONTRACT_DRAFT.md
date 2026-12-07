# Qi 实用应用系统契约草稿

当前状态：2026-11-13，需求 **301 ready**。用户已采纳List V1推荐设计及报告预检B；[List实施登记](docs/config-checker/LIST_V1_IMPLEMENTATION_REGISTRY.md)、[精确授权/启动/预检](docs/config-checker/LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)、[资源预算](docs/config-checker/LIST_V1_RESOURCE_BUDGET.md)为本稿细则。本轮新增API形状、启动选项、私有回执和实验额度为工程设计建议，**未实施源码**。下列191/208/225/286段落保留历史时点，当前采用状态以本段及第9节为准。

日期：2026-11-12，原设计确认版本 **191**；2026-11-13 更新：需求版本 **208** 已授权并完成[独立 schema S1a](docs/config-checker/S1A_RESULT.md)，只包含计划 C-02a/C-04 三文件及 HIR 验证。配置检查器的产品用途与业务方案已采纳，见[独立产品 SPEC](docs/config-checker/SPEC.md)；本稿的序列语法、系统类型/API、profile、依赖拆分仍是**待确认候选**，没有因 S1a 自动开放。语言根 SPEC、其他源码、清单、锁、二进制及原黄金保持。

本文供[架构](docs/config-checker/ARCHITECTURE.md)与[任务计划](docs/config-checker/DELIVERY_PLAN.md)引用。未来路径为 `apps/config-checker/{qi.toml,src/*.qi}`、通用 `crates/qi_app_runner/` 与 `verification/config-checker/`；本轮不创建这些源码或验收程序。现状依据见[能力审查](QI_CAPABILITY_AUDIT.md)。

225 更新：[HIR/schema 接线及旧后端拒绝](docs/config-checker/HIR_SCHEMA_RESULT.md)已按七文件范围完成，158项指定回归通过；本稿的 List、系统类型/调用、应用入口、生产 profile 和运行器仍未实现或确认。后续值/验证的精确范围见[新提案](docs/config-checker/NEXT_CHECKED_EXECUTION.md)。

## 1. 与既有 C1/旧接口的边界

C1 已采纳共享名义类型、不可变聚合、验证与资源方向；**它不包含可增长 List、本文系统类型/调用或 Qi C2 语法**。源码嵌入运行器首版拟依赖获准的 C1a–d 内存模型/验证/执行及必要的提前消费者适配，再接 C2、独立序列和系统契约；这项提前依赖拆分尚待确认，不能称完整 C1 已完成。[C1e/f codec 与完整消费者验收](DATACORE_C1_IMPLEMENTATION_PLAN.md#L63)继续保留，旧 v10 黄金不覆盖，新 List 编码须另登记并真实验收。

旧 `main()` 零参 Unit、`qi run`/bounded 行为、五字段 ExecutionLimits、read_line 与 Print/Println、错误退出码保持原约定。本稿新增显式 application profile，不能用新增必填字段破坏旧 struct literal，也不能让旧 CLI 悄悄获得新 argv、输出或退出语义。[旧限额](../lianyi编程语言/crates/lyi_vm/src/control.rs#L26)、[旧入口](crates/qi_frontend/src/sema.rs#L182)、[旧命令与退出](crates/qi_cli/src/main.rs#L46)。

## 2. 最小序列：内建静态 List，不建设用户泛型

已采纳的List V1语法和操作如下；这是待实现的语言契约示意，当前 parser 不能编译它：

~~~text
fun collect(items: List<Diagnostic>) -> List<Diagnostic> { ... }
let items = List<Diagnostic>()
let count = list_length(items)
let item = list_get(items, index)
let next = list_append(items, item)
~~~

| 项目 | 最小候选定义 |
| --- | --- |
| 类型参数 | T 仅 String/Bool/Int 或当前 schema 的 Named 类型；不接受 Unit、固定 OptionInt/ResultInt 或直接 List<List<T>>。Named 成员可引用 List；包含 List 元素依赖的完整类型图仍须无环，不借空序列放开递归类型 |
| 最小泛型范围 | List<T> 是编译器识别的封闭类型构造器，按确定元素类型静态专门化；不增加用户类型参数、泛型函数、Any、动态元素类型或任意重载。list_* 根据首参推导唯一 T，append 第二参必须精确匹配 |
| 空构造 | `List<T>()` 明确给出 T，空表无推断歧义；首版不增加 [] 字面量、隐式异构序列或类型值表达式 |
| 操作 | length 返回 Int；get 接收非负 Int，返回 T 的值语义副本；负数/越界是有实际操作 span 的运行错误，Qi 以长度/循环控制避免越界。append 返回 List<T>；首版不提供 set/remove/slice/map/reduce/Map |
| 类型表示 | 已采纳：schema保存不透明ListTypeId及元素描述，同schema相同元素类型规范化；共享HIR Type及bytecode签名使用同一List身份，bytecode复用HIR Type。运行时List持schema handle与ListTypeId，根或嵌套外来值拒绝；具体新增API见实施登记。新tag/opcode/编码均未占号 |
| 所有权 | List 节点和元素存储私有不可变，共享 Arc 所有权；安全 API 无可变切片或先占位后补边。`a` 与 `b=a` 后给 a 重赋 append 结果，b 仍见旧表；循环每次构造新结果，不改变旧别名 |
| 首个可实现表示 | 已采纳：私有不可变节点持CheckedValue句柄数组，append新建n+1个槽并共享旧元素，O(n)复制。String get共享不可变句柄，owned文本导出另计UTF-8字节；旧深复制建议已被此设计取代，现有源码费用保持。后续表示优化须另登记计费 |

每条VM指令之外，槽复制、引用、文本字节及请求容量均需独立预算。已采纳设计保留当前逐UTF-8字节工作和单调累计stored计数，释放不退款；如另设活跃槽计数须独立登记。append先checked计算长度、数组字节/isize、逻辑规模、累计引用/存储/work和控制状态，完整批预检后才复制。共享按逻辑occurrence计量。长复制内部需有限批次checkpoint；普通Clone和最终Arc析构在计量边界外，不承诺清理可抢占。V1设计费用见[List设计](docs/config-checker/LIST_V1_DESIGN.md)，新控制桥费用及具体策略是实施登记建议。

List的深度、元素数量、逻辑规模、累计槽/请求容量/工作使用独立显式策略，数字待测后确认；如需新增List活跃槽，另行登记且不改变stored累计含义。不能套用C1或开发CLI数字声称产品必然容纳。类型/值/HIR/操作验证必须支持List后才能执行它，不旁路verifier或伪装成现有Struct/Enum。

## 3. 应用入口与程序结果

新增 application profile 的候选入口为 `app_main(args: List<String>) -> AppResult`。argv 不含程序名，保持操作系统已拆分的参数顺序/重复项，不拼接后重新解析；非 Unicode 参数在调用 Qi 前给明确通用错误。配置检查器的选项解释、文件顺序和业务用法检查由 Qi 完成，Rust 不识别 `--rules` 的业务含义。app_main 可作为该 profile 的入口而无需附带旧 Unit main；旧分析/运行 API 仍要求旧入口。

以下为候选预导入名义类型形状，不是现有源码；由同一 VerifiedSchema 的系统 prelude 提供并保留名称，用户不能用同形声明伪造：

~~~text
ReadText   = Ok(String) | Err(IoError)
IoError    = NotFound(String) | Denied(String) | InvalidPath(String)
           | UnsupportedPath(String) | NotRegularFile(String) | Changed(String)
           | InvalidUtf8(String, Int) | TooLarge(String) | IoFailure(String, Int)
OutputError = ParentNotFound(String) | Denied(String) | InvalidPath(String)
            | UnsupportedPath(String) | NotDirectory(String) | AlreadyExists(String)
            | ProtectedPath(String) | Changed(String) | IoFailure(String, Int)
OutputPreflight = Clear | Err(OutputError)
OutputPlan = None | NewUtf8(path: String, chunks: List<String>,
                          protected_paths: List<String>)
AppResult  = { exit_code: Int, stdout: String, stderr: String, output: OutputPlan }
~~~

路径参数是请求的显示标识；InvalidUtf8 的 Int 是字节偏移，IoFailure 的 Int 是可记录的系统错误码，不附原始配置内容或任意 OS 消息。ReadText 是固定的专用结果类型，不引入通用 Result<T,E>。宿主用已验证 schema 的受检工厂构造结果，不能让业务程序收到外来 schema 值。

AppResult.exit_code 候选范围为 0–255；配置检查器已采纳 0/1/2 业务约定，由 Qi 决定，运行器只传递明确程序结果或报告通用失败。application profile **只通过 AppResult 输出**：旧 Print/Println/read_line 在该 profile 中明确拒绝，不能与 AppResult.stdout 再合并为第二份缓冲；旧 CLI 保持不变。stdout/stderr 原样输出、不 trim、不额外补换行，分别受限。返回结果含完整报告计划时，发布成功后才输出“已保存”之类终端文字；没有计划时也须先验证结果/预算/control，再交付终端输出。

通用运行错误、取消、期限或发布失败走独立 AppFailure，不让 Rust 重新解析规则或补造 JSONL。新运行器的通用失败码推荐为 2，仍待系统契约确认；它不修改旧 CLI 的 Usage=2、其他错误=1。报告已发布后终端写出失败也必须保留 published 状态，不能宣称此前没有文件。

## 4. 最小通用系统与文本接口

| 新候选接口 | 契约与边界 |
| --- | --- |
| `sys_read_utf8(path: String) -> ReadText` | 只读一个普通文件。先做路径/类型/限额检查，再有界分块读取与严格 UTF-8 解码；文件增长仍受累计字节限制。Ok 保留 BOM、CR/LF 和空内容，由 Qi 决定格式语义；错误可与空文件区分，不继承旧 read_line 的空串约定 |
| `sys_preflight_new_utf8(path: String, protected_paths: List<String>) -> OutputPreflight` | 已采纳B的具体接口建议。严格检查精确输出授权、父目录/目标/保护集合，真后端成功登记本次私有回执；Clear不创建/预留文件，不保证未来写入。固定专用结果，不引入通用Result或修改IoError |
| `string_split(text: String, separator: String) -> List<String>` | 仅通用精确字符串分隔，不带配置语法。拒绝空 separator，保留空段与末尾空段，不归一化换行；Qi 自行处理注释、BOM、裸 CR、字段及位置。返回数量、String 复制和工作先计费，不做无限分配 |
| OutputPlan 延迟写出 | 无即时 sys_write 报告 builtin。Qi 返回原样 UTF-8 chunks，运行器受检执行一个新建文件计划；不提供 JSONL、键值、业务诊断或汇总相关宿主函数 |

常规文件错误是 ReadText.Err，Qi 可继续检查其余输入并决定 partial。取消/期限/执行或内部工作预算耗尽是不可由 ReadText.Err 吞掉的终止控制错误；不得读失败后返回伪造空文件，或为继续运行重置 token/期限。只读输入句柄、文件身份及读前后变化检测的具体平台保证须在 Windows 实现中验证；检测到变化应给 Changed，未验证前不承诺对任意并发修改取得一致快照。

宿主接入采用有限的系统操作集合，不建设任意名称回调、完整 FFI、网络、数据库或插件系统。最小 Rust 候选签名如下；这是待确认的接口草稿，不是当前可调用 API：

~~~rust
pub struct AppRunOptions<'a> {
    pub limits: &'a AppLimits,
    pub control: &'a AppControl,
    pub capabilities: &'a AppCapabilities,
}

pub trait AppServices {
    fn read_utf8(
        &mut self,
        path: &str,
        context: &mut AppIoContext<'_>,
    ) -> Result<ReadText, AppFailure>;

    fn preflight_new_utf8(
        &mut self,
        path: &str,
        protected_paths: &[String],
        context: &mut AppIoContext<'_>,
    ) -> Result<OutputPreflight, AppFailure>;
}

pub fn run_application(
    program: &VerifiedProgram,
    argv: &[String],
    services: &mut dyn AppServices,
    options: AppRunOptions<'_>,
) -> Result<AppResult, AppFailure>;
~~~

上述trait、Rust结果/错误DTO、AppControl、AppLimits、AppCapabilities、AppIoContext及run_application归共享lyi_vm；共享层不依赖qi_app_runner。AppLimits显式提供第5节各组数值，不给默认profile；新的AppRunOptions三个引用均必填，旧ExecutionLimits等现有结构不加字段。AppCapabilities为不可变授权描述，Windows LocationKey/句柄/私有回执在具体runner后端，与同一invocation和能力身份绑定。AppControl贯穿整批，取消也通过同一gate，不公开可绕过gate的可写token。

编译入口、检查循环及最小 `CompileControl` 观察接口/`CompileAbort` 错误归 Qi frontend；接口只表达控制检查和编译工作扣额，不包含 VM 类型。通用 runner 负责将同一个 AppControl、绝对 deadline 和本批编译计量适配到该接口，再将终止错误映射到 AppFailure；不复制或重置控制状态。frontend 不直接导入 VM/runner，双方没有反向依赖，也不为这层控制新增 frontend→VM 的 Cargo 依赖。接口方法及编译计量单位仍须在 S2 登记并冻结，不宣称已有受控编译入口。

AppIoContext取代尚未实现草稿名AppReadContext，由共享执行器借出并持有本批IO计量，宿主不能重建/清零；提供同一control和读取、预检、路径/句柄、DTO导出及内部work扣额，分配前使用。read_utf8普通失败返回Ok(ReadText::Err)，preflight普通失败返回Ok(OutputPreflight::Err)；控制/工作耗尽返回Err(AppFailure)。若存在输出授权，首次真实读取前须有对应成功后端回执，否则终止OutputPreflightRequired，不伪装为可吞掉的ReadText.Err。没有输出授权的只读应用无需预检。Qi自行构造Clear不创建回执。DTO同schema转换和argv/结果限额检查归共享执行器；run_application只返回已验证、**尚未发布**的AppResult。

OS 读取实现归通用 `qi_app_runner`。发布后端单独归运行器，接收已验证 OutputPlan、同批 AppControl/限额及保护集合，按第 6 节执行；它不是 AppServices 的写文件方法，共享 VM 不直接创建 OS 报告。现有 `Vm::run_function` 是 Rust→Qi 入口，不证明这些新接口已经存在。新签名/DTO、builtin、来源及能力验证须由共享/Qi owner 在对应实施切片前正式冻结；本稿不占 opcode/诊断号，也不授权本轮改动这些源码。

## 5. 分块报告、限额与同一批次控制

报告计划的 chunks 按顺序直接写入，**不自动插入分隔符**；JSONL 转义、每行字段、行序、末尾 LF 都由 Qi 构造。1 MiB 报告候选是所有 chunk 的 UTF-8 字节累计上限，包含换行；每个 chunk 仍是独立 String，不能超过选定单字符串上限。候选参考仍为每 String 65,536 字节，不把报告拼成一个 1 MiB String，也不把整个报告发往 terminal stdout。超长记录需由 Qi 分为多个连续 chunk，不能静默截断。

| 限额组 | 必须单列的指标 |
| --- | --- |
| 语言执行 | 全次 app_main 的指令计数、原绝对 deadline、取消、单 String、终端 stdout/stderr；不按输入文件重新给预算 |
| List/聚合/内部文本 | 单值逻辑规模/深度、List元素、累计槽/请求容量/引用复制/UTF-8工作；若新增活跃槽另登记，String扫描不能隐藏无限内部工作 |
| 文件输入与报告 | 单文件/累计读取字节、路径/句柄数、chunk 数、报告累计字节、文件与输出内部工作/缓冲；写出不能绕过总量控制 |
| 编译与准备 | 源码规模、类型/函数/图/CFG、缓存与准备工作；不假称 VM 指令预算包含这些阶段 |

产品 SPEC 中 64 文件、64 KiB/文件、输入总量 1 MiB、128 规则、4,096 scalar/行、1,000 诊断、报告 1 MiB、5 秒目标仍为待测工程候选。[数值状态](docs/config-checker/SPEC.md#L94)。旧 bounded 100,000 指令/1,000 ms/65,536 String 与 stdout 不自动成为新应用 profile，尤其旧 stdout 上限不能当作报告文件上限。

候选 AppControl 从接受批次请求起持有唯一绝对 deadline/token，覆盖启动编译、preparation、文件读取、一次 Qi 调用、临时写出与提交授权；各阶段只使用各自 work 上限，不刷新 control。编译一次、准备一次、调用一次 app_main；所有输入由该调用处理。现有 frontend 没有这套编译控制 API，需要新增可选受控入口/循环检查，不能只包装调用计时便声称编译可中断。OS 阻塞 IO/调度不能被合作 token 硬抢占；5 秒是测量目标，不是强墙钟停止或总进程内存保证。

## 6. 新建报告与唯一提交点

AppResult验证成功后才处理OutputPlan。Qi完整提供规则与全部请求输入的protected_paths，包括缺失、未读及not_checked。宿主无条件以**完整不可变读授权集合**为保护基线，合并预检保护路径、计划保护路径、全部read attempts/read-set；不依赖Qi漏传后的成功读取集合。额外未授权保护路径只做有界词法比较，不获外部stat/读权限。runner不解析业务argv；业务请求的授权及保护覆盖仍由产品验收核对。

候选平台实现要求普通目标目录、拒绝不允许的 symlink/reparse、已有目标及与保护路径冲突；已存在文件用句柄身份比较，缺失路径也需规范化路径比较。必须用目录/文件 handle 与身份绑定创建/发布，防止检查后父路径替换；**只做 Test-Path 再 rename 不满足保证**。具体 Windows API/共享模式/文件系统支持须实施时确认并以竞态反例验收，未验证不宣称无竞态或支持所有文件系统。

写入仅使用同目录本次独有的 create-new 临时文件，按原序写 chunks，完成检查/关闭后无覆盖发布。最终目标若被其他进程抢先创建，必须拒绝覆盖。失败只允许识别/清理本次临时身份，不递归清理、不删除输入或既有最终文件；清理失败保留明确临时状态。刷新与发布不等于掉电一致性，本稿不作该保证。

候选状态机为 **Pending → Publishing → Published 或 Failed**：

1. Pending 包含结果验证及临时写入；取消/到期先获胜，则不进入 Publishing、不发布目标，回报 NotPublished。
2. 发布门限在同一 AppControl gate 下做最后一次 token/deadline 检查并转 Publishing，确定取消与发布的先后。宿主取消通过此 gate 接受，不能泄露一个绕 gate 的可写 token；内部 VM/IO 仅观察控制状态。
3. 转入 Publishing 后，执行一次平台无覆盖发布；此临界区可能因 OS 调用而跨过期限，不能承诺可抢占。此后的取消属于 late cancellation，不能把已获发布授权或已发布结果改报为“Cancelled 且没有文件”。
4. 发布成功是不可回滚的可见提交。记录 Published 与实际路径，保留 Qi 的业务退出状态；后到取消/超期记为 late-control 事实，不删除最终文件或伪装未发布。发布明确失败记录 Failed/NotPublished 并给通用错误；若平台不能确定最终状态，明确 PublicationUnknown，不谎报目标不存在，也不能记该验收通过。

发布门限是“是否接受取消”的唯一线性化点，成功无覆盖发布是最终文件的可见提交点；二者阶段不同但不能各自重复决定最终状态。需以受控取消/目录替换/抢先目标/发布失败验证该状态机。当前没有实现或平台测试，产品规格不因此获得原子发布/持久化证明。

## 7. API/消费者影响与确认出口

| 所有权 | 新增影响与必须保留的兼容性 |
| --- | --- |
| 共享 HIR/schema/bytecode/VM | List 类型/不可变值/操作/验证/内部工作，系统 prelude 名义类型，应用 profile、有限系统服务和控制 gate；旧标量、A0 与旧 public 构造/VM 入口兼容另测。完整 codec 增量另登记，不覆盖历史产物 |
| Qi frontend | 在 C2 基础接 List<T>/空构造/内建专门化及系统类型；新显式应用入口策略与可选编译控制。旧分析入口继续按 main()Unit 校验，不让应用签名改变既有项目 |
| 通用 qi_app_runner | 嵌入经记录的 Qi 源，受控编译/准备/调用、严格文件服务、结果验证、终端原样输出与无覆盖发布；不包含配置规则解析、键去重或业务 JSONL 序列化 |
| 配置检查器 Qi | 解析 argv/规则/输入，分类/去重/排序/汇总、错误与 partial 业务状态、报告 chunks 及完整 protected_paths；PT-20/29/30 检查没有 Rust 业务替代 |
| 验收 | 先系统类型/共享人工正反例，再 Qi 源码级调用、真实文件/提交竞态、业务 PT-01–34 与独立机器。保留失败/未验，不能以文档或旧测试代替 |

List封闭类型/操作、线性append成本及预检B已采纳设计。application固定系统类型/输出规则、严格读取/发布gate等新增接口按本稿建议继续登记；完整AppLimits/真实工作量、平台保证及提前C1内存消费者范围仍需落实。本轮源码未实施，所有新增示意均未编译或执行。

## 8. 286设计深化与未决项（历史，采用状态见第9节）

2026-11-13，用户选择四项文档后续，需求286仅确认示例/依赖顺序/List设计/本地I/O验收范围整理，**不是上述新契约的采纳或源码实施授权**。真实聚合能力已在[V3b](docs/config-checker/V3B_RESULT.md)完成，List和本稿系统能力仍未实现。

[List设计](docs/config-checker/LIST_V1_DESIGN.md)细化成员扩展、同schema身份、DAG、候选费用和累计append成本；[本地I/O范围](docs/config-checker/LOCAL_IO_ACCEPTANCE_SCOPE.md)细化路径能力、发布状态机及34项未执行验收；[交付顺序](docs/config-checker/POST_V3B_DELIVERY_ORDER.md)规定后续建议出口。三页不另立同名API，具体新候选均待采纳。

本轮修订第2节原草稿的String深复制、双份类型表示和可能退款的含混措辞，推荐与现CheckedValue共享、共同Type和累计计数一致。仍须采纳Named成员含List、List新费用/策略数字/清理、固定系统prelude和application规则、精确读权限及允许父目录/路径种类、发布平台边界。

另有未决矛盾：产品先“检查报告路径”，而既有API只有AppResult后的身份/发布检查。需在“早期仅词法”与“另登记通用输出预检能力”中明确选择，后者推荐保持原流程顺序；两者都不能省略最终竞争下的无覆盖检查。本稿没有据此添加builtin、改变产品SPEC或承诺OS原子/持久化保证。

## 9. 301采纳与本轮具体登记

用户选择四项后，List V1推荐语义/设计费用及预检B已通过本地需求确认。新增细节作为本轮具体设计建议登记，不将代理建议或工程额度自动升为用户逐项确认。本轮仅文稿与算式验证：源码74输入、原SPEC/C0/C1及历史证据保持，34项PT均未执行。

List精确范围为16个现有生产文件加12个新增独立测试路径；无Jin前端源码可接，Qi lexer已有尖括号token，不预先改动。新ListSchemaLimits/ListPolicy/ListUsage与显式List入口保留旧limits/result字段和旧费用，旧入口拒绝根或Named内含List，完整消费者和all-targets编译见[实施登记](docs/config-checker/LIST_V1_IMPLEMENTATION_REGISTRY.md)。

启动建议采用--app-base、精确--allow-read-file及单个--allow-new-utf8，首个独立--之后原样交给Qi。已授权缺失位置返回NotFound，未授权先Denied。回执绑定同次control/能力/目标/父目录及保护基线；预检无预留，最终在唯一gate下再次校验并无覆盖发布，详见[启动与预检](docs/config-checker/LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)。

资源表区分业务候选、算法条件和未测缺口。批量split避免平方复制；1000诊断append累计500500槽，跨记录有界UTF-8 packing条件下1MiB报告至多17chunks。已知分项1628019槽不是完整AppLimits：Named成员、动态句柄复制、文本中间副本和平台缓冲另计。详见[预算与假设](docs/config-checker/LIST_V1_RESOURCE_BUDGET.md)和[本轮证据](target/verification/list-v1-registry-final-checks.json)。
