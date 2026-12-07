# PT18/21/23/28/30后续实施登记

用户本轮`1.2.3.4`选择上一条四项；同会话需求370已确认ready，英文执行检查通过。沿用原SPEC/架构/计划及原34条判据，所有历史文件保持，新建结果/状态；只验证当前配置检查软件，不构建或运行游戏。

| owner | 精确文件/范围 |
| --- | --- |
| 参数worker | 新`crates/qi_app_runner/tests/config_checker_cli_arguments.rs`：真实CLI业务参数、支持的特殊合法路径、原始参数与实际文件身份、字面注入样式值；固定黄金及零业务I/O拒绝 |
| 故障worker | `crates/qi_app_runner/src/lib.rs`、`src/main.rs`、必要`src/artifact.rs`、`src/local_io.rs`、`src/publication_races.rs`；新`tests/config_checker_fault_controls.rs`：结构化运行失败出口2、可信来源、有限向下CLI预算/期限及test-only真实OS故障排程；不混同Published终端70/工件与宿主参数拒绝；旧公开LaunchConfig和parse_launch兼容 |
| 反例worker | 新`crates/qi_app_runner/tests/config_checker_negative_controls.rs`：内存受控Qi变异，经同一compile/prepare/v11/真实CLI链，使用同一个实际比较子进程做绿→红→绿；原源码与golden不改，不落盘生产源码副本；AppResult/报告生成故障另标 |
| root性能 | 新`target/verification/continuation-pt18-30-performance.ps1`与新证据目录：最终新release32×8192B、至少三次完整独立进程，耗时/采样峰值/平台/限额/身份；不把旧367 exe身份挪给新构建 |
| root证据/状态 | 新`CONTINUATION_PT18_30_RESULTS.md`、`ACCEPTANCE_STATUS_PT18_30.md`；`target/verification/continuation-pt18-30-*`脚本/结果/fixture；建设日志仅追加并验证旧字节前缀；原判据前三列逐字保持 |

故障源文件同一worker独占，其余worker不改；root只调度Cargo，不与worker并发修改其所有源。共享源码、清单锁和当前Qi产品main.qi原则上保持；本轮不提高任何资源上限，不引新外部依赖、不新包/提交/推送/发布/部署/远程写/系统改动、不重新发现独立Windows环境。明确必要的小修先在此登记；不能用统计数量代替原判据。

通用限额如需公开CLI参数，采用`--max-instructions`范围0..100000000及`--deadline-ms`范围0..30000，默认保持现100000000/30000；只可收紧，原始argv先计量，正式选项不作为隐藏failpoint。新增包裹类型可保留旧LaunchCommand/parse_command；不随意改已公开结构体字段。工件源路径只作工件声明，不能当可信磁盘源码或回读；嵌入源可定位真实行列，缺源文本仅给有界源编号/byte span并明确来源性质。

ACL、只读属性、junction/链接、临时句柄故障只允许自有新合成目录；test hook只在cfg(test)/专用测试子进程可用，正式exe不能触发。可用同一自有临时文件的只读句柄制造真实OS写失败，但不得以创建拒绝或合成错误冒称实际write/sync失败。设备故障/掉电/独立Windows/缺依赖没有实测则保持对应限制，不填满磁盘、不改系统权限。

构建只用新`target/verification/continuation-pt18-30-build`。所有旧367源码库存、627测试、99CLI、三组旧缺陷复现及更早172保护记录纳入元数据基线；不运行旧finalizer、不覆盖旧exe/包/失败证据。root统一显式非游戏Cargo互斥调度；worker不自行Cargo。
