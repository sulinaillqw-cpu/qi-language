# DataCore C1：共享层实施切片与登记计划

日期：2026-11-12。状态：**版本 141 已采纳九项 C1 设计决定；158 已交登记差异草稿，数字/API 等仍待确认。本文件是后续实施计划，未修改共享源码、未实现 C2/C3、未运行 C1 测试。**

[C1 决策单](DATACORE_C1_DECISIONS.md)记录已选方向，[详细设计](DATACORE_C1_DESIGN.md)记录类型、值、验证与格式约束。类型身份、不可变值、structured Match、保守标签证明、prepare 凭据、legacy 恢复、四段布局、显式资源策略和分类诊断不重新投票。正式号码、资源数字、精确接受集合、公开 API 差异和实际编辑范围先单独登记，再进入编码。

版本 141 的独立 release 备份更新、真实窗口压力和快照 preview 已交付，实际结果见 [SPEC 第 10 节](SPEC.md#10-可执行例子与验收证据)。preview 没有保存源码/index payload 或执行恢复；76 项 Rust 与 6 套黄金沿用版本 128，未在本轮重跑。上述证据均不替代下文待实施的共享 C1 验收。

## 1. 本轮边界与 owner

下表是后续切片的责任分工，未把当前只读的相邻共享工作区变成已获编辑授权的目录。正式切片任务须给出文件所有权；同一共享文件一次只由一个实施 owner 修改，其他协作者不得回滚其变更。

| 责任 owner | 后续主要文件/模块 | 必须协调的消费者 |
| --- | --- | --- |
| 协议/兼容 owner | 独立登记记录；`lyi_build/src/lib.rs` 格式目录、`lyi_bytecode/src/model.rs` 版本/指令、诊断目录 | 新旧 writer/reader、VM profile、已知外部工具 |
| 类型与 HIR owner | `lyi_hir/src/lib.rs`，必要的 schema/HIR validator 新模块 | 共享 stdlib/bytecode/CLI 及 Qi producer 的穷尽匹配、手工 HIR |
| 降级与 verifier owner | `lyi_bytecode/src/model.rs`、`lowering.rs`，新增 verifier 模块 | VM、writer/reader、共享手工 bytecode 测试 |
| 值与执行 owner | `lyi_vm/src/vm.rs`、`control.rs`，新增不可变值/factory/preparation 模块 | 共享 stdlib/CLI、Qi CLI、桌面宿主、独立 harness |
| codec owner | `lyi_build/src/lib.rs`，新增 v10/new decoder、writer profile 模块 | verifier、来源 metadata、固定黄金与损坏输入测试 |
| 消费者迁移/验收 owner | 经单列授权的共享调用点、Qi 编译适配及验证工具 | 与原 owner 共同核对旧标量/A0/桌面行为；不增加 C2 新语法 |

工作区仍为 `F:\qi语言` 与相邻 `F:\lianyi编程语言`，不能把盘根、用户目录或工具目录当项目。计划没有改变这两个项目的身份边界，也不授权依赖升级、清单/锁文件变化或发布。

## 2. C1-REG：先单独登记，再编码

版本 **158** 已形成 [DATACORE_C1_REGISTRY_DRAFT.md](DATACORE_C1_REGISTRY_DRAFT.md)，核对当前常量、真实 API、目录与现场诊断、消费者及八源 SHA，列出协议/资源/API/接受集合差异供确认。正式 `DATACORE_C1_REGISTRY.md` 或共享工程等价登记文件尚未创建；草稿不是占号或编码授权。登记项完整并获准后，才按后续明确分片范围编码；不再次询问九项架构方向。

| 登记项 | 必须写清的内容 | 不得提前做的事 |
| --- | --- | --- |
| 当前源码与消费者 | 两工作区实际源身份、现有类型/值/API/格式常量、调用点与穷尽匹配清单、旧接口编译样例 | 用旧 rlib 代替当前源码身份；虚构共享 frontend；假定未知消费者已兼容 |
| 协议映射 | envelope/内部模型/opcode 三套分配；新段 kind、TypeRef/tag、保留位与立即数；旧号不重编号 | 将候选 envelope 11、内部 2、opcode 52–56 或设计内 tag 数字直接写成正式常量 |
| 资源政策 | 准备/reader/执行/聚合 profile 的全部数字、逻辑计量系数和工作粒度、图/CFG/来源/文本/缓存上限、取消检查批次与超限结果 | 把[详细设计第 7 节](DATACORE_C1_DESIGN.md)候选数值静默变成默认值；先按未验证长度分配；把逻辑字节说成堆内存配额 |
| 具体 API 迁移 | 新类型/值/凭据/工厂的真实签名与可见性，旧构造器/入口适配、保留期、错误返回、凭据释放和缓存归属 | 给旧 `ExecutionLimits` struct literal 静默加必填项；缓存可变 raw 程序的旧验证结论 |
| 接受集合 | DataCore 规范 CFG、标签来源与失效/合流、legacy 符号参数及返回约束、无法证明输入的拒绝例 | 以执行一次成功代替证明；为兼容跳过 verifier；承诺任意旧手写 v10 都可执行 |
| 诊断映射 | 先核对当前 QI/LYI 目录，再登记新代码/旧代码复用依据；可信 span 与 artifact 偏移分别表达 | 先占号后核对；用坏 SourceId/Span 读取宿主源码；固定完整文案 |
| 验证与范围 | 每片 owner/文件、必须通过的正反例、现有消费者编译范围、新黄金目录和输入来源、明确未验项 | 将 C1 文档、内存执行或旧黄金字节检查计作新 reader/C2/C3 已完成 |

资源度量的维度、逻辑 occurrence 计量和内部工作独立计费已采纳；深度 64、1 MiB、65,536 节点等数值，以及节点/槽位/复制粒度系数仍是候选。固定前缀和目录的字段宽度属于已采纳布局，不能与尚候选的资源阈值混为一类。

旧 CLI bounded 和桌面动作限额保持各自契约。准备阶段另有政策，既有绝对 deadline/token 不得被适配器刷新或延长；准备入口的计时范围及错误归属须在 API 登记中写明，不暗改前端编译边界。

## 3. 分片依赖与退出条件

资源检查从相关切片开始进入实现；最后一片只做集成验收，不把输入分配或大指令计费留到末尾补救。

```mermaid
flowchart LR
  R[C1-REG 登记] --> A[C1a schema 与类型]
  A --> B[C1b 不可变值与 API]
  A --> C[C1c HIR 与降级]
  B --> D[C1d verifier 与 VM]
  C --> D
  D --> E[C1e writer reader 与 legacy]
  E --> F[C1f 消费者与完整验收]
```

| 切片 | owner 与依赖 | 交付和退出条件 |
| --- | --- | --- |
| C1a schema/类型 | 类型/HIR owner；依赖 C1-REG | opaque HIR ID 与产物紧凑 ID 映射、双向模块归属、声明顺序/前向引用、名义类型、无环与规模计算；显式工作栈及 checked arithmetic；共享人工构造正反例通过 |
| C1b 值/API | 值/执行 owner；依赖 C1a | 私有不可变 Arc 聚合、schema handle、受检构造、整体重赋与副本、跨 schema 拒绝；逻辑规模缓存只由受检节点产生；同 schema 宿主 trait 与旧标量兼容。宿主 trait 遍历成本明确，不冒称由 VM 指令预算自动覆盖 |
| C1c HIR/降级 | HIR、降级 owner 分文件协作；依赖 C1a | 四类 HIR 操作与模式只读来源、五种字节码语义、有类型临时槽；反序字段书写仍按源码求值、match 一次求值、分支绑定/控制流/来源保持。只用共享人工 HIR，不要求 Qi parser 存在 |
| C1d verifier/VM | verifier 与执行 owner；依赖 C1b/C1c | 不可变 VerifiedProgram/Schema、宿主入参验证；类型/栈/初始化/标签来源固定点；StoreLocal 失效、合流/循环/try 早返回；执行前失败无 I/O；每次调用独立局部和预算，大操作内部计费/取消/期限及安全清理 |
| C1e 格式/reader/legacy | codec owner 与 verifier owner；依赖 C1d | v10 writer 原字节路径、新格式 writer、两个独立 decoder、legacy 保守类型/栈恢复；新格式完整签名/来源与精确消费；先检查长度/资源再分配；往返、截断/损坏和格式矩阵通过 |
| C1f 消费者/验收 | 消费者 owner 与各共享 owner；依赖 C1e | 旧入口 preparation 适配与新显式入口，已知 stdlib/CLI/Qi/桌面/独立 harness 编译和旧行为回归；新共享案例与资源边界通过；列明拒绝的旧手写输入和未验外部消费者 |

每片验收失败先停在本片修复，不以改号、放宽 verifier、改旧黄金或刷新旧输入基线消除失败。跨文件变更在开始前按已登记所有权分配，不能让独立 owner 同时修改 `model.rs` 或 `vm.rs`。

## 4. API 迁移的具体检查表

| 当前入口/数据 | 已采纳迁移方向 | 实施前必须提供的差异证据 |
| --- | --- | --- |
| 六种内置 Type、五种既有 Value | 保留既有含义，新增 Named/聚合分支；带 schema 格式化真实名称 | 全部穷尽匹配、stdlib 类型契约、Debug/Display/PartialEq/Eq 及公开 struct 构造编译差异 |
| `TypedProgram`/模块/局部/HIR 构造器 | 新 schema/来源/只读角色，旧构造器默认普通局部；机器槽独立 | 旧标量构造样例保持；Match 初始化不是整帧一生一次；源码函数/参数 ID 和成员顺序保持 |
| raw bytecode 与 VM 入口 | raw → preparation → 不可变凭据；新 prepare-once/invoke-many | 验证后修改原 raw 不影响凭据；跨程序值/错误参数第一条指令前拒绝；不以指针/hash 复用可变程序凭据 |
| `run`/`run_function`/limited 变体 | 保留调用形状，legacy 内部适配；新 DataCore 显式选项 | 明确具体签名/错误映射、旧默认 profile、弃用期；原 deadline/token 及 CLI 输入/输出契约保持 |
| `ExecutionLimits` | execution/validation/aggregate 政策显式分离，兼容已有 literal | 原调用点全部列出；新字段/新选项不暗改旧 CLI/GUI；准备与执行的期限边界有测试 |
| `write_artifact` 与新 reader | 现有 v10 writer 保留；新格式显式入口，reader 分版本 | 不可表示内容拒绝降为 v10；旧 v10 六套黄金逐字节保持；新 decoder 的磁盘测试单列 |
| 来源与诊断 | SourceId 不等于 ModuleId；可信 span 与文件偏移分开 | 稀疏 SourceId、多文件、无 SourceMap 及不可信元数据；Sources 路径只作诊断，不自动打开文件 |

Qi 已知消费者为 `qi_frontend`、`qi_cli`、`qi_gomoku_app`。共享消费者包括 hir/bytecode/vm/build/stdlib/diagnostics/cli 的调用点和手工测试；应重新精确枚举，不能把本表当作已完成的源码审计。Qi 所需编译适配须单列授权文件，不把适配扩成 C2 的词法、语法、名称解析或 DataCore 灯塔。

## 5. 接受/拒绝与测试矩阵

以下全是未来验收，尚无 C1 测试通过结果。每项区分 HIR、raw bytecode、文件、宿主值和执行入口，不以浅层 mock 替代实际 verifier/decoder/VM。

| 层面 | 必须接受的正例 | 必须拒绝的反例/失败信号 |
| --- | --- | --- |
| schema | 前向引用、空 struct、非空 enum、菱形 DAG、同形不同名义类型 | 不存在 ID、错模块/双向归属、重复成员、空 enum、任何位置的直接/间接环、checked 计算溢出 |
| 值/factory | 同 schema 合法字段/载荷、不可变共享、副本整体重赋、深层字符串检查 | 跨 schema 嵌套、错类型/标签/数量、伪造缓存、超规模、Unit/不支持成员类型 |
| HIR 与顺序 | 反序具名实参副作用一次、scrutinee 一次、无载荷 variant、只读分支绑定 | 重复/遗漏/多余字段、不完备/重复/不可达分支、绑定越作用域或赋值、错误 nominal owner |
| 控制流/标签 | 正式 lowerer 的成功边解构、嵌套 Match、循环重入绑定、return/break/continue/try | 失败边解构、槽覆盖后旧谓词、错误合流、跨函数借用栈前缀、无法证明或分析预算耗尽 |
| prepared API | raw 验证后隔离、多次调用独立局部与预算、合法宿主参数 | raw 修改污染凭据、跨程序参数、错误参数类型、缺失/伪造验证凭据；失败前无 print/stdin |
| legacy v10 | 当前六套固定黄金、标量/A0 helper、可证明的递归/CFG、安全的未使用符号参数 | 类型矛盾、栈高度/类型冲突、Unknown 用于类型敏感操作、新 opcode/用户类型、不可证明返回 |
| 新格式 | 已登记版本组合、四段空/非空布局、稀疏 SourceId、往返与固定字节 | 未知/错配版本、段/tag/opcode/flags、重复/重叠/空洞/尾随、逐字节截断、无效 UTF-8/计数/偏移溢出 |
| 资源与取消 | 每个登记阈值的 N 边界、共享 DAG 的逻辑 occurrence、准备和执行独立配置 | N+1、深/宽/大字符串、超工作量/验证状态、取消/期限；不先执行或按未核验长度分配，失败后安全清理 |
| 诊断 | 使用/声明位置、多文件/非连续 SourceId、无源码时文件偏移 | 坏 Span 越界/借错文件、猜源码摘录、未登记代码、不受支持内容被报成成功 |
| 既有消费者 | 旧标量/A0、普通与 bounded CLI、桌面动作契约、既有 writer 拒绝覆盖 | 无提示换新格式、变更旧默认限额/输出、以改黄金/基线掩盖回归 |

| 文件/模型组合 | 新工具的验收要求 | writer 要求 |
| --- | --- | --- |
| envelope 10，旧指令 | v10 decoder → legacy 约束恢复 → preparation → 执行 | 标量/A0 可按原字节写 v10 |
| envelope 10，DataCore 内容 | 版本/profile 入口拒绝 | 拒绝，不删除类型表后伪装旧格式 |
| 已登记新 envelope/内部模型 | 新 decoder → schema/类型/栈/标签/资源/宿主值验证 → 执行 | 显式新路径，签名/来源完整 |
| 已知 envelope 配不支持的内部模型，或未知号码 | 执行前、不可逆输出前明确拒绝 | 不生成、不猜测降级 |

当前共享没有 reader。只有实施后真实文件读写测试通过，才能宣称相应组合可读；现有黄金验证只证明当前 producer 字节保持，不能替未知旧工具承诺拒绝或互操作。

## 6. 完成证据与保留范围

各 owner 提供实际命令、执行目标/计数、正反例、错误类别与来源、输入指纹及新构建产物身份；共享、Qi、独立探针、窗口交互分别计数。验证前后源漂移使结果失效，旧 rlib 不自动成为新源码证据。新共享模型导致固定 rlib 身份失配时，应保留失败并登记适配，不能刷新旧记录让门禁变绿。

保留原 38 文件基线、版本 128 两份 40 文件候选/最终基线、现有六套 v10 黄金及 producer 记录。新增源码范围获准且有对应构建后，才另建具名新输入基线和新格式黄金；不覆盖历史文件，也不把新 baseline 采集当作 reader 或安全性测试。

C1 完成应能用共享人工构造完成新 schema/值/操作、执行前证明、受控执行以及两类文件入口的实际测试，并完成登记内消费者迁移。它仍不表示 Qi 已可写 struct/enum/match、JSON parser 已实现、任意旧手写 v10 被接受、总内存沙箱或跨平台发布已完成。C2/C3 和发布工作各自单列范围。
