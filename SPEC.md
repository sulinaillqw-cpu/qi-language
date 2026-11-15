# Qi Language v0.3 规格（现状恢复版）

恢复日期：2026-11-12。适用工作区：`F:\qi语言`，源码基线为 `c3ac8b1` 加整数边界修复、受限 CLI、A0 比较运算、桌面后台受限执行与相应回归测试。

本文依据当前源码、可执行例子、测试记录及用户确认恢复。丢失的原规格没有找到，本文不宣称与原文件逐字一致。资料出处见 [SPEC_RECOVERY.md](SPEC_RECOVERY.md)，历史背景见 [CODEX_CONTEXT.txt](CODEX_CONTEXT.txt)。

## 1. 状态与已确认决定

**已确认**表示用户通过本会话中明确选项作出的决定：D01–D06、禁止遮蔽、D07 显式受限 CLI 与桌面后台受限执行、D08 的 A0 比较运算，以及 D09 的 C0 八项契约与 C1 九项设计决定。A0 与桌面接入已实现；C0/C1 是已确认的未来设计，DataCore 语法、共享表示和新 reader 仍未实现。C1 具体协议号、资源数字及 API 迁移须先登记，见 [C1 决策单](DATACORE_C1_DECISIONS.md)与[实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)。**当前行为**不代替未决细节。

| 决策 | 已确认内容 |
| --- | --- |
| D01 | 先按当前 v0.3 恢复规格，历史未来路线放附录 |
| D02 | `let` 类型固定但可再次赋值；函数参数不可变；禁止遮蔽活动作用域内的绑定 |
| D03 | 保留当前 Unit 与 return 限制，暂不扩展语法 |
| D04 | 稳定错误码和源位置；错误文案暂不承诺逐字兼容 |
| D05 | 递增半开 for：起点一次，终点每次条件检查求值；循环变量可赋值；针对该 for 的 continue 递增一次 |
| D06 | 本阶段保留顶层源文件加载和 qi.toml 存在性检查，暂不引入清单解析或模块系统 |
| D07 首版 B | 增加固定限额的 `qi run --bounded`；普通运行兼容，读取输入前拒绝 stdin，失败不打印运行缓冲并呈现错误码与可得源位置 |
| D07 桌面 | 采纳固定阶段预算、动作共用的 100 ms 绝对期限与取消 token，单 worker 后台执行，完整候选状态通过校验后一次提交 |
| D08 / A0 | 用 Qi 内部按运算位置生成的辅助函数实现 String `!=`、Bool `==` / `!=`，保留求值顺序与诊断来源；共享源码不变 |
| D09 / C0 | 采纳 C0-01 至 C0-08 的数据类型契约；只更新规格，不实施 struct/enum/match 或分配新协议号 |
| D09 / C1 | 版本 141 采纳九项共享设计；类型/值/验证/准备/legacy/布局/登记流程/资源方向/诊断分类已选，具体号码、数字和 API 迁移先单独登记再编码 |

本地确认门禁先后记录版本 66、80、93；A0 与 C0 的选择为 **104**，版本 **115** 授权 C1 详细设计和三项验证工具，版本 **128** 授权桌面接入、决策单、快照方案及 CI 整合。版本 **141** 采纳 C1 九项设计并交共享实施计划，另行完成只读 preview、本机 release 备份更新及记录内的真实窗口压力；该轮覆盖和限制见第 10 节及检查报告第 24 节。最新 **158** 已交 [C1-REG 登记草稿](DATACORE_C1_REGISTRY_DRAFT.md)，候选协议号/资源数字/API/接受集合供确认，未正式占号或实施共享层；同轮其他验证单列实际证据。见 [REQUIREMENTS.md](REQUIREMENTS.md)、[REQUIREMENTS_STATE.json](REQUIREMENTS_STATE.json) 与 [变更记录](REQUIREMENTS_CHANGELOG.md)。本轮 C1 未授权共享实现或 C2/C3；preview 不保存源码 payload，也未执行[快照恢复](LOCAL_SNAPSHOT_PLAN.md)。

## 2. 身份、架构与当前范围

正式名称为 **Qi Language（Qi 语言）**；CLI 为 `qi`，crate 使用 `qi_*`，扩展名为 `.qi`，项目标记文件为 `qi.toml`。这些名称与共享金语言（Jin Language / lyi）的 `lyi` 命名空间分开。

