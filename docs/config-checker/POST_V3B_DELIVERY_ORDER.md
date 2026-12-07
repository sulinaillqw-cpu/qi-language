# V3b之后的实际交付顺序

2026-11-13，需求 **301 ready**。已采纳List V1推荐设计及报告预检B；已完成[28路径实施登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)、[启动与预检细则](LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)、[资源测算](LIST_V1_RESOURCE_BUDGET.md)。**本轮是设计登记，未实施源码**；新增API细节和工程额度为当前建议。基础以[V3b结果](V3B_RESULT.md)为准；[示例](QI_AGGREGATE_QUICKSTART.md)可立即运行。本页承接S0–S7与SC。

## 当前起点

已具备`.qi`聚合语法、非递归名义schema、穷尽语句match、受限编译准备与checked VM；原标量CLI保持。尚无List、系统prelude/文件调用、application profile、通用运行器、业务程序、codec/reader或独立交付。418项测试是语言与兼容性证据，PT-01–34全部仍未执行。

## 建议顺序及每片出口

| 次序 | 现有阶段 | 具体工作与下一片所需证据 |
| --- | --- | --- |
| 1 | S1剩余/S2序列 | List设计已采纳，按[准确登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)的schema/Type/值/指令/验证/前端/CLI完整链路实施；用真实非游戏Qi程序及类型/预算反例验收，旧Named和标量回归保持 |
| 2 | S1/S2系统与文本 | 采纳固定ReadText/IoError/OutputPlan/AppResult及保留名称、application入口策略；实现通用精确string_split和有限文件服务的受检调用；argv与返回值都由同schema工厂校验，无用户泛型或通用Result要求 |
| 3 | S3通用运行器 | 在已确认路径能力、控制生命周期和报告提交状态机下接本地只读/新建报告；验证实际OS读写失败、抢先目标与取消竞态。Rust只做通用执行和I/O，不解释规则、去重或替算报告 |
| 4 | S4业务 | 在真正`.qi`源码编写参数解释、规则/配置解析、位置、去重、检查、汇总及JSONL chunks；只有这一步才形成配置检查器业务候选 |
| 5 | S5产品验收 | 使用合成外部文件执行PT-01–30的实际功能/故障/规模及职责审阅，确认最终资源profile并做release测量，失败和未验独立保留 |
| 6 | S6候选分发 | 嵌入已审阅Qi源与身份，验证脱离开发目录运行；同机搬移只能形成PT-33补充证据 |
| 7 | S7独立机器 | 在第二台Windows机器或独立干净VM运行PT-31指定子集及PT-32/34，记录实际依赖、来源和结果，不能回读开发缓存 |
| 独立保留 | SC/C1e–f | codec/reader、完整消费者和兼容验收仍须实现并登记wire接受集合；内存执行不占wire码，不覆盖原v10黄金；源嵌入提前使用内存子集的方案仍待采纳 |

第2、3步的设计审阅可并行；源码实施仍按已冻结接口和完整文件范围推进。每片先确认语义/预算/接受集合和owner，随后做同会话英文约定、输入指纹、实现及验证。不能把旧十九路径作为新修改豁免。

## 为什么先完成List

argv需要`List<String>`，报告计划需要`List<String>` chunks与protected_paths，业务需要`List<Rule>`和`List<Diagnostic>`；这些同时依赖Named成员可引用List及完整类型图无环。只实现一个Rust Vec或宿主拼装示例不能接通实际Qi业务。

最小平坦不可变append是O(n)。逐项构建n元素至少累计`n(n+1)/2`个新槽及元素引用复制，4096项为8,390,656，已超过现V3b CLI各1,000,000累计槽/引用策略。发布产品profile前必须测量真实业务算法。通用string_split应先计数/预检再批量构造，避免用反复append把文本切分做成平方工作；业务诊断和报告构造的累计成本也不能漏算。

## 已解决事项与剩余出口

| 项目 | 现状、建议与仍待决定的事 |
| --- | --- |
| List元素/成员 | 已采纳Named字段及变体载荷引用List、完整图无环；原C0/C1文档保留历史 |
| String get/费用 | 已采纳不可变句柄共享、累计不退款及V1设计费用；当前源码费用保持 |
| 数字与清理 | 新策略API/检查粒度已登记建议，完整AppLimits仍待真实算法计数；析构不在计量内，不承诺清理可抢占或OS硬期限 |
| 路径能力 | 已具体设计固定基准、精确读location/单输出授权与首个--边界；接口建议和Windows身份/竞态需实现验证 |
| 报告早检查 | B已采纳；已设计固定OutputPreflight与私有回执。首次读取前预检，最终发布再次核验；没有预留保证 |
| 产品与系统退出码 | 产品业务0/1/2已采纳；验收旧稿称其候选是历史措辞。AppFailure通用码2及AppResult范围0–255仍是系统候选，不能合并视为都已确认 |
| C1提前消费 | 源嵌入运行器是否先使用已验证内存子集，及完整SC何时阻挡分发，须采纳明确交付边界，不删除原C1e/f |

接受集合和验收见[List设计](LIST_V1_DESIGN.md)、[本地I/O范围](LOCAL_IO_ACCEPTANCE_SCOPE.md)及三份新细则。系统接口唯一入口仍为[QI_SYSTEM_CONTRACT_DRAFT](../../QI_SYSTEM_CONTRACT_DRAFT.md)。List/B已采纳设计；文档完成不等于源码、容量或产品验收通过。
