# List V1 精确实施登记

日期：2026-11-13。需求账本301已就绪。本轮只登记设计与未来实施路径，**未修改语言、共享库或CLI源码，未创建下列测试，未执行Cargo检查**。

用户已采纳[最小List设计](LIST_V1_DESIGN.md)中的推荐语义。本页将其细化为可核对的文件范围、公共接口候选、兼容边界和验收入口；本页新增API名称、字段、文件拆分和测试组织是**登记建议，不代表用户已经逐项确认或授权本轮源码实现**。[系统契约草稿](../../QI_SYSTEM_CONTRACT_DRAFT.md)仍是唯一候选接口入口。本页不修改原C0/C1，不分配wire opcode、内部版本或envelope号码，不把设计登记计为产品能力通过。

## 1. 真实工程和计数

下文 `Q` 表示 `F:\qi语言`，`S` 表示 `F:\lianyi编程语言`。二者分别是独立工程；相邻共享工程的存在不意味着任意目录获得写入授权。

建议的未来源码登记范围是：

| 类别 | shared | Qi | 合计 |
| --- | ---: | ---: | ---: |
| 修改已有生产文件 | 12 | 4 | 16 |
| 新增生产文件 | 0 | 0 | 0 |
| 新增独立测试文件 | 10 | 2 | 12 |
| 未来修改/新增路径总数 | 22 | 6 | **28** |

本页自身是本轮文档产物，不算未来28条源码路径。已有生产文件中的单元测试适配算在同一文件内，不重复计数。路径清单是建议白名单，未来实施需以最终登记范围为准；发现其他真实消费者时先补登记，不自动扩大。

这里选择在 `lyi_bytecode/src/lib.rs` 增加 `ListTypeId` 的直接重导出，因此计为16个已有生产文件；它仍指向HIR的同一身份。若最终只允许通过既有 `lyi_bytecode::schema::ListTypeId` 使用，应明确将该文件改为只读核对项，并把计数改成15+12，不能把审计过的文件虚报为必须修改。

## 2. 已有生产文件与owner锚点

锚点是本次只读定位时的源位置，后续改动可能移动行号。每条链接均指向真实已有文件；owner指责任区域，不指代人员或已获得的源码授权。

