# Qi 当前发布缺口与验收目标

需求408，核对日期2026-11-16。本清单逐行承接394的十一项缺口，归集401已完成的历史v1数据接收、执行控制和产品容量验收，并加入408的实际结果。本轮备注规则容量修复已通过产品profile实测，当前源码与401新增验收已发布到私有GitHub，真实托管核心CI通过。

401已完成的本机七包结果为342通过、0失败、10项登记ignored，兼容政策103项通过。408本机与真实托管分别完成七Qi包342/0/10、shared VM门禁15/0及policy103。394冻结发行包及其真实托管336通过、0失败、10项ignored作为历史交付基线保留。各次运行按对应源码、提交、制品和环境登记。[394历史清单](STABLE_RELEASE_GAPS_394.md)、[401结果](CONTINUATION_401_RESULTS.md)、[408本机完整回归](../target/verification/continuation-408-core-ci-first/result.json)、[408托管收据](../target/verification/continuation-408-hosted-receipts/result.json)

## 408范围与状态

| 本轮事项 | 当前状态 | 证据与范围 |
| --- | --- | --- |
| 备注规则满容量修复 | 产品profile实测已完成 | 401中开启`require_resolution_notes`、1000条Resolved记录、备注1999个空格加emoji的合法输入触发Run阶段Work上限，实际为99998208/100000000。408在共享VM游标与备注局部绑定优化后，为声明容量校准产品专用profile，三种合法1000条组合和真实Session持久化回归均通过。[原观察](inspection-records/CAPACITY_PROFILE_401.md)、[408实测](../target/verification/continuation-408-capacity-product-profile/run-40012-1794802244360771100/report.json) |
| 当前源码与401新增验收发布到私有GitHub | 已发布，真实托管核心CI通过 | 私有`sulinaillqw-cpu/qi-language`仓库的源码提交为`fb28104893e96b7767db896f7d36f947d2938761`，run 43804867466 attempt 1为completed/success。实际七Qi包342/0/10、shared VM15/0、policy103及shared62准备通过，原始日志和artifact已下载核验。[真实run](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43804867466)、[托管归集收据](../target/verification/continuation-408-hosted-receipts/result.json) |
| 版本化缺口表 | 十一项映射与实际结果已更新 | 分别登记本机与托管执行，旧文档及旧证据按原身份保留。[映射记录](../target/verification/continuation-408-gap-report/gap-mapping.json)、[基线身份](../target/verification/continuation-408-gap-report/baseline-identities.json) |
| 独立Windows云电脑 | 用户已取消本轮验收 | 401接收包及本机Preflight记录保留。此前远程环境未启动，实际远程UI为0阶段、CLI为0命令。408按用户决定取消云电脑，充值和启动事项已取消。[401准备材料](../verification/inspection-records/cloud-401/README.md)、[准备收据](../target/verification/continuation-401-cloud-preparation/preparation-result.json) |
| Android物理arm64 | 用户暂缓 | 394双ABI Debug APK和静态检查沿用既有证据，物理arm64与实际16KiB页设备尚无本轮运行收据。[394交付记录](STABLE_RELEASE_GAPS_394.md) |

## 401已完成的验收

