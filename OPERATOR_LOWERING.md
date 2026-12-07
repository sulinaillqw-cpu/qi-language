# 方案 A：相等运算的最小降级路径

分析与实施日期：2026-11-12。状态：**用户已选择 A0，三种比较已在 Qi 接线并通过回归**，确认版本 104。范围为 `String != String`、`Bool == Bool`、`Bool != Bool`，不增加 `!`、`&&`、`||`、隐式转换、Unicode 标识符或新类型语法。第 1–5 节保留路径分析及独立探针；产品实施证据见第 6 节和[阶段记录](DECISION_OPTIONS.md)。

结论：**共享源码零改动已用于 A0 产品实现**：Qi 按比较位置追加源码不可引用的私有 TypedFunction，通过已有条件、参数和返回值实现 Bool 相等与取反。此前两例最小探针及 12 个复核组合另见第 4.1 节；本轮新增产品回归不与旧探针混计。A1 的 `BoolNot`、`BoolEqual` 两 HIR 运算路径未实施，两者均无需新 opcode。

## 1. 当前阻塞点与推荐表示

下表保存实施前的阻塞点与未选 A1 直接降级候选；已选 A0 见第 4.1 与第 6 节。

| 层 | A0 实施前基线 | 未选 A1 直接降级候选改动 |
| --- | --- | --- |
| Qi sema | String `==` 特殊降为 `StringEquals`；其余二元路径要求两个 Int | 同类型 String `!=` 包装相等调用后取反；同类型 Bool 比较选择新的 Bool 语义运算 |
| 共享 UnaryOperator | 只有 `Negate`，操作数及结果为 Int | 新增内部 `BoolNot`，操作数及结果为 Bool；不开放源码 `!` |
| 共享 BinaryOperator | 现有 `Equal` / `NotEqual` 的操作数契约为 Int | 只新增 `BoolEqual`；Bool 不等组合 BoolEqual 与 BoolNot，保留现有 Int 契约 |
| 共享降级器 | 二元分支硬编码检查 Int，并生成 Int 比较指令 | 按运算选择操作数类型；Bool 变体生成下文配方 |
| VM 与产物编码 | 已有 ConstBool、JumpIfFalse、Jump 和 StringEquals | 推荐路径复用既有指令，不需要增加 VM 指令分支或编码号 |

