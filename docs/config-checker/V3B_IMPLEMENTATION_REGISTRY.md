# V3b 聚合源码链路实施登记

日期：2026-11-13。用户选择上一轮全部四项并再次要求继续，确认本片包括语义/计费冻结、完整路径登记、真实Qi源码实现与类型/身份/预算/旧兼容及原产物验证。实施前先完成本地需求确认、同会话英文约定与输入哈希门禁；具体版本写入执行证据。

执行门禁：需求实际确认277 ready，同会话英文检查ready，68输入/19路径/17历史记录指纹在源码变更前采集。[实施结果](V3B_RESULT.md)记录完整验证和审阅修正，原C0/C1文件保持。

## 1. 继承已有确定契约

直接落实DATACORE_C0和C1已确认的语句match、字段源码顺序、模式只读与五种内存操作，不另选match表达式或重排副作用。先前只读讨论的四操作MatchEnum/Match表达式方案不采纳，不写入源码。原C0/C1文件、根语言SPEC、原基线与黄金保持。

语法为 struct Point { x: Int 换行 y: Int }；构造Point(y: expr, x: expr)，字段base.x，enum Event { Idle 换行 Moved(Point) 换行 Failed(Int,String) }，构造Event::Idle与Event::Moved(value)。类型先跨所有已排序源文件收集，支持前向引用；与函数/内置类型/预导入名称共用顶层命名边界。同名形状不等价。成员只允许String/Bool/Int或非递归Named，空struct允许、空enum拒绝。函数Named参数与返回可标注或推断；let无新增类型标注。

match expr { Event::Idle => { statements } Event::Failed(code, _) => { statements } _ => { statements } } 是语句。只允许平坦变体模式、位置绑定/丢弃、末尾兜底；覆盖完整且无重复/不可达分支。被匹配表达式只求值一次，不执行未选分支；绑定分支内只读且不得遮蔽活动名称，分支外不可读。所有可达分支返回才形成全路径return；break/continue作用于实际循环，for continue重写遍历match但不进入内层循环。字段赋值、聚合打印/相等、match表达式、递归schema、List、泛型与系统I/O拒绝或继续不提供。

## 2. HIR接口冻结

新增TypedFieldInitializer { field:usize, span:Span, value:TypedExpr }，fields按源码书写顺序保存。

- TypedExprKind::StructConstruct { ty:SchemaTypeId, fields:Vec<TypedFieldInitializer> }
- TypedExprKind::FieldRead { value:Box<TypedExpr>, field:usize, field_span:Span }
- TypedExprKind::EnumConstruct { ty:SchemaTypeId, variant:usize, payloads:Vec<TypedExpr>, variant_span:Span }
- TypedStmtKind::Match { scrutinee:TypedExpr, arms:Vec<TypedMatchArm> }
- TypedMatchArm { span:Span, pattern:TypedMatchPattern, body:TypedBlock }
- TypedMatchPattern::{Variant { variant:usize, bindings:Vec<Option<LocalId>> }, Wildcard}
- TypedLocal新增pub kind:LocalBindingKind；LocalBindingKind::{Source, Pattern { ty:SchemaTypeId, variant:usize, payload:usize }}。

TypedLocal::new原签名保留且Source；新增pattern(id,name,span,ty,enum_ty,variant,payload)。共享受限lowerer核对全HIR包括死分支、字段/变体所有权、每成员注解、覆盖/绑定来源及唯一性，拒绝Let写Pattern和跨臂读取。源码Pattern只读和后端可重用机器槽分离，不向字节码signature新增local_kind。HIR类型绑定遍历覆盖全部新节点/模式来源。

Schema仅加O1只读declaration_count()->usize。现type_id(raw_id)线性查找，受限lowerer/verifier转换RawType::Named之前按declaration_count+1预付查找与metadata clone费用，避免未计量扫描；schema验证和身份算法不改。

## 3. 五种新内存指令与证明

Instruction新增ConstructStruct { ty, span }、ConstructEnum { ty, variant, span }、ReadField { ty, index, span }、TestVariant { ty, variant, span }、DecomposeVariant { ty, variant, span }，ty为SchemaTypeId，其余index/variant为usize。不分配wire opcode、版本或新LYI/QI诊断号。完整Instruction变体由50变55，旧50语义保持。

ConstructStruct按声明布局消费成员后产生Named；Enum按payload声明顺序消费；ReadField消费精确Named struct并返回字段；TestVariant消费enum产生Bool，verifier记录来源local的标签谓词；Decompose消费已证明目标tag的同一enum并按声明顺序产生全部payload。VM仍做nominal/tag检查。缺schema、外来身份、错误kind/index/tag、无证明解构均在准备或执行边界拒绝。

verifier栈额外记录origin-local或Bool predicate(local,variant)，枚举local保存可能tag集合。LoadLocal带当前origin；StoreLocal清除残余栈上对此槽的旧origin/predicate，并把本槽tag集重置全部变体。JumpIfFalse的true边只留目标tag、false边排除目标；空集合不传播。Decompose只接受origin对应当前local的singleton tag。合流type必须一致，fact相同才保留，local tags取并集，initialized取交；事实弱化须重排固定点。所有新增metadata、状态复制/合流、tag集分配/扫描计saved-state slots、workspace和work；旧PreparationLimits形状不变，用量会反映新增证明存储。不可达指令结构仍检查，最终拒绝未到达指令。

