# D07–D09 执行方式与下一阶段范围

整理日期：2026-11-12。状态：**B、A0 与桌面后台受限执行已交付；C0 八项契约和 C1 九项设计决定已采纳，DataCore 未实施**。本地源指纹、v10 黄金验证和规则测量已建立；C1 本轮只更新文档，共享 lyi 源码保持不变。

用户先前于版本 **104** 选择 A0/C0，**115** 选择 C1 设计与验证工具，**128** 选择桌面接入、决策单、快照方案和 CI 整合。最新 **141** 采纳 C1 九项设计并交共享实施计划，另行完成记录内 preview、窗口压力和本机 release 备份更新；执行证据见第 8 节，不能用设计采纳替代。见 [SPEC.md](SPEC.md)、[决策记录](SPEC_RECOVERY.md) 与 [需求账本](REQUIREMENTS.md)。本轮 C1 未实施共享源码或 C2/C3，具体协议/资源数字和 API 差异须先登记。

## 1. 建议顺序与选择范围

原建议顺序 **B → A → C0** 已推进到 A0 实施与 C0 契约采纳。A0 采用 Qi 内部逐位置辅助函数；A1 的共享 HIR 直接降级仍是未选备选。

| 候选 | 用户可见变化或交付物 | 当前需要选择什么 |
| --- | --- | --- |
| B / D07 | 普通交互运行保留，CLI 显式受限模式与桌面后台受限执行已实现 | 桌面限额已采纳；长期版本策略和实际依赖升级另议 |
| A / D08 | String `!=`、Bool `==` / `!=` 的 A0 实现 | [运算记录](OPERATOR_LOWERING.md)保存接线、来源与执行成本；共享源码不变 |
| C0 / D09 | struct / enum / match 与格式兼容的已确认契约 | [契约稿](DATACORE_C0.md)八项均已采纳，新语法仍未实现 |
| C1 / D09 | [共享表示设计](DATACORE_C1_DESIGN.md)、[九项决定](DATACORE_C1_DECISIONS.md)与[实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md) | 141 已采纳九项方向；具体号码/资源数字/API 差异先登记，不自动启动共享实现 |

版本 104 的 A0 产品接线已完成，115 交付 C1 设计与验证工具，128 实施桌面接入与验证整合，141 采纳 C1 设计并交实施计划；均不包括 C1–C3 的源码实现。本文不设工期、费用或发布日期。

## 2. D07：普通执行与受限执行

普通 Qi CLI 调用 `lyi_vm::run`，`run --bounded` 调用 `Vm::run_with_limits`；桌面单 worker 调用 `Vm::run_function_with_limits`。共享受限入口是 `Vm` 方法而非同名自由函数，复用相同执行器；本轮没有新增语法、opcode 或字节码格式。

| 比较项 | 普通执行 | 受限执行 |
| --- | --- | --- |
| 指令预算 | 无默认指令数预算 | 按实际执行的字节码指令累计，跨函数和循环共享 |
| 调用深度 | 默认最多 1,024 个调用帧 | 同样保留调用深度限制，并叠加资源限制 |
| 期限与取消 | 不传入 ExecutionLimits | 每条指令前检查取消、绝对 deadline、指令预算 |
| 输入 | `read_line` 读取进程 stdin | 读取前直接拒绝，报 `LYI5024`；没有允许 stdin 的配置开关 |
| 输出 | 收集到成功结果的 stdout，当前 CLI 执行结束后打印 | 同样缓冲输出，另检查累计 UTF-8 字节数 |
| 字符串 | 不使用 ExecutionLimits 的字符串上限 | 检查单字符串 UTF-8 字节数，包含参数、常量、生成值及 ResultInt::Err 的消息字符串 |
| 停止边界 | 无默认指令预算的循环可持续执行 | 协作式检查；单条指令内的处理不会被中途抢占 |

