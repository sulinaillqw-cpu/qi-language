# 需求408修复与发布记录

2026-11-16。用户取消独立云电脑验收，选择备注规则容量修复、401验收与CI发布、当前缺口清单更新三项工作。

## 修复与工程选择

checked VM为连续StringCharAt保留一个有界游标，字符串所有权保证缓存身份有效。向前读取复用UTF-8位置，每个scalar解码前计入4 work并检查取消与期限。共享定向测试15项在debug和release下通过，VM全套177项通过。Qi规则将notes字段绑定为局部值，减少逐次字段读取。

原通用SDK额度在移除二次扫描后仍不足以覆盖部分合法的满容量数据。巡检新增`limits::product_profile()`，由SessionConfig及实际容量验收使用。该产品专用profile的指令限额为1亿、VM work为3.2亿、value work为6亿、stored nodes及reference copies各4000万，操作期限为60秒。这是本轮根据产品声明容量作出的工程校准。

## 实际容量回归

启用备注规则后，1000条记录的末尾非空白、中部非空白、1999个回车加emoji组合均通过。全ASCII空白备注返回ResolutionNotesRequired。真实Session完成1000条导入、保存、编辑、导出和重开，原有字段错误优先级及拒绝后快照核对通过。release容量测试1项通过，执行38.91秒，独立SQLite与完整字段核验16项通过。

| 1000条输入 | 指令 | VM work | value work | 单次用时 |
| --- | --- | --- | --- | --- |
| 末尾非空白 | 37776800 | 138063205 | 192729492 | 6.72秒 |
| 中部非空白 | 25412800 | 94721205 | 126222492 | 4.36秒 |
| 回车前缀及emoji | 64880800 | 215629205 | 304575492 | 11.78秒 |

首次强化回归、单独游标修复、局部绑定和成对处理的中间失败保留在各自目录。最终实现采用直观的逐scalar规则循环和产品profile校准。完整来源、数据及回执以本轮证据索引为准。

## CI与当前清单

401新增6项已进入常规七包合同，最低342项，408增加共享VM的15项前置门禁。巡检核心以release profile运行容量与其他核心测试。本机完整CI与真实托管run43804867466 attempt1均通过，七Qi包342通过、0失败、10项登记ignored，共享VM15项通过，兼容政策103项通过。[真实托管运行](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43804867466)

实测代码提交为`fb28104893e96b7767db896f7d36f947d2938761`，其parent为`99de5bb54b4b60655a2862ef3d168d7779c1d68b`。469份CI输入逐项及执行前后聚合均为`1270601f50fd09abe59dc15cc34e8f7c493787ec58709a32e20c5b68a76fb408`。共享62文件快照为`197cceb47e9438932a1b92d4ed586ac8bf6f6dc9c1402387cf9aafdc756078ff`。artifact14198885208包含113条目，123834字节，下载SHA256 `860a1a4da4454612ef73f2750beb6fe5e71e5325dd48000b9383c45717a08cc2`与服务摘要一致，43项捕获核验通过。两UI job按push配置为skipped。原始日志、API及服务制品已归档。[托管收据](../target/verification/continuation-408-hosted-receipts/result.json)

首次推送的两次连接reset保留原日志，采用本次查询的备用解析地址与正常TLS校验后，第三次推送成功。源码候选使用隔离index建立子提交，1352份来源材料与1289个仓内blob逐项匹配，独立候选核验17项通过。[发布回执](../target/verification/continuation-408-push-3/result.json)、[候选核验](../target/verification/continuation-408-hosted-receipts/candidate-independent.json)

文档收尾提交只包含README、本报告和408缺口表，使用`[skip ci]`并在推送前核对运行源码摘要与实测提交一致。该提交用于回填已经完成的云端结果。GitHub支持通过提交消息控制push触发的工作流。[GitHub工作流说明](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/skip-workflow-runs)

新版缺口表沿用394十一项主题，回填401历史数据、执行控制、默认容量以及408产品profile选择。用户取消的独立云电脑按当前范围登记，物理arm64沿用暂缓安排。[408缺口表](STABLE_RELEASE_GAPS_408.md)
