# Qi 回归测试与验证施工记录

日期：2026-11-12。范围来自用户明确选定的四项后续工作：补测试、修 README、验桌面五子棋、复跑共享 lyi 测试。

## 交付

| 文件 | 改动与目的 |
| --- | --- |
| `crates/qi_frontend/tests/regressions.rs` | 20 个公开前端行为测试，覆盖成功程序、诊断、定位、递归、循环和 Int 边界 |
| `crates/qi_cli/tests/cli_regressions.rs` | 8 个真实 CLI 端到端测试，覆盖创建、禁止覆盖、错误退出、静态检查、共享 VM 输出与控制流 |
| `crates/qi_frontend/src/lexer.rs` | 拒绝大于 `2^63` 的幅值，修复超出 Int 下限仍被接受并截断的问题 |
| `README.md` | 修正已有 demo 的使用步骤、缺失规格链接、依赖数量和测试说明 |
| `verification/2026-11-12/gomoku/*.png` | 四张未编辑的实际窗口截图，记录启动、占位保护、胜局与重开 |
| `EXECUTION_BRIEF.en.md`、`CHECK_REPORT.md` | 更新本次执行范围和证据，保留初检快照 |

## 实测结果

- Qi 全工作区测试：28 passed，0 failed；共享 lyi：49 passed，0 failed，0 ignored。
- Qi 全工作区全部目标 debug 构建：退出 0。构建、测试无 Rust 编译警告。
- demo 的 `check`、`run` 与 README 预期一致。
- 新增边界回归先复现 19/20 通过，完成窄修复后 20/20 通过；CLI 对越界程序返回 `QI3001`，合法 Int MIN/MAX 输出精确。
- 新增测试文件格式检查、`git diff --check` 通过。旧 lexer 的整文件格式差异与 HEAD 基线一致，保留原范围。
- 桌面已验证交替落子、占位保护、横向黑胜、胜局后拒绝落子和重开后的黑方第一手。交互验证使用进程环境 `WGPU_BACKEND=dx12`；默认后端的一次复启未进入正常棋盘，根因未确定。

## 执行中必要的调整

原计划以补测试和验证为主。新测试发现真实整数截断缺陷，因此先记录失败程序和根因，再在 lexer 增加上限检查；没有改动 parser、sema 或共享工程实现。

桌面控件读取超时后，改用本机截图与原生鼠标操作完成实际验证。未将编译成功等同于 GUI 成功，也未将 DX12 条件下的结果当作默认后端稳定性证据。

## 保留与限制

没有新增依赖、修改清单或锁文件；没有覆盖 `五子棋.exe`、提交、发布或打包。共享工程测试后的新增未跟踪需求文件按并发改动保留，未触碰其内容。

完整命令、测试计数、复现程序、截图和限制见 [CHECK_REPORT.md](CHECK_REPORT.md) 第 15 节。后续若需发布桌面产物，需要单独构建并验证 release 版本；本次没有替换已分发二进制。

## 后续交付：CI 与规格恢复资料

用户随后选定将 28 个 Qi 回归测试接入持续集成，以及整理缺失规格的恢复资料。

- 新增 `.github/workflows/qi-regressions.yml`、`scripts/ci.ps1` 与 `CI.md`。共享库按现有相邻路径检出，并以显式仓库名和完整提交 SHA 配置；缺配置时失败，不跳过测试冒充成功。
- 统一入口从 `demo/` 成功调用，真实通过 20 个前端与 8 个 CLI 测试，验证不依赖启动目录。
- actionlint 1.7.11 检查通过；工作流配置校验实测拒绝缺失仓库和分支名 revision。
- 新增 `SPEC_RECOVERY.md`，整理可恢复证据及待确认契约；README 增加 CI 与资料稿的导航，没有新建正式 `SPEC.md`。
- 两个工程当前无 remote，已连接 GitHub 未找到可确认身份；云端首次运行仍需真实仓库与共享库访问配置。没有推送、开通远程服务或设置 secret。

本轮只增加 CI 和文档，不改已有语言实现、测试或依赖版本。细节和开通限制见 [CI.md](CI.md) 与 [CHECK_REPORT.md](CHECK_REPORT.md) 第 16 节。

## 后续交付：本地流程与 D05 例子

用户澄清按本地项目开发后，不再以开通云端或提供远程仓库为前提。CI.md 与 README 改为本机持续验证优先，已有 Actions 配置保留作将来可选参考；没有进行远程写入或修改 Git hooks。

- `verification/for-semantics/` 新增三个独立 Qi 项目和运行说明，分别观察动态终点、端点函数副作用与循环变量赋值。三个项目独立 check/run 均通过。
- CLI 测试复用上述源文件，并增加 continue、嵌套、空/逆向区间和 Int 端点覆盖，共新增 7 项；原 8 项测试保持，CLI 现为 15 项。
- 统一入口真实执行 20 个前端与 15 个 CLI 测试，共 35 项全通过。最低 CLI 计数同步提高到 15，模拟 14 项通过已正确拒绝。
- 没有因当前循环行为修改实现；D05 的长期契约仍待用户选择。D01 已提问，D02–D04 尚未确认，不生成正式 SPEC。

本地自动 Git 检查的偏好尚未明确，暂保留手动运行入口。命令、输出和边界见 [CHECK_REPORT.md](CHECK_REPORT.md) 第 17 节与 [for 例子说明](verification/for-semantics/README.md)。

## 后续交付：D01–D04 确认与 SPEC 恢复

用户在四条明确选择后回复 `1.2.3.4`，确认以当前 v0.3 为准、let 类型固定但可赋值且参数不可变、保留 Unit/return 限制、稳定错误码和源位置但不逐字承诺文案。通过本地 requirements 确认门禁记录，确认版本 66；没有重复询问已经作出的选择。

- 新建 [SPEC.md](SPEC.md)，纳入当前语言/CLI/共享运行边界、25 项内置及预导入签名、定位模型、可运行例子和历史路线附录。
- 更新 SPEC_RECOVERY、README、CODEX_CONTEXT；D02 遮蔽细则、D05–D09 仍待确认，历史路线没有被当作实现授权。
- `ast.rs`/`parser.rs` 仅校正 let 与裸 return 的注释，未改变行为。英文执行简报再次通过检查。
- 本轮再次运行本地入口，20 个前端 + 15 个 CLI，共 **35 项全部通过**。从 SPEC 提取的示例经真实 CLI `check/run` 退出 0，输出 `total=6`；文档链接、锚点和差异空白检查通过。