| 验收范围 | 实际完成结果 | 边界与证据 |
| --- | --- | --- |
| 历史v1兼容接收与备份恢复 | 379、394两份历史合成库通过当前Session、实际Qi业务和SQLite入口的20项检查，独立只读审计19项通过 | storage_version和format_version均为1。覆盖旧状态、连续写入、导出、重开、文件备份回滚和导出快照确认恢复。[升级验收](inspection-records/UPGRADE_V1_ACCEPTANCE_401.md)、[主结果](../target/verification/continuation-401-v1-upgrade/result.json)、[独立审计](../target/verification/continuation-401-v1-upgrade/independent-audit.json) |
| 执行控制表与组合边界 | 已登记compile、lower、prepare、Input、Run、Output、codec及宿主I/O的实际额度、取消点、部分完成结果和恢复方法，新增3项SDK测试通过 | 普通SDK compile按可信源码使用。受控Application runner、阶段取消、零指令额度和SQLite INSERT后提交前取消分别按实际入口核验。[控制矩阵](EXECUTION_CONTROL_MATRIX_401.md)、[3项结果](../verification/execution-controls/401/results.json) |
| 默认产品profile容量与字段边界 | 1000条最大字段记录通过保存、查询、编辑、导出和重开。1001条新增/预览以及6项字段越限均按业务错误拒绝，独立核验16项通过 | 默认profile、Unicode scalar和失败后完整状态已有实测。附加备注规则的有效满容量组合仍以401失败作为408修复起点。当前产品入口提供Add、Edit和ImportReplace，删除记录功能尚缺。[容量报告](inspection-records/CAPACITY_PROFILE_401.md) |
| 本机完整核心CI | 七包342通过、0失败、10项登记ignored，policy103通过 | 401新增6项测试已进入常规CI。469份输入前后摘要均为`5c81ac2e08460ae6e60d8e66511271aaee599f9c615d6ce156bef05b13e93919`。本次记录`hosted_run=false`。[实际结果](../target/verification/continuation-401-core-ci-first/result.json) |

## 408产品profile的工程选择

共享VM的字符串游标消除重复从头扫描，业务源码通过局部绑定减少备注字段的重复费用。合法1000条记录仍可产生约200万个scalar的业务循环，通用SDK的1亿VM work在前述优化后仍不足以完成该组合。408据此新增`limits::product_profile()`，由`SessionConfig::new`和真实Engine容量测试使用。完整核心CI中的`qi_inspection_core`包采用Cargo `--release`执行产品验收。该profile校准是本轮为声明容量作出的工程选择，本轮成功容量对应下表产品配置。[产品profile定义](../crates/qi_inspection_core/src/limits.rs)、[Session入口](../crates/qi_inspection_core/src/session.rs)、[业务源码](../apps/inspection-records/src/main.qi)

| 产品控制项 | 408配置 |
| --- | --- |
| VM instructions | 100000000 |
| VM work | 320000000 |
| value work | 600000000 |
| 累积stored nodes | 40000000 |
| 累积reference copies | 40000000 |
| 每请求控制 | 60秒绝对期限与取消token |

401的1亿VM work失败按原配置保留。408在原通用profile下的中间尝试也触发Run/Work上限，原始失败日志保留。产品profile的release定向测试最终1项通过、0失败，执行38.91秒，报告共41步、failures为空。[中间失败](../target/verification/continuation-408-capacity-final/cargo.log)、[最终Cargo日志](../target/verification/continuation-408-capacity-product-profile/cargo.log)、[最终过程返回码](../target/verification/continuation-408-capacity-product-profile/process.json)

| 开启备注规则的Engine导入预览 | 条数 | 实际结果 | VM instructions | VM work | runtime value work |
| --- | --- | --- | --- | --- | --- |
| 1999个空格加emoji | 1000 | accepted，完整快照一致 | 37776800 | 138063205 | 192729492 |
| 中部非空白 | 1000 | accepted，完整快照一致 | 25412800 | 94721205 | 126222492 |
| 1999个CR加emoji | 1000 | accepted，完整快照一致 | 64880800 | 215629205 | 304575492 |
| 全部为ASCII空白 | 1000 | ResolutionNotesRequired | 873895 | 13569634 | 10524050 |

真实Session在开启备注规则后导入并保存1000条，revision为1。全空白备注编辑返回`ResolutionNotesRequired`，非法标题优先返回`InvalidTitle`，两次拒绝均保持完整快照、next_id、revision和SQLite payload。有效编辑、导出与关闭后重开完成，revision为2，全部字段一致。[41步完整报告](../target/verification/continuation-408-capacity-product-profile/run-40012-1794802244360771100/report.json)

408独立Python核验16项通过。另一次独立只读审查15项通过、0失败，核对41步、6份SQLite与导出持久化文件、实际用量与声明profile、请求阶段的绝对期限和取消控制链，以及来源身份。该审查使用现有原始运行证据和静态代码核对。[独立容量核验](../target/verification/continuation-408-capacity-product-profile/run-40012-1794802244360771100/independent-check.json)、[产品与控制链审查](../target/verification/continuation-408-product-review/result.json)

