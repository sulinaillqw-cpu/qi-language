# DataCore C1：已采纳的共享类型、值、验证与编码设计

日期：2026-11-12。状态：**版本 141 已采纳九项 C1 设计决定；158 已交登记草稿，候选仍待确认。共享实现、C2/C3 尚未启动，正式协议号、资源数字及具体 API 迁移须先单独登记**。

[DATACORE_C0.md](DATACORE_C0.md) 的 C0-01 至 C0-08 已确认：名义类型、只读字段和值语义、限定 enum 变体、完备的语句 match、只读分支绑定、无递归类型、不派生相等，以及新 envelope 与验证先行。本稿在版本 115 交付为提案，版本 128 整理九项取舍；版本 141 通过 [决策单](DATACORE_C1_DECISIONS.md)采纳类型/值表示、structured Match、保守验证、不可变 preparation、v10 恢复、新格式布局、先登记流程、显式资源策略和分类诊断。**v11、内部版本 2、opcode 52–56 仍只是候选，未登记、未保留、未实现；资源数字及编码 tag 也不由设计采纳自动登记。**

下文描述未来实现的已采纳方向，不声称现有共享 crate 已具备它们。示意 API 名、精确接受集合和迁移差异须在 [实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)的登记切片冻结；第 7 节数值仍是候选配置。C1 的实际源码改造及 C2/C3 不在本轮文档工作内。

版本 **158** 的 [登记差异草稿](DATACORE_C1_REGISTRY_DRAFT.md)列明重新取证的当前常量/API/诊断、协议映射、完整资源 profile 和接口/接受集合候选；它没有把本文候选数字升级为正式登记或实现能力。