| 编号 | 精确路径与owner | 已有入口/匹配锚点 | 未来登记工作 |
| --- | --- | --- | --- |
| E01 | `S\crates\lyi_hir\src\schema.rs`；schema owner | [RawType:19](../../../lianyi编程语言/crates/lyi_hir/src/schema.rs#L19)、[SchemaLimits:57](../../../lianyi编程语言/crates/lyi_hir/src/schema.rs#L57)、[validate:222](../../../lianyi编程语言/crates/lyi_hir/src/schema.rs#L222)、[resolve_edges:531](../../../lianyi编程语言/crates/lyi_hir/src/schema.rs#L531)、[validate_graph:582](../../../lianyi编程语言/crates/lyi_hir/src/schema.rs#L582) | RawList独立输入、ListTypeId、规范化描述、完整有界图、旧入口禁List；所有描述和成员均验证 |
| E02 | `S\crates\lyi_hir\src\lib.rs`；HIR owner | [Type:137](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs#L137)、[type_name:692](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs#L692)、[类型遍历:829](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs#L829)、[Expr遍历:906](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs#L906)、[TypedExprKind:1726](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs#L1726) | Type::List与四种专门化表达式；全部身份/子节点遍历及真实span；Stmt形态本片无须新增 |
| E03 | `S\crates\lyi_bytecode\src\lib.rs`；bytecode公共API owner | [exports:13](../../../lianyi编程语言/crates/lyi_bytecode/src/lib.rs#L13)、[共享Type/schema重导出:24](../../../lianyi编程语言/crates/lyi_bytecode/src/lib.rs#L24) | 保留旧导出；按本页选定组织增加同一HIR ListTypeId的直接重导出，不复制schema实现 |
| E04 | `S\crates\lyi_bytecode\src\model.rs`；指令模型/旧接受集合 owner | [validate:225](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L225)、[legacy gate:410](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L410)、[legacy指令匹配:445](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L445)、[Instruction:507](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L507)、[span:665](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L665) | 四种内存操作、结构与span匹配；每种List指令在legacy接受集合中明确为false |
| E05 | `S\crates\lyi_bytecode\src\lowering.rs`；两条lowerer owner | [旧入口:25](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L25)、[旧Expr:573](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L573)、[require_raw:1629](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L1629)、[完整验证:1941](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L1941)、[表达式验证:2203](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L2203)、[发射:2511](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L2511)、[CFG整理:2930](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L2930) | 受限lowerer校验全部节点/描述并发射；旧lowerer早拒绝；所有相关Type/Stmt/Expr/Instruction匹配和单元fixture同步适配 |
| E06 | `S\crates\lyi_bytecode\src\verifier.rs`；准备证明 owner | [check_type:353](../../../lianyi编程语言/crates/lyi_bytecode/src/verifier.rs#L353)、[metadata:378](../../../lianyi编程语言/crates/lyi_bytecode/src/verifier.rs#L378)、[expect_raw:883](../../../lianyi编程语言/crates/lyi_bytecode/src/verifier.rs#L883)、[bound_type:912](../../../lianyi编程语言/crates/lyi_bytecode/src/verifier.rs#L912)、[transfer:1063](../../../lianyi编程语言/crates/lyi_bytecode/src/verifier.rs#L1063) | 全metadata身份、元素类型、四栈效果、local/call/return/合流证明；错误metadata即使不可达仍拒绝 |
| E07 | `S\crates\lyi_vm\src\checked_value.rs`；受检值/费用 owner | [公共类型:29](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs#L29)、[ValueLimits:51](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs#L51)、[Payload:161](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs#L161)、[ValueContext:228](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs#L228)、[validate_type:587](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs#L587)、[matches_type:670](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs#L670)、[check_input:690](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs#L690)、[Meter:733](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs#L733) | 私有数组、ListPolicy/ListUsage、受检API、缓存指标、累计费用、批量预检与一次提交；Named内含List也校验策略 |
| E08 | `S\crates\lyi_vm\src\checked_control.rs`；执行控制 owner | [旧limits:10](../../../lianyi编程语言/crates/lyi_vm/src/checked_control.rs#L10)、[checkpoint:138](../../../lianyi编程语言/crates/lyi_vm/src/checked_control.rs#L138)、[charge_work:172](../../../lianyi编程语言/crates/lyi_vm/src/checked_control.rs#L172)、[reserve:229](../../../lianyi编程语言/crates/lyi_vm/src/checked_control.rs#L229) | 增加内部复制批次checkpoint/work桥；同一token与绝对deadline；维持旧结构字段 |
| E09 | `S\crates\lyi_vm\src\checked_vm.rs`；受检解释/宿主入口 owner | [旧调用:46](../../../lianyi编程语言/crates/lyi_vm/src/checked_vm.rs#L46)、[函数调用:55](../../../lianyi编程语言/crates/lyi_vm/src/checked_vm.rs#L55)、[宿主整批预检:170](../../../lianyi编程语言/crates/lyi_vm/src/checked_vm.rs#L170)、[执行循环:797](../../../lianyi编程语言/crates/lyi_vm/src/checked_vm.rs#L797) | 新显式List入口/成功失败wrapper、四操作、host预检、跨函数同context、真实span与无部分stdout |
| E10 | `S\crates\lyi_vm\src\lib.rs`；VM公共API owner | [控制exports:16](../../../lianyi编程语言/crates/lyi_vm/src/lib.rs#L16)、[checked调用exports:20](../../../lianyi编程语言/crates/lyi_vm/src/lib.rs#L20)、[值exports:22](../../../lianyi编程语言/crates/lyi_vm/src/lib.rs#L22) | 导出新策略/用量/调用/wrapper；旧exports保留 |
| E11 | `S\crates\lyi_vm\src\vm.rs`；legacy VM owner | [入口gate:511](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L511)、[宿主入口:558](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L558)、[Instruction匹配:655](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L655) | 共享gate在执行前拒绝新形态；穷尽匹配也明确拒绝四种List指令 |
| E12 | `S\crates\lyi_build\src\lib.rs`；artifact writer owner | [write_artifact:73](../../../lianyi编程语言/crates/lyi_build/src/lib.rs#L73)、[指令writer:130](../../../lianyi编程语言/crates/lyi_build/src/lib.rs#L130)、[现有拒绝分支:343](../../../lianyi编程语言/crates/lyi_build/src/lib.rs#L343) | 建目录/文件前拒绝；内部writer穷尽分支也拒绝；不分配wire编码 |
| E13 | `Q\crates\qi_frontend\src\ast.rs`；Qi AST owner | [TypeName:83](../../crates/qi_frontend/src/ast.rs#L83)、[ExprKind:266](../../crates/qi_frontend/src/ast.rs#L266) | 带span的List类型与显式空构造 |
| E14 | `Q\crates\qi_frontend\src\parser.rs`；Qi parser owner | [parse_type:260](../../crates/qi_frontend/src/parser.rs#L260)、[parse_primary:664](../../crates/qi_frontend/src/parser.rs#L664) | List<T>及List<T>()；保持比较语法、原构造和函数调用；不引入用户泛型 |
| E15 | `Q\crates\qi_frontend\src\sema.rs`；Qi语义/schema producer owner | [type_expr:1133](../../crates/qi_frontend/src/sema.rs#L1133)、[type_call:1341](../../crates/qi_frontend/src/sema.rs#L1341)、[resolve_type:1703](../../crates/qi_frontend/src/sema.rs#L1703)、[member_type:1721](../../crates/qi_frontend/src/sema.rs#L1721)、[raw_type:1742](../../crates/qi_frontend/src/sema.rs#L1742)、[collect_schema:1755](../../crates/qi_frontend/src/sema.rs#L1755)、[reserved:1874](../../crates/qi_frontend/src/sema.rs#L1874) | 先收集所有Named，再收集全部List提及/规范化；四内建、参数返回/成员；List-only分流与真实错误来源 |
| E16 | `Q\crates\qi_cli\src\main.rs`；Qi CLI owner | [run分流:295](../../crates/qi_cli/src/main.rs#L295)、[checked路径:331](../../crates/qi_cli/src/main.rs#L331) | 显式List策略；List-only也进入typed checked；错误映射和原标量兼容 |

## 3. schema公共输入与身份建议

下列是新登记的有限API形态，尚未实现。名称用于冻结实施讨论，不是现有可调用接口：

```rust
pub enum RawListElement {
    String,
    Bool,
    Int,
    Named(u32),
}

pub struct RawList {
    pub element: RawListElement,
}

// Additional RawType variant; RawType can remain Copy.
RawType::List(RawListElement)

Schema::validate_with_lists(
    raw: &[RawDecl],
    lists: &[RawList],
    limits: &SchemaLimits,
    list_limits: &ListSchemaLimits,
) -> Result<Schema, SchemaError>;

Schema::list_type(element: RawListElement) -> Option<ListTypeId>;
Schema::list_element(id: &ListTypeId) -> Result<RawListElement, SchemaError>;
Schema::list_type_count() -> usize;
```

`RawList`提供函数签名、空构造等独立List描述的公共声明输入。`RawType::List(element)`提供Named字段/enum载荷中的成员类型。二者按精确element合并规范化；重复提及不形成不同List身份，也不免除原始输入扫描费用。`RawListElement`没有List、Unit、OptionInt、ResultInt或Any分支，直接List<List<T>>不能穿过这个边界。

所有显式输入即使未被成员、函数或main引用也必须验证。独立List输入不是“仅收集实际可达类型”的提示。只包含List<Int>且没有Named声明时仍产生schema，List身份仍绑定该实例。

`ListSchemaLimits`建议独立显式承载以下维度，不增加Default：

| 建议字段 | 必须限定的工作 |
| --- | --- |
| `max_raw_list_descriptors` | 规范化前的独立RawList数量及成员List提及数量；重复元素也计入，合计先做checked加法 |
| `max_list_descriptors` | 合并后的List描述量 |
| `max_combined_type_nodes` | 完整图中的Named节点加List描述节点 |
| `max_combined_type_edges` | Named字段/载荷依赖、Named→List及List→Named等全部边 |
| `max_combined_type_depth` | 完整图路径深度，明确同时计算Named和List节点 |
| `max_list_resolution_work` | List提及解析、元素比较、规范化和查找工作 |

既有 `SchemaLimits.max_validation_work` 继续限定整个验证的工作；新增List专门维度同时生效，不能因移入专门计数而绕过总工作限制。旧 `SchemaLimits.max_depth` 的Named路径含义不偷偷改成组合路径；新入口另有组合深度上限。原始数量、节点/边、字节、容量和所有工作累加在分配前检查溢出、usize/isize和显式限额。

Named raw ID先解析到当前schema，再按element建立List描述；不为List额外分配raw整数ID或wire tag。`ListTypeId`是不透明、绑定schema实例的句柄，其相等/排序/哈希应遵循现有SchemaTypeId的实例身份边界；同raw Named ID但不同schema、同形异Named、外来List根和嵌套外来元素均不能通过。公开查找本身不替调用者支付执行费用，受限lowerer/verifier/VM必须在实际查找前支付有界工作。

完整依赖图覆盖所有Named和List，包括未引用描述。Node含List<Node>、互相经List引用等环全部拒绝；空表值不会切断类型依赖。允许经无环Named形成有限层次，不把它误判成禁止直接List<List<T>>的同一规则。

旧 `Schema::validate(raw, limits)` 签名与旧输入语义保留。它在既有有界成员验证流程中显式禁止所有 `RawType::List`，返回如 `ListPolicyRequired` 的明确本地错误；不借用新入口的隐含策略，也不增加一轮收费扫描改变旧输入费用。旧入口没有独立List参数，不能以“调用旧入口”暗示那些元数据已经验证。新入口若传入独立RawList，即使unused也不得忽略。旧入口拒绝、无Named的新入口成功、unused独立坏描述失败分别形成测试。

## 4. HIR、两条lowerer和所有证明边界

Type新增同schema的List身份。四种操作使用专门化HIR/内存指令形态，分别表示空构造、length、get、append；具体enum名称在实施登记中使用描述名，不分配wire编号。每个操作携带明确ListTypeId及真实操作span，length的结果类型是Int也不意味着可以省掉操作metadata的List身份验证。

现有Builtin返回Unit、StdlibFunction的返回类型固定。不能把四操作伪装成名称字符串、通用Any调用或复用旧静态签名后跳过证明。原打印/相等不扩展为List打印/聚合相等，List不参与模式匹配。

| 操作 | 栈效果；P为保留前缀 | 必须证明 |
| --- | --- | --- |
| 空构造 | P→P,List<T> | 本schema List身份、空构造的显式T |
| length | P,List<T>→P,Int | 输入精确List身份；非负i64可表示长度 |
| get | P,List<T>,Int→P,T | 索引为Int、返回精确元素类型；运行时索引范围 |
| append | P,List<T>,T→P,List<T> | 元素精确类型；先list后item各求值一次 |

HIR验证必须遍历全部函数、返回/参数/局部、Stmt中的全部Expr、四新操作metadata及全部子节点，包括return后、死分支和未调用函数。`TypedProgram::type_name`不能仅让新List落入返回静态名字的兜底分支而漏掉绑定检查。

受限lowerer更新完整验证、raw成员匹配、操作发射、CFG整理和所有穷尽匹配。verifier更新check_type、metadata扫描、raw→Type转换、操作transfer和合流证明；metadata有效性不依赖控制流可达性。prepared结果依旧只有不可伪造的VerifiedProgram能进入checked VM，不增加“来源可信”bool或字符串捷径。

旧lowerer即使遇空的已绑定schema也继续早拒绝。无schema但伪造新操作/类型的公开HIR必须在完整检查或显式旧操作分支中拒绝，不能因为length的结果是Int而逃过检查。

旧legacy gate扫描全部指令，四种新指令明确为false；typed profile、schema、signatures的现有拒绝保留。Legacy/raw伪装、未执行位置的新指令也拒绝。旧VM的Instruction穷尽匹配和writer内部穷尽匹配均加入显式拒绝，不能仅依靠profile预筛。writer现有 `write_artifact` 先调用gate，因此未来拒绝证据必须观察目的目录/文件未被创建，而不只检查返回错误。

当前bytecode直接复用HIR Type/schema。保留现有 `pub use lyi_hir::{schema, Type}`，新增直接导出的ListTypeId也是同一个HIR身份。不存在需要平行维护的另一份bytecode schema实现。

## 5. 值策略、宿主调用和内部控制建议

统一使用 `ListPolicy` 和 `ListUsage`。不向旧ValueLimits、CheckedExecutionLimits、ValueUsage、CheckedExecutionUsage增加必填字段，不给新策略增加Default，不改变旧构造器签名。

ListPolicy建议明确包含 `max_list_elements`、`max_array_request_bytes` 与 `checkpoint_batch_elements`。前两者分别限制单个List的长度和累计数组请求字节；批次必须非零且有明确有限上限。首候选批次可取256个元素，但这是新登记参数，不是已经测试的控制保证。数组字节按实际CheckedValue槽宽、实际请求容量及checked算术收费，不冒称覆盖allocator额外空间。

ValueContext保留旧 `new`、`scalar_only`、标量/Named操作和费用。新增 `new_with_lists` 与空构造/length/get/append等受检方法；新构造必须显式提供ListPolicy和该顶层调用的ExecutionLimits控制。可由私有绑定保存传入token的共享句柄与同一绝对deadline，不能新建token、把期限改成“现在加时长”，也不能提供无控制的公有append旁路。公开宿主调用和VM调用须进入同一受检复制内核；进入子函数或调用get/append不重建context或预算。

ListUsage单独提供累计数组请求字节及实施所需的List专门用量，通过新API/结果访问。旧ValueUsage继续承载节点、槽、文本、引用、work，新增列表不能通过独立计数绕过这些旧维度。

建议新增 `run_checked_with_lists`、`run_checked_function_with_lists`，以及成功/失败wrapper：成功wrapper持既有CheckedExecution与ListUsage；失败wrapper持既有CheckedRuntimeError与ListUsage。包装类型的最终名字是登记建议，关键兼容要求是**保持旧成功/失败struct的字段及旧入口签名**。VM新入口把同一个 `limits.execution` 控制交给值层；取消/期限错误仍准确映射到既有取消/期限类别与真实操作span，不变成普通值限额错误。

旧调用没有显式List策略时不得隐式启用List。除了根List，旧上下文消费Named内含List、以及新上下文中单List长度超限的嵌套值，也需要常数工作可核对的完整父值检查。建议在私有Node中缓存 `largest_list_length: Option<usize>`：

- 标量以及不含List的聚合为None；空List为Some(0)，因此“含空List”不会被当成没有List。
- List根取自身长度与全部子值缓存最大值；Named聚合取所有成员缓存最大值；合并只读取已验证缓存。
- 旧上下文遇Some即拒绝缺少策略；新上下文将Some中的长度与max_list_elements比较。
- 这是私有附加缓存，不向旧公开ValueMetrics加必填字段。缓存成立依赖私有不可变构造，不接受宿主提供的缓存或后补边。

所有逻辑指标仍按出现次数计，不因Arc共享免除单值规模；append使用checked增量指标，不重新展开子图。整父schema/策略检查、精确元素类型、新长度/容量、逻辑指标、全部累计存储/引用/work预检都在首个复制前完成。预检失败零新复制/提交、旧别名不变；成功节点一次提交。

内部循环checkpoint的实际owner是E08 `checked_control.rs`。E07的私有复制循环需通过E08的内部桥，在开始、每个有限批次及提交前检查本次token/绝对deadline，并计入明确的检查工作。不能仅依赖E09的opcode外层检查，也不能把预付work当作控制检查已经发生。公有宿主复制使用同一控制绑定与等价批次检查；VM桥不能另外创建控制。

中途取消不返回半张List或stdout，保留已经发生的检查/复制/临时请求用量，销毁未提交候选。最终Arc析构、普通宿主Clone、allocator额外空间/OOM恢复仍属于已采纳设计说明的计量边界；本片没有登记回收队列，因此不能宣称大数组释放可抢占。

## 6. Qi收集、错误来源和真实旧消费者

Qi AST/parser/sema识别List<T>和显式空构造，拒绝无T构造、直接嵌套、Unit/固定OptionInt/ResultInt/Any/用户参数和禁用操作。保留List、list_length、list_get、list_append名称，覆盖用户类型/函数/活动绑定冲突；不引入let类型标注、索引赋值或for-in。

有两个当前实现形态必须明确修正：

1. [collect_schema:1782](../../crates/qi_frontend/src/sema.rs#L1782)现在遇Named声明为空立即返回None。未来必须先收集全部List提及，包括参数、返回、构造和Named字段/载荷，再决定是否无schema；List-only源码始终绑定schema并由CLI现有schema判断进入typed checked路径。
2. [错误映射:1851](../../crates/qi_frontend/src/sema.rs#L1851)现在直接索引Named声明表。新增独立List错误不能继续默认索引0：List-only输入会越界，其他输入可能伪造span。需保存List提及来源并按错误归属映射；宿主错误给参数/成员路径，不虚构源码span。

以下只读核对项不列入源码修改白名单：

| 实际消费者/假定路径 | 核对结果与处理 |
| --- | --- |
| `lyi_frontend` | 当前工程不存在该crate。[shared README:11](../../../lianyi编程语言/README.md#L11)说明旧源码丢失、当前R1仅恢复七个crates，Jin frontend为未重建R2；不登记虚构文件或占位crate。将来重建必须消费新HIR边界 |
| `S\crates\lyi_cli\src\main.rs` | [当前入口:50](../../../lianyi编程语言/crates/lyi_cli/src/main.rs#L50)只有身份/help/version/explain，不匹配Type/Stmt/Expr；无须为本片修改，仍参与编译回归 |
| `Q\crates\qi_frontend\src\lexer.rs` | [Lt/Gt:70](../../crates/qi_frontend/src/lexer.rs#L70)已有所需token；先以parser回归验证，无须预先改lexer |
| `Q\crates\qi_frontend\src\lib.rs` | [analyze:42](../../crates/qi_frontend/src/lib.rs#L42)、[计数入口:54](../../crates/qi_frontend/src/lib.rs#L54)的公开签名可保留；源函数计数仍排除内部helper |
| 假想schema子目录/并列bytecode类型实现 | 真实schema是E01单文件，bytecode复用HIR Type；不把C1草案路径当成已有文件 |
| 新reader、codec、Cargo清单和锁文件 | 不属于本片；List内存成功不能提升为文件互操作成功，不自动新增依赖或分配版本号 |

## 7. 已有测试中的穷尽匹配

[lowering.rs:3205](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L3205)存在真实单元helper `literal(ty: Type)`，其[非标量分支:3218](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L3218)目前只覆盖Unit和Named。新增Type::List后须显式加入非标量拒绝，或使用独立List fixture；不能让通用标量fixture构造List。该适配已属于E05，不新增路径。

[checked_execution.rs:122](../../../lianyi编程语言/crates/lyi_vm/tests/checked_execution.rs#L122)的独立标量observe已有兜底拒绝，无须仅为新增Type变体修改。其余已有标量/Named/profile/host/writer测试继续运行；不能删掉断言、扩大旧接受集合或刷新黄金来消除失败。新增enum引起的编译匹配问题要通过all-targets检出，不能只运行cargo check --lib。

## 8. 新增独立测试清单

以下12个文件当前不存在，仅登记未来新增建议；用代码路径展示，避免为不存在的文件建立链接。

| 编号 | 精确新增路径与owner | 验收责任 |
| --- | --- | --- |
| N01 | `S\crates\lyi_hir\tests\list_schema.rs`；schema测试 owner | 完整DAG/未引用环、独立描述全验证、重复原始描述上限/规范化、图资源、旧validate拒绝、新List-only schema |
| N02 | `S\crates\lyi_hir\tests\list_binding.rs`；HIR测试 owner | 外来根/嵌套身份、同raw ID异实例、死节点、新操作metadata、无schema伪装 |
| N03 | `S\crates\lyi_bytecode\tests\list_lowering.rs`；lowerer测试 owner | 全HIR验证、元素精确类型、求值一次及顺序、metadata保留、原标量兼容 |
| N04 | `S\crates\lyi_bytecode\tests\list_preparation.rs`；verifier测试 owner | 四栈效果、错误元素/local/call/return/合流、不可达位置metadata、有限准备资源 |
| N05 | `S\crates\lyi_bytecode\tests\list_legacy_rejection.rs`；兼容测试 owner | 旧lowerer、typed/schema/signatures拒绝、Legacy/raw新指令伪装及不可达指令拒绝 |
| N06 | `S\crates\lyi_vm\tests\list_values.rs`；值/费用测试 owner | 别名不变、String共享、逻辑occurrence、私有largest_list_length、费用、预检失败零新复制/提交 |
| N07 | `S\crates\lyi_vm\tests\list_execution.rs`；执行测试 owner | 空/length/get/append、标量/Named元素、索引极值、真实span、失败无部分返回/stdout |
| N08 | `S\crates\lyi_vm\tests\list_execution_limits.rs`；资源/控制测试 owner | 各维N/N−1、溢出、累计不退款、跨函数同预算、内部批次取消/期限、清理真实边界 |
| N09 | `S\crates\lyi_vm\tests\list_host_arguments.rs`；宿主边界测试 owner | 整批预检、晚失败无首个复制、根/Named内含List身份与长度策略、同控制、参数/成员路径 |
| N10 | `S\crates\lyi_build\tests\list_rejection.rs`；writer测试 owner | typed和raw伪装在创建目录/文件前拒绝；内部穷尽拒绝；原writer回归 |
| N11 | `Q\crates\qi_frontend\tests\list_frontend.rs`；Qi前端测试 owner | 源语法正反例、跨文件、Named成员/载荷、保留名、无T/禁T/直接嵌套拒绝、List-only错误来源 |
| N12 | `Q\crates\qi_cli\tests\list_cli.rs`；Qi CLI测试 owner | List-only进入checked、显式策略、普通/受限run、索引诊断与无部分stdout、旧标量回归 |

覆盖[已采纳List设计](LIST_V1_DESIGN.md)的L-01至L-08时，必须记录实际断言、计数和失败快照。n次append的累计槽/引用为n(n+1)/2，旧别名释放不退款；同时积累业务诊断和输出chunks必须合计预算。本页不自行定最终AppLimits，不把现CLI限额当作产品容量。

## 9. 未来验收命令与兼容判定

以下命令目前**未执行**，只是在最终授权源码实施后可直接使用的入口。显式选择当前七个shared crates和两个Qi crates；不使用会纳入游戏的Qi `--workspace`，不运行游戏、快照或远程操作。

```powershell
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' check --manifest-path 'F:\lianyi编程语言\Cargo.toml' --all-targets --locked -p lyi_diagnostics -p lyi_stdlib -p lyi_hir -p lyi_bytecode -p lyi_vm -p lyi_build -p lyi_cli

& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' check --manifest-path 'F:\qi语言\Cargo.toml' --all-targets --locked -p qi_frontend -p qi_cli

& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test --manifest-path 'F:\lianyi编程语言\Cargo.toml' --all-targets --locked -p lyi_diagnostics -p lyi_stdlib -p lyi_hir -p lyi_bytecode -p lyi_vm -p lyi_build -p lyi_cli

& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test --manifest-path 'F:\qi语言\Cargo.toml' --all-targets --locked -p qi_frontend -p qi_cli
```

| 兼容面 | 必须保留/观察 | 不能据此声称 |
| --- | --- | --- |
| 公共Rust API | 旧schema/上下文/调用签名与旧公开struct字段；原reexports；新增策略显式传入；所有真实消费者all-targets编译 | 新enum变体对未知外部穷尽匹配天然无影响；本页只登记已定位消费者 |
| 标量/Named值与执行 | 既有语义、费用断言、host预检、普通/受限CLI和失败无部分stdout | 只凭新List正例即旧兼容通过 |
| 资源/控制 | 各维精确边界、请求容量计量、预检前零新复制、内部实际checkpoint、跨函数同控制、失败快照 | 只凭耗时/内存估计证明物理分配、OS调度或析构可抢占 |
| v10 writer | 旧指令字节、布局、span、拒绝覆盖；新操作创建输出前拒绝；既有黄金保留 | List拥有新wire编码或reader互操作 |
| 输入身份 | 保存既有基线，另行登记候选输入与构建前后漂移；遵守[共享兼容规则](../../SHARED_COMPATIBILITY.md) | 覆盖旧指纹/黄金使检查变绿等同兼容 |

List实现将改变消费源，旧源指纹验证发现差异是预期证据，不能通过覆盖旧基线消除。未来候选基线、实际黄金运行及来源记录须按已授权范围另行登记；本轮不执行这些动作。记录保留真实命令、退出码、实际测试数、平台与日志，未具备的codec/reader和未执行项继续标为未验。

## 10. 本轮自检

本页按真实文件定位登记16个已有生产文件与12个未来新增测试，共28条；新增测试未建立虚假文件链接。已区分采纳语义、登记建议和本轮文档授权；保留旧公共结构/入口，覆盖旧lowerer、VM、writer、reexports、实际穷尽测试、List-only schema和嵌套策略检查。当前只完成文档与链接/清单自检，源码实现、Cargo验收、v10黄金与产品验收均未执行。
