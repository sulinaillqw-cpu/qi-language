# S1a 之后的模型接线范围记录

日期：2026-11-13。本页最初为需求 **208** 的下一片提案；用户随后以 1.2.3.4 采纳七文件建议，需求版本 **225** 已授权并完成本批接线，158 项目标回归通过。实际接口见[登记](HIR_SCHEMA_REGISTRY.md)，实际差异/测试见[实现记录](HIR_SCHEMA_RESULT.md)。下文保留实施前范围与迁移依据，其中“拟新增/待冻结/未实施”是 208 时点，不代表已完成本批的现状；后续条件范围仍未授权。根语言 SPEC、既有 C1 计划和完整 codec/消费者验收继续保留。[再下一片受检值/执行验证](NEXT_CHECKED_EXECUTION.md)只形成提案。

## 1. 下一片的目标与边界

推荐下一片做 **HIR 与已验证 schema 关联，并使旧 lowerer 明确拒绝尚不支持的名义类型**。它仍不构造或执行聚合值，不新增 Instruction，不把 schema 当作已完成的 bytecode verifier，不承诺 Qi 源码已经能写 struct/enum/match。

当前 [S1a 结果](S1A_RESULT.md)提供独立 Schema/SchemaTypeId；[旧 Type](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs#L135)仍是六种内建类型。SchemaTypeId 通过 Arc 保持实例身份，**不是 Copy**。如果采用推荐的 Type::Named(SchemaTypeId)，Type 必须去掉 Copy；仅在一个位置加枚举分支会使既有消费者移出借用值，不能遗漏下表的迁移。

裸 u32 不是这个名义 ID 的等价替代。若另选 program 绑定的紧凑索引设计，必须另外证明所有引用的 schema 归属；不能仅按相同数字接受来自另一 schema 的类型。

## 2. 建议登记的七个文件

这是供下一批确认的完整建议清单，不是“必要适配”兜底授权。前五项为现有文件；后两项是拟新增测试文件，当前尚不存在。

| owner | 准确路径 | 具体差异和通过条件 |
| --- | --- | --- |
| 共享类型 | [shared crates/lyi_hir/src/schema.rs](../../../lianyi编程语言/crates/lyi_hir/src/schema.rs) | 只补模型接线确需的身份比较/trait；如 TypedProgram 保存 Schema 并保留 Eq，Schema 的相等必须按验证实例而非声明文字。Type 现有 Hash/Ord 若继续保留，SchemaTypeId 必须有一致实现；进程内身份排序/哈希不能冒充稳定磁盘 ID。不得重写已通过的声明语法、限额或验证规则 |
| 共享类型 | [shared crates/lyi_hir/src/lib.rs](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs) | Type 增加名义类型并去掉 Copy；name/Display 和消耗 Type 的 builtin/stdlib 检查转为借用或明确 clone。TypedProgram 关联 schema、保留旧 new 的标量构造路径，新增明确的带 schema 构造入口。验证覆盖函数返回/参数、局部、每个嵌套表达式及其 schema 归属，不能只验证被使用的局部。真实类型名经绑定 schema 解析，不能只显示通用 Named 分类就声称完成 |
| 旧后端拒绝边界 | [shared crates/lyi_bytecode/src/lowering.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs) | 在新类型被擦除成 arity/local_count 之前明确拒绝不支持的程序；覆盖参数/返回值/表达式，不能只用局部声明白名单。借用读取及错误 payload 按需 clone，旧标量降级结果保持 |
| Qi 兼容 | [Qi crates/qi_frontend/src/sema.rs](../../crates/qi_frontend/src/sema.rs) | TypedState::Done(Type) 不再 Copy；ensure_typed、FnSig 返回类型、局部/函数上下文、lookup 与 builtin/stdlib 检查改借用或 clone。Binding/ComparisonHelper 不因无关原因改动；不新增 Qi 语法或系统接口 |
| Qi 兼容测试 | [Qi crates/qi_frontend/tests/regressions.rs](../../crates/qi_frontend/tests/regressions.rs) | return_type helper 当前从借用函数移出 Type，需要 clone 或改借用；原有语义断言保持，不以改期望消除兼容失败 |
| HIR 桥接测试 | 拟新增 `F:\lianyi编程语言\crates\lyi_hir\tests\schema_binding.rs` | 同实例/clone 的合法绑定；独立同形 schema、无 schema 的名义引用、未用参数、返回类型、局部及嵌套表达式中的 foreign ID 均拒绝。旧构造器和标量表面保持 |
| 降级拒绝测试 | 拟新增 `F:\lianyi编程语言\crates\lyi_bytecode\tests\schema_rejection.rs` | 所有新类型携带位置在进入旧 bytecode 前拒绝，不能生成擦除类型信息的“成功”程序；既有标量仍正常降级 |

这些文件已经体现 Type 非 Copy 的实际影响。若选择不同表示或新增指令/值，须重写清单后再授权；不能从这七个文件自动扩展到 VM、writer、frontend parser 或清单/锁。

## 3. 已定位的迁移点与待冻结细节

现有 HIR 的 Type/name/Display 在 lib.rs 约 135–173 行；TypedProgram/new/validate 约 640–684 行；TypedFunction、参数、局部和表达式的类型分别约 888、960、985、1146 行。新增模块导出使上轮行号顺延两行，以符号定位为准。

- Builtin::accepts_argument_type、StdlibFunction::accepts_argument_type/accepts_argument_at 接收 Type 的方式需与非 Copy 一致。返回新标量的 operand_type/result_type、以及完整移动参数进 TypedExpr 的构造器，不应一概取消 const。
- Type 的 PartialOrd/Ord/Hash 与 SchemaTypeId 对应 trait 尚需明确。推荐保留旧 Type 表面时补实例身份实现，严禁仅比较 raw ID；相同 schema 的 ID clone 必须等价，独立验证实例必须不同。真实名称解析与通用分类名分开。
- TypedProgramValidationError 当前 Copy 只含原有数字身份。若添加携 SchemaError/SchemaTypeId 的错误，它也必须去 Copy 并补 Display；也可另设类型绑定错误。确切错误接口、带 schema 构造器签名和类型遍历的计量边界需在下一片开工前登记，不把 S1a 的 SchemaLimits 假称为整个 HIR/编译预算。
- lowering 约 19 行进入 HIR validate，约 103 行只输出 arity/local_count；它必须在信息丢失之前设置拒绝边界。参数、局部、返回值和表达式的 Type 读取/错误构造均有复制点。
- Qi sema 的 TypedState 约 45 行；ensure_typed 约 244 行；lookup 约 1090 行。回归 helper 约 66–72 行。保留旧 TypedProgram::new 和 Type::name 的普通调用能力，避免为本片更改 CLI 运行链。

## 4. 后续条件范围，不能混进本片

| 若实施的能力 | 必须另登记的准确现有文件 | 原因 |
| --- | --- | --- |
| bytecode 携 schema/完整类型签名 | [lyi_bytecode/src/model.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs)、[lowering.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs) | BytecodeFunction 当前只有 arity/local_count，BytecodeProgram 无 schema，validate 只做结构/索引检查；须登记类型表、重映射、profile 与旧构造器行为 |
| 新聚合构造、字段或 match 指令 | HIR lib.rs、lowering.rs、model.rs，以及下述 VM/writer | 新指令会影响 span、穷尽 match、求值/控制流和序列化，不能只添加枚举分支 |
| 受检值、宿主入参与执行/资源验证 | [lyi_vm/src/vm.rs](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs)、[control.rs](../../../lianyi编程语言/crates/lyi_vm/src/control.rs)、[lib.rs](../../../lianyi编程语言/crates/lyi_vm/src/lib.rs)、model.rs，拟新增 verifier/测试 | 现有宿主调用只验 arity；size 检查默认分支不会遍历聚合。必须有完整 preparation、名义归属、栈/类型/标签流和内部资源计量 |
| 新编码或含新元数据程序的旧 writer 拒绝适配 | [lyi_build/src/lib.rs](../../../lianyi编程语言/crates/lyi_build/src/lib.rs) | 当前 writer 调结构 validate 后直接写旧格式；不能静默丢 schema 后产出 v10。新 reader/codec 及完整 C1e/f 继续独立验收 |
| Qi 可写新类型/集合/入口 | [ast.rs](../../crates/qi_frontend/src/ast.rs)、[lexer.rs](../../crates/qi_frontend/src/lexer.rs)、[parser.rs](../../crates/qi_frontend/src/parser.rs)、sema.rs、[frontend lib.rs](../../crates/qi_frontend/src/lib.rs)，必要时另列 CLI | 当前源码类型和 main 限制没有因 S1a 改变；这属于 C2/系统入口片 |

纯 HIR/schema 接线不要求改 lyi_stdlib、lyi_cli、VM、writer 或游戏源码。Type 非 Copy 本身不要求更改这些文件。既有 artifact-v10/emit.rs 保持；它可作为后续兼容调用链，但旧源指纹会因已授权导出发生预期失配，不能刷新原黄金/基线来“修绿”。

## 5. 下一片验收建议

先冻结上述类型身份/trait、构造器、错误和遍历限额细节，再按七文件范围实施。通过条件包括绑定正反例、旧 lowerer 明确拒绝、原 HIR/bytecode/frontend/CLI 标量回归及原产物保持；只运行精确 crate/test，不启动包含游戏的总 CI。

新 schema 连到 HIR 不等于值能执行；旧 lowerer 拒绝新类型也不等于 verifier 已实现。后续 Value/Instruction、List、系统 API、Qi 业务与第二台机器验收均继续未完成。