当前执行链为 `src/*.qi → qi_frontend → lyi_hir::TypedProgram → lyi_bytecode::lower_typed_program → 共享 VM`。普通 CLI 运行调用 `lyi_vm::run`，显式受限 CLI 运行调用 `Vm::run_with_limits`。Qi 自行完成词法、语法、语义分析及 `QI####` 诊断；桌面在单 worker 上用 `Vm::run_function_with_limits` 调用 Qi 规则函数。

开发构建依赖相邻的 `F:\lianyi编程语言\crates\lyi_*` 路径，保持两个工作区的现有相邻布局。[共享兼容规则](SHARED_COMPATIBILITY.md)与[输入指纹工具](verification/shared-inputs/README.md)记录实际本地源身份；Cargo.lock 不锁定 path 源码字节。本文不新增共享层接口或保证任意共享层升级都兼容，实际升级须另行选择。

当前交付包括 CLI、演示程序、控制台五子棋和 Rust 桌面壳中的 Qi 五子棋规则。验证平台是当前 Windows 开发机；面向 AI、移动端的定位属于目标，不构成已具备相关开发或发布能力的声明。

依据：[前端入口](crates/qi_frontend/src/lib.rs)、[CLI](crates/qi_cli/src/main.rs)、[桌面宿主](crates/qi_gomoku_app/src/main.rs)。

## 3. 项目与 CLI（D06 本阶段范围已确认）

典型项目布局如下：

```text
my_project/
  qi.toml
  src/
    main.qi
    helpers.qi
```

**D06 本阶段已确认：**CLI 从当前目录装载项目，要求 `qi.toml` 是文件、`src` 可读取且存在 `.qi` 源文件；只检查 `qi.toml` 的存在性，不解析其中的 TOML 或项目字段。保持顶层 `src/*.qi` 按路径排序加载，不递归进入子目录，不引入模块系统。源文件按 UTF-8 文本读取。

各文件的函数共用全局函数命名空间，可调用后声明或其他文件中的函数；没有源码级模块或 import 语法。每个完整项目必须包含零参数、返回内部 Unit 的 `main`。缺少入口报 `QI4001`，入口签名不合要求报 `QI4002`。

| 命令 | 当前行为 |
| --- | --- |
| `qi new <name>` | 创建 `<name>/qi.toml` 与 `<name>/src/main.qi`；目标已存在时报 `QI0003`，不覆盖 |
| `qi check` | 装载并完成前端分析，不降级字节码、不执行程序 |
| `qi run` | 检查后降级到共享字节码并执行，成功时输出 VM 收集的 stdout |
| `qi run --bounded` | 检查后在固定执行限额下运行，不读取 stdin；限额、诊断与失败输出规则见第 9 节 |
| `qi --help` / `qi -h` | 输出帮助 |
| `qi --version` / `qi -V` | 输出版本；当前文字声明 `0.3.0` 与 artifact envelope v10 |

`new` 名称须非空，仅含 ASCII 字母、数字、`-`、`_`，不能以数字开头。缺命令、错误参数或非法名称属于 usage 错误。成功退出码为 **0**，usage 错误为 **2**，项目、编译或运行失败为 **1**。结果输出到 stdout，失败信息输出到 stderr。

当前没有 Qi CLI 的 `fmt`、`test`、`build`、`pack`、`explain` 子命令；Rust 项目的构建和测试使用 Cargo。创建操作不承诺失败后的事务回滚。依据：[CLI 实现](crates/qi_cli/src/main.rs)、[CLI 回归](crates/qi_cli/tests/cli_regressions.rs)。

## 4. 词法与表达式（当前行为）

- 标识符为 `[A-Za-z_][A-Za-z0-9_]*`；中文可用于字符串，当前不能作为标识符。
- `//` 开始行注释。语句以换行或块结束分隔，不使用分号；操作符之后允许换行续写表达式。
- 关键字包括 `fun let return if else while for in break continue true false`；`loop` 已保留，但当前没有可用的 `loop` 语句。
- 字符串使用双引号，保留 UTF-8 文字，支持 `\"`、`\\`、`\n`、`\t` 转义；不接受直接换行或其他转义。
- Int 字面量为十进制整数；负号是前缀运算。Bool 字面量为 `true`、`false`。

