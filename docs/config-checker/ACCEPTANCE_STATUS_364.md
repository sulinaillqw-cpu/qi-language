# PT-01～34 独立状态核对（需求364）

核对日期：2026-11-14。本文是[364实施登记](CONTINUATION_364_REGISTRY.md)下新增的状态快照，依据实际保存的329/329-r2证据及仍有效的312实测。原[PT表](../../PRACTICAL_TOOL_ACCEPTANCE.md)、[产品SPEC](SPEC.md)、C0/C1及历史文件保持原样；原表“34项全部未执行”属于规划时点，不能据此忽略后续实际结果。下表保留原ID、场景、通过判据的原文，不重定义验收标准。

**当前不能宣布全产品验收通过。** 已存在真实Qi业务、真实本地文件报告、同机CLI搬移及语义/竞态证据；独立Windows PT-31、真实缺依赖PT-32仍未验，PT-34缺独立运行引用。364工件入口与故障补证已完成实际验证，最终618项去重测试通过；这不自动完成其余产品判据。按本表明确模式为23完整、9部分、2未验。

## 状态与证据口径

- **完整**：下表注明的环境、模式及样例已满足原行判据；不是所有环境或所有可能输入均已验证。**部分**：有实证，但原行仍有具体缺口。**未验**：目标实验没有发生；准备资料或静态推断不算执行。
- **本机CLI**指真实独立OS进程、原始stdout/stderr、OS退出及磁盘报告；这里“独立进程”不表示第二台机器。329-r2的六案七进程保留[完整结果](../../target/verification/independent-delivery-329-r2-result.json)。
- **本机库语义**指真实main.qi编译/受检准备/执行及真实Windows本地I/O，断言AppResult、发布状态和磁盘字节。PT-04～13为11 tests、16批、71个请求；所有实际报告逐字比较固定预期。它们的stdout/stderr由断言检查，没有逐批另存两个流，也没有逐批启动CLI；见[完整矩阵说明](../../verification/config-checker/fixtures/SEMANTIC_MATRIX.md)。
- 329最终[证据索引](../../target/verification/continuation-four-final-evidence.json)记录602项去重通过、22份报告217条记录，以及源码/保护文件/交付哈希。测试数量只证明该次执行，不自动满足34行标准。
- 本地后端范围为Windows AMD64上的受限本地NTFS路径/精确能力授权，拒绝reparse、UNC、ADS、潜在8.3及不受支持的非ASCII大小写变化路径。该范围不等于任意Windows文件系统、ACL或竞态保证；参见[本地预检约定](LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)。
- 证据均为合成数据。本表只记录环境发现的汇总结果，不附个人VM库存、远程账户或凭据。

## 逐项对照

