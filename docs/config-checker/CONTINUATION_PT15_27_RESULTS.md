# PT-15/26/27后续结果（需求367）

2026-11-14。用户选择的四项已按[本轮登记](CONTINUATION_PT15_27_REGISTRY.md)推进；同会话[需求确认](../../target/verification/continuation-pt15-27-scope-confirm.json)ready，[英文执行检查](../../target/verification/continuation-pt15-27-english-check.json)通过。业务校验和报告生成继续由真实Qi源码完成，验证对象为配置检查软件。所有构建和证据位于本轮独立目录；原SPEC、PT判据、golden、旧exe/包和失败记录保持。

## 两处修复

**输出创建失败出口2。** runner按结构化`Output`错误分类，清理错误保留原根因对应出口；实际写入、sync及发布前目录身份查询的OS故障也归输出错误，不把全部Application错误一起改码。CLI在打印错误时若stderr本身失效仍退出70。正式CLI的CreateFiles ACL拒绝（OS 5）已在debug/release验证：出口2、stdout为空、没有最终或临时报告，规则/输入的完整字节和Windows身份保持。输入ReadData拒绝仍产生partial/2；报告已Published后的stdout断管道仍退出70并保留完整报告。[四项实际故障日志](../../target/verification/continuation-pt15-27-release-verified.log)及[最终索引](../../target/verification/continuation-pt15-27-evidence.json)保留原始流、磁盘事实和DACL恢复记录。未把这个创建故障样例扩大为全部写入/发布故障已实测，PT-21仍部分。

**报告不再因保守预留提前截断。** 旧Qi先为汇总预留2048B、每个文件再预留路径与256B，因此正常入口中可完整容纳的报告也会变成partial。新Qi在固定1MiB硬上限内保留完整候选，同时保存可以精确容纳当前file_result、全部后续not_checked结果及partial汇总的checkpoint。完整结果能容纳时优先发布；触顶时只发布完整JSONL前缀及其一致的计数，不发布半条记录。跨文件checkpoint保留前一文件已经完成的判定，全部原始保护路径仍随输出提交。未提高VM、路径、来源或宿主上限，也未将业务移入Rust。

## 规则与资源矩阵

[规则矩阵](../../crates/qi_app_runner/tests/config_checker_rules_rejection.rs)为5个Rust测试、76个合成案例：59次精确拒绝、17个有效对照。覆盖所有现有规则拒绝分支、非法UTF-8/超大规则、边界格式及i64、重复/头部/类型/presence/CR/BOM，并另测规则文件自身的字节和scalar行长±1。拒绝案例固定stderr及行列、出口2、不读业务输入、不产生报告；有效对照实际读取输入并发布，避免把一律拒绝误记为成功。

[产品资源矩阵](../../crates/qi_app_runner/tests/config_checker_policy_edges.rs)为3个Rust测试、23案：七组各三个坐标，加两个跨文件回退回归。所有案例使用原始`main.qi`入口、正常`development_limits`和真实Windows文件I/O；每案完整报告逐字比较固定预期，记录两层I/O、原文件身份/完整字节及最终本地句柄0、清理失败0。

| 维度 | N−1 / N / N+1 | 实际结果 |
| --- | --- | --- |
| 输入请求数 | 63 / 64 / 65 | 前二完整passed/0；65整体拒绝/2，零读取、零预检，不静默丢文件 |
| 单文件UTF-8字节 | 65535 / 65536 / 65537 | 前二完整通过；+1为KV_IO_TOO_LARGE、unreadable、partial/2；规则文件同域另有三案 |
| 总输入UTF-8字节 | 1048575 / 1048576 / 1048577 | 前二17文件完整通过；+1已读字节如实计量，第17个not_checked、partial/2 |
| 规则数 | 127 / 128 / 129 | 前二通过；129精确规则位置拒绝/2，仅规则读取 |
| 逻辑行Unicode scalar | 4095 / 4096 / 4097 | 配置前二通过，+1列4097、not_checked、partial/2；规则域另有三案，+1无报告/2 |
| 诊断数 | 999 / 1000 / 1001 | 前二完整failed/1；1001保留1000条、not_checked、partial/2 |
| 完整报告UTF-8字节 | 1048575 / 1048576 / 1048577 | 前二900条诊断、完整failed/1；+1保留899条、partial/2，实际报告1047422B |

报告三案使用1038B显示路径（重复`./`归一为同一个短路径）和900条未知键诊断。输入分别5118/5119/5120B，最长行远低于4096 scalar，规则、请求和诊断数均低于上限；不是通过提高其他额度制造可达性。正常入口的报告已经精确达到1048576B。旧`measure_exact_1m_report_and_unicode_chunks`会替换入口调用packer，本轮继续验证其通用分块功能，但它不计入上述产品入口三案。