本轮 C1 交付为决策、设计和实施计划文档。C2 的 Qi AST/词法/解析/语义接线和 C3 灯塔不在实施范围；下面的源码、HIR、字节码和文件布局均是设计示例，没有编译或执行，也不是通过测试的证据。同轮独立完成的根 release 备份更新、真实窗口压力与快照 preview 见 [SPEC 第 10 节](SPEC.md#10-可执行例子与验收证据)；它们没有改变共享模型，76 项 Rust 与 6 套黄金仍是未在本轮重跑的版本 128 证据。

## 1. 当前边界与必须新增的工作

以下事实来自本轮对精确 owner 的只读核对，未运行 Cargo：

| 当前 owner | 当前事实 | C1 必须补的能力 |
| --- | --- | --- |
| [lyi_hir Type](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L134) | Unit/String/Bool/Int/OptionInt/ResultInt 闭合集合；`name()` 返回静态字符串 | 名义 TypeId、定义表、带表的诊断名称解析 |
| [TypedProgram 校验](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L675) | 检查入口、模块、函数身份；不构成完整表达式类型证明 | 定义图、字段/变体、结构化 match、绑定和表达式类型校验 |
| [bytecode model](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L13) | 内部版本 1；函数只有 arity/local_count，没有参数、局部、返回类型表 | 类型/来源表、函数类型元数据、DataCore 指令、执行前数据流验证 |
| [bytecode validator](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L141) | 结构性检查索引、分支范围、调用目标和参数个数；不证明栈类型/合流 | 类型栈、初始化、调用签名、variant 事实和全部控制流边的验证 |
| [VM Value](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L66) | String/Bool/Int/OptionInt/ResultInt，无通用记录或变体 | 不可变聚合值、名义类型及所属 schema 身份、受检构造与读取 |
| [VM 入口](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L489) | 入口做版本/入口/arity 等检查，不能视为调用完整 validator | 在执行第一条指令前取得不可变的已验证程序 |
| [writer](../lianyi编程语言/crates/lyi_build/src/lib.rs#L73) | 先做当前结构校验再写；**只有 writer，没有 reader** | 新 writer、新 v10/vNext reader、解码边界与类型验证 |
| [writer 最新分配](../lianyi编程语言/crates/lyi_build/src/lib.rs#L120) | envelope 10；已编码指令到 51（IntToString）；50 为 StringEquals | 实施时再次核对并登记新号码，不能由本文占号 |
| [control](../lianyi编程语言/crates/lyi_vm/src/control.rs#L25) | 指令/期限/取消/stdout/单字符串限额；当前 `check_value_size` 只检查直接 String 和 ResultInt 错误文本 | 聚合内字符串、聚合工作量和准备阶段的独立限制 |

当前 `ARTIFACT_MAGIC` 的实际值是 **6 字节** `LYIBC\0`，尽管邻近注释写 five-byte；格式依据常量及写出的字节。[常量](../lianyi编程语言/crates/lyi_build/src/lib.rs#L29)。内部版本、envelope 版本和 opcode 是三套独立编号。

## 2. 已采纳的共享类型身份与布局

### 2.1 类型身份

HIR 设计增加不透明 `TypeId(u32)` 和 `Type::Named(TypeId)`，保留既有六种内置类型。`TypeId` 只标识 struct/enum，不把 Int 等内置类型改成名义声明。类型定义含 `id`、所属 HIR 模块、全局名称、声明 span 和 `Struct/Enum` 形状；模块另列本模块声明的 type IDs，校验双向归属。

Qi 后续按 D06 的文件顺序及文件内声明顺序分配 ID，先登记所有类型名称，再解析引用。类型表保留声明顺序，不因拓扑排序重编号；依赖排序只是验证/度量缓存。函数 ID 与类型 ID 分开，不因插入类型声明或临时槽改变已有源码函数 ID。

HIR ID 不要求等于 vector 下标。降级器仿照现有函数映射，为完整类型表建立 **HIR TypeId → 紧凑 bytecode TypeId** 映射，随后重写字段类型、载荷类型、签名及指令引用。字节码 TypeId 是所属产物类型表的 u32 行号；字段索引和 variant 索引均为所属类型内的 u32 声明序号。

相等的名称或形状不能代替身份：`Point{x:Int}` 与 `Vector{x:Int}` 是不同类型；类型 ID 也不能跨产物比较。运行时聚合还持有所属已验证 schema 的不可伪造 handle，身份为“schema 实例 + 表内 TypeId”。不同程序的 TypeId(0) 不能互相传入，即使定义文字相同；首版不做自动跨 schema 重绑定。schema handle 不编码进文件，也不向 Qi 暴露对象身份。

`Type::name()/Display` 需要明确迁移：无 schema 时只输出通用的 named-type 标识和 ID，不能返回猜测的真实类型名；编译诊断使用 `format_type(schema, ty)` 解析名称。须更新已有穷尽匹配和 stdlib/builtin 类型契约，不能只给枚举追加一行。

### 2.2 定义表及无环约束

```text
TypeDef {
  id, owner_module, name, declaration_span,
  kind: Struct { fields: [FieldDef] }
      | Enum   { variants: [VariantDef] }
}
FieldDef   { name, type_ref, declaration_span }
VariantDef { name, declaration_span, payload: [(type_ref, type_span)] }
```

字段按声明顺序；载荷按声明位置。空 struct 合法，enum 至少一个变体；同 struct 字段名、同 enum 变体名不能重复。首版字段/载荷只允许 String、Bool、Int 或 Named，拒绝 Unit、OptionInt、ResultInt；后两者保留既有共享标量功能，不因此成为 C0 可写的聚合成员类型。类型名称与函数的源码顶层冲突由 C2 按 C0 检查，类型布局不按同形合并。

将每个字段/载荷的 Named 引用作为有向边。先验证目标存在，再用显式工作栈的三色遍历或等价 SCC 算法拒绝所有环，包括不可达变体中的环；不使用递归 Rust 调用承担任意深度的输入图。失败给出构成环的声明/类型引用位置。前向引用、共享子图和菱形 DAG 接受；拓扑逆序缓存深度及布局信息，计算使用 checked arithmetic。

```mermaid
flowchart LR
  Event["Event: enum"] --> Point["Point: struct"]
  Point --> Int["Int"]
  Event --> String["String"]
```

## 3. 值语义与不可变运行时表示

运行时值设计新增 `Value::Struct(Arc<StructValue>)`、`Value::Enum(Arc<EnumValue>)`。节点持有 schema handle、TypeId、声明顺序的 `Arc<[Value]>`；enum 再持有 VariantIndex。结构体字段、enum 标签与载荷均为私有字段，只通过验证过的构造/访问 API 产生，不提供变更字段、变更标签、可变载荷或可变切片接口。

复制聚合值可以只增加 Arc 引用计数。整体重赋一个 let 只替换该槽持有的 Value；其他绑定继续看到旧的不可变节点。读取 String 字段仍可能复制当前 owned String，不能把所有字段读取都宣传为常数时间或零分配。首版不要求把既有 String 表示一起改成 Arc。

宿主用 `ValueFactory(VerifiedSchema)` 一类受检工厂构造聚合；验证类型/variant/成员数量及每个成员类型，拒绝外来 schema 的嵌套值。无公开的先建空节点再补边 API，因此安全 API 无法构成值环。对人工构造或宿主导入的 raw 值表示，须先验证、再建立封闭节点，不能只相信根标签。

聚合不是 Unit，没有默认零值。字段读取给出该字段声明类型；enum 的所有变体静态类型均为同一个 Named enum。**不增加源码的聚合打印、比较、排序或字符串转换**：HIR、字节码 verifier 和 VM 的 Print/IntEqual 等防御检查都必须拒绝这些类型。Rust 侧保留 `Value::PartialEq/Eq` 接口，新增聚合只在同 schema/同名义类型内比较内容，显示只供宿主诊断；其遍历成本必须计量并测试，不能由此开放 Qi 的 `==`。具体 trait/构造器迁移差异仍须登记。

## 4. 已采纳的 Typed HIR 方向

| 新节点/元数据 | 已采纳的字段与约束方向 |
| --- | --- |
| StructConstruct | `type_id, fields: Vec<(field_index, field_name_span, TypedExpr)>`；**按源码书写顺序存储**，每字段一次，精确类型匹配 |
| FieldRead | `base, field_index, field_name_span`；base 一次求值，类型必须是对应 struct |
| EnumConstruct | `type_id, variant_index, arguments, variant_span`；参数顺序即载荷顺序，个数/类型精确 |
| Match 语句 | `scrutinee, arms`；仅 enum；每 arm 有模式 span、variant 或最终 wildcard、绑定表和 TypedBlock |
| PatternBinding | 每个载荷位置为 `Some(LocalId, binding_span)` 或 `_`；类型由该位置声明决定，不能猜测 |
| TypedLocal 元数据 | 区分普通可重赋局部、PatternReadOnly；记录绑定来源。编译临时槽由 lowerer 单独管理，不伪装成源码绑定 |

共享 HIR validator 检查定义、表达式标注、字段/variant 属主和结果类型；match 检查覆盖、重复/不可达分支、载荷数量、绑定 LocalId 唯一及所属分支，禁止 HIR Let/赋值指向 PatternReadOnly。读取该绑定只能发生在对应分支的活动环境内。每次进入匹配分支均重新初始化绑定，因此不能把“只读”误做成“整个 VM frame 一生只能存一次”。

C2 负责 C0 的源码名称规则、活动名称禁止遮蔽、预导入冲突和 token 定位；共享身份/类型校验不能以“Qi 一定正确”为理由省略。pattern 的源码只读限制在 HIR 明确保留；降级后的可变机器临时槽属于后端存储，不自动代表源语言允许赋值。

来源建议：操作节点保留整个表达式/match span；字段/variant 名、每个实参和载荷绑定有各自 span；定义表保留声明 span。合成布局指令使用构造 span；读取/存储绑定使用相应模式绑定 span；具体操作数失败保留原操作数 span。SourceId 与 ModuleId 不必相同，绝不能通过数值相等推断来源文件。

## 5. 五种字节码操作及求值顺序

以下五种操作的语义及所需立即数已采纳；具体 Rust API 名仍为示意，号码只是候选。先重新核对 writer/model 和项目协议登记，再编码；当前 writer 只分配到 51，不代表本文已经获得 52–56。

记 `P` 为当前函数帧自己的栈前缀。建议新增 `lyi_bytecode::ValueType` 表达六种内置类型或紧凑 Named ID，函数另附 `parameter_types/result_type/local_types`；类型信息和 arity/local_count 必须一致。新格式不能缺省这些元数据。

| 候选 opcode | 操作及立即数 | 栈效果与验证 |
| --- | --- | --- |
| 52 | ConstructStruct `type_id:u32` | `P,f0,…,fN-1 → P,Struct(T)`；字段数由 schema 决定，类型逐一相符 |
| 53 | ConstructEnum `type_id:u32, variant:u32` | `P,p0,…,pK-1 → P,Enum(T,V)`；标签存在且载荷匹配 |
| 54 | GetField `type_id:u32, field:u32` | `P,Struct(T) → P,field_value`；检查名义身份、字段范围和成员类型 |
| 55 | TestVariant `type_id:u32, variant:u32` | `P,Enum(T) → P,Bool`；Bool 还携带 verifier 可用的标签谓词事实 |
| 56 | DecomposeVariant `type_id:u32, variant:u32` | `P,Enum(T,V) → P,p0,…,pK-1`；必须先证明当前值只有该 V，运行时仍检查 |

五种操作均追加来源 span，旧指令语义/号码不改；不增加 SetField、泛型 Equal 或可观察的对象地址。无载荷 variant 的 Construct/Decompose 分别消费/产生零个载荷。构造从栈弹出后按声明位置还原，不把最后一个栈元素当成第一个字段。

### 5.1 具名构造先求值，再整理布局

```text
Point(y: mark("Y", 3), x: mark("X", 2))

EVAL mark("Y", 3) ; StoreLocal tmp_y
EVAL mark("X", 2) ; StoreLocal tmp_x
LoadLocal tmp_x
LoadLocal tmp_y
ConstructStruct Point
```

预期副作用顺序为 Y、X，布局仍为 x、y。lowerer 对每个源码实参只发一次 EVAL，参数类型仍按字段声明验证；不能按布局顺序重新执行 AST。建议首版统一使用有类型的编译临时槽，先保证行为正确，不依赖未来栈重排优化。临时槽在源码 locals 后追加， checked 分配，不占用任何源码名称，也不改 ParameterId/FunctionId。

enum 载荷本来就是位置顺序，可以依次 EVAL 后构造；若选择同样使用临时槽，仍须相同的求值、错误传播及计费语义。字段链 `make().point.x` 的每一级只读取已求出的 base，不能重复调用 make。

### 5.2 match 一次求值、平坦解构及控制流

```text
EVAL scrutinee
StoreLocal tmp_match
LoadLocal tmp_match ; TestVariant Event::Idle ; JumpIfFalse next_arm
  idle_body ; Jump join            # 仅 body 可以自然结束时发出
next_arm:
LoadLocal tmp_match ; TestVariant Event::Moved ; JumpIfFalse last_arm
LoadLocal tmp_match ; DecomposeVariant Event::Moved
StoreLocal point_binding           # 来源为 point 模式位置
  moved_body ; Jump join
last_arm:
LoadLocal tmp_match ; DecomposeVariant Event::Failed
Pop discarded_message             # 反向弹出载荷；_ 不建立源码绑定
StoreLocal code_binding
  failed_body
join: real_next_instruction
```

这是完备显式覆盖的示意；最后一支只有在 verifier 证明剩余标签唯一时才省去测试。最后 wildcard 直接进入兜底 body，不按某个 variant 强行解构。多个载荷总是按栈顶倒序存储/丢弃，最终绑定仍对应声明位置；未选分支不执行。

match 不是 loop，不建立循环上下文。分支的 return 终止函数；break/continue 指向最近实际 loop 的退出/条件位置。所有可达分支均保证 return 时，match 才参与“函数所有路径返回”的证明；break/continue 本身不是函数 return。自然结束的分支合流到真实后续指令；全终止时不制造指向指令总数的假 join。

C2 后续还必须让 D05 的 for-continue 重写遍历 match 分支，并在遇到更内层实际循环时停止，保证只递增目标 for 一次。这是前端后续接线要求，不是本轮已经实现或 C1 擅自修改的行为。

## 6. 执行前验证：类型、标签和栈合流

已采纳不可变 `VerifiedProgram/VerifiedSchema` 方向：raw 程序先验证，成功后封闭为只读所有权对象，VM 只执行它；不能验证一个可变 Vec 后，再让调用者修改同一个程序并复用旧凭据。旧公共入口保留调用形状，通过 preparation 适配后进入执行器，不旁路；具体签名/错误类型及过渡期限须先登记。

验证按依赖顺序进行：

1. **文件边界**：magic、版本、长度、目录、UTF-8、截断、保留位；读取每个 count/length 后先做范围与配置限额检查，再申请内存。
2. **schema**：类型身份唯一、引用有效、字段/变体名称与数量合法、可用成员类型、无环、来源范围合法；即使类型未被入口引用也检查。
3. **签名和指令结构**：所有参数/局部/返回类型存在；索引/立即数/branch/call 在范围内；指令数、byte length、数量字段一致。
4. **每函数数据流**：按 CFG 工作队列验证当前帧栈、局部初始化、局部类型、variant 事实以及每条 successor；调用依据已验证签名弹出实参并产生非 Unit 结果，递归不需要模拟执行调用链。
5. **宿主输入**：执行前逐个验证参数的类型、schema 身份、完整成员结构与限制；不能只检查参数个数。VM 指令仍保留类型/索引检查作为防御。

合流必须具有相同栈高度和逐槽相同的名义/内置类型；禁止把不同 struct、不同 enum 或 Bool/Int 合成“任意值”。局部“确定已初始化”取前驱交集；相同 enum 的可能标签集合取并集。ReturnValue 要求返回类型一致且当前帧只留下应返回的一个值；Return 要求 Unit 结果和空当前帧栈。分支、continue 和 break 边也参与同样检查，不能只验证文本中的下一条指令。

**标签证明不可省略。** 对 enum 抽象值保留可能 variant 集合；`LoadLocal` 保留当前存储定义的来源，`TestVariant` 产生对该来源的谓词。`JumpIfFalse` 在两条边分别排除/限定标签；同一来源未被覆盖时，后续 LoadLocal 才可使用事实。StoreLocal 必须清除相关旧事实；循环用有限的定义位置/到达定义集合及有限标签集合求固定点，不能用不断增长的运行时版本号。合流仅保留共同有效的谓词。只有集合为目标 singleton 才允许 DecomposeVariant；裸解构未知 enum、错误标签的成功边或改写槽后继续沿用旧标签证明，都在执行前拒绝。

不可达指令也需有合法编码、索引、类型引用和 operand；可达路径再做栈/标签证明。非 Unit 函数存在可达 fall-through 就拒绝；不能依赖 VM 碰到指令末尾才报错。现有 OptionInt/ResultInt 的 try 也要为新 verifier 明确普通继续边与早返回边，不可漏算控制流。

当前 model 没有这些类型元数据和分析。以上是 **C1 新增实现及验收要求**，不是现有 `validate()` 的能力描述。

## 7. 字符串与聚合资源规则（方向已采纳，数字仍为候选）

版本 141 已采纳显式聚合/准备阶段限制、确定性逻辑度量、内部工作计费和深层字符串检查；具体数值、计量系数与工作粒度尚未登记。当前 Qi bounded 的 100,000 指令、1,000 ms、stdout/单字符串各 65,536 UTF-8 字节保持现有含义；下面不是对该 CLI 契约的静默变更，也不是总内存沙箱。

采用 `ValidationLimits`、现有执行限制及新的 `AggregateLimits` 分离的设计，通过显式 preparation/执行选项传入。C1 共享测试使用登记后的明确配置，C2/GUI 的接入范围及默认值单列；给旧 `ExecutionLimits` struct 添加必填字段会影响现有构造调用，具体 API 应采用兼容适配并登记，不能假称消费者不受影响。

| 待登记、尚未采纳的候选数值 | 已选计量维度及候选公式说明 |
| --- | --- |
| 单字符串 65,536 UTF-8 字节 | 沿用现有 bounded 的单位，**递归覆盖聚合任意深度**及现有 ResultInt 错误文本；不是 Unicode 字符数 |
| 单值聚合深度 64 | 标量深度 0；聚合为 1 + 子值最大深度；无环不代表任意深度都安全 |
| 单值节点数 65,536 | 每个标量/聚合 occurrence 计 1；重复引用同一不可变子节点仍按逻辑出现次数计算 |
| 单值逻辑大小 1,048,576 字节 | 候选公式：Bool=1、Int=8、String=UTF-8 字节数；每聚合节点额外 16、每成员槽额外 8，加全部成员逻辑大小；是确定的计费指标，不是 Rust 实际堆内存 |
| 每次调用新聚合节点 100,000 | 每次 Construct 分配一个节点即累计；释放不退还，避免“活跃对象”跨宿主生命周期的含糊计算 |
| 每次调用聚合处理工作 1,000,000 步 | 构造/检查/解构/复制字符串等内部工作显式计量；一个 opcode 不能隐藏无限长度的成员遍历 |
| 合作检查间隔至多 256 个成员/图节点 | 检查取消与期限；单条大指令及验证循环内也检查，不只在下一条 opcode 开始检查 |

建议在私有不可变节点中缓存深度、逻辑节点数/大小和最大后代字符串字节数；构造时以子节点缓存计算并使用 checked 加法。这样重复共享的 DAG 不需指数次遍历，也不会以共享句柄绕过逻辑规模限制。读取/复制字段前检查实际字符串复制大小；扩大节点、分配载荷数组、接受宿主参数和返回给宿主前都经过对应边界。缓存只能由受检工厂生成，不能相信外部提供的“已计算大小”。

计费保留每个实际 VM 指令算 1，临时槽的 Load/Store、标签测试、分支、解构都逐条计费；额外内部工作独立扣聚合工作预算的方向已采纳。候选工作单位为每访问一个定义/值节点或成员计 1、每复制 64 个 UTF-8 字节计 1（不足 64 向上取整）；这些数值系数/粒度和组合预算须先登记。只用“每个 Construct 算 1”不足以限制含大量字段的构造。期限/取消检查还必须覆盖验证、字符串复制和节点释放中的较长循环；深度上限和分段/显式栈销毁避免无界递归 drop。超限后仍须安全释放已有值，合作检查不能承诺立即抢占或硬实时停止。准备阶段有自己的期限/工作限额，不能把现有“编译后才启动执行期限”悄悄扩大为包括编译。

reader 还需独立的输入预算。候选评审值为：文件至多 32 MiB、类型 4,096、每类型字段/变体及每 variant 载荷各至多 1,024、函数 65,536、总指令 1,000,000；来源条目和文本字节另限。这些仍是可配置宿主政策的候选数字，**不是已采纳的语言/协议上限或默认值**。二进制仍以 u32/u64 表达长度；即使字段可表示大值也不能先按它分配。所有新数字、超限代码与旧 API 默认行为须先单独登记；明确配置是已采纳方向，不能先编码候选默认值再补记录。

## 8. 新 envelope 的已采纳布局与候选号码

### 8.1 固定前缀及目录

采用小端、无隐式对齐、无主机 `usize` 编码。文件开头保留 6 字节 magic，紧随 u16 envelope，号码 11 仍为候选；内部号码候选 2 单独编码，不用一个版本号代替另一套。固定前缀、目录和各段字段宽度已采纳，段 kind、TypeRef/tag 与其他数值映射须随协议登记。

| 固定前缀偏移 | 字段 | 宽度/候选值 |
| --- | --- | --- |
| 0 | magic | 6 bytes：`4c 59 49 42 43 00` |
| 6 | envelope_version | u16，候选 11 |
| 8 | bytecode_model_version | u16，候选 2 |
| 10 | flags | u16，首版必须 0 |
| 12 | header_bytes | u32，固定前缀与目录合计；4 段时为 128 |
| 16 | file_bytes | u64，含 header 的完整长度，必须等于实际输入长度 |
| 24 | entry_function | u32，函数表索引 |
| 28 | section_count | u32，首版恰好 4 |

32 字节固定前缀之后，每个目录项 **24 字节**：`kind:u16, flags:u16=0, item_count:u32, offset:u64, byte_length:u64`。候选段种类及顺序为 Sources=1、Types=2、Functions=3、Code=4。所有段连续、依次排列，从 header_bytes 开始，无重叠/空洞/尾随字节；空段仍有目录项。首版拒绝未知段、重复段、非零 flags 和未知版本，不通过“忽略未知内容”猜测兼容性。

offset 为文件绝对字节偏移；加法、转换、`offset + length` 全部 checked，且不能超过 file_bytes。目录中的数量必须与实际消费的条目数一致。Sources/Types/Functions 每条为 `record_body_bytes:u32` 加正文，长度不含自身 4 字节；正文须精确消费。Code 为按函数顺序排列的指令字节，不额外套 record 长度。

### 8.2 公共编码与四个段

| 编码 | 已采纳结构与待登记数值映射 |
| --- | --- |
| Text | `utf8_byte_length:u32` 后跟原始 UTF-8；长度是字节；严格 UTF-8，无 NUL 终止、无自动规范化 |
| Span | `source_id:u32, start:u32, end:u32`；start≤end，且不超来源长度；保留当前字节偏移单位 |
| TypeRef | `tag:u8`，仅 Named 再跟 `type_id:u32`，未知 tag 拒绝；候选映射为 0 Unit、1 String、2 Bool、3 Int、4 OptionInt、5 ResultInt、6 Named，须先登记 |
| Bool / Int | 沿用既有 Bool 0/1（其他字节拒绝）与 i64 小端编码 |
| 索引/数量 | 类型/函数/字段/variant/参数/局部/branch 索引和数量均 u32；目录/代码字节偏移与长度 u64 |

**Sources**：条目为 `source_id:u32, path:Text, source_utf8_bytes:u32`。SourceId 可以稀疏，按 raw ID 升序编码，重复拒绝；不等同于模块序号。首版仅保存路径/字节长度，不打包源码；独立 reader 能检验 span 数值边界，但路径和长度不能证明另一个文件内容相同。独立载入默认只报路径/字节位置，宿主仅在确知持有同一源快照时才提供 SourceMap 摘录。该表需要 producer 新提供 metadata，当前 writer 并没有现成的来源表。

**Types**：TypeId 隐含为段内行号，不在每条重复。正文为 `name:Text, declaration_span:Span, kind:u8`，再写成员数量 u32。kind 候选 1=struct、2=enum：struct 成员为 `name:Text, ty:TypeRef, span:Span`；enum 变体为 `name:Text, span:Span, payload_count:u32` 及各 `(ty:TypeRef, type_span:Span)`。允许前向类型引用，完整读完后才验证图；没有指针、Rust enum 内存布局或可变对象地址。HIR owner_module 不作为隐式运行时身份编码；来源由 Span/Sources 表提供。

**Functions**：函数 ID 隐含为段内行号。正文为 `name:Text, span:Span, parameter_count:u32, parameter_types[], result_type:TypeRef, local_count:u32, local_types[], instruction_count:u32, code_offset:u64, code_bytes:u64`。code_offset 相对 Code 段起点；函数代码区连续且不重叠。参数/局部数量由其类型列表长度决定，不再另写一套可能矛盾的 arity。Unit 只用于无值结果，不能是参数/局部/成员。

**Code**：旧 opcode 字节及其既有立即数字段/Span 顺序不变；新五种操作按第 5 节立即数后接 12 字节 Span。每函数恰好解码 instruction_count 条，并消费恰好 code_bytes。branch 目标仍为**函数内指令索引**，不是字节偏移；所有目标小于该函数 instruction_count。Code 目录 item_count 为各函数指令数之和，求和也 checked。没有聚合常量池；聚合通过构造指令形成，因此不能误称已有“聚合值解码器”。

为了保持确定性，writer 使用输入确定的来源顺序、声明布局和函数顺序；类型 remap 一次确定，不能用 HashMap 迭代顺序输出。先验证完整程序并预计算长度、checked 窄化，再写正式产物；保持拒绝覆盖，I/O 失败留下的未完成数据不能被登记为成功产物。标量字符串不做 Unicode 归一化。类型名的 ASCII 限制属于 Qi C2；共享文件文本统一严格 UTF-8，身份不由文本形状推断。

## 9. v10 路径、reader 与验证迁移

**新增 reader 是 C1 的真实新增工作。** 当前 lyi_build 不能读 v10 或新格式，不存在可直接“保留”的 reader。建议先新建独立的 v10 decoder 和新格式 decoder，再汇合到 preparation/验证入口；不让新版 parser 从第 8 字节起猜旧头是否含类型表。

v10 writer 路径保持原字节布局：6-byte magic、u16=10、entry:u32、function_count:u32；各函数 name/Span/arity/local_count/instruction_count 和既有指令。没有内部版本字段、来源/类型表或函数类型签名。建议显式 `write_v10_legacy` / `write_datacore` 两路径；只在程序无用户类型、无新增 opcode 且具有 v10 可表示元数据时允许旧路径。拒绝降级不可表示内容，不能丢弃类型表后伪装成 v10。纯标量（含已交付 A0 helper）应继续具备 v10 编码路径。

v10 不含类型签名，reader 不能凭空恢复它们。已采纳在 v10 decoder 后新增旧指令的约束推断/CFG 验证：从常量、指令类型需求、局部流和调用约束恢复类型；递归用约束固定点，不执行代码求类型。未使用、且对安全无影响的参数可保留仅限 legacy verifier 的受约束变量；不能把 Unknown 当作可通过 Int/Bool 操作的通配类型，也不能把它写入新 TypeRef。矛盾约束、栈高度/类型不一致及无法证明的类型使用在执行前拒绝。

这是一项已选择但未实现的 C1 工程，不是现有 validator 的别名。当前 producer 生成的 v10 黄金样本与 A0 输出作为兼容正例；部分过去能进入解释器的任意手写 v10 程序可能被新验证拒绝，须在兼容报告列明。**legacy 保守恢复、安全的未使用符号参数及旧入口内部适配已采纳；准确接受集合、符号约束和迁移 API 差异须在对应切片前登记，不得跳过验证。** 不能同时承诺任意 v10 皆可执行与全部执行均已证明类型/栈安全。

建议内部新模型候选版本 2 与旧模型 1 使用显式适配边界。新 VM 可支持“已验证 legacy 程序”和“已验证 DataCore 程序”两个 profile，执行都先取得验证凭据；新版内存 struct 的出现本身不等于旧程序版本已被自动升级。没有用户类型的严格签名程序也可以按 writer 选项编码为 v10，但从 v10 回读仍需走上述 legacy 恢复。

| 输入/消费者 | 旧 v10 writer/VM | 未来新 reader + verifier + VM | 未来 writer |
| --- | --- | --- | --- |
| 既有合格纯标量/A0 程序 | 维持原有能力 | v10 decoder → legacy 类型/栈验证 → 执行；黄金样本验收 | 可显式写 v10；也可选新格式 |
| DataCore 新格式 | 无能力；仅支持 v10 的工具应在版本入口拒绝 | 新 decoder → schema/类型/栈/宿主值验证 → 执行 | 必须新 envelope；禁止静默降为 v10 |
| envelope 10 携带新 opcode | 无合法定义 | 在旧 profile 拒绝，不借用新格式含义 | 拒绝编码 |
| 新 envelope + 内部版本不支持 | 无能力 | 解码指令前明确拒绝该组合 | 不生成 |
| 未知 envelope、opcode、段、保留位 | 不宣称外部旧工具实际行为已测试 | 按对应入口拒绝，不忽略 | 不生成 |
| v10 栈/类型错误，或新格式错误 schema/载荷 | 旧 VM 可能到运行时才失败 | 在第一条程序指令前拒绝；来源见第 10 节 | 验证失败，不创建正式产物 |

兼容矩阵描述拟议验收，不是 reader 已存在或跨版本互操作已通过。旧工具源码是否已检查未知版本也需各自验收，不能替它们承诺行为。

## 10. 拒绝规则、来源与正反例

新错误先按类别定义，实施时查共享/Qi 错误目录再分配代码；本稿不占用任何 QI/LYI 号码。文件问题至少带 artifact 路径、段/条目和字节偏移；有可信 Span 时再映射源码位置。编码错误不能使用尚未验证的来源索引渲染源码；真实声明/操作错误同时给出使用位置和可用的声明位置。

| 层 | 正例/反例（均为待实现的验收预期） |
| --- | --- |
| 名义身份 | 同形 Point/Vector 分别构造接受；把 Vector 传给 Point 参数拒绝；外来 schema 的 TypeId(0) 拒绝 |
| 图 | struct/enum 无环前向引用接受；直接 Link→Link、间接 A→B→A、未用 variant 内的环均拒绝 |
| 构造 | `Point(y: markY(), x: markX())` 预期 Y 后 X、各一次；未知/重复/缺字段或错误类型分别定位，不能整理布局后掩盖问题 |
| enum | 空载荷 Idle、两载荷 Failed 合法；未知 type/variant、错误数量、错误载荷类型、把 struct 当 enum 拒绝 |
| 只读/来源 | 读 point.x 接受；字段赋值拒绝；绑定 point 的 pattern 来源正确；给 pattern 绑定重赋或分支外读取拒绝 |
| match | scrutinee 调用计数为 1；只执行命中 arm；缺失、重复、非末尾/冗余 wildcard、嵌套模式均拒绝 |
| CFG | 正常空栈分支合流接受；一支多留一个值、Bool/Int 合流、不同 Named 合流、未初始化载荷读取拒绝 |
| variant 证明 | 测试 V 的成功边解构 V 接受；失败边解构 V、未测试的动态 enum 解构、覆盖 tmp 后复用旧事实拒绝 |
| 文件 | 类型 ID、字段索引、variant、TypeRef tag、代码偏移、数量/长度矛盾均拒绝；每个字节边界的截断、无效 UTF-8、溢出、尾随数据都拒绝 |
| 资源 | UTF-8 字节数临界值接受/超出拒绝，包含深层字段的长串；深/宽/DAG 共享、数量/逻辑大小/工作预算/取消/期限均有边界例 |

需要单独覆盖字段名与 variant 名的 span、构造操作数自身抛错的 span、平坦载荷绑定的 span、两个文件/非连续 SourceId 以及嵌套 match。没有源码文本的 artifact 错误必须仍能用文件偏移稳定报告，不假造源码摘录。

## 11. C1 分层验收与建议实施切片

以下只是未来切片，不构成实施授权。每一层完成后才进入依赖层，不用 C2/C3 的完成替代共享正反例。

| 层次 | 需要交付的检查 |
| --- | --- |
| C1a 类型/schema | HIR 与 bytecode ID 映射、模块归属、声明顺序、前向引用、名义差异、全部图环及错误索引；人工构造 HIR 验证 |
| C1b 值/API | 不可变共享、整体重赋不影响副本、字段读取类型、跨 schema 拒绝、宿主受检构造、错误 payload、规模缓存及边界 |
| C1c HIR/降级 | 五类操作、反序具名构造副作用、match 单求值、平坦载荷/丢弃、完整性、全返回/部分返回、嵌套循环 break/continue；不要求 Qi parser 已存在 |
| C1d verifier/VM | 各 opcode 栈效果、恶意类型标注、tag 谓词及失效、所有合流/回边、递归签名、try 早返回、宿主输入；验证前不执行任何打印/输入 |
| C1e 格式/reader | v10 原字节黄金样本、新格式黄金样本和读写往返；每段/计数/长度/版本/未知号/截断/UTF-8 的拒绝；限制下的解码 fuzz/property 检查 |
| C1f 资源/消费者 | 聚合与深层字符串限额、期限/取消和大操作内部检查；共享工作区与已知宿主编译、旧标量/A0 回归；明确尚未验收的外部消费者 |

主要共享 owner 预计为 `lyi_hir/src/lib.rs`、`lyi_bytecode/src/model.rs` / `lowering.rs`、`lyi_vm/src/vm.rs` / `control.rs`、`lyi_build/src/lib.rs` 及新增 reader/validator 模块。新 API 的编译适配范围要列出已知消费者；这不自动授权 Qi 新语法、GUI接入或依赖升级。writer/reader 的版本和错误目录登记是独立验收，不靠修改常量表示已完成。

## 12. 已采纳决定与实施前登记项

以下九项方向已于版本 141 采纳；右栏是进入后续实现前需要形成的具体登记，不重新打开已采纳设计。完整逐项说明见 [C1 决策单](DATACORE_C1_DECISIONS.md)，owner、依赖和接受/拒绝矩阵见 [C1 实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)。

| 项目 | 版本 141 已采纳方向 | 实施前登记边界 |
| --- | --- | --- |
| 类型与值 API | opaque ID → 紧凑 ID、schema + 私有 Arc、同 schema 宿主比较、跨 schema 拒绝 | 工厂/构造器具体 API、trait 差异、旧构造器保留期限；无总内存承诺 |
| HIR 与 lowered 存储 | structured Match、只读 pattern、有类型临时槽及实际成本 | 新节点/元数据构造器、既有构造器默认角色及消费者适配清单 |
| variant 验证 | 有限标签/来源、分支收窄/覆盖失效，优先规范形式，无法证明则拒绝 | 精确接受集合、有限合流/收敛规则与工作预算数字 |
| 准备/执行 API | immutable VerifiedProgram、prepare 一次重复执行、旧入口适配及宿主输入验证 | 具体签名/错误返回、凭据释放/缓存接口、弃用期与实际适配范围 |
| v10 支持 | 旧 writer、新 decoder、保守约束恢复及安全的未使用符号参数 | 精确接受集合、符号约束、失败数据/API 与恢复器预算 |
| 新格式 | 完整 32-byte 前缀 + 4×24-byte 目录/四段字段、Sources 最小 metadata、严格拒绝 | 正式数值映射、新黄金目录及 producer 身份，不占号 |
| 协议号码 | envelope 11、内部 2、opcode 52–56 仅候选 | 实施时再次查当前分配与登记；本轮不占号 |
| 资源规则 | 显式准备/聚合限制，逻辑 occurrence 计量、内部工作/深层字符串及合作检查 | 第 7 节所有数字、公式数值系数/工作粒度、默认 profile 及消费者接入 |
| 诊断 | 分类、可信使用/声明 span 与坏格式文件偏移分离，不逐字固定文案 | 核对目录后分配代码及诊断数据 API，不能先占号 |

C0 的既有契约及本节 C1 九项设计不列为重新选择项。C1 实施按登记切片单列范围，本轮仅交付文档；C2 Qi 接线、C3 JSON 表示/规模/输入范围仍需后续分别确认。本文所有示例与正反例均待实现后验证。