## 对照394的十一项缺口

下表保留394原来的十一项主题和优先级。已完成范围与后续条件按实际支持范围登记。

| 394原项 | 当前状态与401/408增量 | 剩余缺口 | 可验证的验收条件 |
| --- | --- | --- | --- |
| P0 兼容与版本策略 | **当前登记范围已闭合。** 391政策、v10至v13固定制品和caller门禁已有证据，401增加两份历史v1数据库的当前Session接收、持续写入及备份恢复 | 后续版本、外部调用代码、实际历史发行包及未来格式迁移仍需对应输入与验收 | 保持已登记输入和调用方成功，超出reader版本明确拒绝。兼容边界变化时登记版本、受影响输入、迁移与回滚结果。[兼容政策](RELEASE_COMPATIBILITY_391.md)、[401历史数据验收](inspection-records/UPGRADE_V1_ACCEPTANCE_401.md) |
| P0 完整回归接入 CI | **408当前源码核心回归范围已闭合，平台托管UI部分闭合。** 本机及真实hosted分别完成七Qi包342/0/10、shared VM15/0和policy103。hosted run 43804867466绑定源码提交`fb28104893e96b7767db896f7d36f947d2938761`，469份输入逐项一致且执行前后摘要相同。原始日志与artifact已归集，43项托管核对通过 | Windows交互runner和Android emulator runner两个可选UI job均为skipped，平台托管UI实际验收仍缺 | 持续以真实提交、run ID核对七包逐target结果、十项ignored、shared VM门禁、日志、artifact及执行前后输入身份。平台UI按实际完成的job记录。[408本机结果](../target/verification/continuation-408-core-ci-first/result.json)、[408托管收据](../target/verification/continuation-408-hosted-receipts/result.json)、[真实run](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43804867466) |
| P0 可复现源码和依赖交付 | **本轮私有Git源码与托管准备已验收，离线依赖交付仍有缺口。** 394 r2 ZIP全新目录CI和SDK接收、r3源码及Git blob核对作为冻结基线。408源码提交及候选17项独立核对通过，真实托管逐字节准备62份shared源码，469份CI输入逐项及前后摘要一致 | 第三方依赖与工具链离线包仍缺，后续版本、其他工具链与目标环境需对应源码接收 | 按当前提交、两个lock、shared快照与输入集合复验真实构建和消费者。394旧ZIP按各自冻结身份登记。[394交付清单](STABLE_RELEASE_GAPS_394.md)、[408候选核验](../target/verification/continuation-408-hosted-receipts/candidate-independent.json)、[408来源对照](../target/verification/continuation-408-hosted-receipts/source-comparison.json)、[托管归集](../target/verification/continuation-408-hosted-receipts/result.json) |
| P0 执行与输入信任契约 | **401已交付现行接口控制表和3项组合验收。** 普通SDK compile、受控runner、lower、prepare、invoke、codec与宿主I/O均登记真实控制点和恢复行为 | 普通SDK compile继续按可信源码使用。文件创建后write/sync故障、部分宿主I/O故障和未来不可信源码接收的专项控制仍需对应验收 | 按公开入口核对成功、超额、取消、部分完成状态和新控制对象下复用。未来扩大输入信任范围时交付该范围的控制或隔离证据。[401矩阵](EXECUTION_CONTROL_MATRIX_401.md)、[组合验收结果](../verification/execution-controls/401/results.json) |
| P1 业务容量 profile | **1000条现有业务容量与备注规则实测已完成，产品操作范围仍部分闭合。** 401默认profile与字段边界有实测，408产品profile下三种合法1000条规则组合通过预览，真实Session完成1000条导入、拒绝状态一致性、有效编辑、导出及重开。最终定向1项通过、报告41步 | 产品删除记录入口尚缺。当前容量结论采用408的100M指令、320M VM work、600M value work产品配置，旧100M VM work失败保留。后续设备和新增操作需各自实测 | 按实际产品profile核对120/40/2000个Unicode scalar与1000/1001边界，并保持全空白业务拒绝、标题错误优先级、失败后整库状态和重开一致。删除按实际交付另验。[401容量实测](inspection-records/CAPACITY_PROFILE_401.md)、[408产品profile](../crates/qi_inspection_core/src/limits.rs)、[408完整实测](../target/verification/continuation-408-capacity-product-profile/run-40012-1794802244360771100/report.json) |
| P1 包管理与 SDK 分发 | **既有本地库和双仓SDK接收部分闭合。** 394客户CLI标准库3项、消费者check/run及r2源码ZIP公共SDK消费者已通过，返回42、旧绑定拒绝与重绑返回42均有记录 | registry下载、语义版本约束求解、公开SDK发行、第三方接入机制和离线依赖包仍缺 | 继续以当前版本源码和实际消费者核验来源、锁定、摘要和兼容。公开包生态交付时补齐来源、版本冲突、摘要及离线错误验收。[CLI接收](../target/verification/continuation-394-windows-receiver-cli-first/result.json)、[SDK接收](../target/verification/continuation-394-sdk-zip-receiver/result.json) |
| P1 编辑器精确语义与调试信息 | **部分闭合，沿用既有语义范围。** 顶层和限定成员LSP、未保存文档、UTF-16及slot调试已有回归 | 局部、参数、字段、match绑定精确索引，异步分析和源变量名映射仍待扩展，fmt沿用缩进格式器 | 按实际选择的语义交付验证局部跳转、遮蔽、未保存内容、UTF-16与依赖URI。源变量名、rename和references逐项随实现验收。[工具范围](language-toolchain/README.md)、[扩展说明](../editors/vscode-qi/README.md) |
| P1 平台发布与运行矩阵 | **本机Windows和模拟器证据部分闭合，408独立云电脑验收已取消。** 394 Windows客户包本机20阶段UI和11命令CLI、API35 x86_64模拟器九阶段均已完成，385独立云电脑结果保留 | 当前候选的独立目标运行仍缺，本轮云电脑按用户决定取消。物理arm64用户暂缓，实际16KiB页设备尚未运行，其他OS和架构按产品范围确定 | 每个承诺环境保存制品与设备身份，核对启动、存储、权限、文件选择、生命周期和旧数据。当前已执行环境与未执行环境逐项登记。[394平台记录](STABLE_RELEASE_GAPS_394.md)、[401云准备](../target/verification/continuation-401-cloud-preparation/preparation-result.json) |
| P1 应用发行与数据演进 | **401同格式v1接收和备份回滚专项已完成，应用发行继续部分闭合。** 两份历史库实际完成当前Session读回、写入、导出、重开、文件备份恢复及新库导出确认恢复，20项与独立19项通过 | storage_version与format_version均为1。未来版本变化的可执行迁移、迁移失败中止与恢复仍需实现及验收。公开渠道签名、自动更新和新候选独立目标升级试用仍缺 | 保持历史输入、原备份和原证据身份，核对revision与完整字段。未来迁移按实际版本变更验证失败中止、备份恢复及持续写入，渠道发布按实际签名和更新流程验收。[401升级专项](inspection-records/UPGRADE_V1_ACCEPTANCE_401.md)、[现有恢复边界](inspection-records/STORAGE_RECOVERY_391.md) |
| P2 语言边界扩展 | **仍有缺项，沿用现有语言语义。** 已有泛型、函数值和容器可用 | 直接嵌套List、部分固定容器元素、函数相等、Qi源码async/spawn及通用外部C ABI导入语法仍待实际消费者推动 | 每个实际消费者场景确定类型、求值、预算、制品版本和错误语义，再交付真实Qi源码及宿主消费者验收。[语言参考](language-reference/REFERENCE.md)、[函数值契约](language-reference/FUNCTION_VALUES.md) |
| P2 长期外部使用证据 | **仍缺外部长期证据。** 既有内部消费者、跨平台巡检、固定公共SDK调用方和诊断记录继续有效 | 外部团队独立接入、持续运行、版本升级、故障响应和维护工时仍需实际使用积累 | 选定发布范围下记录真实接入环境、版本、问题、诊断耗时、有效维护工时和兼容结果。[SDK接入](host-sdk/README.md)、[语言选择比较](LANGUAGE_COMPARISON_388.md) |