| 原ID | 原场景（逐字） | 原通过判据（逐字） | 364核对状态 | 现有实证、适用范围与剩余缺口 |
| --- | --- | --- | --- | --- |
| PT-01 | 使用候选稿完整三文件及规则样例 | 1 文件通过、2 文件失败、5 条诊断；完整 failed 汇总；退出 1；JSONL 顺序及位置与样例一致 | 完整／本机CLI | [329-r2实进程证据](../../target/verification/independent-delivery-329-r2-result.json)的三文件案：退出1；1251B实际报告等于原golden，1 passed、2 failed、5诊断；保留原始终端流。范围为同一开发机的新解压目录。 |
| PT-02 | 所有文件合法 | 每份文件 passed；complete=true、零诊断；退出 0 | 完整／本机CLI | [329-r2实进程证据](../../target/verification/independent-delivery-329-r2-result.json)的仅good案：退出0、passed、complete=true、零诊断；[语义矩阵](../../verification/config-checker/fixtures/SEMANTIC_MATRIX.md)另含多文件全合法。独立机仍属PT-31。 |
| PT-03 | 将样例规则 retries 上界从 10 改为 12，再处理原三文件 | 仍为 1 文件通过、2 文件失败；范围问题消失，诊断从 5 减至 4，重复/未知/缺项等其他问题保留；退出仍为 1；Rust/运行器不改，规则解释发生在 Qi | 完整／本机库 | [实际规则变更报告](../../target/verification/config-checker-acceptance-81288-4/rule-change.jsonl)、[usage/出口1](../../target/verification/config-checker-acceptance-81288-4/rule-change-usage.json)，对比[原三文件golden](../../verification/config-checker/fixtures/original-three.expected.jsonl)及[upper12固定预期](../../verification/config-checker/fixtures/upper12.expected.jsonl)；同一编译结果只换规则，诊断5→4、计数1/2不变。[测试断言](../../crates/qi_app_runner/tests/config_checker.rs)及下方职责审阅支持Qi归属；该案不是独立OS进程。 |
| PT-04 | 重复键：首次值错误、第二次合法 | 保留首次值的类型/范围问题，再报重复；不覆盖首次、不补报 missing | 完整／本机库语义 | [实际报告](../../target/verification/config-checker-semantics-pt04-116620-7/pt04-duplicates.jsonl)：两输入五诊断；首次Bool/Int错误后只报重复，首次位置及无missing逐字比对；另覆盖首次合法、重复非法。模式与共同断言见[矩阵](../../verification/config-checker/fixtures/SEMANTIC_MATRIX.md)。 |
| PT-05 | 必需键缺失、optional 缺失、同一未知键多次出现 | 必需键报 null 位置的 missing；optional 不报；未知键每行仅报一次 unknown，跳过去重/类型检查，不另报 duplicate，不泄露值 | 完整／本机库语义 | [实际报告](../../target/verification/config-checker-semantics-pt05-116620-0/pt05-presence.jsonl)：required_z先于required_a的null位置missing、optional无诊断、重复未知逐行unknown及大小写；固定预期和canary断言见[矩阵](../../verification/config-checker/fixtures/SEMANTIC_MATRIX.md)。 |
| PT-06 | 缺 =、空键、非法键；值包含后续 = 或 # | 畸形行报语法错误并继续；后续 =/# 保持值内容；整行 # 才为注释 | 完整／本机库语义 | [语法实际报告](../../target/verification/config-checker-semantics-pt06-116620-2/pt06-syntax.jsonl)与[字面值实际报告](../../target/verification/config-checker-semantics-pt06-116620-2/pt06-literals.jsonl)：缺=、空键、非法键之后继续；后续=/#、引号及内部空白的精确长度证明未截断；只整行#为注释。 |
| PT-07 | 空文件、空白行、注释行、文件中间空行 | 空白不作为 EOF；所有缺失必需键完整列出；中间空行之后仍被检查 | 完整／本机库语义 | [实际报告](../../target/verification/config-checker-semantics-pt07-116620-9/pt07-blank-lines.jsonl)：空/空白/注释各三条missing；中间空行后的7:9错误仍检查；四输入十诊断，未计unreadable。 |
| PT-08 | LF、CRLF、末行无换行的等价内容 | 业务结果、逻辑行列一致；末行完整处理 | 完整／本机库语义 | [合法换行报告](../../target/verification/config-checker-semantics-pt08-116620-3/pt08-valid-encodings.jsonl)与[含错误换行报告](../../target/verification/config-checker-semantics-pt08-116620-3/pt08-error-encodings.jsonl)：LF/CRLF/无末尾LF共六输入，后者同一三条诊断及逻辑行列；不再沿用312时仅部分编码覆盖的状态。 |
| PT-09 | 一个开头 UTF-8 BOM；中间 BOM；裸 CR | 开头 BOM 忽略且首列为 1；中间 BOM 按普通字符/键规则处理；裸 CR 明确报语法问题 | 完整／本机库语义 | [实际报告](../../target/verification/config-checker-semantics-pt09-116620-4/pt09-bom-and-cr.jsonl)：五输入九诊断；一个初始BOM忽略、中间/重复BOM及裸CR均按固定行列验证，含首列1。 |
| PT-10 | 坏 UTF-8、截断多字节序列 | 与空文件或正常 EOF 区别；该文件 unreadable；继续其他文件后只得 partial/退出 2 | 完整／本机库，CLI补证 | [矩阵实际报告](../../target/verification/config-checker-semantics-pt10-116620-5/pt10-utf8-continues.jsonl)：good→坏UTF-8→截断UTF-8→good，2 passed、2 unreadable，partial/complete=false/出口2；[329-r2进程](../../target/verification/independent-delivery-329-r2-result.json)另保存坏/截断后继续good的OS退出2和原始流。 |
| PT-11 | 中文、补充平面字符、组合字符、Tab 后出错 | 列按 Unicode scalar、Tab 一个位置；不按字节或终端显示宽度；不做隐式规范化 | 完整／本机库语义 | [scalar位置](../../target/verification/config-checker-semantics-pt11-116620-6/pt11-scalar-column.jsonl)、[Tab位置](../../target/verification/config-checker-semantics-pt11-116620-6/pt11-tab-value-column.jsonl)、[不规范化](../../target/verification/config-checker-semantics-pt11-116620-6/pt11-no-normalization.jsonl)逐字比较；例如裸CR为1:10，不能误算字节16或UTF-16列11；人工标定见[矩阵](../../verification/config-checker/fixtures/SEMANTIC_MATRIX.md)。 |
| PT-12 | 空值、String 长度恰好上下界及越界 | 类型和长度规则准确；空值位置允许行末后一列；报告不回显值 | 完整／本机库语义 | [上下界/空值实际报告](../../target/verification/config-checker-semantics-pt12-116620-1/pt12-string-bounds.jsonl)和[允许空值案](../../target/verification/config-checker-semantics-pt12-116620-1/pt12-empty-allowed.jsonl)：共十输入，精确端点、越界、行末后一列及不回显值均比较。 |
| PT-13 | Bool 大小写变体、1/0；Int 负号、前导零、负零、加号、小数、指数 | 仅候选 grammar 指定形式接受；无隐式转换 | 完整／本机库语义 | [Bool实际报告](../../target/verification/config-checker-semantics-pt13-116620-8/pt13-bool.jsonl)十种形式2合法8错误；[Int实际报告](../../target/verification/config-checker-semantics-pt13-116620-8/pt13-int.jsonl)十七种形式7合法10错误；正负号、前导零、负零、小数、指数、全角字符等固定矩阵，无隐式转换。 |
| PT-14 | Int 恰好有符号 64 位上下界、超界及规则边界 | 数字语法/表示溢出/规则范围可区分；上下界含端点；不会 panic 或误接受 | 完整／已列本机库样例 | [实际i64报告](../../target/verification/config-checker-acceptance-81288-4/i64.jsonl)及[usage/出口1](../../target/verification/config-checker-acceptance-81288-4/i64-usage.json)：两端点passed，正向超i64为KV_INT_OVERFLOW；[PT-13矩阵](../../target/verification/config-checker-semantics-pt13-116620-8/pt13-int.jsonl)区分语法，原golden区分KV_INT_RANGE；[规则变更](../../target/verification/config-checker-acceptance-81288-4/rule-change.jsonl)验证规则上界12含端点。该结论只覆盖已列极值与边界样例，未声称穷举所有整数。 |
| PT-15 | 规则头部错误、列数错误、重复规则、非法类型/界限 | Qi 拒绝规则；不开始输入业务检查、不发布请求报告、退出 2 | 部分 | [真实测试](../../crates/qi_app_runner/tests/config_checker.rs)只以错误头部rules 2执行，断言出口2、OutputPlan::None、read_attempts=1、目标不存在；[实际usage](../../target/verification/config-checker-acceptance-81288-4/invalid-rules-usage.json)与[329重跑日志](../../target/verification/continuation-four-release-boundaries.log)可查。列数、重复规则、非法类型及各界限变体的独立验收尚缺；源内存在拒绝分支不能替代执行。 |
| PT-16 | 一个缺文件或不可读文件，前后各有合法文件 | 仍检查可读文件；失败文件计 unreadable；最终 partial、complete=false、退出 2 | 完整／本机库及真实CLI拒绝 | [UTF-8矩阵](../../target/verification/config-checker-semantics-pt10-116620-5/pt10-utf8-continues.jsonl)与[缺文件报告](../../target/verification/config-checker-acceptance-81288-4/read-errors.jsonl)继续有效；364的[正式CLI故障证据](../../target/verification/continuation-364-evidence.json)另外验证真实ReadData ACL拒绝（OS 5），产生KV_IO_DENIED后继续good，partial/退出2。原始文件身份和完整字节保持，原DACL二进制恢复；自动继承元数据差异见下节。 |
| PT-17 | 检查 input 顺序与重复/缺失诊断顺序 | 给定文件顺序；扫描问题先于该文件缺失键，后者按规则顺序；summary 最后 | 完整／本机库语义 | [原golden实际报告](../../target/verification/config-checker-acceptance-81288-4/golden.jsonl)与[PT-05实际报告](../../target/verification/config-checker-semantics-pt05-116620-0/pt05-presence.jsonl)逐字比较完整序列：请求输入顺序、扫描诊断先行、required_z后required_a、summary最后；[PT-04](../../target/verification/config-checker-semantics-pt04-116620-7/pt04-duplicates.jsonl)覆盖重复相关位置。 |
| PT-18 | 使用特殊但合法的文件名和参数边界 | 不按配置内容执行命令；每个显式参数只代表其目标；路径显示与实际身份对应 | 部分 | [原参数测试](../../crates/qi_app_runner/tests/application_runner.rs)、[新工件参数测试](../../crates/qi_app_runner/tests/artifact_arguments.rs)与[364通过日志](../../target/verification/continuation-364-qi-tests-verified.log)覆盖首个--边界、重复/缺值/非法Unicode及绝对工件路径、原始参数上限和工件不授予业务读取权；[329-r2](../../target/verification/independent-delivery-329-r2-result.json)覆盖中文空格目录。仍缺产品CLI特殊合法文件名、全部业务参数及注入样式值集中矩阵。 |
| PT-19 | 新报告路径正常写出 | UTF-8 无 BOM、LF、一行一对象，无额外空白记录；返回路径只有发布成功才显示成功 | 完整／本机CLI及库 | [329-r2实际CLI报告/终端证据](../../target/verification/independent-delivery-329-r2-result.json)保存原字节和真实退出；[语义共同断言](../../verification/config-checker/fixtures/SEMANTIC_MATRIX.md)验证严格UTF-8、无BOM、LF、一对象一行、无额外空白及chunks与磁盘相等。成功路径仅在Published后交给终端；门限竞态另见PT-22/23。 |
| PT-20 | 报告已存在，或目标与输入/规则同身份 | 拒绝覆盖，输入、规则和原报告字节均保持；退出 2 | 完整／本机CLI，硬链接为库补证 | [329-r2三种拒绝实进程](../../target/verification/independent-delivery-329-r2-result.json)：已有报告、输出同输入、输出同规则均退出2，stdout为空，SHA及volume/file-index保持；[后端硬链接测试](../../crates/qi_app_runner/tests/application_runner.rs)及[通过日志](../../target/verification/continuation-four-qi-final-tests.log)另验证不同路径同身份受保护。 |
| PT-21 | 输出父目录不允许、含被拒链接、无权限或写入失败 | 拒绝/失败可定位；无最终成功报告，不由 Rust 补造业务报告；退出 2 | 部分／已证实退出码差异 | [364实际CLI证据](../../target/verification/continuation-364-evidence.json)的CreateFiles拒绝确实触发OS 5，stderr为Output(Denied(...))，无最终报告或临时文件，输入/规则身份及字节保持。它发生于预检完成后、发布授权门限之前，实际退出70，与本行要求退出2不符；不能记完整通过。输入ACL拒绝另为业务partial/退出2，stdout断管道发生在Published之后，不能合并成同一种失败。 |
| PT-22 | 临时写入成功但无覆盖发布失败 | 不覆盖目标、不声称已保存；已有文件保持；清楚记录未完成临时文件 | 完整／本机库竞态，终止补证 | [实际OS竞态](../../crates/qi_app_runner/src/publication_races.rs)及[364最终通过日志](../../target/verification/continuation-364-qi-tests-verified.log)验证临时文件sync后竞争目标，重命名失败、竞争文件身份/字节保持、只清理自有临时；真实清理失败记录自有残留路径/身份/错误。新增[三个实际子进程终止证据](../../target/verification/continuation-364-evidence.json)：sync/授权后尚未改名时保留完整临时、无最终；OS改名完成后最终完整、旧临时名消失。范围为本机实际OS与受检宿主；不声称断电持久性、自动崩溃清理或已制造PublicationUnknown。 |
| PT-23 | 发布授权门限前的 Qi 运行错误、取消、VM 指令预算或期限超限；另验证门限后的取消竞争 | 门限前拒绝发布、保留实际运行类别/可信来源、退出 2；若已进入发布授权阶段，按平台实际结果记录 Published/Failed/PublicationUnknown，不能把后到取消伪报为未发布 | 部分 | [门限两侧取消及三阶段终止](../../target/verification/continuation-364-qi-tests-verified.log)保留Pending/Publishing/Published的实际区别；[工件测试](../../crates/qi_app_runner/tests/artifact_cli.rs)补证同一control下加载前取消/期限、加载后取消执行。完整Qi运行错误、VM指令预算、期限、可信来源和CLI退出2组合仍缺。子进程kill不等于合作取消；OS改名后内存仍Publishing的窗口按物理完整最终报告记录。 |
| PT-24 | 合成敏感值出现在错误配置中 | 报告与终端仅路径、键、位置和分类，不含值或整行 | 完整／合成本机库样例 | [语义矩阵共同canary断言](../../verification/config-checker/fixtures/SEMANTIC_MATRIX.md)及[实际测试](../../crates/qi_app_runner/tests/config_checker_semantics.rs)检查报告、AppResult.stdout/stderr均无合成值/整行；诊断只含路径/键/位置/分类。保存的是人工合成输入及通过断言，未读取或保存私有配置；不把合成样例结论扩大为任意异常消息渠道。 |
| PT-25 | 任一文件失败或未完成 | requested、processed、passed、failed、unreadable、not_checked 定义一致；partial 不能算产品成功 | 完整／已列本机库与CLI状态 | [十六批固定矩阵](../../verification/config-checker/fixtures/SEMANTIC_MATRIX.md)逐批验证processed=P+F、requested=processed+U+not_checked；[输入预算partial](../../target/verification/config-checker-capacity-81288-0/total-input-partial.jsonl)覆盖not_checked=2，[诊断截断](../../target/verification/config-checker-policy-boundaries-81288-2/128-rules-1000-diagnostics.jsonl)覆盖未完成文件；[实际CLI](../../target/verification/independent-delivery-329-r2-result.json)出口0/1/2与相应状态吻合。 |
| PT-26 | 64 文件、单文件 64 KiB、总量 1 MiB、128 规则及各上限 ±1 | 每个边界单独验证；不越界分配或无限处理；不静默略过超量文件 | 部分 | [364 release](../../target/verification/continuation-364-release-verified.log)再次执行64输入、恰1MiB总输入、128规则与1000诊断；[原报告](../../target/verification/config-checker-policy-boundaries-81288-2/64-inputs-full-lf-1m.jsonl)及[总量超限partial](../../target/verification/config-checker-capacity-81288-0/total-input-partial.jsonl)保留。新工件16MiB文件上限亦有独立测试，但不代替产品64文件/64KiB/1MiB/128规则各自N−1/N/N+1矩阵，原行仍部分。 |
| PT-27 | 4,096 scalar 行长、1,000 诊断、1 MiB 报告及各上限 ±1 | 单位正确；若截断则 partial/退出 2、列未完成数；不得 complete=true | 部分 | [364 release](../../target/verification/continuation-364-release-verified.log)再次执行1001条触发1000完整诊断及partial、恰1MiB UTF-8报告、单JSONL超过64KiB和跨记录分块；[原报告](../../target/verification/config-checker-packing-1m-81288-1/packing.jsonl)保留。4096 scalar、1000诊断和1MiB报告各自±1尚未全部逐案执行，不以通过测试数量替代。 |
| PT-28 | 32 文件、256 KiB 合成代表批次 | 测 release 全流程；5 秒内为候选目标，未确认/未实测不得写“性能通过” | 部分；旧版实测有效 | [312实际独立release进程三次测量](../../target/verification/config-checker-capacity-125272-0/release-process-20261113-155947-501.json)：32文件256KiB，0.293/0.180/0.172秒，采样peak working set约6.45–6.58MiB，含启动/编译/准备/执行/发布/终端。其二进制是312身份；329的[release测试重跑](../../target/verification/continuation-four-release-boundaries.log)不是相同的独立进程测量。329-r2及364新CLI未补同口径测量，5秒仍按原表候选措辞记录，不宣布当前包性能整项通过。 |
| PT-29 | 审阅 Qi 源、Rust 宿主和边界调用 | 规则、类型/范围、去重、汇总和报告在 Qi；Rust 仅通用 I/O/执行能力，不含此工具专用业务兜底 | 完整／定点职责审阅 | 本表编写者独立对照[Qi业务源](../../apps/config-checker/src/main.qi)、[通用runner](../../crates/qi_app_runner/src/lib.rs)和[本地I/O](../../crates/qi_app_runner/src/local_io.rs)；具体归属/调用链见下节。Qi内规则/类型/范围/去重/计数/JSONL均可定位；[只换规则实际对照](../../target/verification/config-checker-acceptance-81288-4/rule-change.jsonl)支持动态归属。结论是已审阅调用链的业务归属，不扩大为全部Rust安全审计。 |
| PT-30 | Qi 返回错误业务结果或无法生成报告的受控故障 | 测试失败暴露在验收中，不能让 Rust 重新解析文件或替算正确结果 | 部分 | [实际结果导出预算失败测试](../../crates/qi_app_runner/tests/config_checker.rs)保留根因/usage而不补造报告；[364工件CLI拒绝矩阵](../../crates/qi_app_runner/tests/artifact_cli.rs)和[最终日志](../../target/verification/continuation-364-release-verified.log)证明损坏/v10/Typed/超量工件在业务base绑定前退出70，无源码回退。仍缺故意错误业务结果使golden验收失败的完整前后对照，不能凭正常往返升级本行。 |
| PT-31 | 在第二台独立 Windows 机器或独立干净虚拟机运行交付物 | 仅交付物+规则+输入即可完成 PT-01/02/10/20；不依赖开发 target、相邻源码、Cargo、Git 或缓存 | 未验／缺独立目标 | [329-r2结果](../../target/verification/independent-delivery-329-r2-result.json)明确run_kind=local-rehearsal，现[验收脚本/约定](../../verification/config-checker/INDEPENDENT_ACCEPTANCE.md)及交付ZIP已备齐。下节只读发现未找到可用第二Windows环境；不得将本机hostname检查、WSL或8个失效VM登记当作通过。待真实目标身份/连接方式后执行PT-01/02/10/20并保留实际报告/OS出口/依赖。 |
| PT-32 | 独立机缺少必需运行依赖或不支持该平台 | 明确失败；不能静默回读开发绝对路径或下载依赖后称“独立运行” | 未验／缺实际缺依赖或不支持平台实验 | [329-r2 PE导入记录](../../target/verification/independent-delivery-329-r2-result.json)仅列直接import/delay-import，不是传递依赖闭包；本机运行成功不证明缺运行库时正确失败。未在独立Windows目标做真实缺依赖/不支持平台试验；未静默下载DLL或改系统以制造通过。 |
| PT-33 | 同机空目录搬移测试 | 可作补充搬移证据，不能替代 PT-31 或记为干净机器通过 | 完整／仅同机搬移补充 | [329-r2实际解压验收](<../../target/verification/本机 解压演练329-r2-20261114-021121-110/实际 验收证据/acceptance-result.json>)与[环境/依赖/身份汇总](../../target/verification/independent-delivery-329-r2-result.json)：全新中文空格目录运行六案七CLI进程、原始流及OS退出1/0/2/0/2/2/2；开发机依赖仍可见，明确不替代PT-31。 |
| PT-34 | 交付内容及运行结果一致性核对 | 对应已审阅 Qi 业务和通用运行器；无开发会话/私有资料；与本轮实际构建身份一致 | 部分／新旧身份分别绑定 | [329最终证据](../../target/verification/continuation-four-final-evidence.json)和[r2包验收](../../target/verification/independent-delivery-329-r2-result.json)仍绑定旧交付；[364 release收据](../../target/verification/continuation-364-release-verified.json)、[90条源码库存](../../target/verification/continuation-364-source-hashes.json)及[实际旧v11工件执行](../../target/verification/continuation-364-evidence.json)绑定新CLI。旧r2目录/ZIP/exe不覆盖，新exe只在独立构建目录。本轮未产生新便携包，亦无独立机运行引用，整行仍部分。 |