`Int` 是检查运算的有符号 64 位整数，范围为 `-9223372036854775808` 至 `9223372036854775807`。幅值 `2^63` 仅在一元负号直接作用于该整数字面量时组成最小值；单独写正数 `9223372036854775808` 报 `QI3002`。正负 `9223372036854775809` 等更大幅值报 `QI3001`，不截断为其他值。此处沿用 D04 对已有分类的确认。

| 优先级（高到低） | 形式 | 当前类型与结果 |
| --- | --- | --- |
| 1 | 括号、`name(args)` 命名调用 | 调用检查参数数量和类型 |
| 2 | 一元 `-` | `Int → Int`，检查取负 |
| 3 | `*`、`/` | `Int × Int → Int`，检查运算 |
| 4 | `+`、`-` | Int 算术；另有 `String + String → String` |
| 5 | `== != < <= > >=`，全部同级 | Int 比较得到 Bool；String 与 Bool 各支持同类型 `==` / `!=`，结果为 Bool |

二元运算均左结合，操作数从左到右各求值一次；相等和不等不短路。字符串 `+`、`==` 分别降级为共享拼接和相等函数。String `!=` 在现有相等结果上取反，Bool 比较通过内部 Bool 辅助函数实现，不增加隐式整数转换。比较并非数学上的连续比较：`a < b < c` 会按左结合产生中间 Bool，随后通常因类型不匹配被拒绝。

当前没有一元逻辑否定、`&&`、`||` 或 `%`，String/Bool 的排序比较仍被拒绝。混合类型不会隐式转换；拼接数字需显式 `int_to_string`。依据：[lexer](crates/qi_frontend/src/lexer.rs)、[parser](crates/qi_frontend/src/parser.rs)、[sema](crates/qi_frontend/src/sema.rs)。

## 5. 类型、绑定与函数

源码可写的类型名只有 `String`、`Bool`、`Int`。函数声明形如 `fun name(p: Int) -> String { ... }`；参数必须标注类型，返回类型可以省略并从函数体推断。当前没有隐式标量类型转换、泛型或函数值。

**D02 已确认：**`let name = expr` 从初始化表达式推断固定类型；之后可用 `name = expr` 重新赋同类型值。赋值必须指向已存在的局部绑定，参数不可赋值，后者报 `QI4110`。当前不提供 `let name: Type = expr` 标注语法。

**D02 禁止遮蔽已确认：**函数参数、局部变量在其作用域中可见，条件和循环体有局部作用域。重复参数、与活动作用域内已有绑定同名的声明被拒绝，报 `QI4104`；内层块不能遮蔽仍可见的外层绑定。作用域结束后，其他独立块可重新使用该名字。当前预导入函数名还不能用作函数、参数或局部声明名，报 `QI4005`；新数据类型的命名规则见已确认但未实现的 C0 契约。

**D03 已确认：**无返回值函数自然到达右花括号结束，内部类型为 Unit；源码不能写 `-> Unit`、Unit 参数或 Unit 字面量，也不能用 `let` 绑定 Unit 值。裸 `return` 虽可由 parser 表示，但语义阶段统一报 `QI4107`，不是当前可用的提前退出语法。

值函数使用 `return expr`，各返回值须与推断或标注的返回类型一致。当前返回路径检查识别直接返回、两侧均返回的 `if/else`、满足既定检查的 `while true`，不构成一般控制流或终止性证明；不满足检查时报 `QI4108`。

直接递归和互递归可以使用；返回推断遇到递归环时报 `QI4109`，需用返回类型标注打破推断环。重复函数名报 `QI4003`。普通表达式语句须产生 Unit；不能直接丢弃 Int/String 等返回值，否则报 `QI4106`。

A0 的内部比较函数独立于源码声明和名称查找，按运算位置追加到所属模块；源函数 ID、入口和原模块成员前缀保持。`qi check` 的函数数只统计源码声明，公开 `analyze` 仍兼容。辅助调用会消耗实际指令和额外调用帧，内部错误使用比较位置，操作数错误保留各自位置；宿主按名称反射不属于源码私有边界。详见 [运算记录](OPERATOR_LOWERING.md)。

内部还可携带共享标准库的 `OptionInt`、`ResultInt`：可由调用和 `let` 推断并传给对应预导入函数，但不能写在源码类型标注中。当前没有语言级 Option/Result 声明、模式匹配或 `try`。

