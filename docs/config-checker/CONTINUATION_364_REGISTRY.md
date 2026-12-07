# 后续364实施登记

用户选择上一轮四项。需求账本364已确认；同会话英文执行简报通过后开始下列工作。只登记和保存哈希元数据，不复制源码。本轮使用新构建目录 `target/verification/continuation-364-build`，保留329和329-r2交付及历史证据。

| owner | 路径 | 范围 |
| --- | --- | --- |
| root CLI | `crates/qi_app_runner/src/lib.rs`、`src/main.rs`、`Cargo.toml`、Qi `Cargo.lock`；新 `tests/artifact_arguments.rs` | 保持LaunchConfig和旧parse_launch兼容，新增LaunchCommand/parse_command；仅业务参数分隔符前接收单次`--artifact`，计入原始参数预算，绝对本地路径，默认嵌入源码；复用同一AppControl与30秒截止时间；新增Artifact错误。提升既有本地lyi_build到运行依赖，无外部包 |
| artifact worker | 新`crates/qi_app_runner/src/artifact.rs`、新`tests/artifact_cli.rs`；`src/local_io.rs`仅新增工件绑定读入/持有接口；必要时`src/windows.rs`现有句柄辅助 | 显式有界工件读入、持有父链与只读文件句柄到终端结束；工件授权不变为业务文件授权。只接受v11 Application；v10/Typed/损坏/超限一律拒绝且不触碰业务I/O、不回退源码。新增API由root注册，不改root拥有文件 |
| failure worker | 新`crates/qi_app_runner/tests/failure_acceptance.rs`、现`src/publication_races.rs`追加测试 | 正式CLI输入ACL拒绝、输出目录CreateFiles拒绝、真实stdout断管道；现cfg(test)钩子自启动并终止子进程，覆盖TemporarySynced、AfterAuthorize、OsReturned。只操作自有合成目录，恢复ACL；保留实际退出码和残留临时文件事实，无生产注入开关 |
| status worker | 新`docs/config-checker/ACCEPTANCE_STATUS_364.md` | 独立PT01–34状态表，引用实际证据、环境范围及缺口；不改原表、SPEC、C0/C1、产品规范 |
| root证据 | 新`docs/config-checker/CONTINUATION_364_RESULTS.md`；`target/verification/continuation-364-*`脚本/JSON/日志/新合成测试目录；根`CONSTRUCTION_LOG.md`仅追加 | 新基线、执行/失败/修复日志、源码和历史保护哈希审计；独立Windows有真实目标再使用现329-r2包，缺目标保留PT31未验，不冒充通过 |

工件政策：最大16MiB文件、来源100条、路径4096B、来源声明总量4MiB、单文本1MiB、总文本16MiB；Named/List各4096、成员65536、函数4096、参数/局部各262144、指令100万；codec工作1亿、累计请求512MiB、观察间隔256B。Schema深度128、成员总65536、名称总1MiB、验证工作1亿；List解析工作1亿、深度128；准备工作1亿、累计请求512MiB、pending262144、栈16384、类型262144、保存槽16777216。工件文件读入/元数据/句柄同样显式有限，并使用同一控制器；具体费用记录到新增模块中。图验证边界检查不宣称硬实时抢占。 工件读入独立预算为16MiB+1B、累计请求64MiB、I/O工作128MiB、元数据16384次、句柄2049个、每次最多8192B。

各owner共用工作树，不撤销他人改动。Cargo由root独占调度，不构建整个Qi workspace，不构建/运行游戏。不新增外部依赖、不做源码快照/恢复/reset/stash/提交/发布/部署/hook，不覆盖历史文档、证据、黄金和旧可执行文件。只对用户另行提供的独立Windows验收目标写入合成包和证据，其它远程写入不在范围内。