## 本轮执行记录

| 环境 | 当前事实 | 原始证据 |
| --- | --- | --- |
| 401本机核心CI | 342通过、0失败、10项登记ignored，policy103通过，`hosted_run=false` | [401结果](../target/verification/continuation-401-core-ci-first/result.json) |
| 408本机容量定向 | release测试1项通过、0失败，38.91秒，报告41步且failures为空 | [Cargo日志](../target/verification/continuation-408-capacity-product-profile/cargo.log)、[完整报告](../target/verification/continuation-408-capacity-product-profile/run-40012-1794802244360771100/report.json) |
| 408本机完整回归 | 七Qi包342通过、0失败、10项登记ignored；shared VM门禁15通过、0失败；policy103通过。469份输入前后摘要均为`1270601f50fd09abe59dc15cc34e8f7c493787ec58709a32e20c5b68a76fb408`，完成于UTC 2026-11-16 04:21:33 | [本机完整收据](../target/verification/continuation-408-core-ci-first/result.json)、[兼容政策收据](../target/verification/continuation-408-core-ci-first/compatibility-result.json) |
| 408真实GitHub托管CI | run 43804867466 attempt 1，源码提交`fb28104893e96b7767db896f7d36f947d2938761`。七Qi包342/0/10与shared VM15/0合计357项实际通过、0失败、10项ignored，policy103与shared62通过。469份输入与本机逐项一致且前后摘要为`1270601f50fd09abe59dc15cc34e8f7c493787ec58709a32e20c5b68a76fb408`。Windows/Android可选UI job均为skipped | [真实run](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43804867466)、[43项托管核验收据](../target/verification/continuation-408-hosted-receipts/result.json)、[下载的核心CI原始收据](../target/verification/continuation-408-hosted-receipts/run-43804867466/artifact-14198885208/ci-core/result.json) |
| 408独立Windows云电脑 | 用户取消，实际远程UI0阶段、CLI0命令 | [401准备收据](../target/verification/continuation-401-cloud-preparation/preparation-result.json) |
| Android物理arm64 | 用户暂缓 | [394历史登记](STABLE_RELEASE_GAPS_394.md) |