依据：[语法与类型检查](crates/qi_frontend/src/sema.rs)、[前端回归](crates/qi_frontend/tests/regressions.rs)。

## 6. 控制流（当前行为）

`if cond { ... } else { ... }` 支持可省略的 else 和 `else if`；`if`、`while` 条件必须为 Bool，否则报 `QI4103`。`while` 在每次进入循环体前检查条件。`break` 退出最近一层循环，`continue` 进入最近一层循环的下一次检查；在循环外使用两者报 `QI4111`。

**D05 已确认：**`for i in a..b { ... }` 要求两端为 Int，按递增半开区间执行，比较条件为 `i < b`。起点求值一次；终点表达式在每一次条件检查时重新求值，包括最后一次失败检查。

循环变量是可赋值局部变量，循环体内修改它会影响之后的迭代；正常到达尾部仍加一。该 for 的 `continue` 也先加一，再检查条件；内层循环的 continue 不会增加外层 for 的变量。`break` 不执行该尾部递增。第一次条件检查时，若起点值不小于该次求得的终点值，则不进入循环体。

三个可执行项目与预期输出见 [for 例子](verification/for-semantics/README.md)，相关七项回归见 [CLI 测试](crates/qi_cli/tests/cli_regressions.rs)。测试和示例现作为 D05 已确认规则的验收依据；本轮仅更新确认状态，没有改变循环实现。

## 7. 内置与共享预导入（当前行为）

以下三项为内置函数，无需 import，参数数量均为一个：

| 名称 | 签名与作用 |
| --- | --- |
| `print` | `String/Bool/Int → Unit`，输出值 |
| `println` | `String/Bool/Int → Unit`，输出值并换行 |
| `assert` | `Bool → Unit`，false 时运行失败 |

当前 Qi 直接接纳共享层按名称提供的以下 22 项预导入。表中 `OptionInt/ResultInt` 表示内部类型，不扩展第 5 节的可写类型集合。

| 签名 | 签名 |
| --- | --- |
| `string_is_empty(String) -> Bool` | `path_is_absolute(String) -> Bool` |
| `string_concat(String, String) -> String` | `string_contains(String, String) -> Bool` |
| `option_some_int(Int) -> OptionInt` | `option_none_int() -> OptionInt` |
| `option_unwrap_or_int(OptionInt, Int) -> Int` | `option_is_some_int(OptionInt) -> Bool` |
| `result_ok_int(Int) -> ResultInt` | `result_err_int(String) -> ResultInt` |
| `result_unwrap_or_int(ResultInt, Int) -> Int` | `result_is_ok_int(ResultInt) -> Bool` |
| `result_error_or_int(ResultInt, String) -> String` | `int_checked_divide(Int, Int) -> ResultInt` |
| `string_length(String) -> Int` | `string_char_at(String, Int) -> Int` |
| `string_from_char(Int) -> String` | `string_with_char_at(String, Int, Int) -> String` |
| `int_from_string(String) -> ResultInt` | `string_equals(String, String) -> Bool` |
| `int_to_string(Int) -> String` | `read_line() -> String` |

字符串长度和索引按 Unicode scalar 计数，索引从零开始；字符函数使用 Int 表示 Unicode scalar value，并在运行时检查索引和标量有效性。`string_with_char_at` 返回新字符串。`string_equals` 比较精确内容；不隐含 Unicode 规范化。`read_line` 消耗一行标准输入，移除末尾 CR/LF，EOF 返回空字符串。

依据：[Qi 调用解析](crates/qi_frontend/src/sema.rs)、[共享签名](../lianyi编程语言/crates/lyi_hir/src/lib.rs)。完整共享运行行为以对应共享实现为依据，不从函数名称推断额外能力。

## 8. 诊断与兼容范围

**D04 已确认：**错误码与源码定位构成兼容范围，诊断文案不承诺逐字不变。以下列出当前主要分类，不承诺文本、错误排序、一次列出全部错误或共享运行错误的 Debug 格式稳定。

