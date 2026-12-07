# 后续受检值与执行前验证：准确范围提案

日期：2026-11-13。本页原为需求确认 **225** 的后续范围提案。238已完成[V1四文件](CHECKED_VALUE_RESULT.md)；253又按[九文件登记](V2_IMPLEMENTATION_REGISTRY.md)完成[V2元数据/准备/旧入口拒绝](V2_RESULT.md)。V3以[当前八文件提案](NEXT_CHECKED_EXECUTION_V3.md)为准，尚未实施。以下原始路径表保留提案时点，不能据其扩大当前执行/指令/codec范围。

## 1. 当前缺口与推荐次序

HIR 名义绑定证明类型引用属于本 schema，旧 lowerer 的拒绝防止信息丢失；这两项都不证明某个聚合值合法，也不证明 bytecode 栈/调用流正确。

现有 [Value](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L66)只有 String/Bool/Int/OptionInt/ResultInt；[BytecodeFunction](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L44)只保留 arity/local_count。现有 [program.validate](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L141)是结构检查；[宿主函数入口](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L540)只检查参数个数及有限的大小，未做完整参数类型归属检查。[check_value_size](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs#L1217)默认分支也不会递归检查将来的聚合。

建议按 V1 受检值基础 → V2 类型元数据/完整 preparation 及旧入口拒绝 → V3 受检执行接线推进；新聚合指令及 HIR 降级另行登记。任一步的孤立通过不称完整 C1、可用配置检查器或 Qi 新语法完成。

## 2. 推荐先做 V1：四文件独立受检值基础

V1 保持现有 Value/Vm/Instruction 和旧执行入口，不把新值直接塞入旧 VM。它先建立可复用、受检且不可变的值表示。以下四路径已由需求238采纳；具体签名、限额和计费以[当前登记](CHECKED_VALUE_REGISTRY.md)为准，实际通过情况见[实现记录](CHECKED_VALUE_RESULT.md)。本表的“拟新增”是225原提案时状态。

| owner | 精确路径 | 拟改动 |
| --- | --- | --- |
| 值类型 | 拟新增 F:\lianyi编程语言\crates\lyi_vm\src\checked_value.rs | 私有内部载荷的 CheckedValue；仅 String/Bool/Int 和已验证 schema 的 struct/enum；显式受检构造/字段及变体访问；不可变共享，不开放未验证聚合构造器 |
| 导出 | [lyi_vm/src/lib.rs](../../../lianyi编程语言/crates/lyi_vm/src/lib.rs) | 只登记新模块与受检 API 导出，不改旧 Value/Vm 的执行行为 |
| 正常依赖 | [lyi_vm/Cargo.toml](../../../lianyi编程语言/crates/lyi_vm/Cargo.toml) | 当前 lyi_hir 仅为 dev-dependency；新生产模块直接使用 schema 时须显式列为正常 path dependency。不能只因测试已能 import 就漏掉发布构建依赖；不引入外部包 |
| 验证 | 拟新增 F:\lianyi编程语言\crates\lyi_vm\tests\checked_values.rs | 正反例、名义归属、不可变共享、错误与预算边界；原 VM/execution_limits 测试保持 |

若坚持生产层不直接依赖 HIR，则必须先设计由 bytecode 层重导出的 schema 契约，并把 bytecode/lib.rs 列入另一个明确范围；不能在这四文件授权下偷偷加“必要适配”。Cargo.lock 先保持，若依赖提升导致实际锁差异，先列出具体差异；不能无理由升级或重建依赖树。

V1 必须登记的接口行为（238已在[当前登记](CHECKED_VALUE_REGISTRY.md)落实）：

- construct 只能消费已验证 Schema/SchemaTypeId；字段数、字段类型、变体序号、载荷数与顺序必须与声明精确对应。跨 schema 的同形/同 raw ID 值拒绝。
- 本片不包含 Unit、List、OptionInt/ResultInt 的新通用泛型能力；系统类型/集合仍按独立契约推进，不用旧固定容器偷渡任意值。
- 聚合句柄可以共享不可变 Arc；clone 句柄不应深复制整个树。若保留普通 Clone，只承诺宿主外部 O(1) 共享，不自动记入某次构造额度；受限路径的引用复制必须经过显式上下文扣额。循环 schema 已被 S1a 拒绝，值构造也不能暴露可变回填路径。
- 值深度、逻辑节点/槽、字符串字节、累计保存/引用复制及内部工作必须分别受检；共享子树按逻辑出现次数计规模，不能按唯一 Arc 地址少算。边界在复制/分配前检查。
- 用同一个调用方持有的构造计量上下文累计额度；每次新建上下文重新给预算的漏洞必须在生命周期契约中说明。旧五字段 ExecutionLimits 不直接增加必填字段。
- 访问、比较/格式化、深拷贝等若在受限执行中可用，必须有对应计量，不能 derive 一个无限递归 Eq/Debug 后声称已经覆盖所有内部工作；宿主自行调用与执行预算的边界应明示。
- V1 测试覆盖合法空 struct/无载荷 enum、错字段/错类型/错变体、异 schema、深度/逻辑规模/共享别名/累计 work 的 N/N+1，以及旧标量容器行为保持。

这只是下一片接口登记清单，不在本提案预先分配错误号、API 精确签名、资源默认值或协议号。

## 3. V2：元数据、完整 preparation 和旧入口拒绝

状态更新253：本节原225范围建议已收敛为[V2实施登记](V2_IMPLEMENTATION_REGISTRY.md)并完成，实际验证及原Qi锁限制见[结果](V2_RESULT.md)。下表保留原提案，不代表所有后续执行已开放。

V2 必须作为一个具有明确旧路径拒绝保证的批次登记，不能只新增一个名叫 VerifiedProgram 的包装。推荐准确文件集合如下；new verifier 与测试是拟新增，其他为现有路径。

| 文件 | 必须解决的问题 |
| --- | --- |
| [lyi_bytecode/src/model.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs) | 带 schema 的类型表/完整函数签名、局部类型、调用返回信息，以及与旧程序可区分的内存 profile。现有 arity/local_count 不能替代这些元数据 |
| [lyi_bytecode/src/lib.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/lib.rs) | 元数据与新 preparation API 的正式导出，旧导出保持 |
| [lyi_bytecode/src/lowering.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs) | 在独立新入口生成完整元数据与名义重映射，旧入口继续拒绝新 profile；不得删掉本轮的拒绝来假装可以执行 |
| 拟新增 crates/lyi_bytecode/src/verifier.rs | 所有函数/基本块的栈与类型/标签流、调用与返回、分支汇合、局部初始化、schema 归属、元数据一致性，以及完整工作/结构预算 |
| 拟新增 crates/lyi_bytecode/tests/preparation.rs | 全部接受/拒绝矩阵、不可达节点/未调用函数、分支汇合、准备后篡改和预算边界 |
| [lyi_vm/src/vm.rs](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs) | 仅先让所有旧 run/run_with_limits/run_function/run_function_with_limits 及 crate 顶层 run 转发入口，在执行、宿主参数复制或 I/O 前只接受精确 legacy 形状；真正受检执行归 V3。现有旧入口目前只验版本/arity，不能假定新增 metadata 自动生效 |
| [lyi_build/src/lib.rs](../../../lianyi编程语言/crates/lyi_build/src/lib.rs) | 在创建目录或产物前拒绝旧格式不能表示的新元数据；当前 writer 在结构 validate 后直接按旧布局写出，不能静默丢表 |
| 拟新增 crates/lyi_build/tests/schema_rejection.rs | 旧 writer 对新 profile 拒绝且不创建/覆盖文件，旧字节保持 |
| 拟新增 crates/lyi_vm/tests/profile_rejection.rs | 四个旧方法及顶层 run 包装均在首条指令、宿主参数复制、stdout/stdin 或宿主效果前拒绝新 profile/非 legacy 元数据 |

旧入口和 writer 的 legacy-only 谓词必须一致：任何新或未知 profile、schema 存在（包括空表）、新增签名/局部元数据存在（即使全标量）、元数据与 profile 不一致均拒绝；不能只查是否出现 Named 或只查版本号。拒绝在执行、宿主参数 clone、目录/文件创建前发生，防止伪装 legacy 或旧 writer 静默擦表。合法 legacy 标量保持原行为。

V2 是否需要改 HIR 的额外操作节点、diagnostics catalog、版本常量或构造器，应在真实接口登记中逐项列明；不纳入上述清单的文件不得顺带修改。只做元数据而未定义所有现有 opcode 的类型传递规则，不能宣称 verifier 完成。

准备凭据必须拥有或持有不可变程序快照及 schema，不能只给仍可编辑的 BytecodeProgram 一个布尔标记；准备后更改原程序不能绕过证明。验证本身不执行指令、读取 stdin 或调用宿主。指令数预算不等于 verifier 的结构/图工作预算。

内存 profile/版本与磁盘 envelope/tag/opcode 必须分开登记，不能自动采纳旧 C1-REG 候选号。V2 的 writer 拒绝适配不是实现新 codec。

## 4. V3：受检执行与宿主入参

只有 V1/V2 通过并另获授权后再登记本片：

- lyi_vm/src/vm.rs 接新凭据/受检值入口；宿主参数按完整签名验证名义归属、数量、形状、逻辑规模和字符串，错误在建帧、复制或 I/O 前返回。旧入口不能自动升级为接受新值。
- lyi_vm/src/control.rs 或拟新增独立 value/execution limits 模块提供明确的生命周期、deadline/cancel 和内部工作累计；旧 ExecutionLimits struct literal 保持。若新增模块须在登记中写确切路径。
- lyi_vm/src/lib.rs 导出正式入口；拟新增 crates/lyi_vm/tests/checked_execution.rs、必要的 tests/host_arguments.rs 列出宿主边界与无副作用拒绝矩阵。
- 若同时增加聚合构造/字段/match 指令，则 HIR lib.rs、lowering.rs、model.rs、vm.rs、writer 的穷尽 match/明确拒绝与测试必须同批登记；资源检查要在操作前，不仅在栈顶结果出现后。
- 限额内预算需覆盖构造/复制/索引/分支/文本内部工作；不能用 Arc 共享或普通循环中的单条 VM 指令掩盖任意大工作。不可声明 OS 硬超时或全进程内存沙箱。

V3 的准确签名、错误、profile 和全部文件清单尚未冻结，不能用本表自动开始实现。

## 5. 持续保留的后续事项

完整 C1 codec/reader 与消费者验收保留；必要的旧 writer 拒绝不替代它。Qi 新类型/集合/系统 API、应用业务与源码嵌入分发另片，34 项产品验收及独立机器检查继续未执行。所有未来正反例用合成输入，原二进制、备份、源基线和黄金保持历史身份，不刷新旧证据掩盖已授权源变化。