## Qi与宿主职责的独立定点审阅

本表编写者与364其他实现owner分开，只读核对业务源及运行器调用链，并结合只换规则的已执行对照。这里审阅的是业务归属；未作全项目安全证明。

| 职责 | 实际位置/调用链 | 证据及结论 |
| --- | --- | --- |
| 规则解释与规则合法性 | [main.qi](../../apps/config-checker/src/main.qi)的parse_rules（261行起） | 规则头、列数、重复键、类型、上下界在Qi内；未执行变体仍留PT-15缺口。 |
| 配置语法、Unicode位置、类型/范围、去重/缺失 | 同文件validate_value（544行附近）、check_file（565行起） | Bool/Int grammar、Int表示溢出与规则范围分支、seen及unknown顺序均在Qi；不是Rust生成诊断。PT-04～13逐字固定矩阵与PT-03规则对照支持此归属。 |
| 顺序/计数/JSONL/UTF-8分块 | 同文件json_quote（411行起）、报告builder及app_main（668行起） | Qi读取通用系统DTO、按请求顺序累计和生成OutputPlan::NewUtf8；Rust未替算产品汇总。 |
| 通用编译、受检执行、能力与提交 | [runner execute](../../crates/qi_app_runner/src/lib.rs)建立AppCapabilities→LocalServices→run_application→services.publish | execute返回实际AppResult与publication；没有按配置规则重新解析或制造golden的分支。 |
| 通用本地文件及终端 | [local_io.rs](../../crates/qi_app_runner/src/local_io.rs)的read_impl/preflight_impl/publish_impl；[main.rs](../../crates/qi_app_runner/src/main.rs)的run与write_all | 宿主负责受控读取、身份/能力/路径检查、无覆盖提交和输出，不执行配置内容。364新增artifact入口、原始终端失败及新构建身份已由本轮最终证据绑定；编译与工件两入口均执行Qi业务，无Rust业务重算。 |