| 错误码 | 当前含义 |
| --- | --- |
| `QI0001` / `QI0002` / `QI0003` | 命令用法 / 项目布局或读写失败 / 创建目标已存在 |
| `QI3001` / `QI3002` | 词法 / 语法错误，含第 4 节的整数边界分类 |
| `QI4001` / `QI4002` / `QI4003` | 缺少 main / main 签名错误 / 重复函数 |
| `QI4004` / `QI4005` / `QI4006` | 未知函数 / 预导入名称冲突 / 调用参数数量错误 |
| `QI4007` | 源函数或内部辅助函数数量超过共享 u32 函数 ID 空间，拒绝截断或重用 ID |
| `QI4101` / `QI4102` / `QI4103` | 未知绑定 / 类型不匹配 / 条件不是 Bool |
| `QI4104` / `QI4106` / `QI4107` | 重复绑定 / 丢弃非 Unit 值 / 裸 return |
| `QI4108` / `QI4109` / `QI4110` / `QI4111` | 返回路径不足 / 返回推断环 / 参数赋值 / 循环外控制语句 |
| `QI4201` | 运算符操作数类型不支持 |

前端诊断携带 primary span，模型为 `SourceId` 加 UTF-8 字节半开区间 `[start, end)`。显示位置使用从 1 开始的行和 Unicode scalar 列，不是 UTF-16 单位或终端显示宽度。缺失 main 的 `QI4001` 使用合成位置 `source0:0..0`；无源码 token 的项目/用法错误不虚构对应源码位置。

每个文件至多产生其首个词法或语法错误，并跨文件收集；有这些错误时不进入语义分析，语义分析目前首错即停。CLI 当前渲染文本，跨行 span 只展示首行标记，没有结构化 JSON 诊断接口。

共享降级失败使用 `LYI0009`。普通 `qi run` 的运行失败保留原 Debug 文本；`qi run --bounded` 使用共享 `RuntimeError::code()` 和 `span()` 渲染错误码及可获得的源位置，缺失 span 时只输出诊断正文。两者均不提供 JSON 接口或逐字固定的运行文案。依据：[诊断入口](crates/qi_frontend/src/lib.rs)、[共享定位模型](../lianyi编程语言/crates/lyi_diagnostics/src/lib.rs)、[CLI 呈现](crates/qi_cli/src/main.rs)。

## 9. 运行期与宿主边界（D07 CLI 与桌面已接入）

普通 `qi run` 用 `lyi_vm::run`，无默认指令数预算，保留共享 VM 的调用深度检查。`qi run --bounded` 与桌面宿主使用已有受限方法；下表是 CLI 首版约定，桌面采用后文的独立动作限额。语法、字节码格式和普通 CLI 输入行为保持。

| 显式受限执行项目 | 首版约定 |
| --- | --- |
| 指令数 | 每次执行最多 100,000 条实际字节码指令，跨函数和循环累计 |
| 期限 | 前端分析与降级完成后，每次执行前新建 1,000 ms 的绝对 deadline |
| 输出大小 | VM stdout 缓冲累计最多 65,536 UTF-8 字节，含程序的 println 换行 |
| 字符串大小 | 单字符串最多 65,536 UTF-8 字节 |
| 输入 | 在读取 stdin 前拒绝 `read_line`，诊断代码 `LYI5024` |
| 生命周期 | 每次新建未取消 token；首版无可调限额参数、配置字段或 OS 信号取消桥接 |
| 成功 | 退出 0，stdout 与相同程序的普通运行一致；CLI 保留原有的额外末尾换行 |
| 失败 | 退出 1，只向 stderr 输出带错误码及可得位置的诊断，不打印失败运行缓冲 |

`LYI5021` 为指令预算、`LYI5022` 为取消、`LYI5023` 为期限、`LYI5024` 为拒绝能力、`LYI5025` 为字符串或输出大小超限。逐指令协作检查按实际触发原因报告；单条指令内的处理不被强制抢占。限额不包含编译阶段、诊断文本或 CLI 自身追加的换行，也不是总内存配额或操作系统沙箱。

桌面五子棋由 Rust 提供窗口和输入，启动时同步编译嵌入的 `game.qi` 并保留 SourceMap；编译不计入执行期限。先完成安全占位帧，下一实际 UI 帧才接受自动初始化，同帧重复 pass 不提前触发；待接受期间禁止落子，明确重开或取消会撤销自动计划。每次新动作在接受时建立未取消 token 和 100 ms 绝对 deadline，阶段调用与 UI 回执提交共用同一组控制值，不按阶段刷新。