证据：[Qi 类型检查](crates/qi_frontend/src/sema.rs#L829)、[共享 UnaryOperator](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L229)、[BinaryOperator 的 Int 契约](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L300)、[二元降级](../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L846)。

若采用直接降级，建议使用专门的 Bool 变体，避免把既有 `Equal` 改为可接收任意类型，也避免改变 `operand_type()` 的返回形状。新增变体的 `operand_type()`、`result_type()` 均为 Bool；BoolEqual 的比较符号为 `==`。不需要专门新增 BoolNotEqual 变体；内部 BoolNot 的符号元数据不表示前端已经支持逻辑否定语法。

`TypedExpr::unary/binary` 已从运算的 `result_type()` 填写结果类型，无需增加新的 `TypedExprKind`。这些构造器本身不证明操作数正确；Qi sema 和共享降级器仍须各自校验操作数及结果类型。HIR 的 `TypedProgram::validate()` 主要验证跨表身份，不能代替表达式类型检查。[构造器](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L1200)、[HIR 校验边界](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L675)。

## 2. 可执行指令配方与栈证明

记 `P` 为表达式开始前的任意当前帧栈前缀，栈顶写在右侧；`EVAL` 是现有表达式降级。`JumpIfFalse` 检查并消费一个 Bool，`Jump` 不消费值。下面的标签最终回填为函数内指令索引，合流点必须指向实际后续指令。[模型](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L322)、[VM 分支消费规则](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L1068)。

### 2.1 内部 BoolNot

输入为 `P, b`，输出为 `P, !b`：

```text
JumpIfFalse PUSH_TRUE   ; 消费 b，留下 P
ConstBool false        ; b 为 true
Jump JOIN
PUSH_TRUE: ConstBool true
JOIN: 后续消费者
```

两个路径都只留下一个 Bool，不读取或复制原表达式。使用场景是内部转换，直接降级路径不需要临时局部变量、私有函数或新关键字。

### 2.2 Bool 相等

先完整求左侧，再完整求右侧；**即使左侧已经是 false，右侧也必须执行**。

```text
EVAL L                 ; P, L
EVAL R                 ; P, L, R
JumpIfFalse R_FALSE    ; 消费 R，留下 P, L
Jump JOIN              ; R 为 true，L 就是相等结果
R_FALSE:
JumpIfFalse PUSH_TRUE  ; 消费 L，留下 P
ConstBool false        ; L 为 true，结果 false
Jump JOIN
PUSH_TRUE: ConstBool true
JOIN: 后续消费者        ; 所有路径均为 P, Bool
```

`R=true` 时结果为 L；`R=false` 时结果为 L 的反值。因此完整真值表成立，两个操作数只出现在一个 EVAL 位置，不形成短路语义。

### 2.3 Bool 不等与 String 不等

A1 首版建议把 Bool 不等表示为 `BoolNot(BoolEqual(L,R))`，先用 2.2 的配方再接 2.1。两个子表达式仍各求值一次，无需专门的不等 HIR 变体。若以后确有优化需求，可把已求值的 `P,L,R` 降为下列更短尾部；它只是已验证的优化候选，不要求首版识别或合并这两个 HIR 节点。

```text
JumpIfFalse JOIN       ; 消费 R，若 false 则以 L 作为结果
JumpIfFalse PUSH_TRUE  ; 消费 L
ConstBool false
Jump JOIN
PUSH_TRUE: ConstBool true
JOIN: 后续消费者        ; P, Bool
```

String 不等按 `BoolNot(StringEquals(EVAL L, EVAL R))` 表示。已有标准库调用降级会按参数顺序先左后右求值；相等指令消费两个 String，留下 Bool，再使用 2.1 的尾部。因此同样不复制字符串表达式或副作用。[标准库参数降级](../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L721)、[StringEquals 执行](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L981)。

### 2.4 合流、嵌套与诊断约束

- 相等/不等尾部的所有路径都将 `P,L,R` 变为 `P,Bool`；BoolNot 将 `P,Bool` 变为 `P,Bool`。
- 合流标签不能最终等于函数指令总数。表达式后应有 StoreLocal、Print、ReturnValue、外层表达式的后续指令等真实消费者；沿用占位和回填机制。
- 当前字节码校验只做结构检查，包括分支目标在函数范围内，**不证明合流栈类型或高度一致**。新增配方仍须专门验证各分支和嵌套情况。[校验](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L135)、[回填函数](../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L536)。
- 保留原操作数和函数调用的来源 span；合成常量/跳转使用整个比较表达式的 span，便于资源限制错误定位，不能把来源改为不存在的辅助源码。
- 资源计数按实际执行指令累计。此配方不同分支的指令数可以不同；它不是新的“每个比较固定一条指令”承诺。

## 3. 本轮独立探针证据

本轮使用 Qi 已有构建的 `lyi_bytecode`、`lyi_diagnostics`、`lyi_vm` rlib，通过本机 rustc 直接编译独立探针，没有调用 Cargo，没有改共享工程或产品源码。

| 探针组 | 数量 | 验证内容 |
| --- | --- | --- |
| Bool `==` / `!=` | 8 | 两个运算各自完整四种输入组合 |
| Bool 不等的更短尾部 | 4 | 同一真值表，作为非首版必需的优化候选 |
| BoolNot | 2 | true、false 两个输入 |
| StringEquals 后取反 | 4 | 空串、相同中文、不同中文、ASCII 大小写不同 |
| 嵌套 Bool 比较 | 1 | 内层合流后继续求外层右操作数 |

**合计 19 个配方案例通过。**每个程序先通过现有 `BytecodeProgram::validate()`，再调用真实 `lyi_vm::run`；左右操作数通过实际函数调用打印 L/R（嵌套打印 A/B/R），断言顺序且恰好一次。栈前缀预置 Int `7`，结果消费后仍能正确打印 `7`，检查没有误消费前缀或遗留操作数。

源码：[probe.rs](target/verification/operator-lowering/probe.rs)；原始结果：[result.json](target/verification/operator-lowering/result.json)。这是独立配方验证，**不是新增 Qi 回归测试，也不是新增 HIR 或未来前端接线已构建通过的证据**。产物编码是否保持旧黄金样本仍需实施后验证；本轮未做产物读取器的跨版本互操作测试。

## 4. 字节码与消费者兼容性

现有产物编码已支持 ConstBool（2）、JumpIfFalse（16）、Jump（17）和 StringEquals（50）；这些配方没有新指令或新序列化字段。就已核对的编码器和 VM 而言，不需要为这种组合新增编码能力。当前内部 `BYTECODE_VERSION=1` 与 artifact envelope `10` 是两套版本，不能混称。[编码](../lianyi编程语言/crates/lyi_build/src/lib.rs#L127)、[内部版本](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L9)、[封装版本](../lianyi编程语言/crates/lyi_build/src/lib.rs#L23)。

共享 HIR 枚举增加变体会影响 Rust 源码中穷尽匹配的消费者，需要一起更新匹配分支并构建已知工作区。它不等同于字节码格式升级；当前产物编码消费的是降级后的 Instruction，而不是 HIR 枚举。外部宿主或其他消费者未在本次范围内，不能宣称任意旧消费者源码无需适配。

| 路径 | 所需主要改动 | 取舍 |
| --- | --- | --- |
| A0：Qi 合成私有 TypedFunction | 只改 Qi 的内部函数分配、运算语义接线与测试；共享源码零改动 | 可复用现有 HIR 和降级器；有额外调用帧、指令、函数元数据和来源管理成本 |
| A1：HIR 语义运算 + 既有分支组合 | Qi sema、共享 HIR 与降级器、相关测试 | 不加 opcode，无辅助调用帧；需协调共享接口与合流栈证明 |
| 备选：只加内部 BoolToInt | 把 Bool 降为 Int 0/1，再复用现有 IntEqual/IntNotEqual | HIR 只需一个新变体，BinaryOperator 不变；但 Boolean 比较依赖内部整数化，隐藏转换及其指令成本需单独约定，本轮未对该备选做探针 |
| 新增 BoolNot/BoolEqual 等字节码指令 | 还需改指令模型、VM、编码器、版本及兼容测试 | 执行路径直接，但扩大格式和消费者协调面；不适合作为未经确认的默认方案 |
| 复制表达式作真假分支 | 重复发出原操作数求值代码 | 会重复或跳过副作用；不能用这种方式实现相等语义 |

若未来选择专用 opcode，必须按现有追加编号策略确定版本与拒绝规则，并协调历史 P3b 的候选编号；不能任意占用或重用历史编号。采用推荐路径也不能跳过黄金样本与已知消费者构建验证。

### 4.1 A0：零共享源码改动的私有函数路径

当前 HIR 已能表达 `eq(a:Bool,b:Bool)->Bool` 的函数体“若 a 则返回 b；若 b 则返回 false；否则返回 true”，以及 `not(a:Bool)->Bool` 的函数体“若 a 则返回 false；否则返回 true”。Bool 不等调用 `not(eq(L,R))`；String 不等调用 `not(string_equals(L,R))`。调用参数现有左到右求值机制保证每个操作数恰好一次，无需复制源码 AST 或注入可被用户调用的库函数。

本轮 Qi 已按如下组织方式接线；下文“可”与“需要”保留原设计理由，具体落盘证据见第 6 节：

1. 收集所有源函数后，其 ID 当前占 `0..N`。保留这些源函数 ID、原 `decl_order`、入口 ID 和输出次序；在单独的 helper 存储中从 N 开始以检查过的 u32 转换/递增分配合成 ID。不要把合成声明加入源码 `by_name`、`signatures`、`typed` 或递归推断 `states` 数组，避免 helper 被当作源码声明进入 `decl_of` / `ensure_typed`。
2. 类型检查新运算时，直接构造返回 Bool 的 `TypedExpr::call_with_type`，目标为预留的私有 ID；现有源码函数仍按原机制推断。检查结束后将已需要的 TypedFunction 追加到输出。
3. 给每个合成函数选择一个实际所属模块，同时追加到该 `TypedModule.functions`；原有模块成员不重编号、不移动。将 helper 统一追加在源函数输出之后，可同时保留已有字节码函数表前缀及其 `function_ids` 映射；共享降级器会按完整 HIR 表生成映射，无需 Qi 直接指定字节码 ID。保留原入口、模块身份及 default_export，不需要增加源码模块系统。遗漏归属会被 HIR 校验拒绝。
4. 使用 Qi 标识符语法无法拼出的内部唯一名（例如带 `$` 与 ID），并不加入源码名称查找表。这只保证源码不可引用；共享 `run_function` 仍按名称反射，不能称为宿主级私有隔离。
5. Call 节点保留比较位置 span；各操作数保留原 span。若全局共享一个 helper，其内部资源错误只能携带该 helper 的固定 span，不能自动定位到每个调用者。需要精确当前运算定位时，按源码运算位置生成 helper，并把合成指令来源指向该位置，或另行选择明确的来源策略。

证据：[Qi 当前源函数编号与输出组装](crates/qi_frontend/src/sema.rs#L166)、[函数与模块元数据](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L834)、[共享不透明 ID 映射](../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L19)、[现有条件构造器](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L1060)。

独立 [typed_helper_probe.rs](target/verification/operator-lowering/typed_helper_probe.rs) 构造了包含私有 eq/not 的 TypedProgram，先验证模块归属，再通过现有 `lower_typed_program` 和真实 VM：Bool 不等带 L/R 副作用、String 不等两例通过；故意遗漏 helper 的模块归属也正确拒绝。结果见 [typed-helper-result.json](target/verification/operator-lowering/typed-helper-result.json)。没有修改共享源码，也没有给 Qi sema 接线。

补充精确复核 [typed_helper_audit.rs](target/verification/operator-lowering/typed_helper_audit.rs) 经同一 HIR→降级器→VM 路径通过 **12 个组合**：Bool 相等/不等各 4 个输入，String 不等 4 对输入，均断言 L/R 顺序且各一次。还核对了保留 3 个源函数 ID 后追加 2 个 helper、两个模块归属、左右 Call 与 helper Call 的不同 span、`LYI5006` 的 Call 位置以及 helper 内 `LYI5021` 的位置；错误模块表和错误参数类型都被拒绝。结果见 [typed-helper-audit-result.json](target/verification/operator-lowering/typed-helper-audit-result.json)。这是对既有接口的补充审计，不应把 12 例与原 19 个手写字节码配方混称为 Qi 产品测试数。

代价已可量化：上述 eq 函数体实际执行 **4 或 6 条**指令（a 为 true / false），not 体执行 **4 条**；每次进入另有 1 条 Call，ReturnValue 已计入函数体。除操作数求值与最终消费者外，A0 的 Bool `==` 为 **5 / 7 条**，Bool `!=` 为 **10 / 12 条**，String `!=` 为 **6 条**（包含既有 StringEquals）。这些是本节具体 helper 写法的实测成本，不是语言层固定计费承诺。eq 返回后才调用 not，二者不会同时占帧；本例各运算相对调用者的峰值多 **1 层**。接近现有深度上限时仍可能新增 `LYI5006`，预算也会计入 helper 内的所有指令。

复用及逐调用位置生成 helper 会在函数数量、来源准确性和代码大小之间取舍；探针采用比较位置的合成 span，证明这种构造能保留诊断来源，未解决 Qi 如何选择全局复用或按位置生成。若 `qi check` 要报告源码函数数，应避免把内部函数数混为用户声明数。零共享源码改动仍需要 Qi 的函数管理、语义接线、来源策略与回归修改，不等于零产品改动。

用户本次选择 **A0 的 Qi-only 交付范围**，并指定逐运算位置生成以保留诊断来源；本轮产品接线见第 6 节。A1 的两变体路径继续保留为未选备选。旧独立探针不能代替本轮产品验证或完整磁盘兼容验证。

## 5. 建议修改边界与未来验收

以下是直接降级 A1 的实施候选清单，不是本轮实际修改；A0 则把共享改动换成第 4.1 节的 Qi 私有函数管理。

| 文件/模块 | 候选责任 |
| --- | --- |
| `qi_frontend/src/sema.rs` | 精确选择三种新组合；保留 Int 运算、String `==`；混合类型继续拒绝 |
| 共享 `lyi_hir/src/lib.rs` | 增加两个内部语义运算，补 operand/result 类型与构造器契约测试 |
| 共享 `lyi_bytecode/src/lowering.rs` | 按 operator 校验类型，生成并回填 Bool 分支配方，补正反例与嵌套测试 |
| Qi 前端与 CLI 回归 | 完整真值表、Unicode 字符串、混合类型定位、求值一次和顺序、普通与 bounded 运行 |
| 共享现有测试与产物黄金样本 | 既有 Int 降级不变，验证器继续拒绝越界分支；已知工作区构建与旧编码布局保持 |

验收还应覆盖 Bool 值作为参数/局部/返回值、比较结果嵌入调用参数和循环条件、String 不等的错误传播、错误 HIR 类型拒绝、D05 for 语义和 D06 装载规则保持。不能仅在常量真值表通过后宣称函数副作用或栈合流都正确。

前轮探针支持“不新增 opcode 可行”及“共享源码零改动的 HIR 私有函数路径可行”两个局部判断。本轮已选择 A0 并接线 Qi；A1 仍未编译接线。完整磁盘产物兼容验证继续按 [共享兼容规则](SHARED_COMPATIBILITY.md) 区分实际能力与未来 reader，不由内存程序测试推定互操作通过。
## 6. A0 产品接线与验证（版本 104）

本轮用户明确选择 A0 后，三种比较已从真实 Qi 源码接入，不再只停留在探针：

- [sema.rs](crates/qi_frontend/src/sema.rs)：每个 Bool 相等生成 eq；Bool 不等生成 eq/not；String 不等复用 StringEquals 再生成 not。内部函数使用比较 span，操作数保留原 span。helper 存储不进入源码递归推断或名称表，ID 检查过 u32 边界，`QI4007` 拒绝溢出。
- [lib.rs](crates/qi_frontend/src/lib.rs) 增加 `analyze_with_source_function_count`，一次解析同时返回源码声明数，旧 analyze 兼容；[CLI](crates/qi_cli/src/main.rs) 的 check 不把 helper 计入用户函数数。
- [parser.rs](crates/qi_frontend/src/parser.rs) 修正既有调用范围缺陷：参数解析返回实际右括号 span，避免包含后一个 token。此修复由新增严格来源断言触发，没有放宽测试。

新增 **4 项前端 + 8 项 CLI**，连同此前 45 项共 **57 项通过**；完整工作区全部目标 debug 构建通过。真值表、Unicode（含不做规范化的组合字符）、两侧副作用与不短路、嵌套、互递归/条件/循环、源 ID/模块/计数、混合类型和排序拒绝均有产品回归。预算恰好少一条/足额和深度 1/2 检查验证本节 helper 的实际成本与峰值额外一帧；跨文件三个位置分别检查预算和深度错误的比较 span。

证据见 [CLI 回归](crates/qi_cli/tests/cli_regressions.rs)、[a0-ci.log](target/verification/a0-ci.log)、[a0-build.log](target/verification/a0-build.log) 与[完整交付记录](CHECK_REPORT.md)。旧 19/2/12 个独立探针不加到 57 中；本轮没有新增 opcode、共享 HIR 变体或磁盘 reader，也没有验证任意旧工具互操作。