PT-29按上述已审阅业务链及动态规则对照记完整。PT-30另要求错误业务结果/报告故障的受控反例，不因PT-29成立自动通过。

## 第二Windows环境：实际发现与未验边界

2026-11-14只读查询指定命令、已知安装位置、已登记VM配置、相关进程和本机Hyper-V CIM，没有扫描整个驱动器或网络，没有启动/停止VM、改Windows功能、安装映像、远程写入或读取凭据。

| 只读检查 | 实际结果 | 能支持的结论 |
| --- | --- | --- |
| Get-Command Get-VM、vmrun、VBoxManage、virsh、vmconnect、WindowsSandbox | 当前命令解析均未找到；VirtualBox通过已知绝对安装路径找到 | 命令不在PATH并不等于未安装；后续使用实际VBoxManage核实。 |
| VirtualBox 7.2.6r172322的list vms、list runningvms及逐登记showvminfo | 八项均inaccessible，运行清单为空；逐项E_ACCESSDENIED/0x80070005。只取登记的MachineEntry配置路径后核实，八个配置文件及父目录均不存在；配置的默认VM目录也不存在 | 没有发现可直接执行验收的已登记VM。错误同时含访问拒绝和缺失路径事实，不能只归因为ACL；没有Windows客户机成功启动的证据。 |
| 已知VMware安装/登记位置及虚拟化产品卸载项 | VMware Workstation/Player与登记库存未发现；筛选的虚拟化产品登记只有Oracle VirtualBox | 只说明本次所检已知位置和产品登记，未作全盘普查。 |
| Hyper-V本地CIM root/virtualization/v2:Msvm_ComputerSystem与相关服务/进程 | CIM命名空间无效；vmms未发现；vmcompute/hns运行，系统HypervisorPresent=true。未见正在运行的VMware/VirtualBox客户机、vmwp/vmconnect/WindowsSandbox进程 | 虚拟化能力/基础服务存在不证明有独立Windows客户机。VBox注册查询可启动管理服务，不代表启动客户机。 |
| WSL登记 | Ubuntu、docker-desktop | 均为Linux环境，不能替代本次原生Windows PT-31。 |
| ssh/mstsc命令及安全配置存在性 | 两个命令存在；当前用户SSH config与已检查的RDP Servers/Default MRU登记未发现 | 没有发现已配置的独立远程目标；未访问远程机器，也不能断言用户没有其他机器。 |