| 桌面阶段 | 单次调用指令预算 |
| --- | --- |
| `initial_board` | 10,000 |
| `cell_empty` | 5,000 |
| `place` | 5,000 |
| `won` | 85,000 |
| `next_player` | 5,000 |

桌面单字符串最多 4,096 UTF-8 字节，VM 输出缓冲最多 0 字节，输入在读取前拒绝。每阶段严格检查返回类型、值与棋盘变化；完整候选的 `board/player/winner/moves/last_move` 通过校验后一次提交。任一阶段失败、取消、超期或返回过期结果均保持最后已提交状态；真实 VM 错误使用自身 code/span 和规则源码定位，宿主契约错误不虚构 LYI 错误码。

单 worker 和有界通道执行规则，UI 只作非阻塞收发；处理中禁止继续落子，允许取消、重新开局和关闭。快速重开只保留最新待派发重开，旧 token 被取消，代次、状态版本和动作序号过滤迟到回执。UI 提交前再次检查取消与期限；关闭时取消任务且不等待 worker。实现依据：[编译与定位](crates/qi_gomoku_app/src/engine.rs#L153)、[受限调用](crates/qi_gomoku_app/src/engine.rs#L196)、[候选动作](crates/qi_gomoku_app/src/engine.rs#L224)、[回执轮询](crates/qi_gomoku_app/src/engine.rs#L586) 与 [UI](crates/qi_gomoku_app/src/main.rs#L243)。窗口能力不构成 Qi 通用 GUI 语法、FFI 或移动端运行时的证据。

## 10. 可执行例子与验收证据

下列源码放入有效项目的 `src/main.qi`，演示可赋值 let、不可变参数的读取、返回类型标注及共享字符串转换；预期输出为 `total=6`（CLI 可能附加末尾空行）。

```qi
fun twice(n: Int) -> Int {
    return n * 2
}

fun main() {
    let total = 1
    total = twice(total + 2)
    println("total=" + int_to_string(total))
}
```

本地统一验证入口无需云端仓库，在仓库根目录用 PowerShell 7 执行：

```powershell
& .\scripts\ci.ps1 -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe'
```

上一轮 A0 产品交付实测 **24 项前端 + 33 项 CLI，57 passed，0 failed**，全目标构建通过。新增 4 项前端与 8 项 CLI 覆盖三种比较、真值表、Unicode、副作用、递归/循环、源身份/计数、指令费用、额外帧和各运算位置。严格位置断言还发现并修复调用 span 多包含后一 token 的既有缺陷。版本 128 首候选为 17 项桌面、74 项整合回归通过；真实 DX12 冷启动随后暴露首帧问题，修复并补 2 项启动回归后，最终整合 CI 实测 **24 项前端 + 33 项 CLI + 19 项桌面 = 76 passed，0 failed**，6 套固定黄金通过，完整工作区全目标构建通过且无 warnings。桌面测试覆盖正常、满盘、四向胜局、阶段失败与状态保持、取消/期限、旧回执、关闭及启动状态。最终日志为 `target/verification/desktop-ci-final.log` 与 `target/verification/desktop-build-final.log`，首候选记录继续保留。

版本 115 的独立验证另计：[共享输入基线](verification/shared-inputs/README.md)涵盖 38 个文件（共享 20、Qi producer 18），14 项隔离自测通过；[v10 黄金验证](verification/artifact-v10/README.md)通过 6 套当前 producer 固定样本与 8 项隔离负例；[桌面规则测量](verification/gomoku-budget/README.md)通过 1,650 个案例，每例核对返回值、最小成功预算 N 与 N−1 失败。样本最高指令数为 cell_empty 6、place 5、won 1,203、next_player 6、initial_board 1,144，不是任意棋盘的全局上界。版本 128 已独立采纳第 9 节的桌面限额，数值与这些样本最高值不同。独立验证不混入 Cargo 回归；当前没有 artifact reader，黄金验证不证明磁盘读入或跨版本互操作。版本 115 的证据见检查报告第 22 节。

版本 128 保留原 38 文件基线和首候选 [baseline-desktop.json](verification/shared-inputs/baseline-desktop.json)，最终显式另存 [baseline-desktop-verified.json](verification/shared-inputs/baseline-desktop-verified.json)，共 40 文件（共享 20、Qi 20）。最终 CI 前后完整指纹一致，full SHA-256 为 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`；37 个非 GUI 受保护输入保持原字节，仅 GUI `main.rs` 更新并新增 `engine.rs`、`engine/tests.rs`。基线核验不刷新记录，固定黄金及 producer 记录未改；最终证据见检查报告第 23 节。

共享 lyi 的 **49 项通过**沿用此前记录，本轮没有重跑共享测试。版本 128 的开发程序在本机 DX12 下实测启动无期限报错、黑白交替、占位拒绝、横向黑五连、终局拒绝、重开后中心黑子与白方回合，末次窗口正常关闭；[当时结果](verification/2026-11-12/gomoku-bounded/result.json)与 4 份客户区截图保留。该轮未更新根 exe，也未完成窗口压力，属于历史时点。

版本 **141** 的 `cargo build --release -p qi_gomoku_app --bin qi_gomoku --locked` 实测 25.40 秒、退出 0、无 warnings。根目录 `五子棋.exe` 已更新为 14,712,832 字节，SHA-256 `F3F5E6EB546AECC5162AB8C301AB687001E422A2BC9B46094AC9A5A5B63754F1`；旧程序备份 [五子棋.previous.exe](verification/releases/20261112T093554Z-6e6a2907/五子棋.previous.exe) 为 14,603,776 字节、SHA-256 `0AC6C4701126C6103B50C1437DF66D2F4B1BBB712AB9BA3D3C8EE32F25B7E0A8`。[交付记录](verification/releases/20261112T093554Z-6e6a2907/delivery.json)逐项核对 root/release/backup，不代表远程发布。

新根程序的[默认后端实测](verification/releases/20261112T093554Z-6e6a2907/window-evidence/default-result.json)通过启动、中心黑子及关闭 exit 0。[窗口压力](verification/releases/20261112T093554Z-6e6a2907/window-stress-23259601/result.json)通过 **20/20 取消、40 个重开输入、8/8 关闭**，其中 4 次先观察到处理中；所有关闭 exit 0，未见提前退出。取消仅暂停精确命名的 VM worker，向实际 HWND 输入，再校验错误文字区域与 81 格空盘像素；这是受控故障注入覆盖，不承诺任意调度压力或跨平台稳定。复用旧启动方式的 debug PID 43248 跨工具调用存活约 11 分钟后主动关闭 exit 0；旧 PID 78144 缺退出码，仍无法定根因，也没有 GUI 源码修复。

最终[功能补验](verification/releases/20261112T093554Z-6e6a2907/window-stress-4164d938/result.json)逐步确认九子（首行 5 黑、次行 4 白），0 重试；黑胜标题、终局空格落子拒绝、胜局重开后 81 格空盘均通过，两个窗口 close exit 0。该次脚本的取消/重开输入/关闭与主压力分开记录，不合并计数。

[真实 preview 摘要](target/verification/real-snapshot-preview-summary.json)记录两轮观察 stable=true、退出 0：工作树安全候选 **425（Qi 138、共享 287）**，安全 index 版本 **42（Qi 18、共享 24）**，恢复缺口 **18**；index 字节未变，源码/index payload 与 restore 均为 false。保守 token/API key 等键名导致排除 9 路径，不等于 9 份真实凭据，缺口未清理。工具 29/29 隔离自测另计，preview 不等于源码快照或恢复。版本 141 未重跑 76 项 Rust 与 6 套黄金，沿用版本 128 证据；未改 GUI 源码、不新建基线，40 输入 full 指纹仍为 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`。本轮独立结果见检查报告第 24 节。

命令和证据见 [CI.md](CI.md)、[CHECK_REPORT.md](CHECK_REPORT.md)、[施工记录](CONSTRUCTION_LOG.md) 与 [桌面截图](verification/2026-11-12/gomoku/startup.png)。当前保持手动本地验证，未安装自动 Git 检查；云端工作流仅为可选参考。

## 11. 已确认但未实现的 DataCore C0/C1

用户已采纳 [DATACORE_C0.md](DATACORE_C0.md) 的八项推荐，其正反例、求值规则与兼容方向均作为后续实现契约：

| 条目 | 已确认边界 |
| --- | --- |
| C0-01 | 名义类型；跨顶层文件解析，与函数共用顶层声明空间，不新增模块 |
| C0-02 | struct 字段类型固定且只读；值语义；具名构造参数按书写顺序各求值一次，按声明顺序布局 |
| C0-03 | enum 变体用类型名限定；位置载荷从左到右一次求值，支持无载荷变体 |
| C0-04 | enum-only 的语句 match；被匹配值一次求值；完备覆盖，拒绝重复或不可达分支；无表达式、守卫或嵌套模式 |
| C0-05 | 载荷绑定只读、分支局部、禁止遮蔽活动绑定；沿用 return 与最近实际循环的 break/continue 规则 |
| C0-06 | 首版拒绝直接/间接递归类型，不派生用户类型相等，不加入泛型或可变字段 |
| C0-07 | 新 DataCore 使用独立新 envelope，保留 v10 读写边界；新号与 opcode 待 C1 登记，内部版本单独审查 |
| C0-08 | 新诊断分类及源位置明确；新错误码核对后登记；产物校验先于执行 |

版本 **141** 已采纳 [C1 九项决定](DATACORE_C1_DECISIONS.md)：opaque HIR ID 映射为产物内 ID、schema 归属的私有不可变 Arc 值和宿主受检工厂；structured Match 与有类型临时槽；有限标签/来源证明和保守拒绝；不可变 VerifiedProgram 的准备一次/执行多次；v10 writer 保留并新增 decoder/约束恢复；完整四段新格式布局；协议先单独登记；显式准备/聚合资源政策；分类诊断及可信来源。跨 schema 仅拒绝、临时指令成本和无法证明的手写 bytecode 可能被拒绝也属于已接受取舍。

[详细设计](DATACORE_C1_DESIGN.md)与[实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)区分已选方向和登记待办：envelope 11、内部 2、opcode 52–56、其他 tag/错误码仍未登记；聚合/验证资源阈值、计量系数和默认 profile 仍是候选；具体 API 签名、旧入口保留期及消费者适配范围须先形成登记差异。本轮没有实现共享表示、新 reader、C2 Qi 接线或 C3 JSON 灯塔，仍只可标注 String/Bool/Int；不能把 A0、桌面或黄金验证计作 DataCore 实现证据。

## 12. 待登记细节与后续范围

| 决策 | 当前未决内容 |
| --- | --- |
| D07 补充 | 桌面接入于 128 交付，141 已完成记录内 release/窗口压力和只读 preview；旧 78144 原因仍未明。共享依赖升级、长期支持、CLI 后续取消入口仍待选择；[源码快照](LOCAL_SNAPSHOT_PLAN.md)未实际复制或恢复 |
| D08 后续 | Unicode 标识符、逻辑运算等独立扩展的优先级与范围；本轮仅补齐三种相等/不等组合 |
| D09 后续 | C1 九项设计已采纳；按[实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)先登记具体协议/错误码、资源数字、精确接受集合与 API 差异，再单列共享实施范围。C2/C3、JSON 灯塔范围及 P4–P7 仍未启动 |

将来引入模块、清单解析或 DataCore 实现须另提变更。[方案 A 记录](OPERATOR_LOWERING.md)保留 A0 与 A1 的取舍，当前选择为 A0；A1 的共享 HIR 变体没有实施。后续决定应先写入规格与确认记录。

## 附录 A. 历史路线与实施边界

来源是 2026-10-31 重建记录及后续补记，见 [CODEX_CONTEXT.txt](CODEX_CONTEXT.txt)。以下是历史候选，不是当前功能、排期或本次实现授权。

| 历史阶段 | 记载的候选方向 |
| --- | --- |
| P3b DataCore | struct / enum / match；共享字节码 v11 的类型表与记录/变体操作；Qi JSON parser 灯塔 |
| P4 | 集合与堆 |
| P5 | FFI |
| P6 | 工具链扩展，包括尚未提供的 fmt / test / build / pack / explain |
| P7 | AI 与移动端目标 |

P3b 的 C0 契约于版本 104 确认，C1 详细设计在版本 115 交付为提案、128 整理决策单，九项方向于 141 采纳；共享表示、DataCore 语法和灯塔仍未实现。已交付的 A0 只扩展现有标量比较，不更改共享 VM、字节码格式或依赖版本。后续共享实施按独立登记切片推进，不能直接把历史候选号编码。