本轮没有改语言设计或共享工程，没有重跑 GUI、共享测试或 release 验证，没有安装自动 Git 检查或写入远程服务。最新细节见 [CHECK_REPORT.md 第 18 节](CHECK_REPORT.md#18-d01d04-确认与规格恢复)。

## 后续交付：D05、D06 确认与 D07–D09 候选

最新 `1.2.3.4` 明确确认 D05 for 规则和 D06 本阶段加载范围，并要求执行方式比较与下一阶段候选整理。需求账本确认版本更新到 **80**，保留原 D01–D04；D07–D09 的具体建议仍待选择。

- 更新 SPEC、SPEC_RECOVERY、README、CODEX_CONTEXT 与 for 例子说明，使 D05、D06 不再显示为待定；遮蔽细则继续未决。
- 新建 [DECISION_OPTIONS.md](DECISION_OPTIONS.md)：推荐候选顺序 B（显式受限 CLI）→ A（三种相等运算）→ C0（DataCore 契约），说明实际 API、限制、共享层协调与阶段验收。命令、限额与路线建议没有自动成为实施授权。
- 本轮仅文档和本地账本改动，不重复运行 Cargo；此前最近一次 35 项 Qi、此前 49 项共享测试的记录保留原验证时点。完成链接、状态一致性和差异空白检查。

本轮没有改编译器、VM、测试或依赖，没有启动历史路线或远程服务。详细来源与边界见 [CHECK_REPORT.md 第 19 节](CHECK_REPORT.md#19-d05d06-确认与下一阶段方案)。

## 后续交付：受限 CLI、禁止遮蔽与 A/C0 分析

用户选定四项后续工作，本轮通过需求确认门禁记录版本 **93**：B 首版实施、A 路径验证、C0 契约建议、禁止遮蔽长期规则。只有 B 获得功能实现授权。

- `qi run --bounded` 已实现固定指令/期限/字节限制和读取前输入拒绝，失败只输出诊断；保留 code/span 与准确源码映射。普通 run/check、输入及成功输出包装保持。
- CLI 回归从 15 项增为 25 项，前端 20 项保留，本机入口 **45 项全通过**；全工作区全部目标构建通过，demo bounded 运行通过，源码格式、脚本语法及只读复审通过。
- [OPERATOR_LOWERING.md](OPERATOR_LOWERING.md) 提供 A0 零共享改动与 A1 直接降级取舍；独立 19 个字节码配方、2 个私有函数案例、补充 12 个组合与 ID/模块/来源/成本复核另计，不混入 Rust 用例数。
- [DATACORE_C0.md](DATACORE_C0.md) 提供 8 项推荐契约和拟议例子；所有新语法仍未实现。规格、决策资料、README、上下文同步已交付/提案状态，禁止遮蔽成为已确认规则。

共享源码、清单、锁文件和根目录已分发 exe 保持；没有 GUI/release 重验、依赖升级、提交、打包或远程写入。命令、日志和边界见 [检查报告第 20 节](CHECK_REPORT.md#20-受限-cli-实施禁止遮蔽确认及-ac0-分析)。
## 后续交付：A0 接线、C0 确认与桌面/兼容方案

用户以 `1.2.3.4` 选择四项，确认版本 **104**。A0 已实现 Bool `==` / `!=` 和 String `!=`，按比较位置生成内部 helper，保留源函数 ID/模块/入口与操作数求值顺序。为保持源码统计，必要新增一次解析的前端计数入口，旧 analyze 兼容；没有改共享层。

- 新增 4 个前端、8 个 CLI 回归，门禁 **24 + 33 = 57 项全通过**；全工作区全目标构建通过，真实 CLI 三比较例子双模式输出一致。
- 严格来源测试发现原 parser 调用 span 多含后一 token，已修复到实际右括号。测试断言保持，首轮失败与最终通过日志均保存；此项是确保已授权诊断来源所需的小修。
- C0 八项推荐契约已采纳并同步规格；struct/enum/match、协议号和 C1–C3 均未实施。
- 交付 [桌面受限执行方案](DESKTOP_BOUNDED_PLAN.md) 与 [共享兼容规则](SHARED_COMPATIBILITY.md)。GUI、推荐预算、源码快照、黄金产物与 reader 不由文档自动成为已实现能力。

Rust 格式及脚本/文档检查、保留文件校验完成。共享源码、依赖清单、锁文件、GUI 和已分发 exe 本轮保持，未提交、打包或远程写入。详见 [检查报告第 21 节](CHECK_REPORT.md#21-a0-比较运算c0-契约确认与本地方案)。

## 后续交付：C1 详细设计、源指纹、v10 黄金验证与规则测量

用户四项选择经需求门禁记录为 **115**。本轮只授权 C1 方案与本地验证工具；C0 采纳仍为版本 104，C1 候选、新协议号/opcode/限额与 DataCore 实现没有自动获准。

- [C1 详细设计提案](DATACORE_C1_DESIGN.md)覆盖类型、值、校验与编码，未修改共享实现，也未把设计例子作为编译通过的功能。
- [输入指纹工具](verification/shared-inputs/README.md)建立 38 文件基线（共享 20、Qi producer 18），14 项隔离自测通过。显式 record 不覆盖既存文件，verify 不刷新基线；记录文件身份和工具链，不冒充不可变源码快照或 rlib 新鲜度证明。
- [v10 黄金验证](verification/artifact-v10/README.md)通过 6 套当前 A0 producer 固定样本与 8 项隔离负例，核对实际源码、rlib 与生成字节。它们不是旧编译器历史黄金文件；当前没有 reader，不能据此宣称文件读入或跨版本互操作通过。具体防护检查边界见该工具原始记录。
- [桌面规则指令测量](verification/gomoku-budget/README.md)完成 1,650 案例，每例核验结果、成功预算 N 与 N−1 失败。样本最高指令数为 cell_empty 6、place 5、won 1,203、next_player 6、initial_board 1,144；未作为全局上界或 GUI 新限额。

上一轮 57 项 Cargo 回归及全目标构建保留为产品生产者证据，本轮未重复 Cargo build/test，各类工具验证独立计数。未改共享源码、GUI、产品清单、锁文件或根目录已分发 exe，没有提交、打包、安装 hooks 或远程写入。最新命令、输入核验与原始日志见检查报告第 22 节；此前快照继续保留。

## 后续交付：桌面后台受限执行、C1 决策单、快照方案与 CI 整合

用户 `1.2.3.4` 的本轮范围已由需求门禁确认到 **128**。桌面 Rust 宿主获准实施，C1 九项具体建议仍待确认；本地快照只交方案，没有执行复制或恢复。

- 新增 `engine.rs` 和真实 VM/竞态测试模块，桌面单 worker 使用有界通道，UI 非阻塞轮询。处理中禁止落子，允许取消、重新开局与关闭；快速重开合并最新待派发动作，代次/状态版本/序号过滤迟到回执，关闭取消且不等待 worker。
- 已采纳指令预算 `cell_empty/place/won/next_player` 为 5,000/5,000/85,000/5,000，`initial_board` 为 10,000；每个动作接受起共用 100 ms 绝对期限与新 token，字符串最多 4,096 UTF-8 字节，VM 输出缓冲最多 0 字节，输入读取前拒绝。逐阶段检查返回与棋盘，整个 `board/player/winner/moves/last_move` 一次提交，任一失败保留旧状态；提交前重检取消与期限。编译保留 SourceMap，实际 VM code/span 可定位规则源码，宿主错误不虚构共享代码。
- 首候选桌面 **17 passed，0 failed**，日志 `target/verification/desktop-tests-first.log`；整合 CI **24 + 33 + 17 = 74 项通过**，6 套固定黄金通过，验证前后 40 文件指纹一致，日志 `target/verification/desktop-ci.log`。
- 随后真实 DX12 冷启动发现首帧呈现超过已接受的 100 ms deadline，截图 `target/verification/desktop-first-frame-expiry.png`。启动改为先绘制安全占位帧，下一实际 UI 帧才接受自动 reset；同帧重复 pass 不提前触发，初始化待接受时禁止落子，明确重开/取消会撤销自动计划。期限没有延长，补 2 项启动回归后，最终整合 CI 实测 **24 + 33 + 19 = 76 passed，0 failed**，6 套固定黄金通过，日志 `target/verification/desktop-ci-final.log`。全工作区全目标构建通过，耗时 2m05，无 warnings，日志 `target/verification/desktop-build-final.log`。
- 原 38 文件基线、固定黄金及 producer 记录保留。首次显式记录 `baseline-desktop.json`，最终另存 [baseline-desktop-verified.json](verification/shared-inputs/baseline-desktop-verified.json)，均为 40 文件（共享 20、Qi 20），不覆盖首候选。最终 CI 前后 full 指纹一致：`54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`；共享指纹保持 `F127F373B6937AC2A9A6C58F93BF9ED26B435F529335E2599EFF8D6AA817B595`。原基线的 37 个非 GUI 受保护输入保持，仅 GUI `main.rs` 更新并新增引擎/测试模块。最终黄金证据为 `target/verification/artifact-v10/run-20261112T090738574Z-8d44dfb251e94324ac2e656d84f26481/result.json`。
- 最新开发程序本机 DX12 实测通过启动无期限报错、黑白交替、占位拒绝、横向黑五连、终局拒绝、重开后中心黑子与白方回合，末次自有窗口正常关闭。[GUI result.json](verification/2026-11-12/gomoku-bounded/result.json)及同目录 4 份 690×870 客户区原始截图保存。一轮窗口曾在重开前消失原因未明，使用新窗口补验重开，不宣称窗口稳定性、GUI 取消竞态压力或跨平台已验；取消等动作边界由自动测试覆盖。
- [C1 九项决策单](DATACORE_C1_DECISIONS.md)不分配已采纳协议号/opcode/限额；[本地快照方案](LOCAL_SNAPSHOT_PLAN.md)未执行。新版开发入口为 `target/debug/qi_gomoku.exe`，根目录 `五子棋.exe` 未替换。

本轮 `game.qi`、前端、CLI、共享源码、产品清单与锁文件保持，未提交、打包或远程写入。最终构建、完整 CI 与真实窗口交互分别见检查报告第 23 节；修复前日志和旧各轮快照继续保存。

## 后续交付：C1 九项设计采纳与共享实施计划（版本 141）

用户最新四项选择经需求门禁确认为 **141**，其中 C1 九项推荐升级为已采纳设计。本轮先只读调查旧窗口提前消失；现有 main/engine 没有主动关闭路径，旧进程缺退出码，不能据空日志归因或直接修源码。真实窗口监控与压力由独立任务执行。

- [C1 决策单](DATACORE_C1_DECISIONS.md)逐项标明已采纳方向和登记待办，类型/值、structured Match、保守标签证明、prepare 凭据、legacy 恢复、四段布局、先登记流程、显式资源和诊断分类不再笼统待确认。
- [详细设计](DATACORE_C1_DESIGN.md)同步 141 状态，保留 v11/内部 2/opcode 52–56、其他 tag/错误码及资源数字/系数为候选；具体 API/消费者差异与精确接受集合先登记，未实现 reader 或聚合模型。
- 新增 [共享实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)，列明 owner、C1-REG 与 C1a–f 依赖、旧 API 迁移、共享/文件/宿主值的接受拒绝矩阵和既有输入/黄金保留规则。资源检查从相关切片开始，不能先编码候选默认值再补登记。
- 同步 SPEC、恢复资料、README、阶段记录和上下文；104/115/128 历史段落保留。本轮 C1 文档未改共享源码、桌面或 C2/C3，未运行 Cargo，不将文档例子算成已通过测试。

同轮独立执行结果如下，均不作为 C1 共享实现证据：

- `cargo build --release -p qi_gomoku_app --bin qi_gomoku --locked` 25.40 秒、无 warnings，根 `五子棋.exe` 已更新，14,712,832 字节、SHA-256 `F3F5E6EB546AECC5162AB8C301AB687001E422A2BC9B46094AC9A5A5B63754F1`。旧程序备份 [五子棋.previous.exe](verification/releases/20261112T093554Z-6e6a2907/五子棋.previous.exe)，14,603,776 字节、SHA-256 `0AC6C4701126C6103B50C1437DF66D2F4B1BBB712AB9BA3D3C8EE32F25B7E0A8`；[delivery.json](verification/releases/20261112T093554Z-6e6a2907/delivery.json)记录一致性，未远程发布。
- [根 release 默认后端](verification/releases/20261112T093554Z-6e6a2907/window-evidence/default-result.json)启动、中心黑子、主动 close exit 0 通过。[真实窗口压力](verification/releases/20261112T093554Z-6e6a2907/window-stress-23259601/result.json)为 **20/20 取消、40 个重开输入、8/8 关闭**，其中 4 次观察到 pending 再关闭，所有 close exit 0、0 提前退出。取消通过仅暂停精确命名 VM worker、实际 HWND 输入、错误文字区域与 81 格空盘像素验证，且始终恢复 worker；不是任意调度或跨平台保证。
- [最终功能补验](verification/releases/20261112T093554Z-6e6a2907/window-stress-4164d938/result.json)逐步确认首行 5 黑、次行 4 白，0 重试；黑胜标题、终局空格落子拒绝、胜局重开后 81 格空盘均通过，两个窗口 close exit 0。每步确认落子颜色后才推进，未把截图存在当作胜局证据；补验计数独立于主压力。
- debug PID 43248 复用旧启动方式，跨工具调用存活约 11 分钟后主动 close exit 0；旧 PID 78144 未保留退出码，仍不能定根因，未以猜测修改 GUI 源码或声称修复。压力中的受控暂停与实际用户空闲操作分别描述，不冒充自然负载复现了旧故障。
- [真实 preview](target/verification/real-snapshot-preview-summary.json)退出 0、stable=true：425 个安全工作树候选（Qi 138/共享 287）、42 个安全 index 版本（18/24）、18 恢复缺口；index 字节未变，source/index payload 与 restore 均 false。保守键名命中排除 9 路径不等于发现 9 份真实凭据，缺口未清理。工具 **29/29 隔离自测**另计，[使用说明](verification/snapshot-preview/README.md)已交付；没有源码快照或恢复。
- 本轮未重跑版本 128 的 **76 Rust/6 黄金**，没有 GUI 源码变更或新基线，40 输入 full 指纹仍为 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`。141 的 release/窗口/preview 命令与边界见检查报告第 24 节；旧候选、基线、黄金和所有历史记录保留。

## 后续交付：C1-REG 登记差异草稿（版本 158）

需求门禁已确认 **158**。新增 [DATACORE_C1_REGISTRY_DRAFT.md](DATACORE_C1_REGISTRY_DRAFT.md)，重新只读核对共享常量、真实签名、诊断目录/现场与实际消费者，记录八份核心共享源 SHA。旧 v10 envelope 10 不序列化内部模型版本 1，6 字节 magic 和历史保留 opcode 3 按实际写出代码判断。

草稿列出协议/tag 候选、reader/validation/aggregate 全 profile 数字、API/依赖与兼容差异、legacy/CFG 接受拒绝集合、诊断候选代码。九项架构沿用 141，不重新投票；所有新增数字/API/错误号仍待确认，正式登记文件未创建，不占号。共享源码、C2/C3、GUI/game.qi、产品清单/锁文件与根 exe 未因本轮文档工作修改，未运行 Cargo 或 C1 测试。其他三项独立工具/窗口验证待实际结果后记录，不提前写通过。

## 后续交付：面向实用软件的审查与规划（版本 178）

用户要求停止继续五子棋工作，并明确选择四项非游戏任务。先通过本地需求门禁确认本轮规划范围和英文执行简报，再只读审查 Qi/共享层源码；用途、接口和资源数字没有因规划范围确认而自动采纳。本轮没有修改正式 SPEC 或产品实现。

- [能力审查](QI_CAPABILITY_AUDIT.md)给出计算、数据类型、集合、模块、输入输出、宿主接口与构建分发的准确源码依据，区分历史测试和本轮未执行事项。EOF/空行/读取失败混淆、输出缓冲和业务退出状态缺口单列。
- [首个实用工具候选](PRACTICAL_TOOL_PROPOSAL.md)推荐批量键值配置检查器，解析、规则、诊断和报告业务由 Qi 承担。首版具体格式/行为仍是建议。
- [验收方案](PRACTICAL_TOOL_ACCEPTANCE.md)覆盖实际外部文件、规则变更、错误与位置、报告写出和独立机器运行；没有将标准输入探针或游戏成功计作产品通过。
- [开发优先级](QI_PRACTICAL_ROADMAP.md)以通用系统契约、DataCore/独立集合契约、可靠 I/O、Qi 业务和分发为顺序。C1 不包含自动可用的集合或 Qi 新语法；共享目录仍只读。

README 调整了能力定位和入口，历史游戏记录保留。正式 SPEC、40 项产品输入、二进制、旧备份和固定基线/黄金继续核对；本轮没有运行游戏、Cargo、业务探针、源码快照或恢复。文档链接、保留核验和门禁结果见[最终记录](target/verification/usability-final-checks.json)；新产品验收状态仍为未执行。

## 后续交付：配置检查器规格、系统契约与实施切片（版本 191）

用户以 1.2.3.4 采纳首个实用产品方案，并明确要求独立产品规格、具体最小接口、开发任务和嵌入源码运行器方案。本轮先确认需求与英文执行简报，再进行文稿工作。产品用途及业务约定不再重复待选；新语言/共享 API、资源 profile、C1 提前切片和代码实施范围仍单列一次确认。

- [独立产品规格](docs/config-checker/SPEC.md)承接键值/规则/报告/退出和失败语义；现有语言根 SPEC 不变。
- [系统契约草稿](QI_SYSTEM_CONTRACT_DRAFT.md)列拟议类型、最小序列、通用文件与程序结果接口及兼容影响，不等于新增能力已实现。
- [运行器架构](docs/config-checker/ARCHITECTURE.md)明确源码嵌入/启动编译、Qi 业务与 Rust 通用系统边界，以及内存验证/消费者的前置关系；完整 C1 codec 验收继续保留。
- [开发计划](docs/config-checker/DELIVERY_PLAN.md)给出任务、实际/拟新增路径、owner、依赖、正反例和一次性确认清单；未来路径没有被当作现有源码链接。

旧产品候选稿、验收表、路线和 README 已同步当前采纳状态；178 的资料保留来源。[34 项产品验收](PRACTICAL_TOOL_ACCEPTANCE.md)仍全部未执行。本轮不运行游戏、Cargo 或业务探针，不实施共享/语言/应用，不改源码/清单/锁/二进制/备份/金样或根语言 SPEC。最终保留和文档检查见[本轮记录](target/verification/config-contract-final-checks.json)。

## 后续交付：独立 schema S1a（版本 208）

2026-11-13，用户 1.2.3.4 明确采纳 C-02a/C-04 并授权首批三文件实现、正反例、既有 HIR 回归和下一批只读迁移提案。本轮需求与英文简报先通过，再记录源/产物哈希元数据并串行交接代码职责。

- 实现共享 schema.rs，lib.rs 只增导出；测试 owner 只新增 config_tool_types.rs。支持独立名义身份、原序/前向引用、无环及最长深度、必传限额与受计量保存，不连接既有 Type/Value/Instruction。
- 目标 Cargo 运行 **52 passed，0 failed**：40 集成、3 私有溢出/尺寸、9 旧 HIR。新文件格式检查通过，独立只读审阅无阻塞项，详见[S1a 结果](docs/config-checker/S1A_RESULT.md)。
- [下一片范围](docs/config-checker/NEXT_MODEL_INTEGRATION.md)具体列类型非 Copy 的迁移文件和旧后端拒绝边界，未编码后续片。

其他源码/清单/锁、根语言 SPEC、原二进制备份与黄金保持；原 source baseline 不刷新，导出变化作为当前候选差异单列。共享其他人的 .gitignore 编辑与未跟踪内容保留。未运行游戏、快照恢复、提交或发布。配置检查器及34项产品验收仍未完成。[最终记录](target/verification/schema-s1a-final-checks.json)。

## 后续交付：HIR/schema 七文件接线（版本225）

2026-11-13，用户1.2.3.4采纳七文件建议并明确授权登记后实施及验证。先确认需求225、检查英文简报、记录55个输入的哈希，随后HIR、lowerer、Qi兼容分别拥有互斥路径。

[登记](docs/config-checker/HIR_SCHEMA_REGISTRY.md)固定名义类型/非Copy兼容、schema构造与真实名、显式迭代限额、错误及旧lowerer拒绝顺序。[实现记录](docs/config-checker/HIR_SCHEMA_RESULT.md)列准确七文件和实际测试：共享99、Qi最终59，共158通过0失败。首次新fixture漏fallback的失败单列保留，只修新增测试后复测；其他生产接口未为测试改变。七文件格式及独立审阅通过。

[受检值/执行验证提案](docs/config-checker/NEXT_CHECKED_EXECUTION.md)只规划后续，VM/model/Instruction/writer/清单锁本轮均不改。S1a算法与原40测试、范围外源码、根语言SPEC、原产物/备份/黄金/源基线保持，其他人修改保留。[最终核验](target/verification/schema-binding-final-checks.json)记录候选身份，不刷新原基线。没有游戏/快照恢复/提交发布；配置检查器及34项产品验收仍未完成。

## 后续交付：独立受检值 V1（版本238）

2026-11-13，用户采纳 V1 四文件并授权先登记后实施、形状/归属/预算正反例、指定 VM 回归和 V2 文稿登记。[接口登记](docs/config-checker/CHECKED_VALUE_REGISTRY.md)明确独立 CheckedValue 与 ValueContext，支持 String/Bool/Int 和 schema struct/enum，不接旧 Value/Vm 执行。源码限共享 checked_value.rs、lib.rs、Cargo.toml、tests/checked_values.rs；其中两文件新增，lib 仅导出，既有 HIR 路径依赖由 dev 移到正常依赖，无外部包。

十项显式限额区分每值逻辑规模、同上下文保存/引用和累计 work；共享子树按逻辑出现次数计算。普通宿主 Clone 与受计量 copy 分开，访问先检查完整父值。失败已耗 work 不退，四项保存/引用计数不部分提交；不声称控制释放、任意新上下文或整个进程内存。[实现记录](docs/config-checker/CHECKED_VALUE_RESULT.md)列具体 API、预算与边界。

正常依赖 `cargo check --lib` 通过；[首次完整 VM suite](target/verification/checked-value-tests.json) **68 passed，0 failed**，分别为47新集成、3私有算术、9既有 VM 和9既有限额。审阅后只将原同 schema 异 ID 反例增强为同形，[定点复跑](target/verification/checked-value-nominal-test.json)1 passed、0 failed，生产未改；没有再跑整个 suite，47用例数不变，定点复验不增加为第69个测试。三个 Rust 文件最终 rustfmt --check 均通过。本轮不重计225的158项结果为新产品验收。

[V2 preparation](docs/config-checker/V2_PREPARATION_REGISTRY.md)只完成候选契约登记，后续源码未实施。旧 Value/Vm/control/Instruction/writer 与锁不在本轮修改范围；[本批最终核验](target/verification/checked-value-final-checks.json)通过，范围外55输入、六项原语言/C1/基线文档、12原产物与10固定证据的哈希保持，43文档939链接无问题。原基线不刷新，其他人的编辑保留。没有游戏运行或构建；配置检查器、34项产品验收和独立机交付仍未完成。

## 后续交付：V2 静态准备与 Qi 锁定兼容验证（版本253）

2026-11-13，用户采纳 V2 范围并授权登记后实施、旧入口早拒绝、指定回归和 V3 范围提案。需求253 ready、英文门禁及59输入 preflight 完成后，各 owner 只修改互斥的九文件；[实施登记](docs/config-checker/V2_IMPLEMENTATION_REGISTRY.md)和[V2结果](docs/config-checker/V2_RESULT.md)记录准确 API、范围与验证边界。

Typed 模型保存 schema/完整签名，owned preparation 产生不可变 VerifiedProgram，覆盖现有50指令及全函数 CFG/初始化/类型流。独立 lowerer 先检查完整原始 HIR，再受限生成、prune/重定位；旧 VM 五入口与 writer 共用 legacy 早拒绝。显式准备/降级额度各自独立，没有新增指令、协议号、聚合执行或 reader/codec，旧 lowerer 逻辑保持。

生产库及指定共享 `--all-targets` 编译通过；共享实际 **179/0**：build单元1、新writer6、bytecode单元53（旧8+lower44+verifier私测1）、prep34、旧schema_rejection11、VM单元12、V1 checked_values47、旧限额9、新profile6。既有测试是本轮重跑，不把历史V1的68项另加进总数。

原 Qi `--locked` 测试在执行任何测试前退出101，原锁缺少V1依赖提升后的VM→HIR记录；[结果](target/verification/v2-qi-tests.json)与[日志](target/verification/v2-qi-tests.log)保留。因本轮禁止修改原锁，另建 `target/verification/v2-qi-compat` 薄清单工作区，以 path 直接引用原 lib/bin/tests 源码且使用独立锁，没有复制源码；[隔离59/0](target/verification/v2-qi-isolated-tests.json)及[兼容说明](target/verification/v2-qi-compatibility-note.json)只证明这组原源码的兼容测试通过。总计 **238项独立测试通过、0失败**，原锁定工作流仍未修复。[一行锁补丁](target/verification/v2-qi-lock-update.patch)通过 `git apply --check`，未应用。

[最终范围与保全门禁](target/verification/v2-final-checks.json)通过：其余54输入、V1四文件、六受保护文档、12原产物和10固定证据保持；原基线未刷新，46文档991链接无问题。原Qi锁定命令仍被原锁拦截，未应用补丁。其他人的修改与历史记录保留。[V3](docs/config-checker/NEXT_CHECKED_EXECUTION_V3.md)仅为下一批范围提案，完整C1、配置检查器、34项产品验收和独立机器交付未完成。没有游戏运行或构建、源码快照、恢复、提交、发布或远程写入。

## 后续交付：V3a 受检执行与原 Qi 锁修复（版本266）

2026-11-13，用户确认需求 **266 ready** 后按[V3a登记](docs/config-checker/V3_IMPLEMENTATION_REGISTRY.md)实施共享VM八文件及Qi原锁一行。独立 checked engine 只执行真实 VerifiedProgram，50种既有指令全部有处理与测试，其中 InputLine 在读取前拒绝；支持标量/文本/控制流和固定OptionInt/ResultInt，Try保留Err来源。宿主名义值可经参数、local、call和return传递，仍没有聚合新指令或Qi聚合语法。

宿主完整签名与同schema身份/缓存逻辑策略先验检查，整批copy/work、帧/槽/容量预检早于首个复制和建帧。后项错误及预检失败以公开快照验证零reference_copies、零peak_frames、零instructions，不宣称观察到所有物理分配。所有调用共用累计执行和值预算；槽限额覆盖全部同时存活帧，文本内部扫描/复制及输出先计费，失败不返回部分输出。取消与绝对deadline仍为协作式控制。

生产库检查通过；本轮实际共享 **229/0**，即既有179项+新增值22项+三份执行集成27项+control私有1项。原Qi `--locked --offline` 回归 **59/0**，总计 **288项独立测试通过、0失败**，见[V3结果](docs/config-checker/V3_RESULT.md)。增强Named真实callee后的host定点9/0为原用例复验，不重复加数。本轮只补齐Qi锁中VM→HIR一行；版本253当时的原锁退出101、隔离59/0和补丁未应用记录全部保留，不追溯改写。

[本轮核验](target/verification/v3-final-checks.json)已通过：状态为v3a_checked_execution_verified_original_qi_locked_workflow_repaired，九路径为四个既有文件、五个新文件；其余59输入、六受保护文档、12原产物、10固定黄金及V2失败证据保持，八Rust文件格式和最终指定共享全目标编译通过，49文档1033链接0问题。原基线不刷新，其他人的编辑保留。[下一片依赖](docs/config-checker/NEXT_PRODUCT_DEPENDENCY_V3B.md)仅提案；完整C1、Qi聚合语法、List、系统I/O、通用runner、codec/reader及配置检查器未完成，34项产品验收与独立机器验收全部未执行。本轮未运行或构建游戏。

## 2026-11-13 V3b：真实 Qi 聚合源码

需求277 ready及英文执行门禁后，按十九路径登记完成struct/enum/字段/语句match和原CLI有限checked管线。共享348+Qi70，共418独立测试通过；新增50项；十九Rust格式、指定共享及Qi全目标编译通过。独立交叉审阅修复一个match-break返回误判，修后Qi70项通过。真实源码check及两run输出5。清单/锁、其余55输入、原文档/产物/黄金与历史记录保持；产品34项及独立机仍未执行。详见[V3b结果](docs/config-checker/V3B_RESULT.md)和[最终核验](target/verification/v3b-final-checks.json)。本轮无游戏构建运行、源码快照、恢复或远程写入。

## 2026-11-13 需求286：四项设计与用法

新增[聚合示例用法](docs/config-checker/QI_AGGREGATE_QUICKSTART.md)、[剩余交付顺序](docs/config-checker/POST_V3B_DELIVERY_ORDER.md)、[List设计候选](docs/config-checker/LIST_V1_DESIGN.md)、[本地I/O与34项验收映射](docs/config-checker/LOCAL_IO_ACCEPTANCE_SCOPE.md)，系统草稿同步候选澄清。已有示例check与两种run均exit0/输出5，无Cargo重跑。新契约未采纳、源码未改；List深度公式经独立审阅修正，预算/平台未知和报告预检矛盾如实保留。原SPEC/C0/C1、源码/清单/锁与历史产物记录保持，产品验收全部未执行。见[最终核验](target/verification/post-v3b-final-checks.json)。

## 2026-11-13 需求301：List采纳与四项具体登记

用户选择全部四项，采纳List V1推荐设计及报告预检B。新增[List准确实施登记](docs/config-checker/LIST_V1_IMPLEMENTATION_REGISTRY.md)、[本地启动与预检](docs/config-checker/LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)、[资源预算](docs/config-checker/LIST_V1_RESOURCE_BUDGET.md)，九份既有文稿同步当前状态，286记录保留历史。定位16现有加12新增测试路径，新API及实验额度明确为建议，本轮不实施源码。

预算分别核算split批量构造、append累计槽、动态引用及报告packing条件，未把已知分项当完整AppLimits。精确授权、argv边界、缺失location、固定预检结果与私有回执、最终发布重查均登记验收。新[核验记录](target/verification/list-v1-registry-final-checks.json)单独保存；74源码/清单/锁、原规格与历史产物保持，无Cargo重跑，34项产品验收未执行。

## 2026-11-14 后续364：工件CLI与真实故障验收

需求账本364和同会话英文执行检查通过。新增qi-config-check --artifact绝对本地v11 Application入口，独立有界文件绑定、有限codec/准备、同一AppControl及截止时间；不增加业务读权，无坏工件源码回退。保持原嵌入源入口、业务main.qi和shared源码不变。

真实输入ReadData ACL拒绝、输出CreateFiles拒绝、stdout断管道及三个发布阶段实际kill均完成。CreateFiles发生于预检后、发布授权前，实际exit70（PT-21期望2仍为缺口）；断管道实际232/Published、完整报告保持；sync/授权后kill可留完整自有tmp，OS改名后kill保留完整最终报告。原DACL字节恢复，仅OS重算自动继承元数据位，未冒充完整SDDL文本相同。

shared七包464、Qi三包151、release13通过；release中11重复，去重617，最终0失败/0警告。新release还直接运行329已保存的v11工件并得到原1251B黄金报告。新exe SHA256 9C24126ED8714A4CC7C928A6DF472511A9BDE98949A7A3784171DA77CBB1E0A8；新target/verification/continuation-364-build隔离，旧包/证据154条保护记录全部保持。

新增docs/config-checker/ACCEPTANCE_STATUS_364.md（34条原ID/场景/判据不改；23完整、9部分、2未验）及CONTINUATION_364_RESULTS.md。最终证据target/verification/continuation-364-evidence.json。保留全部失败尝试，未构建或运行游戏、未复制生产源码、未覆盖历史、未提交发布部署。原建设日志只追加，并核验原字节前缀哈希。

独立Windows目标尚未提供且本次指定发现范围未找到可运行环境，PT-31/32仍未验、PT-34部分；保留329-r2原包供后续真实目标执行，不把同机结果冒充独立验收。

### 364最终补强：错误诊断期间工件持有

终审发现run返回错误后绑定会先于main最终stderr提示释放，已改由main持有成功加载的工件，提示写完再drop。新增真实4096B管道回归，仅读32B、最终5851B诊断尚未排空时write-open仍拒绝32，结束后释放且工件身份/完整字节保持；坏工件未成功加载的局部绑定不包含在此持有者范围。

最终verified收据为shared464、Qi152、release14（12重复、2新增重型边界），去重618，0失败/0警告。最终exe SHA256 49939E8D6A83BEC4A8FB3E339A97FDDE36ACE4D92874B16B0B23D562FDB407EB；90条源码哈希库存SHA256 032A8943723F270795B5FC2D3D922B4243F3EA319439567D09D34D142E5672DD。前述9C241首个成功release及其哈希库存另行保留作为补强前历史，最终构建以qi-tests-verified/release-verified及当前CONTINUATION_364_RESULTS.md为准。再次用最终exe执行原329工件，1251B黄金保持。独立机缺口、PT-21实际70差异和34项状态不变。

## 2026-11-14 需求367：PT15/26/27与输出出口后续

同会话需求367确认ready、英文执行检查通过，用户选择四项继续；按CONTINUATION_PT15_27_REGISTRY登记实施。结构化输出故障出口2，真实CreateFiles ACL拒绝已证实无最终/临时、原文件保持；已Published stdout及错误提示stderr断管道保持终端故障70，未把所有Application错误粗暴映射为2。

真实Qi main.qi以完整有界候选和精确partial checkpoint替换过量固定预留，保持1MiB、各VM和host限额。规则76案（59非法、17有效），产品资源21个±1坐标加2个跨文件回归共23案；另规则文件/行域6案计在76内。最终实际exe99个独立OS进程全部通过，冻结364 exe三案均复现旧898诊断提前截断且哈希保持。

Qi三包159通过/5忽略，共享七包464通过，release专项23通过（19重复、4新增重型），去重627，最终0失败/0警告。新exe SHA256 01FE1358A18E65ACF75F755489B18CBB4DECFF6B7F0351B72E8275C4811B79F7；92条源码库存SHA256 A68067C9A7779A51D74763F0F669ABE857DE09D283CAEB618A442D786AF3E595。6个登记旧路径修改、2个新测试，共享源码/manifest/lock未变；172条历史保护记录保持，原日志38723字节前缀另核验，所有失败尝试保留。

新结果docs/config-checker/CONTINUATION_PT15_27_RESULTS.md、新34行状态表ACCEPTANCE_STATUS_PT15_27.md（原前三列逐字保持，26完整/6部分/2未验）、INDEPENDENT_WINDOWS_MINIMUM.md及最终target/verification/continuation-pt15-27-evidence.json。独立信息页只需目标身份、现有入口或现成VM与客户访问方式、客户系统自有NTFS目录；无需云端。本轮未重新发现环境或远程执行，PT31/32未验、34部分。旧329-r2包和历史结果均不覆盖；未构建/运行游戏，未复制生产源码、未新依赖/打包/提交/发布/部署。


## 2026-11-14 — 需求370 PT-18/21/23/28/30后续验收

用户选择四项，同会话门禁ready。修改运行器5源、新增3测试，Qi业务/共享源/清单锁不变；95项库存SHA256 0EC013958D70749DABA59BB53C72383C6C5EC04967FE78B2728E04E307142887，新release SHA256 8760206CAD6594FDAD6118273EAFA448E72F0B5C9B0E46745017BE383679255B。

最终Qi178、release38、共享核心464次通过，0失败/警告；去重646项。40案参数、8故障集成、4真实OS故障子进程与两组实际黄金绿→红→绿通过；WriteFile5及Cleanup5单列，清理失败真实保留1自有tmp。三次32×8192B完整进程耗时 0.2597786/0.2273569/0.2295341秒，报告逐字一致；5秒仍候选，性能部分。累计30完整/2部分/2未验，独立Windows/缺依赖/本轮新包及独立引用未完成。

结果 docs/config-checker/CONTINUATION_PT18_30_RESULTS.md；状态 ACCEPTANCE_STATUS_PT18_30.md；索引 target/verification/continuation-pt18-30-evidence.json。5840历史记录保持；本日志仅追加，旧40620字节前缀需最终审计复核。无游戏/生产源码副本/提交/新包/部署/远程操作。


## 2026-11-14 — 需求373 当前构建使用与交付准备

用户选择四项。新增CURRENT_BUILD_GUIDE.md，提供当前exe直接命令、公开规则及配置示例、独立Windows三字段及目标命令、旧329-r2到当前构建差异、5秒阈值评估。Windows PowerShell 5.1实际运行正常/业务问题/报告已存在三案，OS出口0/1/2，固定报告及原件身份检查通过。指南前三个PowerShell代码块逐字执行，报告golden匹配，四块均经5.1语法验证。示例采用新GUID目录及公开合成输入。

旧ZIP内13 payload核验、静态PE直接表及86到95项库存比较完成，交付更新范围已列。三次历史性能均值0.2388899秒、最慢0.2597786秒，5秒建议条款待确认。目标三字段待填写，PT31/PT32待实测，PT28/PT34仍部分。当前exeSHA256 8760206CAD6594FDAD6118273EAFA448E72F0B5C9B0E46745017BE383679255B。本轮证据 target/verification/current-build-guide-evidence.json。

## 2026-11-14 — 需求376 巡检P0与语言成熟度

用户确认巡检计划并授权P0，同时要求比较导入方式、列出Android精确工具链、建立三实现共用夹具。实施已新增9个业务与核心文件，Cargo.lock登记本地包。Qi承担字段、编号、状态、排序和筛选，Rust承担按名绑定、受检值转换和操作控制。

最终普通测试15通过、0失败，显式release容量1通过。100与1000条代表性恢复、筛选、编辑均执行，1000条新增返回容量错误。共用参考夹具74快照和25操作步通过独立校验。Android文档5段PowerShell静态语法通过。

首轮实际Qi编译的CR转义错误已通过字符构造修正。还修正了技术容量预检、输入逐记录控制检查、恢复借用编码和嵌套控制错误分类。原始尝试和最终日志保存在target/verification/inspection-p0-*.log。

P0_RESULTS.md记录实际API、实验额度、单次容量诊断和边界。IMPORT_STRATEGY.md保留首版完整恢复替换，并比较追加与真正多设备合并。ANDROID_TOOLCHAIN.md提供精确候选版本及待执行步骤。共用成本CSV保留真实工时待采集，Go/C#产品结果继续pending。

本轮验收范围为P0内存业务与宿主，P1存储、完整GUI和手机执行继续按后续阶段验证。语言成熟度差距包括表达与模块、标准库和SDK、开发工具、平台交付、兼容与性能画像、公开文档和生态。当前结果见docs/inspection-records/P0_RESULTS.md。
## 2026-11-14 需求379 语言、SDK与双平台交付

用户要求P1及四项后续、六类成熟度缺口一起实施。落地严格JSON/SQLite会话、实际74快照与25操作夹具、模块与本地依赖、短路与结构相等、泛型/局部闭包/Map/有限Float、可复用宿主SDK及四种Qi Application服务、项目工具/LSP/DAP/VSIX、本地标准库、Windows与Android巡检软件。

最终共享471、Qi281、显式release重型5项通过，共757个独立Rust测试。10000条追加研究实际Run阶段RecordLimitExceeded，10404微秒，三阶段计量完整。默认CLI Map10键成功，100/1000键到100000指令额度并保留真实用量。真实VSCode宿主11项与VSIX隔离安装通过。

Windows静态CRT发布程序真实UI12步通过，实际SQLite读锁引发保存失败时草稿和旧库保持，释放后同按钮重试只增加一次revision。最终APK9阶段UI通过，旋转及后台kill进程重建导出成功。实际WindowsGUI导出、最终APK恢复编辑导出、WindowsGUI恢复及再次导出，独立JSON逐字段核对中文/emoji/CRLF/状态/编号一致。

交付dist/qi-inspection-379.zip、qi-inspection-android-379.apk及qi-language-0.1.0-379.vsix。ZIP35文件身份核验，PATH只含Windows系统目录时包内示例及System32制品运行通过。APK双ABI优化库、v2 debug签名、16KiB ELF/ZIP对齐及包内payload身份通过。

能力边界包括局部闭包、线性Map及复制成本、本地path依赖、Typed DAP与slot名、合作式控制。arm64真机、独立干净Windows及公开生态需要实际目标和使用记录。详细结果docs/MATURITY_RESULTS_379.md，证据target/verification/maturity-379-evidence.json。

## 2026-11-14 需求382 函数值、千级Map与语言对照

用户选择四项后续，变更381由需求382确认。新增完整函数schema、按值捕获环境、间接调用、程序身份和v13编码，Qi源码支持返回、参数及struct/enum/List/Map保存函数值，SDK可跨调用复用，DAP可展开捕获。独立审查发现的四项泛型推断问题已修，13个原失败与对照进程复验通过，三个完整文档示例12步通过。

Map以一次不可变List重建替换循环append，并为Int/Float/Bool/String键提供受预算原生顺序扫描。保留原CLI100000指令/1000ms，10/100/1000项全部成功，分别499/4189/41089指令，发布CLI进程23.9722/19.8386/31.0403ms。旧v12的100/1000项触及100000指令。SDK旧1000项实际ReferenceCopies拒绝，新v13通过，profile与失败用量分别登记。查询O(n)、累计插入复制O(n²)边界保留。

Go与C#两份真实独立程序执行原74快照和25操作步，各三轮，共594项通过。记录环境、构建和进程耗时、源码行数与哈希。范围为严格JSON和内存业务，人工工时为空，SQLite/UI/Android的跨语言成本待采集。原夹具与独立静态期望保持。

最终共享七包483、Qi七包311及显式release边界5项，共799个独立Rust测试通过。新Windows静态CRT发布软件本机UIA12步通过，真实SQLite读锁失败保草稿和旧库，释放后只提交一次。新APK API35 x86_64模拟器9阶段通过，旋转、进程重建、整库导出、候选清理和旋转设置恢复均有实际证据。VSCode真实宿主11项、实际LSP客户端及VSIX隔离安装通过。

交付dist/qi-inspection-382.zip、qi-inspection-android-382.apk及qi-language-0.1.0-382.vsix。APK优化双ABI、v2 debug签名、16KiB ELF与ZIP对齐及包内原生库身份通过。软件接入脚本支持显式设备和只读预检，用户因没有手机明确暂缓真机验收，独立Windows目标仍待提供。本次AVD已结束，设备接入命令和状态见DEVICE_ACCEPTANCE_382.md。

Qi七包及共享改动四包格式通过。全共享格式检查列出lyi_diagnostics既有样式差异，其SHA256与379库存一致。379六项历史产物保持，建设日志按字节追加并核验原前缀。完整结果docs/CONTINUATION_382_RESULTS.md，最终身份库存与证据target/verification/continuation-382-evidence.json。
382最终包核验补充完成。首候选发现CLI版本横幅读取列表遗漏v13，已修正并加入既有制品回归断言；首候选ZIP及目录保留在target/verification/continuation-382-package-first。最终ZIP6692271字节、SHA256 85748866b4a3ff19aeca7a368f5a71cbf790a11b5818dbae96bf6a7509f2c574，38个payload身份及PATH仅Windows系统目录的6个真实进程通过，返回闭包、Float和System32制品运行均完成。最终CLI475d9b9a0b7ca27b10f87a28bd35a79123fdc551b9455047830adf161cb657c4，GUI7699d80698827ca828df1ebc2ddd71c44742529a4ce29984d96b3ea493846775，APK15704c57668153a3a402d9f1375301704378669c8822cec99d666adeab25bf01。主APK之外的配套AndroidTest APK亦已重建，设备执行状态仍按前述实际范围登记。
## 2026-11-15 需求385 实施及打包准备

用户选择四项后续，正式需求385确认变更384。Qi业务工厂返回按值捕获配置的函数，巡检Engine在后续写入中复用受检闭包。Windows新增本次会话处理备注开关，默认关闭。开启后编辑与导入候选需填写已处理备注，规则拒绝保持草稿和原库，规则切换使旧预览失效，历史记录仍可读。

三个平台核心包编译检查通过，核心38项及原74快照25操作步骤通过。联合七包317项通过、0失败，9个默认忽略入口沿原配置保留。新增6项测试含真实SQLite读锁造成提交失败、同草稿释放重试和规则切换边界。本批Windows发布版及独立机器验收包进入构建准备，当前尚未宣称其UI完成。

复合键与长字符串Map测量固定旧382编译器和原完整CLI预算。Go/CSharp扩展真实SQLite存储及同一夹具，结果在后续本批验收补记。独立Windows入口已在开发机完成只读预检，未收到独立目标连接。手机真机继续用户暂缓。历史379和382交付物保持，本批新输出使用385路径。

385打包前补记。独立审查发现Serde位置数组及enum对象表达会绕过原JSON对象和status字符串形状，已在codec通用map-only visitor与Status字符串visitor修正，新增负例和正例后最终七包317项通过、0失败。Windows及双ABI原生库按修复后源码重建，旧候选EXE单独保存。Map正式24组、813进程及独立核对通过，Go/CSharp SQLite三轮618项与468份数据库只读静态期望核对通过。用户现已提供网易UU远程既有云计算机并授权实际验收，当前传包及目标环境准备进行中。

## 2026-11-15 需求385 目标接入与Android最终验收

用户提供已连接的网易UU远程云电脑，既有独立Windows10 x64目标CLOUDCOMPUTER，未另行开通机器。通过UU发送同一385验收ZIP，在目标核对原包6735575bytes/SHA5702983c…与GUI SHA7db6b281…一致，40个产品文件manifest通过。测试依赖使用固定官方PowerShell7.6.9便携ZIP及Python3.14.3按用户安装，目标再次核对上游SHA；两者仅用于验收。云规则专项8阶段已通过，原通用流程前8阶段通过，第native-export因脚本选错同ID地址栏而等错路径失败。产品反馈已导出默认Documents路径，第一轮失败与所有原始日志保留，接下来只修验收对话框定位并以新路径复测。

Android385最终APK实际完成API35/x86_64模拟器9阶段，378条ADB命令、PID4992→6176，基线4条保持、新记录5、revision7→9、五份SQLite quick_check、导出与数据库全字段一致。双ABI原生载荷与最终发布构建一致，ELF及ZIP16KiB对齐、apksigner v2 Debug签名核验通过。metadata已生成，本轮自有AVD正常关闭。arm64手机按用户安排暂缓，不计模拟器为物理真机通过。最终七包格式检查通过。


## 2026-11-15 需求385独立云电脑验收完成

用户提供的UU远程云电脑已实际执行验收，目标为CLOUDCOMPUTER / Windows10 10.0.19045 x64交互Console会话。测试支撑工具使用独立核验并另行传输的官方PowerShell7.6.9和Python3.14.3（SQLite3.50.4）；工具用于验收，不是巡检软件运行依赖。首次规则专项8项通过，最终通用12项通过。原始证据位于target/verification/cloud-windows-385-return/evidence及cloud-windows-385-fifth-return/evidence，最终独立审计continuation-385-cloud-final-independent-audit.json通过。

保留前三轮通用8项通过后native-export失败与第四轮9项通过后native-import-preview失败的原始记录。修正前述“初步可能选中地址栏”的假设：第二、三轮trace确认真正文件名host/edit均显示请求路径，第三轮额外窗口显示旧默认文件巡检记录.json的覆盖确认，同时受控写探针通过。没有确认覆盖旧文件。第四轮改用验证PID/HWND和焦点后的真实键入，导出成功；第五轮补充实证Open旧式1148控件分支，完整导入、恢复与再次导出成功。

最终只读独立复核核对18项身份、151B与167B两份导出全字段、SQLite quick_check和单slot1/storage1/revision4。三次native dialog全部完成且各一次invoke。规则8项采用首轮已通过证据，本第五轮没有重复计入规则测试。产品GUI始终为7db6b281306b172770a6c577d3af6d288c4fd72ca7e045aef495fa05f3872d90；原first结果、旧验收输入和旧helper保持不变。

成功执行的完整helper46403B/SHA256 3f4b1b34c53ab392e57598cd48bfee541f8c3771557df2988548dbd36df4324e按原字节回填verification/inspection-records/windows-check.ps1，并保存回填前备份。相同helper在本机中文路径重新跑12项全部通过，证据windows-entry-385-unicode-final/result.json。产品源码和二进制未因验收脚本修正发生变更，317通过/0失败/9默认ignored的产品回归结果继续有效。

新独立验收包dist/qi-inspection-windows-acceptance-385-r2.zip为6739297B，SHA256 99fe9dcd64150cebcb3c4887d074d91a2f6ec0ef7f9243c1efbc73d677010aa3。其MANIFEST明确verified_on_user_provided_cloud并引用实际目标12项、首轮规则8项及证据身份。原385验收包与r2目标元数据回填前ZIP均保留；产品ZIP保持a963937e2636351d69d5735dbcdf258e37931a030bbacb94cb52cbf3f53cf047。验收软件按流程关闭，云会话和D盘证据保留。手机arm64真机测试仍按用户要求暂缓，Android运行验收仅登记API35 x86_64模拟器九阶段。


## 2026-11-15 需求388四项交付

需求388 / 变更事件386 / session-5f67b37e6dc7。用户选择全部四项后续：语言对照、Java独立业务和SQLite、稳定发布缺口表、Windows一键验收。沿用现有巡检规格和385证据，root维护账本、英文执行简报及最终索引；任务分别负责Java、新入口、对照和缺口文档，独立审查另行只读核验。未改共享VM、语言前端、Android工程和产品二进制。

新增docs/LANGUAGE_COMPARISON_388.md和docs/STABLE_RELEASE_GAPS_388.md。对照覆盖C/Rust/Go/Java/C#（语言）/.NET（平台）与Qi的相同维度，依据当前源码、实测和官方资料，不以旧根文档抹去已实现的List/Map/闭包/build。Qi适合嵌入自有软件的受限规则，成熟语言通常更适合依赖完整生态的通用应用；不宣称Qi全面优胜或已达到稳定生产语言成熟度。缺口表给出状态、P0–P2优先级和具体验收条件；现有CI尚未持续覆盖385全部七包及平台专项，是后续真实缺口。

Java新增四类源码、依赖锁、专用runner及说明，共7文件；原74快照、四组25步操作和104份fixture保持。每轮99业务项加4个SQLite专项，三轮309通过/0失败，3次新JVM重开。独立Python只读核对234个静态expected库和12个专项库；另一个审查任务重新打开全部246个实库、核对报告/依赖/编译类/静态expected及拒绝code+layer，未发现阻塞缺陷。真实读锁导致writer提交SQLITE_BUSY，rollback保留旧payload/revision/草稿/库字节；释放锁后同候选仅提交一次。版本拒绝、损坏payload、双实例revision冲突及重载重试均通过。证据continuation-388-java-sqlite-first和continuation-388-java-independent-review.json。

使用已安装Microsoft OpenJDK17.0.14+7，固定sqlite-jdbc3.50.3.0/SQLite3.50.3、Jackson Core2.18.2、SLF4J2.0.17，保留发布方校验与强SHA256锁。首次依赖下载约20.016秒；三轮进程约75.098/1.830/1.868秒。首轮较长原因未定位，不编造JIT或杀毒解释，不用此数据排名语言；人工有效工时空值。Java覆盖冻结夹具的业务和SQLite协议，完整V1 request/rules/UI、任意DDL、WAL损坏、CommitUnknown与强杀恢复不在本次覆盖内。

Windows一键入口使用系统PowerShell5.1引导，自动检测PowerShell7/Python3 sqlite3、交互桌面和包身份，独立证据目录，缺依赖exit2、UI未运行；保留真实子进程退出码，不自动安装或永久更改PATH/执行策略。源位于verification/inspection-records/windows-acceptance-one-click.ps1、开始验收.cmd、package-windows-acceptance-one-click.ps1，新验收包创建在用户已指定的dist。

初388显式Python命令管道通用12+规则8通过，随后实际无参数Shell关联启动通用9+规则8后Open拒绝：节点为ControlType.Pane、Win32 Button/id1、patterns为空，前后trace相符。保留原388 ZIP和失败记录；新增windows-check-388.ps1兼容副本，仅Complete-InspectionFileDialog改变，严格验证控件PID/父对话框/类/id/名称/enabled后支持一次有时限BM_CLICK，其余优先Invoke。原385三脚本和制品不动。包装器在独立证据harness中使用新副本，40个产品文件保持逐字节相同。

字节探针还确认PS5启动的PS7继承gb2312，导致子stdout中文乱码；新入口在安全EncodedCommand内显式UTF8。中文/emoji/引号/字面量$()往返和exit37保留探针通过。r2冻结后缺PS、缺Python、损坏manifest三负例均exit2/passedfalse/ui_not_run，包只读审计49文件/48 payload及40产品身份全部通过。

最终388-r2实际无参数Shell关联启动通用12+规则8/exit0（oneclick-388-r2-default-return）。独核确认两份导出、fixture逐字节、SQLite generic revision4/rules revision3；Open确实以Pane+空patterns的Button走一次BM_CLICK通过，stdout严格UTF8。r2显式Python第一次命令管道在native-export的前景激活检查失败，通用8+规则8/exit1，尚未键入或调用保存；保留一键验收 388 r2 实测，不推断产品或Python故障。随后同一冻结r2、相同Python参数改用可见窗口正常完成通用12+规则8/exit0，证据一键验收 388 r2 可见窗口。两次成功均为当前开发机Windows内核10.0.26300 x64，本轮未在云机重跑388入口；385在CLOUDCOMPUTER的12+8另属历史独立目标证据。

最终dist/qi-inspection-windows-acceptance-388-r2.zip为6758144B，SHA256 37277b436b394743091d903baf7c37c2eef3723edc2a62caff7dedb4b0fb6a86；包装器63a80eccf0339d1db4e4356536a09c3689ab98e91f7fca9eebd561b8d779682e，新兼容helper c0cb0aa79edce8c7f966935bece74c74f906c3d4eb45c6b0bf2cadae407e6949。原385产品ZIP a963937e2636351d69d5735dbcdf258e37931a030bbacb94cb52cbf3f53cf047及GUI 7db6b281306b172770a6c577d3af6d288c4fd72ca7e045aef495fa05f3872d90保持。手机arm64按用户安排暂缓，模拟器结果不计物理真机。

最终汇总docs/CONTINUATION_388_RESULTS.md，README当前导航更新。保留本日志原54701字节前缀；收尾重新核对139项受保护文件、明确选择的源码库存和新制品/证据身份，并登记continuation-388-evidence.json。没有为本轮重跑Cargo或创建Git提交：本轮不改Rust产品源码，385的317通过/0失败/9默认ignored继续作为既有证据，388新增验证单独计数。具体边界、复现方法、包使用说明和原始失败均可由总表追溯。

# 需求391施工记录：CI、兼容政策、Java诊断与SQLite恢复

2026-11-15。变更事件389、账本390由用户四项选择确认升为391，session-5f67b37e6dc7。交付总表为docs/CONTINUATION_391_RESULTS.md；完整证据索引为target/verification/continuation-391-evidence.json。本段追加于原日志60171字节之后，保留全部既往内容。

## 1. 施工摘要

四项均已按本轮确认范围实施。新增完整CI和独立平台job、源码绑定的兼容与升级回滚政策、可复现Java阶段诊断、真实SQLite强杀/WAL/提交不确定恢复覆盖。验证使用Qi工具链与巡检软件。当前七包336通过、0失败、10登记ignored，Windows20阶段及Android9阶段通过。

## 2. 输入基线

沿用巡检SPEC、ARCHITECTURE、DELIVERY_PLAN与388冻结记录，新增docs/CONTINUATION_391_PLAN.md登记。本会话root补充并核验纯英文EXECUTION_BRIEF.en.md，未向其他代理转交。continuation-391-baseline.json登记546个指定历史保护文件和日志60171字节前缀。root串行持有Cargo及平台操作权，工作者各自拥有CI、Java、存储路径，互不回退修改。

## 3. 计划与交付

CI主入口实际执行七包，按target解析最低测试数、忽略名单、返回码及无过滤；平台零用例只算host编译。原CI逐字节移存ci-legacy.ps1，旧source/v10门禁保留。工作流拆成核心、交互Windows和指定Android模拟器job；主入口验证当前软件。

兼容政策区分源语义、组件版本、Program身份、磁盘reader/writer、JSON/JNI及存储版本；明确预1.0源码、两份lock与工具链成套身份、错误拒绝、升级及回滚。固定writer生成样本和旧v10黄金分别说明来源，CI不刷新冻结输入。

Java新增诊断runner和副本计时，原388源码/依赖/夹具/证据保持。存储仅作必要生产修正：Store::open在连接与PRAGMA前检查同路径WAL，非空拒绝为UnexpectedWal，属性失败/非普通文件为InspectWalFailed，原文件保全；正常DELETE/FULL契约保持。

## 4. 主要变更

主要源码为scripts/ci*.ps1、scripts/ci-contract.json、.github/workflows/qi-regressions.yml、verification/compatibility、CLI固定消费者、SDK公共消费者、store.rs及仅cfg(test)的store_recovery_tests.rs。Java新增run-java-latency.py、LatencyTrace/LatencyProbe和诊断报告；新增只读存储审计工具。root维护本轮计划、报告、兼容政策、README、英文简报和日志。公共Store签名、业务协议号、共享VM及旧分发包保持。

## 5. 验证与测试结果

核心CI实际336/0/10，含新CLI7、SDK1、存储父测试11；兼容政策103/0。独立重新解析51个target汇总，130检查0失败；341个源码与输入在三个实际job前后及当前一致。旧v10输入18文件完整包含。24合成CI门禁控制通过，独立Android设备保护控制通过。兼容对照正常103/0，四个单点破坏各103/1并只命中预期字段；46个原文件保持。

Windows由正常可见控制台启动当前源码的新x64程序，12通用及8规则阶段通过；独立61检查0失败，程序哈希及两份数据库只读快照一致。此为开发机本轮结果；独立云电脑实测仍引用385原证据。

Android使用新的x86_64原生库与APK，API35专属emulator-5580，只读overlay。安装前只读核验serial/qemu/API/ABI/APK，九阶段add、edit、filter-match、filter-empty、restart、picker-landscape、export-rotation、export-process-recreation、export-cancel-cleanup全部通过。完成/导入/删除不由这九项推断。APK与设备前后身份受检；本轮模拟器已按PID、创建时刻、可执行路径和命令行核对后通过adb指定serial关闭，保留原AVD基盘。创建收据为CIM微秒精度，关闭时最初100ns精确比较被保护拒绝且未操作进程，随后按原收据精度精确核验并记录完整ticks；两次记录均保留。

存储主CI独立审计：15案例、8个强杀子进程、11数据库、3组WAL、96原始证据文件前后SHA保持；涵盖四事务边界及真实COMMIT busy_handler内强杀。完整WAL副本得revision1，损坏header/frame副本可能静默得revision0且quick_check=ok。Unknown用真实提交错误和仅测试的独立核对故障，恢复后再继续写；会话丢回执核对新或旧完整快照并拒绝过期预览。

Java两批各9JVM/12轮/1236通过，两批累计2472通过、0失败，1968个数据库独立核验；不是2472种新能力。原约75秒异常前22快照额外时间占97.50%，本次未复现。r2控制/插桩新JVM中位1676.7987/1732.4409ms；捕获718.1619ms初始建库COMMIT等待，不能解释历史异常。人工有效工时保持空值。

## 6. 偏差与修正

首轮存储10通过、1失败、1子进程入口ignored，原因是父读锁早于Store初始化导致未到COMMIT握手即退出；改为初始化完成后再由父加锁并握手到真实busy_handler后强杀，第二轮11/0，最终完整CI再次通过。首轮CLI未计额外展示LF导致6项失败，修正为仅去除一个末尾展示LF；保留原始CRLF、VM内换行和空行，旧样本不变，后续及主CI7项通过。

Android首次native构建通过，Gradle分发下载约200秒后按本轮wrapper精确进程身份停止，exit-1且ui未运行；复用已有Gradle8.11.1 ZIP，SHA256与wrapper锁定值一致，填充缓存后在全新second目录通过。未改版本或wrapper配置，首次失败、恢复收据及后续结果保留。此为构建环境恢复，无新增生产依赖。

## 7. 已消除风险

CI遗漏实际包、合法零用例被误报平台成功、过滤/ignored漂移、旧黄金遗漏、物理手机误选、APK/EXE与被测结果身份脱节均设明确门禁。损坏WAL被SQLite静默忽略后误当新完整库的风险通过pre-open拒绝及字节保全收紧。未知提交结果进入恢复流程，避免未经核对重复写入。

## 8. 剩余及暂缓

约75秒历史Java物理原因仍未确定。进程强杀不证明掉电持久性；本产品不宣称普遍WAL模式支持。Android真机arm64由用户暂缓；模拟器不替代真机。本轮没有配置Git remote或托管Actions运行，没有外部dispatch/commit/push，工作流配置与本机实测不冒充托管或新云电脑验收。原388缺口报告保留历史时点，其余生态和公开发行建设不自动视为已完成。

## 9. 重点路径与证据

docs/CONTINUATION_391_RESULTS.md、docs/RELEASE_COMPATIBILITY_391.md、CI.md、docs/inspection-records/STORAGE_RECOVERY_391.md、verification/inspection-records/comparisons/JAVA_LATENCY_391.md。target/verification/continuation-391-core-ci-first、windows-platform-first、android-platform-second、java-latency-r2及storage-independent-core-ci为主要收据目录；首轮失败保留。

## 10. 验收说明

以本轮报告、实际平台收据、各项独立审计和最终索引核对交付。所选源码清单为原388的1069输入与本轮实际CI输入、明确新增文件的并集，不宣称全盘扫描。最终门禁核验原546历史文件、60171字节日志前缀、全部选定源码和规范证据身份。

## 11. 打包交接

本轮产物是源码、门禁、验证构建和证据，未请求新的产品发行包；385/388原分发包冻结。后续若用户要求新候选包，再按明确版本、目标平台与验收范围制作；不以target下的模拟器专用debug APK代替完整产品发行。
## 需求394：候选交付及本地接收完成，托管接入待授权回传

确认394，变更392、账本393，session-5f67b37e6dc7。用户明确选择四项后续并授权新候选包和必要Git接入。保留旧385/388/391包与历史记录，不运行游戏验证，物理arm64按用户安排暂缓。

交付dist/qi-inspection-394.zip（Windows客户包53文件），新中文与空格目录实际通用12+规则8阶段通过，CLI11命令通过。EXE与CLI重新构建，第二次构建PE导入检查未见动态CRT，首次动态CRT观察保留。新VSIX来自当前编辑器源码，包含规则385、兼容391/存储391、四个固定制品及冻结调用方，外部receipt与BUILD_INFO逐项锚定。

新dist/qi-inspection-android-394.apk含arm64-v8a及x86_64，11111335字节，SHA256 3394cecaba548e0c29afa19346d97234d458a3015c3ed986baeb61c00f6e3f83。原生及Gradle均成功，aapt中文绝对路径检查失败通过等SHA ASCII副本恢复。首次UI因settings尚未就绪0阶段失败保留；确认启动后第二次九阶段通过。自有只读AVD按PID/完整ticks/映像/参数验证后已关闭。Debug及静态16KiB对齐不代表手机或实际16KiB页设备运行。

开发者源码r2 ZIP含1327份清单文件及SOURCES.json，精确1328条ZIP及全新解压逐bytes/SHA核对通过，两个Cargo.lock及相邻共享62文件齐全。排除内部brief/CODEX_CONTEXT/AGENTS、环境盘点、Git和缓存。首次源码ZIP保留；r2仅因checkout attributes保留政策CRLF字节而修订输入。新解压r2目录完整七包CI336通过、0失败、10登记ignored，兼容政策103通过；公共SDK消费者另行1项通过，返回42、旧绑定拒绝、重绑定42，源码聚合前后均33f07971986d72581ea4f07ff274d945d5840879f85e4c938478ad1c510a5778。首轮错误将存储证据目录置于工程外，11父测试安全guard拒绝；改用工程自己的target/verification恢复，未削弱Rust保护。

Git候选aea0b441ce6e9c5afc416406f8bbce5a0fc6ccf6为无parent root commit，1264仓内blob与r2清单精确匹配，旧master/HEAD/index保持。第一轮暂存混入测试生成target、第二轮policy换行被属性归一化均由门禁在commit前拒绝；第三轮按manifest literal pathspec通过。私有sulinaillqw-cpu/qi-language实际创建，origin配置完成。实际push因OAuth缺workflow scope被服务拒绝。用户完成网页授权，但CLI取回token发生GitHub网络超时，本地结果不计hosted通过。当前按官方device flow进行恢复，后续服务结果另行追加。

Java原采样完成但归档中断，从C盘保留数据恢复11 JVM、13轮、367断言0失败，342+4库只读审计，4 JFR和452归档文件核对通过。最长COMMIT6.9696ms，历史75秒及391的718ms未复现，物理原因未定，人工工时null。本轮是系统I/O诊断，不冒称新增故障注入或所有执行阶段控制已完成。

当前缺口STABLE_RELEASE_GAPS_394.md保持388十一项映射并回填实际范围；registry、更多编辑器语义、容量profile、生产签名及长期外部使用继续列具体残余验收条件。源码包/commit内文档按冻结时点保留，最终本地报告为docs/CONTINUATION_394_RESULTS.md。

独立历史保全16项通过：2150旧文件、1127源码胶囊及67663字节日志原前缀匹配；收据target/verification/continuation-394-preservation-audit/result.json。当前为追加记录，原前缀不改。详细失败/恢复、制品身份与实际收据见394结果报告及最终总索引。
## 需求394收尾：真实托管CI通过及r3源码交付

GitHub设备授权回传成功，workflow scope生效，私有仓库真实推送完成。首次run43715983149保留failure原件：shared62、policy103和461源码身份通过，application_runner七项失败。真实8.3短TEMP在本机复现同七失败；仅修测试fixture的长路径规范化与自有目录清理断言，同短TEMP和普通TEMP各14/14通过，0ignored/0filtered，生产路径策略不变。

新r3源码ZIP2292899字节、SHA256 8011db7c16b88cde90851b1f26af89cbfb15bab1f8219fd1f5f8a2ed64ad5b5f；1327份负载加清单、1264仓内blob与461输入逐项核对。独立r3审核3198项通过，相对r2只变测试fixture和workflow临时目录观察，客户EXE/CLI/APK不变。child99de5bb54b4b60655a2862ef3d168d7779c1d68b以aea候选为唯一parent常规fast-forward推送，原master/HEAD/live index保持。固定IP重连reset两次保留，系统DNS恢复推送成功，无全局网络改动。

真实run43717567532 attempt1完成success：七包336通过、0失败、10登记ignored，兼容政策103、共享准备62通过；461输入前后逐项字节/SHA及聚合ad5dedbc355f7ad1d4f1ad4d52c1274285d2a271ee4514dcbafcdf8cbdc450e3相同。原始服务日志和artifact下载/API摘要绑定归入hosted-fixed-receipts。两托管UI job按push条件skipped，本机Windows20阶段/CLI11和Android模拟器9阶段分列，不混为云端UI实测。

本地冻结检查点5951文件、62制品经独立129项核验通过，8份可变文档按独立冻结副本回溯。2150历史文件、1127源码胶囊和原67663字节日志前缀保持；本段仅追加，先前71195字节也保持。本轮四项交付闭合，最终总索引为target/verification/continuation-394-evidence.json，完整结果为docs/CONTINUATION_394_RESULTS.md。手机arm64用户暂缓，新394独立Windows接收未验，Debug APK非生产签名，Java历史75秒物理原因仍未定，当前生态残余继续保留在STABLE_RELEASE_GAPS_394.md。

## 需求401本地验收与云电脑接收准备

2026-11-16，用户选择上一轮四项后续，当前账本确认401。历史v1数据、控制矩阵和默认产品容量三项完成，云电脑实际接收等待UU余额补充及开机。

379和394历史合成库复制到本轮夹具及新工作目录，以当前Session、SQLite及真实Qi业务入口完成2个测试、20项检查。379 revision4→5→6、备份恢复4后再写5；394 revision3→4→5、备份恢复3后再写4。两导出在新库预览、确认恢复和重开成功，目标revision1。独立SQLite审计8库、19项通过，原来源及备份摘要已核对。

执行控制矩阵记录SDK可信编译、Application受控编译、lower/prepare、Input/Run/Output、codec和宿主服务真实边界。新增3项组合验收通过，涵盖输入后取消、输出后取消、零指令Run分类，以及真实INSERT后提交前取消和事务回滚复用。

默认产品profile完成1000条最大UTF8字段、尾部非空白及组合Unicode字段的实际处理，1001条和6项字段越限拒绝，失败后完整快照及SQLite payload一致。release测试通过、独立核验16项通过。额外规则开启场景发现1000条合法尾部非空白备注达到Run/Work上限，99998208/100000000，材料保留实际错误及用量，规则开启的该容量组合仍需优化。

新增6项进入常规CI合同，历史v1夹具5文件进入输入集合。本机完整七包342通过、0失败、10登记ignored，政策103通过，469份源码输入前后均5c81ac2e08460ae6e60d8e66511271aaee599f9c615d6ce156bef05b13e93919。SDK21、core52，其他包按本次raw日志登记。定向容量首次测试编译漏标mut已修正，原失败与成功日志保留。

UU远程实际开机操作得到余额不足提示，每小时标价450 U币。已通过消息工具请求用户充值并开机。云端20UI及11CLI尚待运行。现有394候选接收ZIP已生成，6780083字节、SHA256 baad1603b95d06a49e1cee67cda3f9ebcdb422232c0de7bb74dd6775f81eadc8，10条目。解压副本本机Preflight通过，acceptance_passed=false，UI0/CLI0。实际接收由receiver.ps1在解锁云桌面运行并输出设备、EXE、CLI及返回证据ZIP。

日志原73210字节前缀保全。主要交付为docs/CONTINUATION_401_RESULTS.md、执行控制矩阵、升级与容量说明、3个integration目标、CI合同与来源输入更新、cloud-401接收入口。物理arm64沿用用户暂缓安排。

## 需求408备注容量修复、私有发布及当前缺口更新

2026-11-16。用户取消云电脑并选择上一答复2、3、4项。独立云电脑接收当前范围为取消，物理arm64继续原暂缓安排。401历史数据/控制/容量原记录保留其时点。

共享checked VM新增单个有界StringCharAt游标，owner保活维持buffer身份，连续scalar访问复用byte位置，解码前预付4 work并检查控制。notes局部绑定减少反复字段读取。定向debug15项、release15项及lyi_vm全套177项通过，首次测试helper InvalidEntryArity修正后原始失败仍归档。

完整产品回归显示，去除二次扫描后原通用SDK配额仍不足满容量长备注。固定旧配额是本助手引入的工程前提，已在需求解释、工作计划与英文简报纠正。新增巡检product_profile并接入SessionConfig，有限边界为100M instructions、320M VM work、600M value work、40M stored nodes及reference copies，绝对操作期限60秒。共享计量与取消门禁继续参与全部实际执行。

真实产品release容量测试通过1项、41步，38.91秒，独立核验16项通过。1000条末尾/中部非空白和1999CR+emoji的有效记录均接受，Work分别138063205/94721205/215629205。纯ASCII空白仍返回ResolutionNotesRequired。真实Session开启规则后导入1000条revision1，拒绝空白编辑和非法标题后整库一致，合法编辑及export/reopen revision2精确匹配。15项独立产品review通过，6份持久化制品身份匹配。游标单独修复、局部绑定及成对处理的中间容量失败均按各阶段留存，最终规则保留直观for循环。

本机完整CI为七包342通过、0失败、10登记ignored，共享VM门禁15通过，policy103通过；469输入前后摘要1270601f50fd09abe59dc15cc34e8f7c493787ec58709a32e20c5b68a76fb408。共享62文件snapshot197cceb47e9438932a1b92d4ed586ac8bf6f6dc9c1402387cf9aafdc756078ff。新的CI合同包含共享门禁与核心release profile。

冻结source stage1352份材料，Qi仓内1289份blob逐字节匹配，独立candidate17项通过。代码commit fb28104893e96b7767db896f7d36f947d2938761以99de5bb为parent正常fast-forward推送至私有sulinaillqw-cpu/qi-language。普通解析连接reset两次保留失败，per-command备用解析与正常TLS成功，无全局网络设置改动。原master/index身份保持。

真实push run43804867466 attempt1成功，七包342/0/10、共享VM15/0、政策103、bundle62及469逐项前后身份核对通过，捕获主审计43项通过。artifact14198885208共113条目、123834字节，SHA256 860a1a4da4454612ef73f2750beb6fe5e71e5325dd48000b9383c45717a08cc2与服务API一致。两UI job按push事件skipped。准备helper394和policy391保留自身版本标签，主core receipt为408。

当前缺口表STABLE_RELEASE_GAPS_408.md沿用十一主题并登记实际新增、产品profile校准和云电脑取消。最终README/408报告/408缺口表以单独文档提交发布，使用skip ci并校验运行源摘要等已通过的代码提交。原401结束记录中等待云电脑代表当时状态，本轮决定已收口。详细结果docs/CONTINUATION_408_RESULTS.md。


## 需求417构建检查点

2026-11-16，用户选择上一答复全部四项，授权本轮产品删除、编辑器精确跳转、版本约束与离线依赖，以及新版Windows打包和实际软件验收。交付目录沿用项目dist。

删除定向8项通过，语义索引4项及真实LSP9项通过，依赖CLI9项通过。第二轮完整CI七Qi包366通过、0失败、10项登记ignored，共享VM15项与兼容政策103项通过。478份输入前后摘要459b21a144707fdfce88365e4dafc855f833b5ab10829dc25e097d1e2f593bd8。首轮夹具与测试读取方式的问题及局部别名fallback修复保留实际失败记录。Android Kotlin离线编译通过。

Windows x64 release构建完成，两程序PE导入检查通过。下一步按用户已给授权组装417便携包并执行真实窗口通用、备注规则、删除及1000条长备注验收，同时验证包内CLI的历史制品和离线依赖接收。本检查点尚未声称发行包运行验收完成。具体收据位于target/verification/continuation-417-*。


## 需求417完成与交付记录

2026-11-16，按用户“1.2.3.4”已确认的四项范围完成：新版Windows包、巡检记录删除、局部/参数/字段精确定义跳转、semver锁定及离线安装。需求417确认状态保持，原计划及同会话英文执行brief为输入基线，中文结果见docs/CONTINUATION_417_RESULTS.md。

删除新增Qi命令并接通Engine/Session/Store事务，Windows与Android提供确认入口；保留数据库/交换v1、旧variant顺序、next_id单调性及失败状态。编辑器使用实际语义绑定和类型索引，覆盖未保存文本、UTF-16及依赖物理URI。包管理使用本地catalog、JSON qi.lock及摘要缓存，传递约束回溯和离线安装共用实际加载链，新增semver直接依赖沿用锁定1.0.28。主要变更在frontend、CLI、inspection core/desktop、Android MainActivity及验收工具。

第二轮完整本地CI七Qi366通过、0失败、10项登记ignored，共享VM15、兼容政策103通过。478份输入前后及最终摘要459b21a144707fdfce88365e4dafc855f833b5ab10829dc25e097d1e2f593bd8。核心删除8、导航4、LSP9、依赖9均包含于完整CI。Android Kotlin离线编译退出0。夹具、测试读取方式及初轮CI失败保留，更正后已回归。

实际最终包窗口通用12、备注规则8、删除6及满容量4阶段全部通过。真实SQLite COMMIT Busy下草稿或旧记录完整保留，解除后只提交一次。1000条已处理记录各1999空格加emoji，实际启用规则、原生导入预览/确认、导出和重开，独立只读SQLite核对所有字段、revision1及next_id1001。包内CLI11命令通过；同机第二个新目录离线10命令33检查通过，来源移走和缓存篡改拒绝已有实际证据。扩展显式绑定最终qi.exe重跑1项通过，使用真实server及VSCode API替身。独立制品审计790项通过。

通用窗口首轮原生对话框前台注入失败，使用暂存副本改为核实本程序PID的UIA ValuePattern回读和单次InvokePattern后通过，CI478输入未改。初版417说明含379历史安装措辞，已标历史；自动审批拒绝清理初版，未删除，改用417-r2作为最终交付。ZIP审计首轮遗漏顶层目录，修正模型后逐字节核验通过。所有失败收据按历史保留。

最终交付路径dist/qi-inspection-417-r2.zip，6674255字节，SHA256 dd63f1d28772b1b1bbf54af37984b1272be0088d5f98fc313b35e7ba8abac047；解压运行Qi巡检记录.exe。本轮用户选择已授权打包，沿用项目dist，构建检查点在组装前已记录。最终包为Windows x64便携ZIP，非MSI。包内原创建时manifest和package receipt保持不变，后续通过结果由独立验收及最终索引承载。旧394三种发行物身份保全。

剩余范围：公开registry/下载/签名、异步编辑分析及更多编辑调试、渠道签名与长期外部使用仍见417缺口清单。本轮仅Android源码Kotlin编译，不声称新APK、手机运行、独立Windows机器或417托管CI；云电脑按用户决定取消，物理arm64继续暂缓。未执行本轮Git提交或推送。实施、验收与交付范围已具备评审条件，日志原78880字节前缀逐字节保全。


## 需求424完成记录

2026-11-16，用户选择四项后续，已交付私有仓库同步与真实Actions、异步LSP、远程签名包下载及恢复、包含删除的新Android APK与模拟器验收。输入依据需求424确认状态、424计划及同会话英文执行brief，用户选择已授权本轮构建和项目dist交付。

源码实施采用单分析worker和有界最新任务、代次约束与协作取消，精确定位使用行起点索引。包管理复用既有锁定及安装链，新增ring/ureq直接依赖并保持所有已锁版本。签名离线安装用同一内存图绑定验签和消费，避免并发替换目录。Android版本424/0.1.424，新增确认删除入口沿用Qi事务语义，并修复API35安全区和系统栏图标。主要变更在frontend、CLI、extension及MainActivity和验收工具。

最终本地与真实托管七Qi378通过、0失败、10项登记ignored，共享VM15、policy103、Node2通过，CI日志解析针对检查5通过。492输入摘要976573a03e1af14d45b3a335726cecdde8af42f80972e2cd2f0dca28120c40a5完全一致。代码提交3477ef07bc8dc2d167c16828b2c675eb7d992b7f，真实push运行43836401973。定向LSP12、remote8、旧依赖9及目录替换1项均纳入整轮。大输入活跃分析状态响应最长13.45ms，最新5000函数版本完成正确诊断和定义。

最终APK dist/qi-inspection-android-424-r3.apk，11162671字节，SHA256 21f91cb082528a77ef9cf1d87621a0683c8cd8df55e1e8468f76d97732ebeda5。两ABI原生库构建及16K ELF/ZIP检查通过，实际API35 x86_64安装/装载身份一致，16阶段操作和7安全区状态通过。11份SQLite快照、删除失败状态、成功提交、重开、DocumentsUI导出和下一ID已核对，权限及旋转设置恢复。交付使用调试签名，物理arm64和真实16K页设备列入后续设备验证。

源码编译API可见性、HTTP fixture的Windows非阻塞读取、r2 helper变量覆盖、几何验证口径、Node多路径解析和libtest双流顺序问题均已修正，保留失败原记录。Git HTTPS连接重置后使用正常后继Git Data API发布，隔离index保留本地开发状态，结果文档另作skip-ci说明提交。394及417交付保护继续通过。公网托管、自动密钥轮换撤销及更多编辑器功能在本轮外，云电脑取消和手机暂缓按用户既定安排。结果与统一证据见docs/CONTINUATION_424_RESULTS.md及target/verification/continuation-424-evidence.json。


## 需求431构建与交付检查点

2026-11-16，按用户已选的四项授权完成语义引用与跨文件重命名、正常发包自动轮换签名密钥及撤销目录、Ubuntu托管Android16阶段入口，以及Windows工具链和真实VSCode验收工具。需求431确认状态与同会话英文执行brief为实施输入，用户选择已授权本轮打包，交付沿用项目dist。

定向导航6、LSP19、包管理32和Node协议3项通过。重命名覆盖源声明身份、UTF-16、未保存版本、名称捕获、依赖保护、外部新增源码与依赖配置变化。在线与离线安装均消费已验签的同一内存依赖图，根信任状态锁覆盖安装与清理，下载失败仍持久保留已观察撤销。独立只读审查指出的目录替换与新增源码遗漏均已修复并有回归。

完整第二轮CI七Qi包401通过、0失败、10项登记ignored，共享VM15、兼容政策103、Node3及CI日志解析5项通过。499份输入前后摘要为adf8a5f306e723244a66a7746554ba15d9cdcdda4dca0c64779ecf145a78a193。5万函数全量初次分析约3.3秒、变更后约4.5秒，原10秒分析等待和2秒响应检查保持；完整CI的重命名heartbeat最长6.023ms。

首轮编译的单测错误、夹具语法/输出/Windows锁文件读取问题均已修复并保留失败日志。逐绑定重复canonicalize导致大项目超时，改为按SourceId缓存物理路径和URI并补取消观察。第一次完整CI遇到F盘短暂不可读，恢复后逐项499源码核对无变化，在新目录完整重跑成功。旧394、417、424五份交付摘要保持。

当前已具备Windows发行构建和打包输入，随后执行新VSIX实际安装及真实编辑器验收，并发布私有源码跟踪两个实际托管工作流。此检查点尚未声称Windows新包运行或托管Android已完成。苹果环境的问题已核实为可移植基础，当前无macOS/iOS构建验收，苹果适配未纳入本轮四项。


### 需求431最终候选输入检查点

完整第三轮CI再次401/0/10、共享VM15、policy103和Node3通过，499输入前后摘要97d5c57cc1685c9de6760cbe4182edb4bd99be7eb9f40f09002fa2fc3a557d05。私有代码首轮真实核心运行43863812875亦401通过，其499输入与当次本地second完全一致。Ubuntu Android首轮双ABI及APK构建通过，运行emulator -version时缺libpulse.so.0；已按实证加入libpulse0最小系统依赖，失败artifact完整摘要已核对，UI当轮0阶段。

真实VSCode1.146.0已安装扩展0.1.431，独立profile第四轮六阶段全部通过，实际跨文件未保存重命名及保存后包内qi check成功，5万函数期间真实type输入328.673ms；双栏窗口截图已保存。前两轮验收工具对installer metadata和命令枚举的假设已纠正，第三轮六断言通过后截图等待超时保留，第四轮系统截图完成并正常结束。当前按相同授权构建最终r2工具链包并重验包内CLI/VSIX，同时发布修复后的自动Android工作流追踪至实际UI完成。


## 需求431完成与交付记录

2026-11-16，用户选择的四项均完成，继续使用当前私有仓库和项目dist交付。最终代码24995371d8810866c215f2196e45b4b9210f3e07，499输入前后摘要97d5c57cc1685c9de6760cbe4182edb4bd99be7eb9f40f09002fa2fc3a557d05。实际hosted核心43867930004完成401/0/10、共享VM15、Node3和policy103；独立Android自动push43867930002完成16阶段，制品独立核验928/0。两个流程均对应同一最终代码，Android79源码逐项匹配核心499。

最终Windows包dist/qi-toolchain-431-r2.zip，2685005字节，SHA256 da64d6fb8cf29d5a643f9dfcdbba245813e284eeabc6aa1168c49510d009bdd3。CLI11命令与3标准库测试、v10-v13固定制品和负控通过，真实安装VSIX0.1.431并在VSCode1.146.0真实宿主通过6阶段，5万函数分析期间真实输入360.672ms。独立864项核验通过。另以普通安装模式验证onLanguage自动启动包内LSP及F12跨文件跳转，窗口正常退出0并保存截图与进程祖先链。Windows构建采用x64静态CRT，PE独立解析支持导入结论。

最终Android APK dist/qi-inspection-android-431.apk，11198075字节，SHA256946af79d0d424cb0503d5f7e97c04d8603775403384f20cb7c11645c97e22398。自动CI实际使用Ubuntu24.04/KVM/API35/x86_64/4096字节页，双ABI构建并检查16KiB ELF与ZIP对齐，606条命令完成16阶段、11SQLite及3导出、实际安装APK和4PT_LOAD映射身份、权限和旋转恢复。Debug签名及物理arm64/16KiB实际设备边界登记在报告。

语义引用重命名使用真实声明身份、带版本编辑及候选重分析，包含外部新增源码和依赖配置失效、类型与捕获冲突、依赖保护和未知泛型成员拒绝。密钥生命周期在正常发包自动轮换，根签目录累计撤销，消费者保存最高版本并持锁至安装清理，在线/离线均直接消费已验证内存图。离线撤销以已经送达的有效目录为准，CLI最低Rust版本因标准库OS锁调整至1.89。

Android首轮缺libpulse.so.0已按真实stderr最小修复，首轮失败制品完整摘要已复核。完整UI制品24317807字节分块Range恢复后精确匹配API摘要。最终核心首次取证TLS握手超时，重试成功。早期编译/夹具/反复路径解析/F盘中断与VSCode验收工具假设的问题均保留原始记录，最终收据登记实际通过。旧五份交付受保护摘要核对通过。

苹果环境部分完成当前架构可移植性核对，macOS工具链及iOS/iPadOS宿主和实际构建运行验收列入后续。当前四项交付采用独立VSCode配置、Windows本机和Android托管模拟器，实体手机按用户既定安排暂缓。完整报告docs/CONTINUATION_431_RESULTS.md，统一证据target/verification/continuation-431-evidence.json。最终结果文档以单独skip-ci正常后继提交发布，独立审计回执在target/verification/continuation-431-final-independent-audit/result.json登记。


### 需求431关闭生命周期修复检查点

最终首轮整体审计5762通过、1失败，发现普通VSCode关闭时QiClient.dispose在诊断集合释放后clear的实际错误。旧索引d633及失败收据完整保留。现以单一生命周期按client、diagnostics、output释放，增加待完成请求与迟到进程事件防护，严格资源mock红绿测试及真实CLI协议共4项通过。VSIX推进0.1.432支持正常升级，本轮需求号431。完整本地第四轮401/0/10、VM15、Node4及policy103通过，499输入摘要632db70f73d6f424df234e47f177ef5e7a83a4223c66575b15cd89559e6da5ff。随后按原授权组装r3并验证真实扩展宿主和普通升级关闭日志，再发布同提交的自动CI。


### 需求431修复后的平台验证检查点

Windows r3的真实扩展宿主六阶段及普通安装从0.1.431升级至0.1.432均通过，实际F12、F2及三处引用截图保存，两个窗口原生退出0且Qi激活和关闭错误为0。普通升级首次启动受环境变量ELECTRON_RUN_AS_NODE的空值存在语义影响，已改用Env provider真正移除该键，保留首次exit9和修复收据。r3 ZIP为2685428字节，SHA256 acf4520c0ede959aad6cb74dae412cf98baf130ee2af0d41bb1365724a8f7aec，原构建499摘要632db70f73d6f424df234e47f177ef5e7a83a4223c66575b15cd89559e6da5ff。该代码556aba4e19dd61ad467557b94fa3026ace19cf80的托管核心43883893766也401/0/10、VM15、Node4和policy103通过，独立取证141/0。

同代码Android43883894431第一次尝试构建通过，模拟器创建userdata需要7372.80MiB而实际可用6021.10MiB，UI未执行。完整失败制品9816961字节，SHA2566804e882bddf895ad2f927eab62404f4b8656f486e622f24b22451e793685f37，与API一致，79项Android输入逐项匹配该轮核心499。官方emulator实现对API24及以上首启userdata设6GiB下限，因此放弃此前自选2GiB方案。新CI helper将native、Gradle和staged工程放入本次调用独占临时目录，先归档并核对APK、两SO和构建收据，再只回收该目录。实际记录中间目录大小、文件系统空间、6GiB配置原文及启动后回读，启动前要求至少8267812045字节可用。10项局部控制及AST检查通过。

完整第五轮CI401/0/10、VM15、Node4、policy103、解析器5通过，499输入前后摘要a93bf680747f51dfe7a408180dd61838c3884bc869e259c85631f413fd470048。与r3原始清单比较，仅qi/scripts/ci-android.py发生变化，其余498项及Windows135份原始实物和收据保持，独立组件绑定1274/0通过。因此保留r3真实构建归属及其GUI验收，在组件证明中另记最终全局源码摘要。正常后继代码c8ab5990ef0ef4a93a22b8abd414fde2987cf69b已通过原有GitHub授权发布，自动core43889513327和Android43889513762已开始。最终UI、APK、证据索引及整体审计在后续完成记录中登记。


## 需求431修复后最终交付

2026-11-17，最终代码e94b7117b38e285d9eaa02c4ae74df92f1411734已正常承接c8ab5990ef0ef4a93a22b8abd414fde2987cf69b。完整本地第六轮与真实托管核心43894474439均401/0/10、共享VM15、Node4、policy103通过，解析器本地5项通过。499输入前后摘要ebf7f1e609e5506f8a72f24e85b60ece85c4bbc8a2c3a29ec75cc909fbeb85b5，核心完整制品独立141/0通过，成功收据位于hosted/fifth-final-retry1。首捕API unexpected EOF及其空stdout/exit1已保留，第一次重试成功。源与最终文档分别通过已授权私有仓库正常后继提交发表。

Windows最终交付继续使用qi-toolchain-431-r3.zip，2685428字节，SHA256 acf4520c0ede959aad6cb74dae412cf98baf130ee2af0d41bb1365724a8f7aec，VSIX0.1.432。真实扩展宿主六阶段、实际普通安装升级及F12/F2/三处引用、两窗口原生退出0和Qi错误0均通过。该包原构建摘要632db70f73d6f424df234e47f177ef5e7a83a4223c66575b15cd89559e6da5ff持续保存在原始收据。最终组件绑定-r2独立1274/0通过，比较原499输入与最终499，唯一变化为Android CI helper，其余498项及135份Windows原始实物和收据逐项一致。

过渡代码c8的Android43889513762构建通过，归档后回收本次中间文件1362993152字节，实际可用7675400192字节，仍比SDK要求7730941133少55540941字节。完整失败制品与源码79对499绑定已验证保留。额外512MiB余量属于本轮自选条件，现按SDK实际1.2倍需要核对。新helper仅在明确GitHub-hosted Linux临时job且SDK同盘时，先保存真实安装清单、路径、Pkg.Revision与目录大小，再通过sdkmanager有界回收非选定组件，保护使用中的固定SDK/NDK。25项局部控制通过，第一次控制夹具默认编码失败保留，显式UTF8后通过。

最终Android自动push43894474434真实16阶段成功，606命令、16张PNG、156份XML、11份SQLite和3份导出保存在1556文件制品内。实际为API35、x86_64、4096字节页、自有AVD qi_ci_8d58d0e101d4，安装前无该应用。只卸载一个未使用的ndk;29.0.14206865，原生退出0，空间7676682240增至10196447232字节，受保护SDK身份前后一致。boot前10196414464字节、boot后9337245696字节，userdata配置及启动后回读均6442450944字节。补充存储资源独立53/0通过，完整平台制品独立928/0通过。权限恢复771、旋转0及auto0回到本轮原值、待清理导出为空。删除取消及失败维持revision2，确认后3，新增ID2后4且next_id3。

最终APK已从独立核验的原始制品复制为dist/qi-inspection-android-431-r2.apk，11198011字节，SHA256 d9061648a3d1d4bfc96b8cde478a6ea308790dd19e9254bcf19fd1263a089a2d。双ABI各4个16384对齐PT_LOAD，实际x86库四段映射与安装APK身份核对。全ZIP24239164字节，SHA256 a302eda1dfaaceb7820534613f874fca5dec178924b355b71af37025e280165b，与GitHub API完全一致。慢链路的大Range多次超时后，新增target取证恢复工具复用5个完整旧块并按256KiB累计93块完成，先前资源预览逐字与完整ZIP闭合。原版工具、所有失败日志、旧APK及旧索引均留存。

语义引用与跨文件重命名、发布密钥自动轮换及撤销按本轮真实CLI及SDK入口工作。CLI因标准库操作系统锁最低Rust版本为1.89，实际构建与CI为1.95.0。最终Windows验收采用独立VSCode配置，Android采用Debug签名托管模拟器。实体arm64和实际16KiB页设备继续按用户安排后续验收。macOS本地I/O及工件绑定后端、苹果构建验收、iOS原生宿主桥接仍待实施与验证，现有非Windows本地I/O分支返回UnsupportedPlatform。语言核心与VM的苹果移植基础属于架构判断。

最终交付说明docs/CONTINUATION_431_RESULTS.md、统一索引target/verification/continuation-431-evidence-r2.json与最终整体独立审计target/verification/continuation-431-final-independent-audit-r2/result.json共同记录本轮结果。整体审计在文稿及索引冻结后生成，原首轮5762/1失败审计及d633旧索引继续作为历史证据。五份394、417、424保护制品按冻结摘要纳入最终复核。


## 需求438优势实证与对照交付

2026-11-17，用户1.2.3.4选择上答复全部四项。已登记438并通过同会话英文brief检查。新增公共Engine/Store演示caller与本轮三份专项文稿及一份综合报告，保留431及旧源码、包、索引和收据的历史时点。Lua采用本轮选定的5.4系列，Wasmtime按当前官方稳定50.0.1核对，旧latest API为52开发版的情况已在文稿注明。

新增standalone caller位于verification/inspection-records/advantage-demo-20261117，使用Engine::new固定编入真实巡检main.qi，通过生产SDK与Store公共API运行。两次独立进程均在64条真实VM指令处得到Run/Instructions额度拒绝，公开源码位置为main.qi第134行第40列。1000条合法逆序记录导入两轮分别在595、880条指令后观察到Run/cancelled，新正常profile重试后得到1000条有序记录。两轮预算失败前的旧状态和revision1保持，成功新增重试提交revision2；取消与规则替换失败继续保留旧state、payload和SQLite字节。严格备注规则仍有效，空备注已处理编辑被拒绝，补备注候选成功。候选计算失败及宿主提交选择是本轮状态保全范围，SQLite提交故障恢复沿用既有独立历史验收。

root用Rust1.95.0绝对路径rustfmt格式化新增源码，release首次构建及两轮caller运行全部成功，91项registry依赖均来自原根锁文件集合。根Cargo.lock保持原摘要9f50542c09b445991e3bf7f17a179a6511dee3f8fc6858548448c9ad61634f7f。前后499项产品输入逐条等于431最终ebf7f1e609e5506f8a72f24e85b60ece85c4bbc8a2c3a29ec75cc909fbeb85b5清单，实际embedded-business.qi与原业务逐字一致。演示调用公共业务核心，当前界面验收按385与431各自历史范围引用。本轮选择独立caller以获得公开HostError的stage、typed kind、源码位置和实际用量。

演示EXE复制到本轮demo-tool目录，4321792字节，SHA2569320ed914c170b8bfc7ca9a216d3b0bd7afb25fb0f8d1306601ebc1abb364afb。交付副本实际新输出目录启动通过，重复使用已有输出目录返回1且原文件逐项摘要一致。每次运行使用独立合成SQLite库和新目录，记录完整原始JSON及查询快照。

Qi/Lua/Wasmtime研究核对19份官方页面和12份公开本地输入，比较同业务的类型、程序身份、预算、取消、能力、更新、定位和平台边界。首次稿把Lua5.4写成用户指定，root复核后已更正为本轮研究选择。没有据此生成跨语言性能排名。Go/CSharp文稿交付为同业务测量设计，复用74快照、4组25步原夹具，明确后续适配器、冷热启动、Qi编译与CSharpJIT、SQLite差异及活动工时。历史未记录人工工时保持空值。定位稿提供三条正式定位及对应证据和适用边界。

综合报告docs/QI_ADVANTAGE_EVIDENCE_20261117.md，专项文稿为QI_LUA_WASMTIME_COMPARISON_20261117.md、QI_GO_CSHARP_MEASUREMENT_PLAN_20261117.md和QI_POSITIONING_20261117.md。本轮统一证据在target/verification/advantage-evidence-20261117，最终复核记录新文件摘要、所有演示核心断言、只读SQLite、源码/旧交付身份以及本地链接。


## 需求445三语言适配器与先导交付

2026-11-17，用户1.2.3.4已选择长驻适配器、原99共同用例、先导计时与SQLite配置核对、一页项目介绍四项。登记445并通过同会话英文门禁。新增源码统一位于verification/inspection-records/comparisons/pilot-20261117，原生产源码、共享VM、旧Go/CSharp实现与夹具保持。Qi使用生产Engine/SDK与Store，Go/CSharp暂存构建只作可追溯入口和可见性接线，原依赖锁保持。

Qi和Go各两次release构建、CSharp一次构建通过。Qi首次夹具98/99，完整未配对surrogate已被生产codec拒绝，原生InvalidJson与公共InvalidUnicodeScalar类别不同。新适配器诊断投影依据实际escape和整份JSON语法，完整native错误保留。4组13输入回归通过，第二次预检99/99。Go/CSharp首轮均99/99，完整两轮三方各99/99。

首轮24个进程原生均退出0，业务字段和checksum核对通过，Go time.Since在150长驻批中136批为0，单次有2个零批及2个零准备时间，计时验收失败，控制器仅写入314个正值批并保留完整原始结果。定位当前Go工具链共享中断时钟后，新Go适配器改为原生QPC，实测频率10000000Hz，保存准备和每批原始tick差，并作完整宽度整数换算，原源码逐字备份。控制器严格JSON失败保留修复前版及六种非法JSON内存负控范围在报告登记，原始事件以base64保留。

第二轮24进程全部通过，9长驻、9单次、3共同夹具与3存储诊断。三种顺序轮换，每种3长驻进程，10/100条、5操作、每场景预热10、5批各10调用，共450有效批、4500计时与900预热调用。逐项完整state/output、旧状态、消费checksum及独立oracle通过。三方SQLite实际3.54.1/3.50.4/3.46.1，均保存重开revision1和完整payload。Qi独立诊断连接5000ms/trusted_schema1与生产源码250ms/OFF分开登记，Go/CSharp实测250ms/OFF，CSharp命令与连接默认1秒。三存储候选标题不同，按各自完整输入核对，仅诊断往返与配置。

计时边界经独立源码审阅，三方均含实际调用、完整结果可访问和轻量消费，读文件/JSON及结果输出在批计时外。Qi状态深拷贝、typed准备与Go/CSharp解析树提取、不同频率的计时外基态核对均写入报告。当前Qi新增编辑筛选导入批平均耗时高于Go/CSharp，CPU是ready到done完整会话，峰值working set覆盖启动准备。Go导出批中位总300ns接近100ns tick，正式长批/聚类测量仍按原方案后续范围，活动人工工时unknown。

交付docs/QI_COMPARISON_PILOT_20261117.md及一页QI_PROJECT_INTRO_20261117.md。最终复核重新计算批次分位数和完整业务预期，逐项核对QPC tick，独立只读SQLite，冻结本轮索引，核对原499源码、锁、Git索引、旧431/438证据及保护交付身份，保留全部首轮失败。本轮交付为本地适配器、可复跑控制器及Markdown文稿。