因此，普通模式不能笼统称为“完全无限制”，受限模式也不承诺操作系统沙箱、总内存配额或严格的进程墙钟超时。限制不覆盖源文件读取、前端分析或字节码降级。

依据：[共享执行入口](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L475)、[逐指令执行](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L613)、[输入处理](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L992)、[限制模型](../lianyi编程语言/crates/lyi_vm/src/control.rs#L1)、[Qi CLI 调用](crates/qi_cli/src/main.rs#L289)。

### 2.1 共享默认值与生命周期

下表是共享 API 已有默认值。首版 B 已明确采用同样的数值，但在 CLI 中显式设定，不依赖共享默认值今后保持不变。

| ExecutionLimits 字段 | 共享默认值 |
| --- | --- |
| `max_instructions` | 100,000 条指令 |
| `deadline` | 从构造对象时起 1 秒的绝对 Instant |
| `cancellation` | 新建、未取消的 token |
| `max_stdout_bytes` | 65,536 UTF-8 字节，println 的换行也计数 |
| `max_string_bytes` | 65,536 UTF-8 字节 |

一次顶层 `run*` 调用内累计指令，新一次调用重新计数；复用同一 limits 不会刷新 deadline。token 的克隆共享取消状态，取消后没有复位方法。每次新任务应明确生成或更新期限、分配取消 token，不能把对象复用等同于预算整体复用。依据：[control.rs](../lianyi编程语言/crates/lyi_vm/src/control.rs#L23)。

### 2.2 B：已交付的 CLI 显式受限模式

普通交互 `qi run` 保持现状，首版 `qi run --bounded` 已实现，用于不需要 stdin 的程序；控制台五子棋继续使用普通模式。下表保存已确认的首版范围。

| 范围 | 建议内容 |
| --- | --- |
| 包含 | 宿主调用已有受限 API；明确预算、deadline、输出/字符串限制与取消生命周期 |
| 诊断 | 显式使用 RuntimeError 的 `code()` / `span()`；首版候选退出约定见下表，错误文案不逐字固定 |
| 本切片排除 | GUI 接入、默认限制所有运行、清单字段或模块语法、云端、流式输出和 JSON 诊断接口 |
| 共享层影响 | 现有公开方法已具备接入能力，预计由 Qi 宿主适配；不要求共享实现或格式升级 |
| 兼容边界 | 普通 `run` / `check`、D05 for 规则和 D06 文件发现方式保持；具体共享版本支持策略仍待定 |

**B 的首版约定，已确认并实现：**

| 条目 | 已确认约定 |
| --- | --- |
| 命令与配置 | 增加 `qi run --bounded`；普通 `qi run` 兼容。除模式选择外，首版不增加可调限制参数或配置文件 |
| 指令数 | 每次执行 100,000 条实际字节码指令 |
| 期限 | 1,000 ms；编译完成后、每次执行开始前新建绝对 deadline，不复用此前执行的期限 |
| 大小 | VM stdout 缓冲累计与单字符串各 65,536 UTF-8 字节；CLI 保留原有额外末尾换行，该换行不计入缓冲 |
| 取消生命周期 | 每次执行新建未取消 token；首版不增加操作系统信号到 token 的取消桥接 |
| 输入 | 按现有受限 API 在读取 stdin 前拒绝 `read_line`，呈现 `LYI5024` |
| 成功 | 退出 0，stdout 与相同程序的普通运行保持一致 |
| 失败 | 退出 1，不向 stdout 打印失败运行中已累积的缓冲；将错误信息送至 stderr |
| 诊断 | 使用现有 `code()` / `span()` 呈现错误码和可获得的源位置；不承诺固定文案或新增 JSON 接口 |
| 首版排除 | GUI、编译阶段时限、操作系统沙箱、总内存配额、格式变更和新增操作系统信号取消能力 |

上述数值只作用于显式受限模式，普通运行不新增这些限额。deadline 按共享执行器逐指令检查，不构成严格的进程墙钟超时；编译、诊断文本与 CLI 包装换行不计入执行限额。

现有受限错误码可作为未来诊断依据：

| 代码 | 原因 |
| --- | --- |
| `LYI5021` | 指令预算耗尽 |
| `LYI5022` | 取消 |
| `LYI5023` | 到达 deadline |
| `LYI5024` | 拒绝能力，目前包括 stdin |
| `LYI5025` | 字符串或 stdout 大小超限 |

这些错误提供来源 span；受限模式现使用 code/span 渲染诊断，普通模式保留 Debug 文本。没有新增 JSON 接口或固定文案承诺。依据：[运行错误接口](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L251)。

B 的新增十项 CLI 回归已通过，覆盖有限程序两种模式结果一致、死循环按实际预算或 deadline 原因终止、保持 stdin 打开时仍及时拒绝读取、UTF-8 字节精确边界、跨文件运行诊断、失败输出抑制和普通运行兼容。每次执行的 deadline/token 在编译后重新建立；共享取消/期限测试不冒充本轮新 CLI 测试，首版没有取消触发入口。

### 2.3 桌面后台受限执行：版本 128 已采纳并实现

GUI 使用一个 worker 和有界通道，UI 非阻塞轮询回执。落子阶段依次检查 `cell_empty`、`place`、`won`、必要时 `next_player`；单次调用预算分别为 **5,000 / 5,000 / 85,000 / 5,000**，初始化 `initial_board` 为 **10,000**。每个动作接受时新建 **100 ms 绝对 deadline** 与未取消 token，所有阶段及 UI 提交前共用并检查，不按阶段刷新；单字符串最多 **4,096 UTF-8 字节**，VM 输出缓冲 **0 字节**，输入读取前拒绝。

启动编译保留 SourceMap，先完成安全占位帧，下一实际 UI 帧才接受自动初始化，同帧重复 pass 不触发；待接受期间禁止落子，明确重开/取消会撤销自动计划。各阶段严格校验返回类型和棋盘变化，完整候选 `board/player/winner/moves/last_move` 一次提交；失败、取消、超期与过期回执均保持最后已提交状态。处理中禁止落子，允许取消、重开与关闭；快速重开合并最新待派发动作，旧 token 取消，代次、状态版本、序号拒绝迟到结果，关闭不等待 worker。真实 VM 错误使用自身 code/span，宿主契约错误不虚构共享错误码。依据：[规则编译](crates/qi_gomoku_app/src/engine.rs#L153)、[受限调用](crates/qi_gomoku_app/src/engine.rs#L196)、[候选动作](crates/qi_gomoku_app/src/engine.rs#L224)、[回执轮询](crates/qi_gomoku_app/src/engine.rs#L586)、[UI](crates/qi_gomoku_app/src/main.rs#L243)。

### 2.4 版本术语

当前共享 **artifact envelope 为 10**，内部 **BYTECODE_VERSION 为 1**，两者含义不同。受限执行复用当前格式，不代表承诺任意未来共享升级兼容。长期支持、锁定和迁移责任仍是 D07 未决部分。依据：[封装版本](../lianyi编程语言/crates/lyi_build/src/lib.rs#L23)、[内部版本](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L13)。

## 3. D08：A0 补齐相等运算

建议将 `String != String`、`Bool == Bool`、`Bool != Bool` 作为独立切片，结果均为 Bool。字符串沿用已有精确内容相等规则，布尔值采用完整真值表；保留现有优先级和左右求值顺序。

本切片不捆绑一元 `!`、`&&`、`||`、`%`、隐式类型转换、Unicode 标识符或新类型。Unicode 标识符可单独讨论词法、诊断列与命名兼容，不作为这次运算补齐的前提。

### 3.1 共享层影响

实施前 Qi 只为 String `==` 特殊降级，其余二元路径要求 Int。共享 HIR 的 Equal / NotEqual 仍要求 Int，一元运算仍只有 Int Negate；本轮没有放开共享运算类型。

用户选择的 **A0** 已由 Qi 追加逐运算位置的 TypedFunction，复用现有 HIR/降级器，共享源码零改动。Bool 不等为 eq 后 not，String 不等为 StringEquals 后 not。**A1** 增加 BoolNot/BoolEqual 两个 HIR 运算的路径没有实施。两者无需新增 opcode 的局部证据保留，完整产物互操作没有因 A0 回归而自动通过。

本次已采用按位置生成 helper 的来源策略，源函数 ID/模块成员前缀与 `check` 源函数数保持。代价是额外指令和一层峰值调用帧；源码不可引用不等于宿主反射不可见。完整证据与取舍见 [OPERATOR_LOWERING.md](OPERATOR_LOWERING.md)。

依据：[Qi 字符串相等](crates/qi_frontend/src/sema.rs#L848)、[共享运算类型](../lianyi编程语言/crates/lyi_hir/src/lib.rs#L298)、[降级约束](../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L866)、[Int 比较执行](../lianyi编程语言/crates/lyi_vm/src/vm.rs#L754)。若选择 A1，须明确共享编辑边界；A0 保持共享源码不变。

### 3.2 建议验收矩阵

| 维度 | 验收要求 |
| --- | --- |
| String 不等 | 空串、中文、相同内容与不同内容均有正确结果 |
| Bool 比较 | `==`、`!=` 分别覆盖 true/false 的四种输入组合 |
| 类型与诊断 | 混合类型继续拒绝；现有诊断分类与源位置保持 |
| 求值 | 左右操作数按既有顺序各求值一次，包括带副作用的函数调用 |
| 优先级 | 不改变比较同级左结合及原有算术优先级 |
| 兼容 | A0 时 57 项通过；桌面首候选 74 项保留，修复后最终 76 项通过，D05、D06 保持 |

## 4. D09：候选 C，按阶段恢复 P3b

历史记录提出 struct / enum / match、v11 类型表与 `ConstructRecord` / `ConstructVariant` / `GetField` / `TypeTagTest` / `DecomposeVariant`，候选操作码为 52–56，灯塔是 Qi JSON parser。C0 确定字段、变体和 match 语义；[C1 设计](DATACORE_C1_DESIGN.md)的九项方向已于 141 采纳，历史及本文仍不分配候选号。依据：[历史 P3b 记录](CODEX_CONTEXT.txt#L108)。

| 阶段 | 建议交付范围 | 进入下一阶段前的验收 |
| --- | --- | --- |
| C0 契约 | 字段顺序与可变性、变体载荷、match 完备性及作用域、递归类型、相等语义、v10/v11 兼容 | 每项有明确选择、正反例及兼容规则；确认共享工程边界 |
| C1 共享表示 | 类型表、值与操作的编解码、校验和执行 | 格式兼容/拒绝矩阵；错误类型索引、字段、标签和载荷被拒绝 |
| C2 Qi 前端 | 构造、字段访问、匹配的解析、类型检查和降级 | 合法与非法源码、类型/名称诊断及执行结果；D05、D06 保持 |
| C3 限定 JSON 灯塔 | 先定义接受范围、结果表示和错误定位，再写真实 Qi 程序 | 明确的接受/拒绝输入集、结果与位置样例，以及选定的规模边界 |

C0 八项契约与 [C1 九项决定](DATACORE_C1_DECISIONS.md)已采纳：类型/值身份、structured Match/临时槽、保守标签证明、不可变 preparation、legacy 恢复、四段布局、先登记流程、显式资源方向及分类诊断。版本 128 尚未采纳九项属于历史时点，现由 141 更新。[实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)先登记正式号码、资源数字、精确接受集合和具体 API/消费者差异，再按依赖分片；本轮没有改共享源码，也不整包启动 C2/C3 或历史路线。

完整 JSON 的数组/对象表示、递归值及小数/指数数值表示均未选择。可以评估保留数值原文等候选，但不能仅凭 struct / enum / match 就承诺完整 JSON parser，也不能未经方案评估便断言必须先完成 P4。

P4 集合与堆、P5 FFI、P6 工具链、P7 AI 与移动端继续作为历史候选；本次没有确定其顺序或交付承诺。

## 5. 待选择条目与证据时点

| 决策 | 建议交给用户选择的具体条目 |
| --- | --- |
| D07 | B、桌面后台接入与固定限额已交付；实际共享升级、长期支持和 CLI 后续取消入口仍需独立选择 |
| D08 | A0 三种比较已选择；逻辑运算、Unicode 标识符与其他类型另列 |
| D09 | C0/C1 设计已采纳；正式协议/资源/API 先登记，共享切片、C2 前端与 C3 灯塔的实际改动范围分别列出 |

上一轮 A0 产品入口实测 **24 项前端 + 33 项 CLI = 57 项通过**并完成全目标构建；版本 128 首候选整合 CI **24 + 33 + 17 = 74 项通过**的记录保留。真实冷启动发现首帧问题后修复并补 2 项启动回归，最终实测 **24 + 33 + 19 = 76 项通过**，全工作区全目标构建通过且无 warnings，结果见检查报告第 23 节。桌面测试包括真实 VM 失败注入、动作竞态和启动状态。共享 [execution_limits.rs](../lianyi编程语言/crates/lyi_vm/tests/execution_limits.rs) 的九项与此前共享 49 项结果仍保留原时点。方案 A 的旧独立探针另见[运算记录](OPERATOR_LOWERING.md)，不计入 Qi 回归数；C0/C1 新语法或表示例子尚不可编译。

桌面已接入的预算与调度见 [DESKTOP_BOUNDED_PLAN.md](DESKTOP_BOUNDED_PLAN.md)，共享升级记录与验证规则见 [SHARED_COMPATIBILITY.md](SHARED_COMPATIBILITY.md)。实际依赖升级未执行；[本地快照方案](LOCAL_SNAPSHOT_PLAN.md)尚未复制或恢复。已有 D01–D06、禁止遮蔽、D07 首版、手动本地验证及相邻共享库布局继续有效。

## 6. 版本 115 的本地验证交付

| 交付 | 证据与边界 |
| --- | --- |
| [共享输入基线](verification/shared-inputs/README.md) | 38 文件：共享 20、Qi producer 18；14 项隔离自测。核验不刷新基线，指纹不等于不可变源码快照或 rlib 新鲜度证明 |
| [v10 黄金验证](verification/artifact-v10/README.md) | 6 套当前 producer 固定样本与 8 项隔离负例通过；不是旧编译器历史产物，没有 reader，不能声称文件读取或跨版本互操作通过 |
| [桌面规则测量](verification/gomoku-budget/README.md) | 1,650 案例分别验证 N 与 N−1；样本最高指令数 cell_empty 6、place 5、won 1,203、next_player 6、initial_board 1,144；不作为全局最坏上界或已采纳 GUI 限额 |
| [C1 详细设计](DATACORE_C1_DESIGN.md) | 类型/值/验证/编码方案供选择；不登记版本、opcode 或资源限额，不实施共享表示 |

独立验证数不混入 57 项 Cargo 回归。输入、rlib 与工具身份的最终核对及日志见检查报告第 22 节；本轮不改 GUI、共享源码、产品清单、锁文件或已分发 exe。

## 7. 版本 128 的桌面接入与本地 CI 整合

桌面 Rust 宿主获准修改并完成第 2.3 节接入；`game.qi`、前端、CLI、共享源码、产品清单、锁文件和根目录已分发 exe 保持。新开发程序为 `target/debug/qi_gomoku.exe`，没有替换 `五子棋.exe`。

旧 38 文件源基线、首候选 [baseline-desktop.json](verification/shared-inputs/baseline-desktop.json)与固定黄金记录均保留。最终显式另存 [baseline-desktop-verified.json](verification/shared-inputs/baseline-desktop-verified.json)，共 **40 文件（共享 20、Qi 20）**；37 个非 GUI 受保护输入逐项保持，只有 GUI `main.rs` 更新并新增 `engine.rs`、`engine/tests.rs`。最终整合 CI 实测 **76 项回归与 6 套黄金通过**，前后完整指纹一致，full SHA-256 为 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`，日志 `target/verification/desktop-ci-final.log`；首候选 74 项日志继续保存，工具样本独立计数。

最新开发程序的本机 DX12 实测覆盖启动无期限报错、黑白交替、占位拒绝、黑五连、终局保护、重开后中心黑子与白方回合，末次自有窗口正常关闭。[GUI 结果](verification/2026-11-12/gomoku-bounded/result.json)及 4 份客户区原始截图保存；一轮窗口曾在重开前消失，原因未明，重开使用新窗口补验。窗口稳定性、GUI 取消竞态压力和跨平台尚未验证；完整构建、日志与边界见检查报告第 23 节。

## 8. 版本 141 的 C1 设计采纳与独立桌面工作

C1 的九项取舍现为已采纳设计，具体 API 名仍是示意，reader/VerifiedProgram/聚合模型尚未实现。[共享实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)列出 C1-REG 和 C1a–f 的 owner、依赖、迁移、接受/拒绝矩阵及输入/黄金保留规则。资源阈值、计量系数、正式 envelope/内部版本/opcode/tag/错误码须先单独登记，不能从候选数字直接编码。

本机 release 构建 25.40 秒、无 warnings，根 `五子棋.exe` 已更新为 14,712,832 字节，SHA-256 `F3F5E6EB546AECC5162AB8C301AB687001E422A2BC9B46094AC9A5A5B63754F1`。旧程序备份 [五子棋.previous.exe](verification/releases/20261112T093554Z-6e6a2907/五子棋.previous.exe)，具体 SHA/大小及一致性见 [delivery.json](verification/releases/20261112T093554Z-6e6a2907/delivery.json)，不是远程发布。[默认后端](verification/releases/20261112T093554Z-6e6a2907/window-evidence/default-result.json)启动、中心黑子、close exit 0 通过。

[根程序真实窗口压力](verification/releases/20261112T093554Z-6e6a2907/window-stress-23259601/result.json)通过 20/20 取消、40 个重开输入、8/8 关闭（4 次观察到 pending），所有关闭 exit 0、未见提前退出。取消通过精确命名 worker 短暂停顿、实际 HWND 输入及错误文字区域/81 格空盘像素校验，不是无限调度或跨平台保证。旧启动方式 debug 窗口约 11 分钟跨工具存活后主动 close exit 0；旧 78144 无退出码，仍原因未明，没有源码修复。

[最终功能补验](verification/releases/20261112T093554Z-6e6a2907/window-stress-4164d938/result.json)逐步确认首行 5 黑和次行 4 白，0 重试，黑胜、终局空格拒绝、胜局重开后 81 格空盘均通过，两个窗口正常 close exit 0；与主压力分开记录。

[真实快照 preview](target/verification/real-snapshot-preview-summary.json)退出 0、stable=true：425 个安全工作树候选（138 Qi、287 共享）、42 个安全 index 版本（18 Qi、24 共享）、18 缺口，index 字节未变；不保存源码/index payload、不恢复。保守键名命中的 9 路径不等于发现 9 份真实凭据，缺口未清理；工具 29/29 隔离自测另计。版本 141 未重跑既有 76 Rust/6 黄金，未改 GUI 源码或新建基线，40 输入仍为已记录 full 指纹 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`。版本 104/115/128 历史和本轮独立证据分别见检查报告第 24 节。
