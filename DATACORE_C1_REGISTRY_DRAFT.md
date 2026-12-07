# DataCore C1-REG 登记差异草稿

日期：2026-11-12。需求确认版本：**158**。状态：**供确认的登记草稿，不是正式登记；未占号、未改共享源码、未运行 C1 测试。**

版本 141 已采纳的九项架构继续有效，见 [决策单](DATACORE_C1_DECISIONS.md)与[详细设计](DATACORE_C1_DESIGN.md)。本文不重开类型身份、不可变值、structured Match、保守验证、prepare 凭据、legacy 恢复、四段布局、显式资源或分类诊断的选择。本文新增的号码、资源数字、API 签名、兼容期限和精确接受集合均为 **DRAFT 候选**；确认后仍须形成正式登记及单列源码实施范围，不能直接据本文编码。C2/C3 不在范围内。

## 1. 取证范围与当前事实

只读对象为 Qi 实际消费的共享 Rust 闭包与调用点。相邻共享工程其他并行 bootstrap 工作不是本轮改动，也不并入本稿来源保证。旧输入基线见 [说明](verification/shared-inputs/README.md)与 [40 文件最终基线](verification/shared-inputs/baseline-desktop-verified.json)：full SHA-256 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`，shared SHA-256 `F127F373B6937AC2A9A6C58F93BF9ED26B435F529335E2599EFF8D6AA817B595`。引用旧基线不代表本轮重新执行其 76 项 Rust/6 套黄金，也不证明未知消费者已兼容。

下列八份当前共享源分别只读计算 SHA-256，供以后核对登记时点；不是新建或刷新基线：

| 相对共享工作区路径 | 当前 SHA-256 |
| --- | --- |
| `crates/lyi_hir/src/lib.rs` | `F454D366E6BB128F836113A1E607EED7ACB5FD37745EB0F001D3E6BF52E91965` |
| `crates/lyi_bytecode/src/model.rs` | `85C1EF6B1364549119F98CBD412EB17F5250E0B7F9D66D393824BDF055FE32AD` |
| `crates/lyi_bytecode/src/lowering.rs` | `5D858748BA2888FEB1E1896C921991CB991D12FF81EA6A82A7DA5DF1832643AA` |
| `crates/lyi_vm/src/vm.rs` | `1EBC5672CA7AEB4A750796637D8C53587F72742DEBD08E5461A457111F16EC2A` |
| `crates/lyi_vm/src/control.rs` | `6B314CF9EB755C3A36A404CB4D98725AE5548173603BF9493FBD580B9BC55432` |
| `crates/lyi_build/src/lib.rs` | `AF8C408CAB0E7CFA8195B2CF2CEA67F4123CA1213133342095E416CED0A4A377` |
| `crates/lyi_diagnostics/src/lib.rs` | `84FB2FDD92DFD863B1CD195C5B23A81653893C58D46DC2616154D7D8887BDC64` |
| `crates/lyi_diagnostics/src/catalog.rs` | `2B653EC170A8D86CA3E3DD94ABCADFA8DD397A96B488BED6EC905FE0169741F3` |

| 当前事实 | 精确依据与影响 |
| --- | --- |
| 内部模型版本为 1，产物 envelope 为 10 | [model.rs:13](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L13)、[writer:23](../lianyi编程语言/crates/lyi_build/src/lib.rs#L23)。v10 文件没有独立内部模型版本字段，两套数字不能混用 |
| magic 实为 6 字节 `LYIBC\0` | [常量:29](../lianyi编程语言/crates/lyi_build/src/lib.rs#L29)。邻近 five-byte 注释不作为字节格式依据，本轮不修改该注释 |
| 指令分配覆盖 1–51，3 是历史零参 call 保留号 | [writer:127](../lianyi编程语言/crates/lyi_build/src/lib.rs#L127)。当前 ConstBool 是 opcode 2 加 bool 字节；Call 为 9；50/51 是 StringEquals/IntToString，不把历史 3 当空号 |
| v10 writer 只含 entry、函数表及指令 | [write_envelope:104](../lianyi编程语言/crates/lyi_build/src/lib.rs#L104)。没有来源表、类型表或参数/返回类型签名；不含聚合常量 |
| 现有 writer 验证是结构验证 | [write_artifact:73](../lianyi编程语言/crates/lyi_build/src/lib.rs#L73)、[validate:141](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L141)。拒绝覆盖并使用 create_new；不证明操作数类型、完整 CFG、初始化和标签安全 |
| HIR 六种 Type，VM 五种 Value | [Type:134](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L134)、[Value:66](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L66)。Unit 无运行时 Value；Type 是 Copy；Value 已实现 Clone/PartialEq/Eq/Debug/Display |
| raw HIR/bytecode 表为公开字段，可由宿主修改 | [TypedProgram:638](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L638)、[BytecodeProgram:98](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L98)。不能给原可变对象缓存长期验证凭据 |
| 受限执行有五字段、每次调用新计数、绝对期限和共享取消 token | [control.rs:26](../lianyi编程语言/crates/lyi_vm/src/control.rs#L26)。默认 100,000 指令/1 秒/stdout 与单字符串各 65,536 字节；limited 不读 stdin |
| 尚无 reader、Schema、VerifiedProgram 或 preparation API | [build 公开入口](../lianyi编程语言/crates/lyi_build/src/lib.rs#L73)、[VM 导出](../lianyi编程语言/crates/lyi_vm/src/lib.rs#L11)。本文接口全是新增候选，不能把内存 validate 叫做现有 reader |

## 2. 协议差异：候选映射，不正式保留

### 2.1 三套号码及公共 tag

| 域 | 当前已用 | 本稿 DRAFT 候选 | 确认/实施前条件 |
| --- | --- | --- | --- |
| envelope | 10；历史 1–9 有既有布局含义 | 11 | 重新查询共享正式登记及已知工具，不由“下一整数”获得占号权 |
| 内部模型 | 1 | 2 | 新 raw 模型、已验证 profile 和 decoder 分支一起登记；旧内存对象不自动升级 |
| opcode | 1–51，含保留 3 | 52–56，见下一表 | 旧号与立即数不变，不从 v10 decoder 借用新操作含义 |
| 段 kind:u16 | 当前 v10 无目录 | 1 Sources、2 Types、3 Functions、4 Code | 只有这些值，顺序固定；flags=0，未知/重复段拒绝 |
| TypeRef tag:u8 | 当前无此字段 | 0 Unit、1 String、2 Bool、3 Int、4 OptionInt、5 ResultInt、6 Named | Named 后跟 type_id:u32；其余不带额外字节；未知 tag 拒绝 |
| 类型 kind:u8 | 当前无类型表 | 1 Struct、2 Enum | 字段/variant/载荷按声明顺序；成员不接受 Unit/OptionInt/ResultInt |
| bool、保留位 | bool 已有 0/1 | bool 仍限 0/1；全部新增 flags 首版为 0 | 非 0/1 bool、未知位均在执行前拒绝 |

32 字节前缀、4×24 字节目录、四段总 header 128 字节、小端 u16/u32/u64、严格 UTF-8、记录和文件精确消费属于 **141 已采纳布局**，不是本轮新增资源数字。完整字段沿用[详细设计第 8 节](DATACORE_C1_DESIGN.md#8-新-envelope-的已采纳布局与候选号码)。索引为 u32，文件/代码字节偏移为 u64；branch 始终为函数内指令索引。Sources 按 raw SourceId 升序；类型/函数沿 producer 的稳定声明/remap 次序；不使用 HashMap 迭代顺序输出。

### 2.2 五种指令候选

| DRAFT opcode | 操作 | 立即数；之后均追加 12 字节 Span | 拒绝条件 |
| --- | --- | --- | --- |
| 52 | ConstructStruct | type_id:u32 | 非 struct、成员数/声明类型不符、schema 不符、资源不足 |
| 53 | ConstructEnum | type_id:u32, variant:u32 | 非 enum、variant 越界、载荷类型/个数不符 |
| 54 | GetField | type_id:u32, field:u32 | base 不是该名义 struct、字段越界 |
| 55 | TestVariant | type_id:u32, variant:u32 | base 不是该 enum；结果携带 verifier 的受限标签来源事实 |
| 56 | DecomposeVariant | type_id:u32, variant:u32 | 无法证明当前值只可能为该 variant；运行时仍防御检查 |

栈消费/产生顺序、源码求值一次、按声明布局构造、反向弹出载荷及有类型临时槽沿用已采纳设计。每条实际指令算 1，内部工作另计；不增加 SetField、通用 Equal、聚合 Print 或可观察对象地址。v10 writer/decoder 遇到上述新操作一律拒绝，不截断号码或丢弃类型元数据。

## 3. 资源候选 profile 与计量

以下所有阈值、系数、检查批次和时间数字是 **158 草稿候选**，不是已采纳默认值或协议可表示上限。拟命名 `c1_reference` 作为共享验收的显式参考 profile；不自动应用到现有 CLI/GUI。宿主选择配置须可记录，不能以 Rust 分配失败代替规范资源拒绝。

### 3.1 Reader/准备阶段候选

| 候选配置项 | DRAFT 值 | 单位、范围与检查时机 |
| --- | --- | --- |
| max_file_bytes | 33,554,432 | 完整文件字节；读取前和每个分块后检查，文件增长也不能绕过；不先 read_to_end 再判断 |
| read_chunk_bytes | 65,536 | 文件 IO 单次缓冲上限；每块前后检查 control，缓冲也先受文件剩余额度检查；不宣称能抢占阻塞系统调用 |
| max_sources / max_source_path_bytes | 4,096 / 4,096 | 来源条目数/单条路径 UTF-8 字节；先查数量与长度，不自动打开路径 |
| max_declared_source_bytes | 67,108,864 | Sources 声明长度之和，checked 累加；是 metadata 政策，不宣称已读取/核实源码 |
| max_text_bytes / max_one_text_bytes | 8,388,608 / 65,536 | 所有 name/path/ConstString 等实际编码 Text 的累计/单条 UTF-8 字节；来源声明长度不当作嵌入文本 |
| max_name_bytes | 4,096 | 单个类型/字段/variant/函数名的 UTF-8 字节；另受累计文本上限约束 |
| max_types / max_type_depth | 4,096 / 64 | 定义数/Named 依赖最长聚合路径；包括不可达定义，先检查再建图/缓存 |
| max_fields_or_variants / max_variant_payload | 1,024 / 1,024 | 每个 struct 字段或 enum variant 数/每个 variant 载荷数 |
| max_schema_members | 1,000,000 | 全类型字段、variant 记录及载荷项的累计条数，checked 求和 |
| max_functions / max_instructions | 65,536 / 1,000,000 | 函数数/全程序总指令数，包含不可达函数 |
| max_parameters / max_locals | 4,096 / 65,536 | 每函数参数/局部数量；包含 lowerer 新临时槽，旧槽 ID 不重排 |
| max_operand_stack | 65,536 | verifier 可达状态中的单函数操作数栈高度；不把 call frame 数混作此指标 |
| max_cfg_edges | 2,000,000 | 所有函数可达和结构边累计；非法目标先拒绝，不先索引后计数 |
| max_analysis_cells | 2,000,000 | 同时保留的抽象栈/局部/参数单元、标签集合成员及来源别名项累计；状态被释放才归还此存量 |
| max_analysis_work | 20,000,000 | 累计准备工作，不因队列/缓存释放退还；见下文定义 |
| max_cached_metadata_bytes | 16,777,216 | 缓存逻辑规模，不是实际 Rust 堆大小；缓存每标量计量项按 8 字节、每索引/引用按 4 字节、文本按 UTF-8 字节，checked 相加；状态项仍单独受 cells 限制 |
| max_control_batch | 256 | 至多累计这些节点/成员/工作单位后检查取消与绝对期限；大复制和图循环内部也检查 |
| preparation_timeout_ms | 1,000 | 仅显式参考 profile 从接受准备请求起创建绝对期限；不得为重试、每阶段或每队列项刷新 |

准备工作候选单位：读取/验证每个表条目、类型边、CFG 边、状态单元或标签集合成员计 1；工作队列每次处理及每次合流比较逐单元计数；复制/检查 UTF-8 每 64 字节向上取整计 1。一个条目的内部成员仍逐项计费，不能只计外层 1 次。Reader 与后续验证共用这次 preparation 的累计工作计数和 control，不在解析结束清零。所有加乘、类型转换和 `offset + length` checked；溢出是拒绝，不饱和为合法长度。

`max_analysis_cells` 约束同时保留的抽象状态，`max_cached_metadata_bytes` 约束派生缓存，二者都不代表整个进程内存配额。优先检查文件长度、计数和预计分配规模；容器实际分配仍须可失败。IO 系统调用及线程调度不能被合作 token 硬抢占，期限不是硬实时保证。

### 3.2 聚合构造/调用候选

| 候选配置项 | DRAFT 值与定义 |
| --- | --- |
| max_string_bytes | 65,536 UTF-8 字节；覆盖任意深度成员、现有 ResultInt 错误文本、宿主输入、返回、字段复制 |
| max_value_depth | 64；标量 0，聚合为 1 + 子值最大深度 |
| max_value_nodes | 65,536；每个标量/聚合 occurrence 计 1；重复共享句柄仍按每处逻辑出现计 |
| max_value_logical_bytes | 1,048,576；Bool=1、Int=8、String=UTF-8 字节数，聚合额外 16、每成员槽额外 8，再加所有成员逻辑大小 |
| max_new_aggregate_nodes | 100,000/次调用；每个成功构造计 1，释放不退还；失败前预留/检查预算，不能先分配再记账 |
| max_aggregate_work | 1,000,000/次调用；每访问/复制一个成员或节点计 1，每复制 64 UTF-8 字节向上取整计 1 |
| max_live_vm_slots | 1,000,000/次调用；当前操作数、所有活动 frame 的参数及局部槽累计，包括空局部槽；另设 `InvocationStorageLimits`，创建 frame/复制参数前 checked 预留，释放归还存量，槽创建工作不退还 |
| max_control_batch | 256 个内部工作单位；与执行现有 deadline/token 相同，不产生新动作期限 |

固定 OptionInt/ResultInt 保留旧标量语义，不成为 C0 聚合成员；若用于宿主顶层输入，其内部文本仍受现有字符串检查。单值逻辑规模缓存只由受检工厂生成，不能接受调用者填写的“已计算大小”。重复共享子图通过缓存 checked 求和，不能指数展开；构造/复制/参数/返回均先检查对应资源。失败后安全释放仍需有界深度或显式工作栈，不能为尽快取消泄漏节点。

实际 invocation 的单字符串上限取 `ExecutionLimits.max_string_bytes` 与 `AggregateLimits.max_string_bytes` 的较小值，不能借聚合 profile 放宽桌面的 4,096 字节。live slots 单独限制是为了避免“每函数 locals 合法 × 很多 frame”在少量 opcode 内产生巨大向量；它是新增候选运行存储政策，不是现有 ExecutionLimits 已有字段，也不等于总进程内存限制。

宿主 `PartialEq/Eq` 不能接受限额参数或返回超限错误。候选迁移保留其同 schema/同名义类型内容语义，使用显式栈，**不声称由 VM 指令或聚合工作计数自动约束**；其最坏遍历范围取决于工厂已经接受的值规模。另拟受检 `content_eq`/`format_value` 入口供需要显式工作和输出上限的宿主使用。Debug/Display 仅供诊断，不授权 Qi Print/比较聚合，也不虚构所有 trait 操作零成本。

### 3.3 现有政策保持及边界验收

现有 CLI 显式为 100,000 指令/分析降级后 1,000 ms/stdout 与单字符串各 65,536 字节；桌面为 initial 10,000、cell_empty/place/next_player 各 5,000、won 85,000、动作接受起 100 ms、字符串 4,096/输出 0。它们是既有独立契约，本稿没有覆盖或延长。VM 现有默认 call depth 为 1,024；本稿也未改该数字。

每个 count/size/work 上限需有 N−1/N/N+1，取消需覆盖开始前/长内部循环/返回前，期限需覆盖已到期/处理中/返回前；同一绝对 deadline 不刷新。验证失败须在首条程序指令前发生，无 stdout/stdin 副作用。测试区分实际文件分块读取、人工 schema/CFG、宿主构造值、真实 VM 和 trait；共享子图、极深非法图、checked 溢出及安全释放都必须有反例。本文没有执行这些 C1 测试。

## 4. API 登记差异草案

### 4.1 当前真实签名与兼容表

| 当前接口/字段 | 本稿拟议差异及代价 |
| --- | --- |
| `lower_typed_program(&TypedProgram) -> Result<BytecodeProgram, BytecodeLoweringError>` | [真实入口](../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L19)保留 legacy 输出；新增严格签名的 DataCore lowerer。不能给旧返回值悄悄附加缺省 Unknown 类型再当完整证明 |
| `TypedProgram::new(entry, modules, functions)`；公开三个字段 | [当前构造器](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L649)保留旧调用形状，旧构造器给空用户类型表；新增 schema/type-aware 构造入口。若给公开 struct 加字段，外部 struct literal 会破坏编译，须明确迁移，不能只说构造器兼容 |
| `TypedModule::new(id,name,path,functions,default_export)` | [当前构造器](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L849)保留；新 type-aware 构造器增加本模块 type IDs，双向归属验证。公开 literal 同样需适配 |
| `TypedFunction::new/with_locals(...)`，`TypedLocal::new(id,name,span,ty)` | [函数](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L894)、[局部](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L988)旧构造器继续普通局部；新增显式角色/来源构造器。pattern 只读不是每 frame 一生只能存一次；临时槽独立管理 |
| `Type::name(self) -> &'static str`，Type: Copy | 新 `Named(TypeId)` 仍可 Copy；`name()` 对 Named 仅返回通用 `Named`，Display 可带 ID；真实名称用 schema-aware formatter。穷尽匹配和诊断格式需改，不能返回伪造静态名称 |
| `BytecodeProgram {version,entry,functions}`；函数 `{name,span,arity,local_count,instructions}` | 候选新增独立 `DataCoreProgram/DataCoreFunction` raw 容器，完整 signature/local_types/schema/sources；旧模型 1 容器和字面量保留。这是本稿待确认的具体 API 选择，不是现有类型 |
| `Vm::run(&BytecodeProgram)`、`run_with_limits(&BytecodeProgram,&ExecutionLimits)` | [真实入口](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L476)形状及 `Result<VmExecution,RuntimeError>` 保留，内部 legacy preparation；新增验证拒绝可能使过去运行到错误位置的手写程序提前失败 |
| `Vm::run_function(&BytecodeProgram,&str,&[Value])` 与 limited 多一 `&ExecutionLimits` | [真实入口](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L521)保留形状，仍按源码名首次匹配的既有查找规则；prepared 新入口优先受检 FunctionId handle，跨凭据 handle 拒绝 |
| `ExecutionLimits {max_instructions,deadline,cancellation,max_stdout_bytes,max_string_bytes}` | 五字段和公开 literal 不变；validation/aggregate 单独 options。所有调用继续使用原 token/deadline，prepare 与 execute 不复制新期限 |
| `Value` 的五旧分支/trait；`ResultIntError {message,origin}` | 新增私有封闭 Struct/Enum 节点；旧 Value/ResultIntError 构造形状保留，宿主穷尽 match 必须适配；宿主内容比较与 diagnostic formatting 的成本见第 3 节 |
| `write_artifact(&BytecodeProgram,&Path) -> Result<(),BuildError>` | [当前入口](../lianyi编程语言/crates/lyi_build/src/lib.rs#L73)保留 v10 字节路径与拒覆盖；未来内部增加 legacy preparation 后写出，新 `BuildError::Preparation` 分支是兼容成本。新增显式新格式 writer/reader，不让旧函数根据内容偷偷切换 envelope |

### 4.2 具体新接口候选形状

下面仅是可供确认的 Rust 签名提议，类型均未实现、未编译；crate 放置及错误名也须登记。私有字段不意味着宿主反射不可见，安全 API 的限制是不能伪造或修改已验证节点。

```rust
// lyi_bytecode 候选；拥有完整类型/签名/来源，字段经登记后定义。
pub struct DataCoreProgram { /* raw、可修改；不携带验证凭据 */ }
pub fn lower_datacore_program(
    hir: &TypedProgram,
    sources: &[SourceMetadata],
) -> Result<DataCoreProgram, BytecodeLoweringError>;

// lyi_vm 候选；VerifiedProgram/VerifiedSchema 字段私有，只读共享所有权。
pub fn prepare_legacy(
    raw: &BytecodeProgram,
    options: &PreparationOptions<'_>,
) -> Result<VerifiedProgram, PrepareError>;
pub fn prepare_datacore(
    raw: DataCoreProgram,
    options: &PreparationOptions<'_>,
) -> Result<VerifiedProgram, PrepareError>;

pub struct PreparationOptions<'a> {
    pub validation: &'a ValidationLimits,
    pub deadline: Option<Instant>,
    pub cancellation: &'a CancellationToken,
}
pub struct InvokeOptions<'a> {
    pub execution: &'a ExecutionLimits,
    pub aggregate: &'a AggregateLimits,
    pub storage: &'a InvocationStorageLimits,
}
impl Vm {
    pub fn run_prepared(
        &self, program: &VerifiedProgram, options: &InvokeOptions<'_>,
    ) -> Result<VmExecution, RuntimeError>;
    pub fn invoke_prepared(
        &self, program: &VerifiedProgram, function: &PreparedFunction,
        arguments: &[Value], options: &InvokeOptions<'_>,
    ) -> Result<VmExecution, RuntimeError>;
}
impl VerifiedProgram {
    pub fn schema(&self) -> &VerifiedSchema;
    pub fn function(&self, name: &str) -> Option<PreparedFunction>;
    pub fn value_factory(&self) -> ValueFactory;
}
impl ValueFactory {
    pub fn struct_value(
        &self, ty: &PreparedType, fields: &[Value], context: &mut ValueContext<'_>,
    ) -> Result<Value, ValueError>;
    pub fn enum_value(
        &self, ty: &PreparedType, variant: u32, payload: &[Value],
        context: &mut ValueContext<'_>,
    ) -> Result<Value, ValueError>;
}

// lyi_build 候选；版本分派后在内部解码 legacy 或 DataCore raw。
pub fn read_artifact(
    path: &Path, reader: &ReaderLimits, options: &PreparationOptions<'_>,
) -> Result<VerifiedProgram, ArtifactReadError>;
pub fn decode_artifact(
    bytes: &[u8], reader: &ReaderLimits, options: &PreparationOptions<'_>,
) -> Result<VerifiedProgram, ArtifactReadError>;
pub fn write_datacore_artifact(
    program: &VerifiedProgram, path: &Path, options: &ArtifactWriteOptions<'_>,
) -> Result<(), BuildError>;
```

候选归属为：Raw DataCore/TypeRef 在 bytecode，VerifiedProgram/Schema/Factory/ValueContext 与错误在 vm，build 依赖 vm 的 preparation 后暴露经验证读取入口。当前 [build 清单](../lianyi编程语言/crates/lyi_build/Cargo.toml)仅依赖 bytecode/diagnostics，[vm 清单](../lianyi编程语言/crates/lyi_vm/Cargo.toml)依赖 bytecode/diagnostics/stdlib，故上述候选是新增 build→vm 依赖，当前图未形成反向环；**本轮不改 Cargo 清单**，正式实施前仍须复核最新图并单列授权。备选是将 verifier/凭据放入独立共享 crate，本稿推荐前者以减少首片新 crate，但此 API/依赖取舍尚待确认，不能把文稿当作依赖变更授权。

`PreparedFunction/PreparedType` 是绑定凭据/schema 身份的不可伪造 handle，不等同裸 u32；安全查找函数/类型返回 handle，裸索引经受检 lookup 转换，不能跨程序使用。ValueFactory 自持 schema 的共享所有权；所有聚合节点也持同一 schema，无从节点到程序/工厂的反向引用，不产生所有权环。`VerifiedProgram: Clone` 只克隆不可变共享所有权；raw 变化不影响旧凭据；最后一个 owner 释放才回收。首版不新增全局凭据缓存或显式 invalidate API。

候选只读访问补充：`VerifiedSchema::type_by_name(&self, name: &str) -> Option<PreparedType>`；`StructValue::fields(&self) -> &[Value]`；`EnumValue::variant_index(&self) -> u32` 与 `payload(&self) -> &[Value]`。节点的 schema/type 访问仅返回只读 handle，不提供 `&mut`、可变成员切片或标签 setter。旧 `Instruction` 枚举拟追加五分支并由 legacy/DataCore profile 分别检查；旧 writer 即使收到带新分支的旧 raw 容器也必须拒绝，不能因同一 Rust 枚举而获得 v10 编码资格。

`ValueContext` 候选含 `&AggregateLimits`、累计工厂/工作计数、原绝对期限和 token；多次构造可由宿主显式共用，不能一次构造暗自清零。一次 invoke 只新建其执行计数/局部槽，接受的参数仍先查同 schema/类型/深层字符串/逻辑规模，返回前同样检查。从 `&[Value]` 复制 String 及 legacy raw 克隆均须先检查规模并计费，在长循环内检查 control；不能先做无限 clone 再验证。

read/decode 拟共享同一次 preparation control 与累计工作；不把“解码成功 raw”公开称为可执行凭据。新格式 writer 要求完整确定签名和 Sources metadata；legacy 凭据缺失这些内容时拒绝，须经显式补充/重新验证迁移，不从路径或运行实参猜出内容。Sources 仅 metadata；没有可信同源 SourceMap 时只报告路径/字节位置，不据路径打开文件。可信 SourceMap 的附件/生命周期 API 仍需在实施切片用编译样例确认，本稿不声称路径相同足以建立信任。

可信摘录候选前提是宿主明确提供同一源快照，SourceId 存在且声明长度与实际 UTF-8 长度一致，start/end 有序、在范围内且位于实际文本字符边界；只有 metadata 长度时只能验证数值范围，不能据此声称字符边界或内容一致。失败不读取外部路径、不强造 Label，保留 artifact/指令/数值位置用于报告。

`ArtifactWriteOptions` 候选包含 `max_file_bytes`、原绝对 deadline 与 token，参考上限/批次沿用第 3 节；长度预计算、序列化大循环及文件分块写入均检查，拒覆盖仍在正式写入前。取消/IO 失败的未完成文件不能登记成功；旧 writer 没有新 options 的调用形状，候选 legacy 适配使用单列 profile 并在兼容报告记录其准备/写入限制。

### 4.3 旧接口适配、错误和期限

候选兼容承诺为：上述旧构造器/VM/writer 调用形状至少保留到 C1a–f 验收完成及后续首个明确版本迁移决定之前；不擅自给日历期限或删除版本号。保留形状不等于任意 raw 程序继续可执行；拒绝集合见第 5 节。

普通 `run/run_function` 内部采用有界 legacy 验证 profile，但不凭空创建普通执行期限或关闭 interactive stdin；验证工作/结构限额导致的新拒绝须列入兼容报告。limited 适配器使用调用者已有 cancellation/deadline，准备也受该绝对期限约束，不能在准备后重建 `Instant::now()+duration`。准备工作单独计费，不冒充执行指令；构造 clone 也在准备工作/期限内。

未来 Qi 显式新接入可在分析/降级后单独准备，再创建原执行限额；GUI 可在装载规则时准备，动作接受后保持原 100 ms。两者源码文件另行授权，不能在本轮草稿中把当前 GUI/CLI 说成已迁移。准备有自己的 policy，其时间范围与旧 limited 适配器范围分别记录。

`PrepareError/ValueError/ArtifactReadError` 候选为分类结构化枚举；旧 VM 错误返回类型不变，拟新增 `RuntimeError::PreparationFailed { error: PrepareError }` 适配。新枚举分支会影响穷尽 match；旧有真实执行失败仍用原 LYI5001–5025，不把所有验证错误硬塞入某个现有运行时错误。增加的代码及类别见第 6 节，尚未正式登记。

旧 `RuntimeError::code(&self) -> &'static str` 与 `span(&self) -> Option<Span>` 形状也须保留，新增适配分支委托结构化准备错误；现有 const 方法要求新增内部分类查询同样可 const，或另行明确 API 兼容差异，不能实现时静默去掉 const。

## 5. 精确接受/拒绝集合候选

| 输入与证明范围 | DRAFT 接受集合 | DRAFT 明确拒绝及验收 |
| --- | --- | --- |
| schema | 唯一身份、双向 HIR 模块归属、合法前向引用/菱形 DAG、空 struct、至少一个 variant 的 enum；声明顺序不变 | 重复 ID/成员、悬空引用、包括不可达定义的所有环、Unit/OptionInt/ResultInt 成员、超资源；环给声明/引用位置 |
| HIR 构造/field/match | 构造字段精确一次且按源码求值，match 一次求值；各 variant 显式覆盖或最后 wildcard；分支绑定只读且仅分支内可见 | 字段缺失/重复/错属、重复/不可达 arm、非最终 wildcard、越分支读取、赋值只读绑定；副作用顺序及错误 span 必测 |
| 严格签名 CFG | 规范 lowerer 的常量、参数/局部、调用/递归、前后向 branch、嵌套 loop、return/try；可达合流的栈高度/类型精确一致 | 参数/局部/返回缺类型、Unit 入参/局部/成员、未知调用、未初始化读取、无 return 路径、错误跳转、栈高度/名义类型冲突；不执行代码推断 |
| 标签事实 | 为参数和静态 StoreLocal 指令位置分配有限定义身份，重复迭代同位置不新增号；LoadLocal 复制来源；TestVariant 的 Bool 谓词紧邻或经保持类型的槽传到 JumpIfFalse；true/false 收窄标签集合，空集合路径不可达 | 算术/普通 Bool 调用结果不携带标签事实；StoreLocal 每次转移均保守清除依赖被覆盖槽/重用定义位置的谓词与来源别名事实，再建立当前定义；合流只保留全部入边共同有效的来源/谓词，标签集合取安全并集；不得把旧测试用于新值 |
| Decompose 与循环固定点 | 已证明该值只有目标 variant 才解构；规范最后余一变体可省测试；重复入环分支每次初始化只读绑定 | 多 variant 或来源无法对应时拒绝；循环单调合流到稳定，工作超限明确失败，不截断状态当成功；任意手写 CFG 不承诺可证明 |
| legacy 模型 1 / v10 | 从现有指令、局部流和函数调用约束恢复六内置类型；跨递归 SCC 做有限单态约束固定点；安全未使用参数可留内部符号 | 同一受约束参数被冲突类型调用、未知值流入类型敏感使用/返回、合流冲突/未初始化、非 Unit 函数无法证明返回、无界约束工作；未使用符号特例另列，Unknown 不变成新 TypeRef |
| legacy 未使用参数特例 | 无 LoadParam、无通过局部/调用/返回可观察使用，或经分析证明只有无类型约束丢弃，且不影响任何控制/结果；调用点实参仍受资源检查 | 不可仅凭“样例没执行该支”认定未使用；类型敏感支即使入口不可达也不能借此放过不合法索引/结构；准确 dead-code 类型规则见下文 |
| 文件与宿主入口 | envelope/profile 配对、完整长度/计数/UTF-8/Source 边界验证；同 schema 的宿主值与正确签名；首指令前拒绝错误参数 | 未知 version/tag/保留位/段，尾随/重叠/空洞/截断，恶意数值，跨 schema 嵌套值/handle；旧 v10 无可信源时不做宿主文件摘录 |

候选统一规则：所有函数/指令先做结构与立即数检查；每函数从入口进行类型数据流，**没有可达前驱的指令只接受不依赖类型流的结构检查，不伪造栈状态**。reader/writer 都不执行不可达指令。严格签名函数的不可达区仍不得含未知 opcode、坏 type/branch/call/local 索引。若未来要要求所有字节都类型可证明，应作为接受集合变更登记，不能在实现中悄悄扩大承诺。

返回边候选补充：Unit 函数的普通 Return 要求本 frame 操作数栈为空；非 Unit 的 ReturnValue 要求本 frame 恰好一个匹配签名的值，不能用丢弃多余残值掩盖错误。TryOptionInt/TryResultInt 的成功边按原规则产生 Int；失败边仅在函数返回对应固定容器时接受，丢弃本 frame 的其他中间操作数并保留原 ResultInt 错误来源。该早返回是独立终止边，不强套普通 ReturnValue 的单值栈条件。

legacy 未使用参数的符号变量只留在 legacy 凭据内；不得序列化成新格式 Unknown、不得跨程序复用或作为某 Named 类型。向新格式迁移的 writer 必须获得完整确定签名，否则拒绝编码，不能以运行一次的实参类型补签名。旧 v10 writer 字节路径、A0 helper 名义归属/稳定 ID 与六套固定黄金保持，未知外部旧产物需新样本，不代为承诺互操作。

## 6. 诊断目录、现场使用与候选映射

现有共享 catalog 的 **条目** 为 LYI0001–0004、2000–2007、3001–3004、3101–3107、4001–4007、4101–4111、5001–5025、9000，依据 [catalog](../lianyi编程语言/crates/lyi_diagnostics/src/catalog.rs#L54)。仅搜索全文会把测试中明确“不在目录”的 LYI0009 算进去，故目录条目与现场使用分列。

Qi CLI [main.rs:294](crates/qi_cli/src/main.rs#L294)实际使用 LYI0009 表示共享 lowering 拒绝，catalog 的 [lookup 测试](../lianyi编程语言/crates/lyi_diagnostics/src/catalog.rs#L600)明确返回 None；本轮不修这个既有差异，也不复用该号。Qi crate Rust 源的 QI 现场/引用集合为 QI0001–0003、3001–3002、4001–4007、4101–4104、4106–4112、4201；包含测试引用，不能据缺口推断其他历史消费者无占用。共享运行时映射见 [RuntimeError::code:253](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L253)，现有预算/取消/期限/能力/尺寸分别为 LYI5021–5025。

只读核对的共享/Qi crate Rust 源未发现下列候选号；这不是全项目、历史工具或未来并行工作的全局占号证明。正式登记前还须由协议 owner 核对最新目录与分配记录，下面全部维持 DRAFT：

| DRAFT 代码 | 候选类别 | 来源及旧码关系 |
| --- | --- | --- |
| LYI5201 | 文件头/版本/profile 不支持 | artifact byte offset；不冒充已执行后的 LYI5001 |
| LYI5202 | 截断/长度/目录/保留位/UTF-8/数值溢出 | 可定位偏移和字段；无可信 SourceMap 则无源码摘录 |
| LYI5203 | schema/成员/身份/引用/环错误 | 有可信来源时给引用与声明 span，否则 metadata 位置 |
| LYI5204 | 签名/索引/指令结构验证失败 | function/instruction/type 位置；不复用运行时越界码掩盖阶段 |
| LYI5205 | 栈/类型/初始化/返回数据流失败 | 指令及相关合流/声明位置 |
| LYI5206 | variant 证明失败 | 使用点与保留的类型/模式来源 |
| LYI5207 | reader/准备资源或分析工作耗尽 | 具体资源、limit、已用值、阶段；溢出区分于普通超限 |
| LYI5208 | preparation 取消/期限 | 结构化 reason 区分两者；执行阶段仍使用 LYI5022/5023 |
| LYI5209 | 宿主 schema/handle/参数/成员类型拒绝 | 参数/成员路径及已验证签名声明；不虚构源调用 span |
| LYI5210 | 聚合规模/构造/内部工作超限 | 实际操作 span 或宿主路径；现有非聚合字符串/stdout 仍按原 LYI5025 |
| LYI5211 | legacy 类型恢复无法证明 | 相关函数/指令与冲突约束；不能说“旧格式损坏”涵盖所有不支持输入 |
| LYI5212 | writer 无法表示目标 profile | 格式/缺失元数据说明；ArtifactExists/IO 保留现有结构，不套验证码 |

错误对象候选字段为 `category, phase, reason, resource?, limit?, observed?, function?, instruction?, trusted_span?, related_spans[], artifact_offset?, value_path?`，用枚举/Option 表达不适用项。人工或文件 raw 的 span 在完成来源边界/信任判断前不作为宿主文本索引；SourceId 与 ModuleId 不互换；完整英文/中文 message 不逐字固定。

## 7. 消费者、实际实施 owner 与确认出口

| 当前消费者/责任 | 本稿核对的实际入口 | 后续需登记的改动与验证 |
| --- | --- | --- |
| Qi producer | [sema TypedProgram 构造](crates/qi_frontend/src/sema.rs#L228)，源码/helper ID、模块/局部构造 | 新空类型表/局部角色/穷尽匹配的编译适配；不增加 C2 语法，源码计数与 A0 span/成本保持 |
| Qi CLI | [lower/interactive/bounded](crates/qi_cli/src/main.rs#L288) | 未来单次 preparation、真实错误返回与来源；不刷新 deadline、不改 ordinary/limited I/O 契约 |
| 桌面 host | [compile/call](crates/qi_gomoku_app/src/engine.rs#L153)、[五字段限额](crates/qi_gomoku_app/src/engine.rs#L371) | prepare 存于 CompiledRules、每次仅验证输入；100 ms/取消/候选一次提交不变；本轮不改 GUI/game.qi |
| 独立 harness | [黄金 emit](verification/artifact-v10/emit.rs#L52)、[规则测量](verification/gomoku-budget/measure.rs#L290) | 新调用/rlib 依赖闭包显式适配；旧 producer/hash/goldens不覆盖，新增格式黄金另建并获准 |
| HIR/bytecode/VM/build | 公共 struct/enum 构造、lowerer、writer、手工单元测试 | 每个文件单一 owner；先共享人工正反例，再已知消费者编译；新错误分支/Type/Value 穷尽匹配一并登记 |
| 共享 stdlib | [lib.rs](../lianyi编程语言/crates/lyi_stdlib/src/lib.rs)是独立 Rust 文本/路径/整数函数 | 当前未持有共享 Value/Vm，不虚构直接准备调用；真正 Type/StdlibFunction 契约在 HIR、执行分派在 VM |
| 共享 CLI | [main.rs](../lianyi编程语言/crates/lyi_cli/src/main.rs)只做 identity/help/explain | catalog 新条目及 explain 测试是实际影响；不存在本轮可直接迁移的共享 frontend/run/build 命令 |

责任顺序沿用[实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)：协议/兼容 owner 正式登记；类型/HIR owner；值/API owner；lowerer/verifier owner；codec owner；消费者/验收 owner。共同文件先分所有权，不能多 owner 同时改 model.rs/vm.rs。新 build→vm 依赖、是否新 crate、旧公开 HIR literal、错误枚举和 raw/new 容器是 API 评审必须明确的编译影响，不在正文中隐去。

供下一次确认的具体差异是：第 2 节号码/tag 映射；第 3 节全部资源数字/系数/期限 profile；第 4 节独立 DataCore raw、凭据/工厂/API 归属和旧接口保留方案；第 5 节接受集合；第 6 节错误号/分类。每项可接受或修改，**不重新投票九项架构**。正式确认前不创建 `DATACORE_C1_REGISTRY.md`，不改任何共享常量、Cargo 清单/锁文件或源码；正式确认后也须给出首个实施切片的文件范围和实际验证命令。

本稿只完成当前源事实与候选差异的文档核对，没有 C1 编译、reader 往返、资源边界或跨版本测试结果。版本 158 其他 preview/退出监测/窗口验证按各自实际证据记录，不充当本稿候选的实施证明。