托管artifact 14198885208为123834字节，下载SHA256为`860a1a4da4454612ef73f2750beb6fe5e71e5325dd48000b9383c45717a08cc2`，与API digest相符。shared源码快照为`197cceb47e9438932a1b92d4ed586ac8bf6f6dc9c1402387cf9aafdc756078ff`。托管收据归集核对43项通过、0失败，核对时间为UTC 2026-11-16 04:48:25。核心执行收据的需求标签为408，shared准备入口沿用394接口标签，兼容政策收据按391定义执行103项检查，各收据的真实run、源码快照和提交身份已经核对。[原始捕获收据](../target/verification/continuation-408-hosted-receipts/run-43804867466/capture-result.json)、[最终托管归集](../target/verification/continuation-408-hosted-receipts/result.json)

394和401文档中的待云端安排反映各自冻结时间点，当前云电脑范围采用408取消决定。源码提交内的首次408缺口文稿归集截至UTC 2026-11-16 04:21:33的本机实测，17243字节、SHA256为`22dc5703f1b30c46d9fcac8c231c36d16eef6ec721b6b106f32edeb4e9c0c9a5`。本版随后加入真实托管结果及独立产品审查，首次文稿快照保留原身份。[首次文稿冻结收据](../target/verification/continuation-408-gap-report/publication-freeze.json)、[首次文稿快照](../target/verification/continuation-408-gap-report/publication-document.md)、[仓库Actions](https://github.com/sulinaillqw-cpu/qi-language/actions)