结论是**在本次明确检查的安装/登记/配置范围内未发现可用第二Windows目标**。仍需真实已就绪Windows AMD64机器或独立VM身份及连接方式；相关用户问题待答。现成329-r2包可按[独立验收说明](../../verification/config-checker/INDEPENDENT_ACCEPTANCE.md)执行，但在目标出现前PT-31/32维持未验，PT-34维持部分。不同hostname检查只是脚本防误记措施，物理/VM独立性仍需真实环境记录。

## 364实际结果与限制

以下均引用[本轮最终证据索引](../../target/verification/continuation-364-evidence.json)、[完整Qi日志](../../target/verification/continuation-364-qi-tests-verified.log)及[release日志](../../target/verification/continuation-364-release-verified.log)，不把测试数量当作34行全部通过。

| 实际事项 | 关联判据 | 已执行结果与限制 |
| --- | --- | --- |
| v11 Application显式CLI加载 | PT-18、23、29、30、34 | 参数4项、工件6项全部通过；release重复工件6项。实际Qi工件与嵌入源链路均产生原1251B golden；另用新release直接运行329保存的工件，出口1、原始流与报告一致。损坏/v10/Typed/计数超限拒绝不回退，工件授权不变成业务读权。16MiB/取消/期限仅覆盖已列测试，不声称每个预算都有完整CLI±1矩阵或解码中段动态打断。 |
| 真实ACL与stdout断管道 | PT-16、21、23、24 | 正式debug和release各三项通过。ReadData拒绝为partial/2；预检后临时创建被拒为无报告/70，尚未满足PT-21的出口2；真实断管道实际232，保留Published完整报告并退出70。每案核对原文件卷号/file index及完整字节，原始终端和磁盘结果保存。 |
| ACL恢复边界 | 仅测试自有合成目录 | 原DACL二进制逐字相等，其余控制位相同；Windows重算SE_DACL_AUTO_INHERITED（XOR1024），因此明确记录sddl_exact=false。前次严格SDDL假设失败的两个夹具已[修复并核验](../../target/verification/continuation-364-acl-repair-118264-2/repair.json)，无残留Deny。未声称完整安全描述符文本不变。 |
| 真实进程终止 | PT-22、23 | cfg(test)专用子进程实际运行Qi，父进程等待精确观察点再kill。TemporarySynced/AfterAuthorize时无最终、完整自有临时残留；OsReturned成功后最终完整且临时旧名不存在，虽此时内存仍Publishing。未添加正式程序故障开关，不声称断电或自动残留清理。 |
| 工件绑定实测 | 新入口自己的文件保护 | 选中路径删除、所有同身份链接的write-open及父目录改名被拒32；另一个未持有的hardlink名称可以unlink，但选中工件身份/完整字节保持。首个过强别名断言的失败日志与独立OS探针保留，不把名称别名与数据保护混同。 |
| 独立Windows执行 | PT-31、32、34 | 本次指定发现范围内无可运行目标，用户目标问题待答；329-r2原包仍可用于PT-31。没有新独立运行或缺依赖实验，PT-31/32仍未验、PT-34仍部分。 |


新增[错误提示阻塞期间的实测](../../target/verification/continuation-364-artifact-final-error-pin-25352-1794628068174172800-3/evidence.json)覆盖成功加载后run返回错误的路径：4096B管道仅读32B，5851B诊断尚未完成时工件仍拒绝写入32，退出后才释放。该证据不声称坏工件加载失败也保留成功持有者。

## 尚未齐备的验收

- PT-15规则拒绝所有类别、PT-18特殊合法文件名/业务参数边界，以及PT-26/27各上限±1，仍须独立逐案补齐。
- PT-21～23/30应按真实CLI、门限两侧及失败来源分别留证；真实终端/崩溃补证不能取代其余业务运行错误/VM指令预算/期限矩阵。
- 当前包性能结论须绑定当前exe后重做PT-28同口径完整进程测量；312三次实测保持有效历史证据。
- 缺独立目标时无法补成PT-31和独立PT-34；PE直接导入清单与本机成功不能替代PT-32实际缺依赖/不支持平台实验。

