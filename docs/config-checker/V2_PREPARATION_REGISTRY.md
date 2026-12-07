# V2 类型元数据与 preparation：候选契约登记

日期：2026-11-13。本页保留需求 **238** 时的V2候选契约。随后用户在需求 **253** 采纳并授权[九文件实施登记](V2_IMPLEMENTATION_REGISTRY.md)，实际改动和验证见[V2结果](V2_RESULT.md)。以下“候选/待确认/未授权”及源码行号均为238登记时点，当前接口与范围以253登记为准；不分配wire profile、磁盘envelope/tag/opcode、诊断号或生产默认限额。根语言SPEC、原C1契约与旧证据保持；下一片只见[V3提案](NEXT_CHECKED_EXECUTION_V3.md)。

## 1. 已有能力与需要补齐的证明

当前 [model.rs:44](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L44) 的函数只有 arity/local_count；[program.validate:141](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L141)检查版本、入口、索引、分支边界和调用参数数量，不证明栈、类型或局部初始化。其内存版本当前为 1，与 writer 的磁盘 envelope 10 是两套现有标识，不能据此自动采用任何旧候选号。

[旧 lowerer:19](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L19)已经拒绝附加 schema（含空 schema）及无 schema 的 Named；保留该入口及其拒绝顺序。[VM 的两个内部入口:489](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L489)和 [540](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L540)目前只作运行所需的部分检查；宿主参数在 [588](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L588)被复制。[writer:73](../../../lianyi编程语言/crates/lyi_build/src/lib.rs#L73)先检查目标存在，再做结构验证，随后创建目录及文件；旧布局不保存 schema 或类型签名。

V2 的交付应是完整静态准备与旧路径拒绝，而非一个名为 VerifiedProgram 的布尔包装。V2 不执行新值，不增聚合构造/字段/match 指令，不接系统 I/O 或应用入口，不实现 reader/新 codec。V1 CheckedValue 尚不包含 Unit、OptionInt/ResultInt；V2 对旧固定容器的静态证明不等于 V3 已有这些值的受检运行表示。

## 2. 原始元数据及候选入口

推荐在 BytecodeProgram 增加私有的内存 profile、可选 Schema、可选完整函数类型表；BytecodeFunction 的旧数据仍保留。内存 profile 语义区分 Legacy、Typed、未知/不支持，具体 Rust 表达和数字表示尚待确认，不借磁盘字段表达。

| 数据 | 候选不变量 |
| --- | --- |
| 原始程序 | 可以表示尚未通过准备的输入；原始构造器不返回证明，不假装输入已经有效 |
| 旧构造器 new/with_version | 保持签名，生成 Legacy、schema=None、类型表=None；已有合法标量调用不迁移 |
| Typed 函数类型表 | 每个函数恰有一项，按同一 FunctionId 表顺序对应；参数类型数=arity，局部类型数=local_count；返回类型恰一项 |
| Schema | None 时所有位置只能是内建类型；Some 时所有 Named 逐项属于该 Arc 身份；空 schema 允许作为 Typed 元数据，但旧路径仍拒绝 |
| 类型 | String/Bool/Int/OptionInt/ResultInt 或同 schema Named；Unit 只允许作函数返回类型，不占 operand、参数或 local 槽 |
| 名义身份 | 保留 HIR schema 的 clone 身份；不得独立重新 validate 同形 raw 声明后假装仍是同一 SchemaTypeId；函数/槽 ID 可重映射，类型身份不可按 raw ID 合并 |

候选语义入口如下；名字和 Rust 签名在实施前仍须确认，不由本文发布：

~~~rust
prepare_program(program: BytecodeProgram, limits: &PreparationLimits)
    -> Result<VerifiedProgram, PreparationError>
lower_typed_program_for_preparation(program: &TypedProgram, options: &TypedLoweringOptions)
    -> Result<BytecodeProgram, BytecodeLoweringError>
~~~

新 lowerer 返回 Typed 原始程序，再进入 preparation；不得把旧 lowerer 去掉拒绝后改名复用。完整类型表消除从指令或调用位置猜测参数/返回类型的需要。所有声明包括未使用参数、局部、未调用函数都验证。入口必须存在且参数数量为零，返回类型由签名决定；本片不引入 app_main/AppResult。

新增私有字段会使外部 struct literal 需要迁移；精确搜索两项目 crates 当前没有发现实际 BytecodeProgram/BytecodeFunction 字面量构造消费者。此结论不承诺未知外部 Rust 使用者兼容。保留旧构造器及旧 BytecodeFunction 形状可缩小已知消费者改动。

## 3. 不可变证明与输入所有权

prepare_program 消费 owned 程序，验证同一份随后封存的数据；优先移动现有 Vec/String 到私有快照，不在检查前对借用输入作不受限深 clone。失败只返回错误，不泄露半成品 VerifiedProgram。若未来另增借用输入入口，必须先登记完整的限额复制与所有权策略。

VerifiedProgram 的内部程序、类型表、schema、验证状态均私有，只提供不可变访问；无公开未验证构造、可变引用、可写共享内部对象或可用于替换程序的字段。它持有或共享被验证的不可变快照，不能仅保存原始可变程序的地址、哈希或“validated=true”。验证后修改调用方事先保存的独立 clone，不改变证明中的指令、常量或 metadata；V3 将只消费这个快照，不重新读取调用方的原始程序。

Schema/证明句柄允许不可变共享。普通宿主 clone 若保留，只说明 O(1) 共享及外部生命周期，不宣称自动扣某次 preparation 或执行的预算。受限执行里的句柄复制、值验证、格式化和宿主入参检查仍需 V3 单独接线。Debug/完整导出/深复制不作为免费受检操作。

## 4. 新 lowerer 不能丢失的注解

HIR 的完整 validate 证明类型归属，未证明表达式 kind 与 ty 一致。当前 [literal 降级:570](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L570)按 kind 推导指令；[参数/局部读取:591](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L591)会返回 expression.ty。新入口不能把这些行为直接当成完整类型检查。

新入口应在丢弃任何 HIR 注解前完整检查：literal 的自然类型、参数/局部声明类型、callee 完整参数及返回类型、builtin/stdlib 参数和结果、Unary/Binary/Try 规则，都必须与 expression.ty 精确相等；Named 用名义相等，不能用同形或同 raw ID 相等。即使表达式最后仅 Pop，Int kind 配 Named 注解也必须拒绝。绑定和注解检查覆盖所有嵌套表达式、两分支、循环、return 后语句及未调用函数，不能先删死代码再跳过检查。

本候选不增加 HIR 操作节点。Named 只经参数、局部、调用、返回及 Pop 传递；没有现存 opcode 能新建或拆开 Named 值。需要构造/字段/match 时另行登记跨 HIR、lowerer、model、VM、writer 的范围。新降级的遍历、指令生成、类型/常量复制必须有独立显式工作与输出上限；不能将 HIR 绑定遍历额度当作整个降级预算。

## 5. 全函数 CFG 与固定点

每个函数均独立从 instruction 0 开始验证，初始 operand 栈为空，参数按签名可读，locals 全未初始化；不以是否被 entry 调用筛选函数。空函数、非法索引/目标、不可表示的 FunctionId、数量不一致和落出函数末尾均拒绝。函数调用直接使用已检查签名，不递归展开调用图；递归本身不证明终止或运行调用深度安全。

状态包含有序类型栈和 definitely-initialized local 位集。同一 PC 的 incoming 栈高度及每槽名义类型必须完全相同；locals 初始化位取所有入边的交集，不能把某一路赋值当成所有路径已赋值。回边和交集变化都重新传播，工作队列、状态保存、比较、位集扫描、重排/增长及每次再处理累计计费，预算耗尽即拒绝，不把任意迭代次数包装成“验证成功”。

JumpIfFalse 两条边都保守保留；Try 的成功与提前返回两条控制结果都检查，不依据常量 Bool 或已知容器 tag 削边。因此语义上 false 的分支仍参与证明。固定容器允许的 tag 只限 OptionInt 的 Some/None、ResultInt 的 Ok/Err；类型流不假定来自参数/调用的具体 tag，不把静态准备称作值区间/除零/字符有效性证明。

候选死代码策略：**从本函数 instruction 0 沿上述 CFG 仍不可达的任何指令都拒绝**，包括 return 后孤岛和孤立环；结构检查先覆盖所有指令，不能静默略过孤岛的坏索引。没有 entry 栈状态的块不能凭空设置一个栈再声称已证明。新 lowerer 在完整检查原 HIR 后省略真正无 CFG 入边的尾部代码并正确重定位分支；这是新入口的输出要求，旧 lowerer 不改。此策略比旧结构 validate 严格，须在 V2 授权时明确采纳。

## 6. 所有现有指令的类型转移

本表穷尽 [Instruction:222](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L222)的 **50 个现有变体**。writer 的历史 opcode 覆盖 1..51，其中 3 是保留的历史 call 布局，无当前 Instruction 变体；本表不占新号。约定栈右侧为栈顶，Σ 是本 frame 既有前缀，S/B/I/O/R 分别为 String/Bool/Int/OptionInt/ResultInt，T 是任一非 Unit 合法值类型。无特别说明的行继续到下一条；参数顺序从左到右，执行时先弹右侧。

| Instruction | 输入 → 输出及要求 |
| --- | --- |
| ConstString | Σ → Σ·S；常量 UTF-8 字节计入输入上限 |
| ConstBool | Σ → Σ·B |
| ConstInt | Σ → Σ·I |
| StringIsEmpty | Σ·S → Σ·B |
| PathIsAbsolute | Σ·S → Σ·B；静态准备不访问文件系统 |
| StringConcat | Σ·S·S → Σ·S |
| StringContains | Σ·S·S → Σ·B |
| IntNeg | Σ·I → Σ·I |
| IntMultiply | Σ·I·I → Σ·I |
| IntDivide | Σ·I·I → Σ·I；运行仍可算术失败 |
| IntAdd | Σ·I·I → Σ·I |
| IntSubtract | Σ·I·I → Σ·I |
| IntLess | Σ·I·I → Σ·B |
| IntLessOrEqual | Σ·I·I → Σ·B |
| IntGreater | Σ·I·I → Σ·B |
| IntGreaterOrEqual | Σ·I·I → Σ·B |
| IntEqual | Σ·I·I → Σ·B |
| IntNotEqual | Σ·I·I → Σ·B |
| OptionSomeInt | Σ·I → Σ·O |
| OptionNoneInt | Σ → Σ·O |
| OptionUnwrapOrInt | Σ·O·I → Σ·I |
| OptionIsSomeInt | Σ·O → Σ·B |
| ResultOkInt | Σ·I → Σ·R |
| ResultErrInt | Σ·S → Σ·R；来源 span 是数据，准备不执行构造 |
| ResultUnwrapOrInt | Σ·R·I → Σ·I |
| ResultIsOkInt | Σ·R → Σ·B |
| ResultErrorOrInt | Σ·R·S → Σ·S |
| IntCheckedDivide | Σ·I·I → Σ·R；Ok/Err 两种 tag 都允许 |
| TryOptionInt | Σ·O → Σ·I 成功边；失败边以 O 返回，函数返回类型必须为 O |
| TryResultInt | Σ·R → Σ·I 成功边；失败边以 R 返回，函数返回类型必须为 R，保留 error provenance |
| StringLength | Σ·S → Σ·I |
| StringCharAt | Σ·S·I → Σ·I |
| StringFromChar | Σ·I → Σ·S |
| StringWithCharAt | Σ·S·I·I → Σ·S |
| IntFromString | Σ·S → Σ·R |
| StringEquals | Σ·S·S → Σ·B |
| IntToString | Σ·I → Σ·S |
| InputLine | Σ → Σ·S；只验证类型，不读 stdin；旧 EOF→空串语义不变 |
| LoadParam | Σ → Σ·parameter_types[index]；index 合法，非 Unit |
| StoreLocal | Σ·local_types[index] → Σ；index 合法；标记已初始化，允许同类型重存 |
| LoadLocal | Σ → Σ·local_types[index]；index 合法且所有入路均已初始化 |
| JumpIfFalse | Σ·B → Σ；将相同后态传给 target 与下一条，二者均须合法 |
| Jump | Σ → Σ；仅传给合法 target，无 fallthrough |
| Call | Σ·p0…pN → Σ·r；target/argc/顺序类型精确匹配完整签名；r=Unit 时不压值 |
| Print | Σ·S/B/I → Σ；新 profile 沿用 HIR builtin 接受集合，不自动批准容器/Named 格式化 |
| Println | Σ·S/B/I → Σ；同上，运行输出和工作预算归 V3 |
| Assert | Σ·B → Σ；正常继续，false 为运行错误终止 |
| Pop | Σ·T → Σ |
| Return | 只允许空 frame 栈，函数返回类型必须 Unit；无 CFG 后继 |
| ReturnValue | 只允许单项 frame 栈 [r]，r 非 Unit 且精确等于返回类型；无 CFG 后继 |

任一操作缺操作数、混错类型或推入 Unit 都拒绝。Return/ReturnValue 的空栈/单项要求是 Typed profile 的严格规则；旧 VM 会截断多余 frame 栈，不能把旧宽松行为当成此证明。

Try 的失败边按 [现有 VM:835](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L835)和 [861](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L861)终结本 frame，允许 Σ 非空并丢弃该前缀，再返回原固定容器；不能错误地要求 Try 失败前 Σ 必须空，也不能把失败边继续传播到下一条。成功边继续保留 Σ。算术溢出、除零、索引/字符范围、Assert(false) 和未来执行资源错误仍可能发生；准备成功不表示运行不会失败。

当前没有 Named 字段/变体操作，不能声称已验证尚不存在的新 opcode 的 tag 分派。将来增加 Instruction 变体必须同步扩展此穷尽表、验证器和拒绝策略；不能用通配分支当作已支持。

## 7. 预算、错误与失败原子性

PreparationLimits 不提供 Default；字段名仍是候选，但实施前必须逐项冻结以下独立维度：函数数、总指令数、总参数/局部类型槽、单状态栈深、累计保存状态槽、pending 队列节点、输入文本 UTF-8 字节、workspace 分配字节、累计 work。所有字段由调用方显式提供，不沿用 ExecutionLimits 五字段或把 VM 指令预算当作验证预算。

输入文本包含函数名和 ConstString；schema 是已经通过 S1a 的不可变共享对象，原始 schema 构造及其宿主保活内存由 SchemaLimits/调用方生命周期负责。V2 须明确 preparation 自身工作与存储上限，不声称重新限制所有传入对象的既有宿主内存。若要求统计整份共享 schema 的声明/名称规模，当前 Schema 公共 API 无完整统计接口，应先登记 schema.rs 的只读指标扩展，不能暗增范围。

每函数/指令/边/类型身份访问、栈槽读写与比较、local 位集扫描、pending push/pop、队列去重、固定点重复传播、保存/复制类型句柄与缓冲增长搬移均累计 work。Vec/位集/CFG/state 的元素数、size_of 乘积、总和、计数器增长须 checked 运算；先检查额度、待处理上限和分配尺寸，再增长/复制。owned 输入构造、OS 分配失败、进程外部调用不纳入保证，不承诺硬超时或全进程内存沙箱。

候选错误类别需区分：不支持 profile/版本、metadata 不完整或不一致、MissingSchema/ForeignSchema、非法函数/槽/目标/arity、栈下溢/类型/汇合不一致、未初始化 local、错误 return/Try、fallthrough、不可达指令、限额耗尽及算术溢出。携带可用的 function/instruction/span 和上限类别；不复制原始常量或宿主秘密值到错误。错误 Rust 形状和旧 RuntimeError 的 code 映射另行登记，不借本页分配 LYI/QI 编号。

失败不产生可用证明、不执行指令、不读取 stdin、不产生 stdout 或调用宿主。准备失败可释放内部工作区；不宣称已消耗 work 自动退回而可无限重试，重试/新上下文的生命周期须由调用方声明。

## 8. 旧 VM 与 writer 的统一早拒绝

推荐由 bytecode 层提供同一个只读 legacy-shape 检查，VM/writer 调用而非各自复制宽松谓词。其接受条件是下列条件**全部成立**：

~~~text
version 是现有受支持的 legacy 内存版本
AND profile 恰为 Legacy
AND schema == None
AND 完整函数类型/其他新 metadata == None
AND 所有指令属于明确允许的现有 legacy 指令集合
~~~

任何 Typed/未知 profile、Some(empty schema)、Some(全标量类型表)、部分 metadata、Legacy 标签夹带 metadata 或其他不一致形状均拒绝。未来新指令即使伪装 Legacy 也不得放行。本谓词只判旧格式可表示性；合法 legacy 仍可能在原有运行检查中报告栈/类型错误，不把它说成通过完整 preparation。

| 入口 | 必须发生拒绝的位置 |
| --- | --- |
| Vm::run / run_with_limits | run_configured 在建 frame、复制指令、第一条指令及任何 I/O 之前 |
| Vm::run_function / run_function_with_limits | run_function_configured 在宿主参数 to_vec、建 frame 及任何效果之前；不得先复制参数再拒绝 |
| crate 顶层 run | 当前 [vm.rs:1447](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L1447)转发到 Vm::run；测试验证转发路径确实拒绝，不只测试内部方法 |
| write_artifact | 在 create_dir_all/OpenOptions/create_new/write_envelope 之前；推荐先作形状 gate，再沿用合法 legacy 的既有存在/结构/写出流程 |

writer 拒绝应无新目录/文件，已存在文件保持字节不变。VM 拒绝应无 stdin/stdout/宿主效果；仅看返回错误不足以证明没有先复制参数，须结合 gate 位于现有 arguments.to_vec 之前的代码审阅及可观测探针。V2 不为此把生产 API 扩成通用宿主回调接口。必要隔离探针若超出下表文件须先登记。

旧 lower_typed_program 的 schema/Named 拒绝及 HIR 结构错误优先规则保持；新 lowerer 不能让旧入口隐式升级。已准备 Typed 程序也不能传给旧 VM 或旧 writer 来执行/落盘。

## 9. 候选源码与测试矩阵

共享根为 F:\lianyi编程语言。下表只是后续准确范围候选，不是本轮写入许可；具体 owner 在实施授权时分配。

| 路径 | V2 责任 |
| --- | --- |
| crates/lyi_bytecode/src/model.rs | 内存 profile、schema/完整函数类型表、原始构造与只读 accessor、统一 legacy-shape gate；保留旧构造器和磁盘不相关的旧字段语义 |
| crates/lyi_bytecode/src/lib.rs | 明确导出元数据、prepare/VerifiedProgram/limits/errors及 gate；决定下游构造 fixture 需要的同源 Type/Schema 重导出 |
| crates/lyi_bytecode/src/lowering.rs | 独立新入口、完整 HIR 注解检查/元数据生成/同 schema 身份、死代码输出与分支重定位、显式降级工作及输出额度；旧入口拒绝保持 |
| crates/lyi_bytecode/src/verifier.rs（新增） | owned 快照、完整元数据检查、50 种转移、全函数 CFG/固定点及准备预算；无执行、I/O 或 codec |
| crates/lyi_bytecode/tests/preparation.rs（新增） | 全接受/拒绝、快照不变、全 opcode、限额边界及新 lowerer 回归；已有 schema_rejection.rs 保留 |
| crates/lyi_vm/src/vm.rs | 两个内部入口接共同 legacy gate，覆盖四方法及 free run；仅拒绝适配，不实现 V3 |
| crates/lyi_vm/tests/profile_rejection.rs（新增） | 四方法+free run 的早拒绝、输入/输出效果和合法 legacy 回归 |
| crates/lyi_build/src/lib.rs | 创建前共同 legacy gate，错误渲染；旧 envelope/所有 opcode 字节保持 |
| crates/lyi_build/tests/schema_rejection.rs（新增） | 新/未知/伪装 profile、空 schema、全标量 metadata 均拒绝；不建目录/文件/不覆盖，合法 legacy 字节回归 |

build 目前 [Cargo.toml](../../../lianyi编程语言/crates/lyi_build/Cargo.toml)只有 bytecode/diagnostics 依赖，不能在新集成测试里直接 import lyi_hir。实施前必须二选一：经 bytecode/lib.rs 明确重导出 metadata 必需的同源 schema/type 构造接口；或将 build/Cargo.toml 的 lyi_hir dev-dependency 加入额外授权范围。前者不代表复制第二套 schema，后者不能默认为“测试顺手依赖”。bytecode 已正常依赖 HIR；V1 正在将 VM 的 HIR 依赖移到正常依赖，V2 不重复宣称已完成本批外的依赖迁移。

若还需 schema 全量指标、诊断 catalog、版本常量、VM lib 导出、额外探针或其他构造器消费者改动，必须先追加精确文件及原因，不能由此表推定授权。当前无 HIR 新节点、Instruction 新变体、Value 修改、VM checked 执行、writer 新布局、reader/pack 或 Qi frontend 变更计划。

| 维度 | 必须接受/保持 | 必须拒绝/验证 |
| --- | --- | --- |
| 元数据 | 完整 builtin-only Typed、同 schema Named、schema clone 身份；旧合法 Legacy 行为及字节 | 缺表/多表、arity/local 数不符、Unit 值槽、missing/foreign schema，即使在 unused 声明 |
| 指令 | 每个现有变体至少一条合法完整路径；参数顺序及结果 | 每个有操作数变体的下溢/错类型，非法 slot/call/branch、错误 return、Try 的错误返回签名 |
| CFG | 两分支同型、合法回边、循环后的 definite initialization | 栈高度/类型冲突、一路未初始化、孤岛/孤立环、空函数/falloff；未调用函数也同样检查 |
| lowerer | 原始注解一致后输出完整表，正确省略/重定位不可达尾部 | literal.kind 与 Named/其他 ty 不符，即使 Pop；参数/local/call 注解谎报；return 后及未执行分支中的坏 HIR |
| 证明 | owned 输入移动后仅不可变共享；修改独立原始 clone 不影响证明 | 无公开未验证构造或可变 accessor；篡改原始数据不能改变已准备快照 |
| 预算 | 每个维度恰好 N 可接受，N+1 拒绝；空边界、深 CFG、共享汇合 | 工作队列/状态增长前扣额、重复传播累计、checked overflow、共享状态不能少算逻辑复制/比较 |
| 旧边界 | 四 VM 方法、free run、writer 的合法 Legacy 回归 | Typed/unknown、空 schema、全标量 metadata、伪装 Legacy 均在 effects/参数复制/创建前拒绝 |

## 10. 实施前需要确认的选择

下一次授权需明确采纳本页更严格的 Unit/return/不可达策略、新 lowerer 全注解检查、原始 metadata 构造和 legacy gate API、所有 PreparationLimits/降级限额字段及累计口径、错误及 RuntimeError code 映射、build fixture 依赖路线，以及准确源码/测试 owner。字段/接口候选的存在不等于这些选择已经获得确认。

内存 profile 与版本的具体表示、任何磁盘 envelope/tag/opcode、默认 profile/资源数值均继续单独登记；无新 codec、reader 或可执行 Typed 入口。完成 V2 后才能另行登记 V3 受检宿主入参/值表示/执行预算；V1+V2 也不构成完整 C1、Qi 新语法、系统契约、配置检查器或独立机器验收完成。
