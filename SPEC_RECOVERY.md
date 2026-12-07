# Qi 语言规格恢复资料

整理日期：2026-11-12。资料基线为 Qi v0.3 的当前工作区，包含本轮新增回归测试与整数边界修复；Git HEAD 为 `c3ac8b1`，本轮改动尚未提交。

本文保存恢复依据与决策记录。[SPEC.md](SPEC.md) 已纳入 D01–D06、禁止遮蔽、D07 CLI 与桌面接入、D08 A0 及 D09 C0/C1。A0/C0 的确认版本为 **104**，**115** 交付 C1 设计与工具，**128** 完成桌面接入等交付，最新 **141** 采纳 C1 九项设计并要求共享实施计划。正式号码、资源数字及 API 迁移尚需登记，DataCore 未实施。第 7–11 节保留各轮快照，本轮状态见第 12 节。

## 1. 资料清单与使用方式

| 资料 | 时间与证据类型 | 能支持的恢复内容 | 使用限制 |
| --- | --- | --- | --- |
| [前端公开入口](crates/qi_frontend/src/lib.rs#L36)、[lexer](crates/qi_frontend/src/lexer.rs#L125)、[parser](crates/qi_frontend/src/parser.rs#L141)、[sema](crates/qi_frontend/src/sema.rs#L110) | 2026-11-12 当前源码静态核对 | 当前语法、类型检查、诊断与降级方式 | 实现可能包含缺陷或临时限制，不能自动证明最初设计意图 |
| [前端回归](crates/qi_frontend/tests/regressions.rs#L76)、[CLI 回归](crates/qi_cli/tests/cli_regressions.rs#L200)、[桌面 VM 与竞态回归](crates/qi_gomoku_app/src/engine/tests.rs)、[启动回归](crates/qi_gomoku_app/src/main.rs#L309) | A0 时 57 项、桌面首候选 74 项的记录保留；版本 128 修复首帧问题后最终 24 + 33 + 19 = 76 项通过，全目标构建通过且无 warnings | 分目标及整合 CI 的实际执行证据 | 最终日志与覆盖见检查报告第 23 节；工具样本独立计数，不以自动测试代替窗口验证 |
| [检查报告](CHECK_REPORT.md#L139)、[施工记录](CONSTRUCTION_LOG.md#L16) | 2026-11-12 各轮记录 | Qi 各轮回归、此前共享 lyi 49 项、整数修复、示例与 GUI 证据 | 前 14 节为早期零测试快照；后续各节按轮次保留，不能混用时点 |
| [README](README.md#L93) | 当前说明，含 2026-10-31 重建背景 | 身份、架构、使用方法、声明的语言面与能力边界 | 已依据 D02 修正“let 不可变”，历史重建说明不证明逐字恢复原规范 |
| [CODEX_CONTEXT.txt](CODEX_CONTEXT.txt#L1) | 2026-10-31 重建记录，另有后续补记 | 已丢失规格的线索、模块职责、历史路线与共享 VM 约定 | 原规格本体未找回，当前 SPEC 是恢复版；历史“下一步”不是现有功能 |
| [demo](demo/src/main.qi#L2)、[控制台五子棋](gomoku/src/main.qi#L1)、[桌面规则](crates/qi_gomoku_app/src/game.qi#L3) | 当前可读示例；demo 与部分棋盘交互已有实测 | 能运行的语言组合、实际调用方式与共享 VM 使用场景 | 示例仅覆盖其路径；`demo/src/main.qi:12` 的“返回类型推断”注释下面实际有 `-> String` 标注，应依代码描述该例 |

证据采用两种标记：**测试覆盖**表示已有相应用例；**源码观察**只描述实现。各轮真实测试命令与输出见检查报告；A0 的 57 项、版本 115 的工具验证、版本 128 的桌面及整合 CI 按时点分别记录。链接后的 `#L数字` 是当前核对的行号，后续源码变化时需重核。

## 2. 可用于现状章节的行为契约证据

以下是恢复规格的当前行为证据；D01–D06、禁止遮蔽与 D07 首版已经确认，边界见第 6–8 节，其余观察保留状态标记。

| 主题 | 当前观察到的行为 | 精确依据 |
| --- | --- | --- |
| 项目身份与责任边界 | 名称 Qi Language，命令 `qi`、扩展名 `.qi`、清单名 `qi.toml`；Qi 负责词法、语法、语义与 `QI####` 诊断，产出共享 `lyi_hir::TypedProgram`；字节码降级与 VM 来自 lyi | [命名说明：README:150](README.md#L150)；[公开入口职责：lib.rs:5](crates/qi_frontend/src/lib.rs#L5) |
| 源文件装载 | **D06 本阶段已确认**：CLI 要求当前目录存在 `qi.toml` 文件，并按排序装载顶层 `src/*.qi`；不解析 TOML 内容、不递归遍历子目录，不引入模块系统 | [装载实现：main.rs:207](crates/qi_cli/src/main.rs#L207)、[路径排序：main.rs:222](crates/qi_cli/src/main.rs#L222) |
| 声明与换行 | 顶层为 `fun`；参数写 `name: Type`，返回类型可省略或用 `-> Type`；语句以换行、`}` 或 EOF 结束，操作符之后允许续行 | [函数语法：parser.rs:141](crates/qi_frontend/src/parser.rs#L141)；[语句边界：parser.rs:240](crates/qi_frontend/src/parser.rs#L240)；[续行测试：regressions.rs:130](crates/qi_frontend/tests/regressions.rs#L130) |
| 类型与 Unit | 源码可写的类型名是 `String`、`Bool`、`Int`；内部存在 `Unit`，无返回值函数自然到达右花括号结束；`let` 不能绑定 Unit | [类型语法：parser.rs:189](crates/qi_frontend/src/parser.rs#L189)；[Unit 推断：sema.rs:324](crates/qi_frontend/src/sema.rs#L324)；[Unit 绑定测试：regressions.rs:303](crates/qi_frontend/tests/regressions.rs#L303) |
| Int 范围 | `Int` 的字面量端点为 `-9223372036854775808` 到 `9223372036854775807`；lexer 保留幅值 `2^63` 给紧随一元负号的最小值特例，拒绝更大幅值，避免截断 | [上限守卫：lexer.rs:218](crates/qi_frontend/src/lexer.rs#L218)；[最小值特例：parser.rs:486](crates/qi_frontend/src/parser.rs#L486)；[精确端点测试：regressions.rs:181](crates/qi_frontend/tests/regressions.rs#L181) |
| Int 越界诊断 | 正数字面量 `9223372036854775808` 报语法诊断 `QI3002`；正负 `9223372036854775809` 等更大幅值报词法诊断 `QI3001`。按 D04 保留已覆盖分类，文案不逐字承诺 | [正数拒绝：parser.rs:525](crates/qi_frontend/src/parser.rs#L525)；[越界回归：regressions.rs:222](crates/qi_frontend/tests/regressions.rs#L222) |
| 局部绑定与赋值 | **D02 已确认**：`let` 建立固定类型、可重新赋值的局部绑定；`x = expr` 须保持类型，不能给未知名字赋值。README 与 AST 注释已同步修正 | [赋值实现：sema.rs:548](crates/qi_frontend/src/sema.rs#L548)；[执行结果为 `8`、`3`：cli_regressions.rs:339](crates/qi_cli/tests/cli_regressions.rs#L339) |
| 参数与重复声明 | **D02 已确认参数不可变及禁止遮蔽活动绑定**：参数赋值报 `QI4110`，重复参数或活动作用域已有同名绑定报 `QI4104`；条件/循环体有局部作用域 | [参数保护：sema.rs:557](crates/qi_frontend/src/sema.rs#L557)；[重复绑定检查：sema.rs:408](crates/qi_frontend/src/sema.rs#L408)；[回归测试：regressions.rs:303](crates/qi_frontend/tests/regressions.rs#L303) |
| 主函数与跨文件函数 | 项目必须有零参数、返回 Unit 的 `main`；函数名跨文件共用全局命名空间，重复函数报 `QI4003`；被调函数可后声明 | [入口限制：sema.rs:173](crates/qi_frontend/src/sema.rs#L173)；[跨文件测试：regressions.rs:84](crates/qi_frontend/tests/regressions.rs#L84)；[重复定义测试：regressions.rs:248](crates/qi_frontend/tests/regressions.rs#L248) |
| 返回与递归 | 普通函数可从 `return expr` 推断返回类型；直接/互递归在具备返回标注时可分析，遇到返回推断环报 `QI4109`；值函数要求所有可达路径返回，当前检查并非一般控制流证明器 | [推断环检查：sema.rs:241](crates/qi_frontend/src/sema.rs#L241)；[显式返回类型递归测试：regressions.rs:104](crates/qi_frontend/tests/regressions.rs#L104)；[路径规则：sema.rs:1174](crates/qi_frontend/src/sema.rs#L1174) |
| 裸 return | **D03 已确认保留限制**：parser 可表示无值的 `return`，但语义阶段拒绝它并报 `QI4107`；parser 与 AST 注释已同步说明，不扩展语法 | [parser.rs:274](crates/qi_frontend/src/parser.rs#L274)；[语义拒绝：sema.rs:429](crates/qi_frontend/src/sema.rs#L429)；[回归：regressions.rs:348](crates/qi_frontend/tests/regressions.rs#L348) |
| 条件与循环控制 | `if`、`while` 条件必须为 Bool（`QI4103`）；`break`/`continue` 只能在 `while` 或 `for` 内使用（`QI4111`） | [条件检查：sema.rs:470](crates/qi_frontend/src/sema.rs#L470)；[条件与循环控制测试：regressions.rs:336](crates/qi_frontend/tests/regressions.rs#L336) |
| for 区间与 continue | **D05 已确认**：`for i in a..b` 两端为 Int，递增半开区间；起点一次、终点每次检查重新求值。循环内可给 i 赋值，尾部仍加一；该 for 的 `continue` 先加一再继续，内层 continue 不误增外层 | [降级与比较：sema.rs:616](crates/qi_frontend/src/sema.rs#L616)、[条件节点：sema.rs:694](crates/qi_frontend/src/sema.rs#L694)；[continue 重写：sema.rs:1121](crates/qi_frontend/src/sema.rs#L1121)；[新增 CLI 验证：cli_regressions.rs:369](crates/qi_cli/tests/cli_regressions.rs#L369)；[三组可执行例子](verification/for-semantics/README.md) |
| String 与运算符 | `String +` / `==` 保留共享标准库调用；A0 增加 String `!=` 和 Bool `==` / `!=`，按位置生成内部辅助函数；混合类型及 String/Bool 排序拒绝 | [字符串降级：sema.rs:833](crates/qi_frontend/src/sema.rs#L833)；[运算路径与计费](OPERATOR_LOWERING.md)；[Unicode 拼接与相等类型测试：regressions.rs:130](crates/qi_frontend/tests/regressions.rs#L130) |
| 词法文字范围 | 字符串复制 UTF-8 字符，支持 `\"`、`\\`、`\n`、`\t` 转义；标识符扫描目前只接纳 ASCII 字母、数字与下划线，中文字符串可用不意味着中文标识符可用 | [源码观察：lexer.rs:301](crates/qi_frontend/src/lexer.rs#L301)、[标识符规则：lexer.rs:359](crates/qi_frontend/src/lexer.rs#L359)；[中文标识符错误定位测试：regressions.rs:206](crates/qi_frontend/tests/regressions.rs#L206) |
| 诊断收集 | 公开 `analyze` 先收集各文件的词法/语法诊断，再进入语义分析；语义阶段目前报告首个错误，诊断带 SourceId/Span 以供定位 | [入口说明与实现：lib.rs:36](crates/qi_frontend/src/lib.rs#L36)；[多文件诊断与 UTF-8 定位测试：regressions.rs:206](crates/qi_frontend/tests/regressions.rs#L206) |
| CLI 命令和退出码 | `new`、`check`、`run [--bounded]`，另有 help/version；成功 0、usage 2、其余错误 1；`new` 创建清单与模板且已有目标报 `QI0003`，保留原文件 | [退出码：main.rs:46](crates/qi_cli/src/main.rs#L46)；[命令分发：main.rs:89](crates/qi_cli/src/main.rs#L89)；[逐字节不覆盖测试：cli_regressions.rs:221](crates/qi_cli/tests/cli_regressions.rs#L221) |
| check 与 run | `check` 仅作分析；`run` 降级后调用普通 VM，`run --bounded` 用固定限额。静态检查不执行 `assert(false)`，失败运行均不打印已缓冲的程序 stdout | [main.rs:278](crates/qi_cli/src/main.rs#L278)；[CLI 区分测试：cli_regressions.rs:305](crates/qi_cli/tests/cli_regressions.rs#L305) |
| 预导入与运行期边界 | 能力经共享预导入接入；普通运行保留 Debug 错误文本，受限模式使用 code/span 渲染可得位置。文案不逐字固定，没有新增 JSON 接口 | [预导入声明：README:101](README.md#L101)；[AST 边界：ast.rs:5](crates/qi_frontend/src/ast.rs#L5)；[实际错误呈现：main.rs:289](crates/qi_cli/src/main.rs#L289) |

### 需要单独校核的细节

- `for` 的源码把终点表达式保留在循环条件中，没有先保存成独立的固定终点槽（[sema.rs:674](crates/qi_frontend/src/sema.rs#L674)、[sema.rs:694](crates/qi_frontend/src/sema.rs#L694)）。[D05 例子](verification/for-semantics/README.md) 和 7 项 CLI 回归证实终点重复求值、终点副作用重复发生及循环变量可赋值；用户现已明确选择保留，见第 7 节。
- 现有返回路径检查只识别 `return expr`、两侧均返回的 `if/else`，以及满足特定条件的 `while true`（[sema.rs:1174](crates/qi_frontend/src/sema.rs#L1174)）。恢复规格时应写清当前限制，不能写成任意代码的完备终止/返回证明。
- 参数声明要求源类型名，而 `Unit` 不在可写类型名列表（[parser.rs:189](crates/qi_frontend/src/parser.rs#L189)）。内部 Unit、用户可写 `-> Unit`、裸 return、`let` 绑定 Unit 是不同问题，不能共用一句“支持 Unit”概括。

## 3. 已落地事实、历史规划和验收边界

| 材料中的内容 | 当前可作的判断 | 依据 |
| --- | --- | --- |
| `new -> check -> run` 与共享 Typed IR/VM | 当前链路已实现，并有 demo 和 CLI 回归执行证据 | [run 实现：main.rs:289](crates/qi_cli/src/main.rs#L289)；[创建后检查运行测试：cli_regressions.rs:200](crates/qi_cli/tests/cli_regressions.rs#L200) |
| 字节码 v10 | 当前 CLI 的版本文字仍声明 v10；历史补记称 bounded API 没有改变 v10/opcodes。本轮资料整理未逐项复核兄弟工程的格式常量，不扩展为永久格式兼容承诺 | [版本输出：main.rs:94](crates/qi_cli/src/main.rs#L94)；[历史补记：CODEX_CONTEXT:120](CODEX_CONTEXT.txt#L120) |
| 控制台和桌面五子棋 | 桌面启动编译 `game.qi` 并保留 SourceMap；单 worker 用受限 VM 调用规则，完整候选状态一次提交 | [规则编译：engine.rs:153](crates/qi_gomoku_app/src/engine.rs#L153)；[受限调用：engine.rs:196](crates/qi_gomoku_app/src/engine.rs#L196)；[候选动作：engine.rs:224](crates/qi_gomoku_app/src/engine.rs#L224) |
| 桌面胜局提示 | 更新窗口内状态标题“X（黑）获胜！”等；没有独立胜局弹窗 | [状态标题：main.rs:353](crates/qi_gomoku_app/src/main.rs#L353)；[UI：main.rs:243](crates/qi_gomoku_app/src/main.rs#L243) |
| GUI 验证通过 | 128 的 DX12 交互保留；141 根 release 默认后端启动/中心黑子/关闭 exit 0，真实压力 20 取消、40 重开输入、8 关闭（4 pending）通过。覆盖受控 worker 暂停与 HWND/像素校验，不证明无限调度/跨平台稳定；旧 78144 原因未明 | [128 GUI](verification/2026-11-12/gomoku-bounded/result.json)、[141 默认后端](verification/releases/20261112T093554Z-6e6a2907/window-evidence/default-result.json)、[141 压力](verification/releases/20261112T093554Z-6e6a2907/window-stress-23259601/result.json)及检查报告第 24 节 |
| P3b DataCore：struct/enum/match、字节码 v11、JSON parser 灯塔 | 是历史“下一步”方案；当前 README 明示没有 struct/enum/match，不能写入已实现语言面，更不能据此直接开展实现 | [历史路线：CODEX_CONTEXT:9](CODEX_CONTEXT.txt#L9)、[下一步细案：CODEX_CONTEXT:109](CODEX_CONTEXT.txt#L109)；[当前限制：README:142](README.md#L142) |
| P4 集合/堆、P5 FFI、P6 工具链、P7 AI/移动端 | 仅保留为历史路线候选；没有当前交付证据或本轮实现授权 | [历史阶梯：CODEX_CONTEXT:9](CODEX_CONTEXT.txt#L9)；[未提供的命令：README:143](README.md#L143)、[平台边界：README:145](README.md#L145) |
| ExecutionLimits / CancellationToken / bounded VM API | CLI 显式受限模式与桌面后台调用均已接入；普通 CLI `run` 保持。桌面采用共用动作期限/token，不构成 OS 沙箱或强制抢占 | [历史说明：CODEX_CONTEXT:115](CODEX_CONTEXT.txt#L115)；[CLI：main.rs:289](crates/qi_cli/src/main.rs#L289)；[桌面受限调用：engine.rs:196](crates/qi_gomoku_app/src/engine.rs#L196) |

原“13 套测试”是共享工程历史记载。A0 时实测为 Qi 24 个前端 + 33 个 CLI，共 57 个；版本 128 增加桌面回归，其验收状态见第 11 节。共享 lyi 的 49 个沿用此前结果，本轮未重跑。不能把套数、阶段数、独立探针或 GUI 操作数混为一个指标。历史计数见 [CHECK_REPORT:159](CHECK_REPORT.md#L159)，版本 128 验证见检查报告第 23 节，版本 141 独立交付见第 24 节。

## 4. 原始决策问题与影响

以下保留原始问题，便于追溯。**D01–D06、禁止遮蔽与 D07 首版已确认**；D07 后续策略和 D08–D09 仍有未决项。原问题中的其他备选方向没有自动成为需求。

| 编号 | 需要确认的问题 | 为什么现在不能直接恢复为定论 | 确认后的影响 |
| --- | --- | --- | --- |
| **D01 恢复目标** | 首份恢复后的 `SPEC.md` 是否只固化当前 v0.3 行为，并把历史未来路线放入附录？若希望恢复丢失原规范，是否还有原文件、会话或其他已确认资料可作为优先依据？ | 当前只有重建记载，缺少原规格本体；“忠实重建”的历史说明不能填补缺失原文 | 决定规格版本、事实基线和哪些历史条款仍需逐项核对 |
| **D02 绑定与作用域** | `let` 是否正式定义为“类型固定、值可再次赋值”的局部绑定？还是恢复“不可变 let”并另设可变声明？参数不可变、活动作用域禁止遮蔽的现状是否一并固化？ | README/AST 注释称 let 不可变，实现和测试明确允许赋值；更改哪一侧属于语言设计决策 | 影响现有 demo/五子棋兼容性、赋值与循环语义、关键字和迁移需求 |
| **D03 Unit 与返回** | 是否保留 Unit 仅由无值函数隐式产生、自然落出结束、裸 return 报错的现状？是否需要可写 `Unit` 类型和提前返回语法？ | parser 的 Unit-return 注释与 sema 的拒绝行为不同层次；共享 IR 限制是当前原因，不能自动当作永久设计 | 影响函数签名、提前退出、路径检查，以及所需共享 IR/VM 能力 |
| **D04 诊断兼容范围** | 越界 Int 的 `QI3001`/`QI3002` 分阶段分类是否稳定保留？稳定契约只覆盖错误码与源位置，还是也覆盖错误文本、排序和运行期呈现格式？ | 当前回归已固定部分分类；CLI 对运行错误输出 Debug 表示，说明文字与具体呈现保证不同 | 决定错误码表、脚本/编辑器集成接口，以及今后更改诊断是否需兼容处理 |
| **D05 for 精确语义** | 是否固定递增半开区间？是否把现有“终点每次检查求值、循环变量可赋值”固化为正式语义，还是另行设计为终点只求值一次或限制变量赋值？ | 当前行为已由 7 项新增回归和 3 个例子验证，但实现现状不自动等于长期设计确认 | 影响带副作用程序的结果、迭代次数、兼容性及后续验收用例 |
| **D06 项目与模块** | `qi.toml` 是否需要实际解析并校验字段？是否固定只加载顶层 `.qi`、跨文件全局函数命名，还是计划引入递归目录/模块命名空间？ | 当前存在性检查与“清单”一词容易被理解为有配置语义；模块结构尚未写成规格 | 决定项目布局、清单 schema、文件发现顺序、名称解析与兼容范围 |
| **D07 执行与共享兼容** | 交互 CLI 是否继续使用无默认指令预算的普通 VM API？自动化/嵌入是否另设受限执行契约？Qi 与共享字节码版本如何声明、锁定与迁移？ | 其他宿主的 bounded API 已被历史记录，但 Qi 当前没有采用；“共享层升级自动受益”未定义版本兼容责任 | 影响死循环处理、取消/输入限制、宿主接口、发布依赖与字节码兼容策略 |
| **D08 当前运算边界** | 规格是否先明确保留现有 String `+`/`==` 与 Int 运算集合？字符串 `!=`、Bool 相等/否定、Unicode 标识符等缺口，哪些仅列未来候选、哪些需要单独立项？ | 当前实现限制能查到，但不能从“通用语言”的目标自动补出新语义，也不能因已有 token 就推断类型支持 | 避免规格超出 VM/前端实际能力，决定后续语言扩展范围与测试矩阵 |
| **D09 历史路线是否继续** | P3b 的 struct/enum/match、v11 操作码方案和 JSON parser 灯塔是否仍是下一步？其后 P4–P7 顺序是否继续沿用？ | 可用材料明确称其为历史规划，缺少本轮重新确认的范围、接口和验收条件 | 只在确认后形成新的需求/架构/交付计划；不会因恢复资料而自动启动实现 |

对桌面程序，“状态栏还是独立弹窗”、默认图形后端异常、其他胜负方向的测试可另设应用验收项，不必混入核心语言语义决策。本轮截图仅作为语言运行案例证据保留。

## 5. 恢复后的 SPEC 建议结构

| 建议章节 | 当前已有足够材料起草的描述 | 必须确认或补证的部分 |
| --- | --- | --- |
| 版本、身份、适用范围与术语 | Qi/lyi 职责、当前 Windows 证据、明确未实现能力 | D01；发布支持范围与兼容承诺 |
| 词法与表达式 | 当前标识符/字符串/Int 规则、换行与运算优先级入口 | D04、D08；各项边界的完整语法/诊断例子 |
| 类型、绑定、作用域与函数 | 三个源码类型、参数、跨文件函数、返回推断与递归限制 | D02、D03 与禁止遮蔽已确认；扩展 Unit 方案另议 |
| 控制流 | if/else、while、break/continue、D05 已确认的 for 行为及相关用例 | 新语义另行立项，不改变已有 D05 契约 |
| 项目、CLI 与诊断 | 已实现命令、退出码、排序装载、禁止覆盖、SourceMap 定位 | D04、D06 已确认；清单解析与模块不在本阶段范围 |
| 共享 IR、运行期与嵌入 | 当前调用链及普通、受限 VM API，CLI 与桌面的已采纳限额和取消边界 | D07；实际共享升级、长期版本支持与 CLI 后续取消入口 |
| 验收证据与已知边界 | 分轮次 Qi 回归与此前 49 个共享测试的时点和覆盖，demo、for 例子、桌面受限测试与实际窗口证据 | 未覆盖行为的验收用例；跨平台与发布二进制证据 |
| 历史设计附录与未来路线 | 有出处的 P3b、v11、P4–P7 记载 | D09；重新确认后才进入正式计划 |

D01–D06、禁止遮蔽、D07 CLI 与桌面接入、A0、C0 契约和 C1 九项设计已处理。[SPEC.md](SPEC.md) 区分“当前行为”“已确认但未实现”和“待登记”；C1 的号码/资源/API 迁移登记、实际共享实施、C2/C3、长期版本支持及 CLI 后续取消入口继续单列范围。

## 6. 已确认决定与剩余问题

用户已澄清当前按本地项目开发。因此，本机持续验证不依赖云端仓库，远程 CI 和远程合并保护不再作为当前交付条件；已有云端工作流仅作可选参考。这是项目工作流范围的调整，没有替用户决定语言语义。

用户通过明确选项依次确认 D01–D04（66）、D05–D06（80）、B/禁止遮蔽及分析（93）、A0/C0（**104**）、C1 设计及工具（**115**）、桌面接入/决策单/快照方案/CI（**128**），最新 **141** 采纳 C1 九项设计，要求共享实施计划并另行执行 preview、窗口调查/压力和 release 备份更新。见 [REQUIREMENTS.md](REQUIREMENTS.md)、[REQUIREMENTS_STATE.json](REQUIREMENTS_STATE.json) 和[变更记录](REQUIREMENTS_CHANGELOG.md)。本轮 C1 是文档与计划，不实施共享源码或 C2/C3。

| 决策 | 当前状态 | 规格处理 |
| --- | --- | --- |
| D01 恢复目标 | **已确认**：先按当前 v0.3 恢复规格，历史未来路线放附录 | 不声称逐字恢复遗失原文，不启动历史规划 |
| D02 绑定与作用域 | **已确认**：let 类型固定可赋值、参数不可变，禁止遮蔽活动绑定 | 原 `QI4104` 规则保持；C0 模式绑定只读与作用域规则已确认但未实现 |
| D03 Unit 与返回 | **已确认**：保留当前 Unit 与 return 限制，暂不扩展语法 | Unit 不可写进类型标注或绑定；无值函数自然结束，裸 return 仍报错 |
| D04 诊断兼容范围 | **已确认**：稳定错误码和源位置，文案不承诺逐字兼容 | 保留已覆盖的 Int 越界分类；不新增诊断排序、全量错误收集或运行期 Debug 格式承诺 |
| D05 for 精确语义 | **已确认**：递增半开区间，起点一次，终点每次检查求值，循环变量可赋值，continue 递增一次 | 既有 7 项回归和 3 个例子作为契约验收依据，保持内层 continue 不误增外层 |
| D06 项目与模块 | **本阶段已确认**：保留顶层源文件加载与 qi.toml 存在性检查，暂不引入模块系统 | 不解析清单，不增加递归加载；跨文件全局命名仍描述现状，不额外确认未来模块设计 |
| D07 执行与共享兼容 | **B 与桌面后台受限执行已实现；本地验证工具已交付** | 桌面固定限额已采纳；实际依赖升级仍需选择，本地快照仅方案 |
| D08 当前运算边界 | **A0 实施已确认** | 补齐 String 不等与 Bool 比较；不开放逻辑否定、短路运算或 Unicode 标识符 |
| D09 历史路线是否继续 | **C0 八项及 C1 九项设计已确认，DataCore 未实施** | 正式协议号、资源数字、API 差异先登记；共享切片、C2/C3 及 P4–P7 实际实施另列范围 |

版本 104 按 A0 扩展比较并采纳 C0，115 追加 C1 设计与工具，128 实施桌面及 CI，141 采纳 C1 设计并交共享实施计划；均未实施 DataCore 或授权本轮共享工程编辑。第 7–11 节保留各轮快照，当前状态见第 12 节。

## 7. D05、D06 的后续确认及分析范围（版本 80 快照）

本轮四条选项中，前两条是明确的设计决定；后两条是比较和整理任务。用户回复 `1.2.3.4` 的含义分别为：

1. 固定递增半开 for，终点每次检查求值，循环变量可赋值，针对该 for 的 continue 递增一次。起点一次、嵌套循环隔离和 break 不递增沿用既有规则。
2. 本阶段保留顶层源文件加载和 qi.toml 存在性检查，暂不引入模块系统；本轮不增加清单解析。
3. 分析 D07 普通与受限执行对本地项目的影响，暂不修改实现；没有确认默认预算或取消策略。
4. 整理 D08 运算扩展与 D09 历史路线，给出下一阶段范围供选择；没有确认某个功能包或启动历史规划。

比较与验收候选见 [DECISION_OPTIONS.md](DECISION_OPTIONS.md)。本轮只读核对共享 API 和源码，沿用前轮 35 项 Qi、此前 49 项共享测试的实测记录，未重复运行 Cargo；新方案的验收项是未来交付条件，不是本轮已通过的测试。

## 8. B 实施、禁止遮蔽确认及 A/C0 分析（版本 93 快照）

用户最新 `1.2.3.4` 选择四项：采用 B 首版并实现/测试；验证 A 的降级路径且暂不实现；提出 C0 推荐契约和例子且暂不改语言；确认禁止遮蔽活动绑定。最新需求确认版本为 **93**。

- **已交付 B：**`qi run --bounded` 在编译与降级后新建固定限额和 token；100,000 指令、1,000 ms 期限，VM stdout 缓冲与单字符串各 65,536 UTF-8 字节；拒绝 stdin，失败退出 1 且不打印运行缓冲，使用共享错误码和可得源位置。
- **兼容边界：**普通 `run` 的交互输入、Debug 运行错误及成功输出包装保持；受限成功输出也保留末尾额外换行，该包装换行不计入 VM 缓冲。没有 GUI、可调限额、OS 取消桥接或格式变化。
- **D02 补充已确认：**活动作用域内禁止同名绑定和内层遮蔽，现有 `QI4104` 拒绝规则不变。新 DataCore 的模式绑定细则仍属于 C0 建议。
- **A 分析已交付：**[OPERATOR_LOWERING.md](OPERATOR_LOWERING.md) 给出真实现有字节码可执行配方、兼容边界及共享改动取舍；不是 String 不等或 Bool 比较已进入 Qi 的证明。
- **C0 提案已交付：**[DATACORE_C0.md](DATACORE_C0.md) 提供字段、变体、match、递归类型、相等及格式迁移建议；全部新语法仍未实现，C1–C3 没有自动实施授权。

本轮真实本地回归为 **20 个前端 + 25 个 CLI = 45 项通过**，全工作区全目标构建通过，demo 的 bounded 运行输出与预期一致。独立运算探针另计，不混入 Rust 回归数；共享 49 项与 GUI 证据沿用此前时点。本轮没有修改共享源码、Cargo 清单、锁文件或根目录已分发可执行文件。完整日志和覆盖见检查报告第 20 节。
## 9. A0 实施、C0 采纳与两份本地方案（版本 104）

用户再次以 `1.2.3.4` 选定前条四项原文，需求确认门禁记录为 **104**：

1. 采用 A0，实现 String 不等及 Bool 相等/不等；按源码运算位置生成内部辅助函数，共享源码保持。
2. 采纳 C0-01 至 C0-08 全部推荐契约，更新 SPEC；不实施 DataCore 新语法或分配新协议号。
3. 交付 [桌面受限执行方案](DESKTOP_BOUNDED_PLAN.md)，明确动作预算、deadline、取消、候选状态提交与验收；没有改 GUI。
4. 制定 [共享版本兼容规则](SHARED_COMPATIBILITY.md)，区分内部字节码与磁盘 envelope，明确 path 依赖的源码身份、升级验证与读写能力边界；没有升级依赖。

A0 已实现，源函数 ID/入口/模块成员前缀与 check 源函数数保持。严格位置回归发现原函数调用 span 多包含后一 token，已精确修复为实际右括号；未改语法或放宽断言。新增四项前端、八项 CLI 后，本地 **24 + 33 = 57 项全通过**，全目标构建通过；新增三种比较的真实 CLI check、普通 run、bounded run 通过，输出一致。

[C0 契约稿](DATACORE_C0.md)现为已确认但未实现的未来规范，不能据此编译 struct/enum/match。桌面预算数值/后台接入仍是方案建议，具体新 envelope/opcode、C1–C3 与实际共享升级仍须另行选定。旧 49 项共享测试和 GUI 证据保留原时点，本轮没有复跑。日志与保留范围见检查报告第 21 节。

## 10. C1 详细设计与本地验证工具（版本 115）

用户最新 `1.2.3.4` 选择 C1 详细设计、实际消费源指纹、v10 黄金样本和桌面规则指令测量，需求确认版本为 **115**。C0 的八项契约仍是版本 104 的采纳；115 没有确认 C1 具体表示、编码、版本号、opcode 或资源限额，也没有授权 DataCore/GUI/共享源码实现。

- [C1 详细设计](DATACORE_C1_DESIGN.md)交付类型、值、验证器与编码候选，状态仍为提案；其中的示例和候选算法不作为已运行代码。
- [输入指纹](verification/shared-inputs/README.md)初次建立 38 文件基线（共享 20、Qi producer 18），14 项隔离自测通过；既存基线不由 verify 刷新，前后输入漂移使结果失效。源码 hash 记录身份，不是不可变快照，也不独自证明 rlib 对应当前源码。
- [v10 黄金验证](verification/artifact-v10/README.md)通过 6 套当前 A0 producer 固定样本与 8 项隔离负例，源码、依赖 rlib 和产物分别核对。样本不是旧编译器遗留黄金文件；当前没有 reader，未验证磁盘解码或跨版本互操作。
- [桌面规则测量](verification/gomoku-budget/README.md)对 1,650 案例核对返回值、最小成功预算 N 和 N−1 失败。样本最高指令数为 cell_empty 6、place 5、won 1,203、next_player 6、initial_board 1,144；不是全局最坏上界，也没有更新 GUI 预算。

上一轮 **24 + 33 = 57 项 Cargo 回归**和全目标构建继续作为产品生产者证据，本轮未重跑 Cargo，不与工具样本或脚本负例相加。共享 49 项和 GUI 证据继续保留原时点。共享源码、GUI、产品清单、锁文件及已分发 exe 保持；最终核验与日志见检查报告第 22 节。

## 11. 桌面受限接入、决策单与本地验收整合（版本 128）

用户以 `1.2.3.4` 确认本轮四项：实施桌面受限后台执行、整理 C1 九项决策单、制定本地快照方案、将指纹与黄金验证接入本地 CI。后两份方案没有变成 C1 采纳或实际复制、恢复操作。

- 桌面采用单 worker、有界通道和非阻塞 UI 回执；阶段预算 `cell_empty/place/won/next_player` 为 5,000/5,000/85,000/5,000，`initial_board` 为 10,000。接受动作起共用 100 ms 绝对 deadline 和新 token，字符串上限 4,096 UTF-8 字节、输出缓冲 0 字节，输入读取前拒绝。
- 返回类型、棋盘和完整候选逐阶段校验，整个 `board/player/winner/moves/last_move` 一次提交。失败、取消、超期和迟到结果保留原状态；处理中禁止落子，允许重开、取消、关闭，快速重开不累积任务。UI 提交前再次检查控制值；真实 VM code/span 配合编译 SourceMap 定位，宿主错误不虚构共享错误码。
- 首候选桌面 17 项、整合 24 + 33 + 17 = 74 项及 6 套黄金通过的记录保留。真实 DX12 冷启动发现首帧呈现消耗动作期限，已改为先完成安全占位帧，再在下一实际 UI 帧接受初始化，期限仍为 100 ms；补 2 项启动回归后，最终 **24 + 33 + 19 = 76 项通过**，6 套固定黄金通过，全工作区全目标构建通过且无 warnings。
- 首候选显式新建 `baseline-desktop.json`，最终另存 [baseline-desktop-verified.json](verification/shared-inputs/baseline-desktop-verified.json)，均为 40 文件（共享 20、Qi 20），不覆盖旧 38 文件基线或首候选。最终 CI 前后 full 指纹一致：`54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`；共享指纹仍为 `F127F373B6937AC2A9A6C58F93BF9ED26B435F529335E2599EFF8D6AA817B595`。37 个非 GUI 受保护输入逐项保持；本轮仅 GUI 宿主及新增模块、测试改变，固定黄金及 producer 记录保持。
- 本机 DX12 已实测启动无期限报错、交替落子、占位拒绝、横向黑五连、终局拒绝、重开后中心黑子与白方回合，末次自有窗口正常关闭。[GUI result.json](verification/2026-11-12/gomoku-bounded/result.json)与同目录 4 份 690×870 客户区原始截图保存。一轮窗口曾在重开前消失原因未明，重开使用新窗口补验；不宣称窗口稳定性、GUI 取消竞态压力或跨平台已验，取消等边界由 19 项自动测试覆盖。
- [DATACORE_C1_DECISIONS.md](DATACORE_C1_DECISIONS.md)中的九项推荐仍待确认；[LOCAL_SNAPSHOT_PLAN.md](LOCAL_SNAPSHOT_PLAN.md)只是方案，尚未复制或恢复。新版开发程序为 `target/debug/qi_gomoku.exe`，根目录 `五子棋.exe` 保持此前分发版本。

最终 CI 日志 `target/verification/desktop-ci-final.log`，最终构建日志 `target/verification/desktop-build-final.log`，黄金结果为 `target/verification/artifact-v10/run-20261112T090738574Z-8d44dfb251e94324ac2e656d84f26481/result.json`；完整证据与边界见检查报告第 23 节。首候选测试日志 `target/verification/desktop-tests-first.log`、`target/verification/desktop-ci.log` 与首帧失败截图均保留，不与修复后的最终验收混用。

## 12. C1 九项设计采纳与共享实施计划（版本 141）

用户本轮四项选择经需求门禁确认为 **141**。[C1 决策单](DATACORE_C1_DECISIONS.md)九项推荐均升级为已采纳设计，逐项注明已选部分与登记待办，不再笼统称 C1 全部待确认。

- 已选 opaque ID/名义 schema、私有不可变 Arc 值与受检工厂、同 schema 宿主 trait/跨 schema 拒绝、structured Match 与有类型临时槽及成本、有限标签/来源证明和保守拒绝、不可变 prepare-once 凭据及旧入口适配、v10 decoder/保守恢复、完整四段布局、先登记流程、显式资源政策和分类诊断。
- 未登记的是 envelope/内部模型/opcode/tag/错误码的具体映射、全部资源数字/计量系数/默认 profile、精确字节码接受集合和实际 API/消费者迁移差异。11/2/52–56 与设计中的资源数值仍为候选，不等于已占号或可直接编码。
- 新增 [C1 共享实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)：先 C1-REG 单独登记，再按 schema、值/API、HIR/降级、verifier/VM、codec/legacy、消费者验收的依赖分片；资源检查贯穿，列明 owner、迁移与接受/拒绝矩阵。计划没有修改共享源码、C2 parser 或 C3 灯塔，所有 C1 示例/测试仍待未来实现验证。
- 同轮本机 release 构建 25.40 秒、无 warnings，根程序已更新为 14,712,832 字节、SHA-256 `F3F5E6EB546AECC5162AB8C301AB687001E422A2BC9B46094AC9A5A5B63754F1`。旧程序备份 [五子棋.previous.exe](verification/releases/20261112T093554Z-6e6a2907/五子棋.previous.exe) 为 14,603,776 字节、SHA-256 `0AC6C4701126C6103B50C1437DF66D2F4B1BBB712AB9BA3D3C8EE32F25B7E0A8`；[delivery.json](verification/releases/20261112T093554Z-6e6a2907/delivery.json)核对备份/root/release，不代表远程发布。
- [默认后端](verification/releases/20261112T093554Z-6e6a2907/window-evidence/default-result.json)已通过启动、中心黑子和正常 close exit 0；[真实窗口压力](verification/releases/20261112T093554Z-6e6a2907/window-stress-23259601/result.json)通过 **20/20 取消、40 个重开输入、8/8 关闭**（4 次看到 pending 后关闭），全 exit 0、0 提前退出。取消只暂停命名 VM worker 并始终恢复，实际 HWND 输入后核对错误文字区域与 81 格空盘像素；不扩大为任意调度/跨平台保证。旧启动方式 debug PID 43248 跨工具约 11 分钟存活后主动关闭；78144 缺退出码，不能定根因或标修复，GUI 源码未改。
- 最后一次[功能补验](verification/releases/20261112T093554Z-6e6a2907/window-stress-4164d938/result.json)逐步核对首行 5 黑和次行 4 白，0 重试，黑胜、终局空格拒绝、胜局重开 81 格空盘均通过，两个窗口 close exit 0。补验不混入主压力计数。
- [真实 preview 摘要](target/verification/real-snapshot-preview-summary.json)为退出 0、stable=true：安全工作树候选 425（138 Qi、287 共享），安全 index 版本 42（18 Qi、24 共享），18 个缺口；index 字节未变，源码/index payload 和 restore 均 false。保守 token/API key 键名命中排除 9 路径不代表 9 份真实凭据，缺口没有清理；工具 29/29 隔离自测另计，使用方法见 [preview README](verification/snapshot-preview/README.md)。
- 本轮未重跑旧 **76 项 Rust/6 套黄金**，沿用版本 128；没有 GUI 源码变化或新基线，40 输入 full 指纹仍为 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`。版本 104/115/128 和原始日志保持原时点，141 的 release/压力/preview 独立证据见检查报告第 24 节。