lowerer为每次match追加具类型tmp_match，只求值/保存一次，再按源码arm顺序测试；最后显式arm可利用排除后的singleton直接解构，wildcard直接进入body。payload倒序StoreLocal或Pop，对应绑定/丢弃位置。具名struct每个实参先按源码顺序存独立有类型机器临时，再按声明次序LoadLocal构造；临时追加源码locals之后，类型槽/指令/容量/work均计量，不占源码名称。保留全终止分支、return/loop与CFG重定位规则。

## 4. 执行费用与兼容

新指令同样先before_instruction和checkpoint。VM按schema查询/标签比较/槽移动及清理预付工作；所有新增operand容量先ensure/reserve。构造直接借用operand成员slice走同一ValueContext.structure/enumeration，V1值费用仍7+3m；ReadField使用field费用6；TestVariant使用variant费用3与布尔构造4；Decompose先variant费用3，完整parent策略校验后统一预检m个payload的reference_copies与6m值work，再逐项payload费用6。空载荷有效。跨帧预算不重置，失败不返回部分stdout；所有旧值费用与固定容器保持。

旧VM和旧writer继续在复制/建帧或文件创建前legacy gate拒绝新变体，穷尽match增加防御分支；writer不编码新变体，旧v10字节不变。旧lowerer仍拒绝schema/new聚合节点。Typed/新指令程序只能prepare后进入checked VM。

## 5. Qi和CLI的显式配置

frontend现有analyze入口保持，类型声明使用同实例Schema；schema验证显式上限：声明1024、每struct字段1024、每enum变体1024、每variant载荷1024、总members16384、单名256字节、总名1048576字节、深度64、验证work10000000。前端词法/语义分析不因此宣称被VM计量。

原标量CLI路径保持；带schema程序的qi run和--bounded都进入typed lowerer→prepare→run_checked。新路径显式CLI策略：lowering函数4096/指令100000/类型槽100000/文本1048576/pending100000/workspace67108864/work10000000；preparation函数4096/指令100000/类型槽100000/operand深度4096/pending100000/输入文本1048576/saved-state槽1000000/workspace67108864/work10000000。执行保留100000指令、1秒绝对期限、stdout与单串65536字节；call深度1024、活跃operand槽4096、活跃frame槽65536、VM workspace67108864/work10000000。Value策略单串65536、每值节点100000/槽100000/逻辑串1048576/深度64、累计stored nodes1000000/slots1000000/string bytes16777216/reference copies1000000/work10000000。这是本地CLI有限策略，不给新公共类型加Default，不声称OS沙箱或分发/codec已完成。错误复用既有诊断编号并保留来源span。

## 6. 唯一十九路径与所有权

共享根F:\lianyi编程语言，Qi根F:\qi语言。13既有修改、6新增；清单/锁均不改。若发现额外生产路径必须先记录原因并更新本地范围，不暗中扩张。

| owner | 路径 |
| --- | --- |
| HIR/lowerer | shared crates/lyi_hir/src/lib.rs；crates/lyi_bytecode/src/lowering.rs；新增crates/lyi_bytecode/tests/aggregate_lowering.rs |
| model/verifier | shared crates/lyi_bytecode/src/model.rs、src/verifier.rs；新增crates/lyi_bytecode/tests/aggregate_preparation.rs |
| Qi frontend/CLI | Qi crates/qi_frontend/src/ast.rs、lexer.rs、parser.rs、sema.rs；crates/qi_cli/src/main.rs；新增crates/qi_frontend/tests/aggregate_frontend.rs和crates/qi_cli/tests/aggregate_cli.rs |
| root运行/兼容 | shared crates/lyi_hir/src/schema.rs、crates/lyi_vm/src/checked_vm.rs、src/vm.rs、crates/lyi_build/src/lib.rs；新增crates/lyi_vm/tests/aggregate_execution.rs和crates/lyi_build/tests/aggregate_rejection.rs |

全体保留他人编辑，互斥所有权，同文件只有owner修改。root统一Cargo，owner可单文件rustfmt skip_children。哈希预检不复制源码。没有游戏构建/执行、源码快照、restore/reset/stash/clean/commit、hooks、远程写入、发布或部署。

## 7. 验收与产品边界

实际.qi源码经原CLI证明：反序具名字段副作用、单次scrutinee、嵌套聚合/Named调用返回、全部variant及wildcard/载荷丢弃、分支只读与作用域、return和嵌套for-continue；拒绝递归、同形异类型、坏字段/载荷、漏分支/重复及不可达模式、聚合打印比较。共享人工HIR/bytecode补来源与标签证明伪造、被覆盖local/被保存Bool/合流事实弱化、逻辑规模及copy/work/槽资源边界。旧标量共享与原Qi回归、旧writer字节与原产物保全必须通过，失败记录保留。

本片为语言能力与CLI接线，不是配置检查器业务交付。List、系统I/O、通用运行器、codec/reader、34项产品验收与独立机器仍未完成。结果另写V3B_RESULT，不能把合成配置记录示例或CLI测试说成完整产品验收。