两个额外回归分别验证：回退后为所有后续请求保留not_checked结果；以及保留前一文件的900条诊断与failed判定，后续文件not_checked，汇总requested=2、processed=1、failed=1、not_checked=1，实际报告1048453B。发生过读取不等于完成业务检查，回退结果不会伪报complete=true。

## 实际构建及验证

最终[release exe](../../target/verification/continuation-pt15-27-build/release/qi-config-check.exe)SHA256：

```text
01FE1358A18E65ACF75F755489B18CBB4DECFF6B7F0351B72E8275C4811B79F7
```

[92条源码哈希库存](../../target/verification/continuation-pt15-27-source-hashes.json)与[构建收据](../../target/verification/continuation-pt15-27-release-verified.json)绑定。此报告修复对应当前嵌入Qi源码；显式加载的历史v11工件仍执行其自身业务代码，不会被宿主偷偷替换。

| 验证 | 结果 |
| --- | --- |
| [Qi三包](../../target/verification/continuation-pt15-27-qi-verified.json) | 159通过、5忽略、0失败/警告；忽略项含4个另在release明确运行的重型测试及专用子进程helper |
| [release专项](../../target/verification/continuation-pt15-27-release-verified.json) | 23通过、0忽略/失败/警告；含规则76案、产品边界23案、旧packer及工件/真实故障回归 |
| [共享层七包](../../target/verification/continuation-pt15-27-shared-verified.json) | 464通过、0失败/警告 |

去重Rust测试627项；release中19项是重复、4项是额外重型测试。76/23是各测试内部的案例数量，不再加到627中。完整Cargo显式选包、互斥运行；没有构建或运行游戏。

最终exe的逐案进程结果及旧exe报告缺陷复现另见[CLI矩阵](../../target/verification/continuation-pt15-27-cli-result.json)，总证据、保护检查和逐项验收统计见[最终索引](../../target/verification/continuation-pt15-27-evidence.json)。真实Qi库计量与OS进程结果分别留证；库usage不等于完整CLI进程峰值或PT-28性能结论。

**99案真实CLI全部通过**（76规则＋23边界/回退），保留实际命令向量、OS出口、原始流、报告、原文件卷号/file index及SHA256。冻结364 exe另在三组新合成夹具中均复现旧缺陷：完整候选1048575/576/577B，实际仅898条诊断、报告1046258/259/260B，partial/退出2；旧exe自身哈希保持。新旧对照串行执行，正常限额不变。长显示路径900诊断的重型报告在本机库约2.5秒、真实CLI约15.7秒；后者包含CLI原有30秒控制期限及完整进程链，不能把两者当成相同测量，更不能替代PT-28的32文件/256KiB代表批次。

首轮失败日志保留：规则测试把VM返回时仍持有预检pins的gateway快照误当发布后终态；补充stderr用例最初误传受拒的extended base路径；Qi初稿重复使用函数内binding名导致编译拒绝。分别修正测试生命周期/夹具路径/绑定名后，最终完整回归通过；原始失败日志未覆盖。gateway快照仍可非零，发布后的local终态严格为0。

CLI脚本首轮在首案本身通过后，遇到异步流任务返回值混入结果对象的问题；该目录仍保留。抑制helper额外返回后在全新目录执行全部99案及3个旧版对照，最终全通过；此脚本问题不记为产品语义失败。

## 保护与独立Windows边界

[源码审计](../../target/verification/continuation-pt15-27-source-audit.json)确认90条起点全部存在，最终92条：6个登记原路径改动、2个新测试文件；共享源码、manifest和lock未改。172条历史保护记录全部保持，原建设日志仅追加并验证原38723字节前缀。Rust格式通过，没有源码副本、新依赖、新包、提交、发布或部署。

[34项新状态表](ACCEPTANCE_STATUS_PT15_27.md)保留原判据：PT-15/26/27在明确的本机模式补齐，26完整、6部分、2未验。PT-21全部输出故障、PT-18全部参数/特殊路径、PT-23运行错误/预算/期限、PT-28当前exe同口径性能、PT-30错误业务结果反例仍各有缺口，不能凭测试总数宣布全产品通过。

第四项已整理成[独立Windows最少信息及三字段模板](INDEPENDENT_WINDOWS_MINIMUM.md)：现有第二台Windows AMD64电脑或就绪干净VM即可，**无需云端**。本轮没有重新环境发现或远程执行；PT-31/32仍未验，PT-34仍缺独立运行引用。329-r2旧包与可信哈希保留，正常独立运行也不自动完成缺依赖实验。
