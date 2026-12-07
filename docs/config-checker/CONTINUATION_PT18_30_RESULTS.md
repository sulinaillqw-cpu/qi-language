# PT-18/21/23/28/30 后续验收结果（需求370）

2026-11-14。用户选择四项后，同一会话完成需求确认、英文执行检查和本页所列实施。仅验证现有配置检查软件。原SPEC、原34条判据、C0/C1、黄金、历史证据、旧exe与旧包保持；[实施登记](CONTINUATION_PT18_30_REGISTRY.md)限定了实际所有权和写入范围。

**四项工作已执行：特殊文件名/参数40案通过；输出与运行故障按实际阶段验收；最终release三次全进程测量完成；两种错误Qi业务结果被真实黄金比较程序检出。** 按[34项新快照](ACCEPTANCE_STATUS_PT18_30.md)，累计30项限定完整、2项部分、2项未验。PT-28保留部分，因为5秒仍是未确认候选；PT-34缺本轮新交付包与独立运行引用；PT-31/32未执行。

## 构建身份与变更

- 当前源码库存95项：SHA256 `0EC013958D70749DABA59BB53C72383C6C5EC04967FE78B2728E04E307142887`，[逐项库存](../../target/verification/continuation-pt18-30-source-hashes.json)。源码仅保存哈希元数据，不复制/快照/恢复生产源码。
- 当前[release可执行文件](../../target/verification/continuation-pt18-30-build/release/qi-config-check.exe)：SHA256 `8760206CAD6594FDAD6118273EAFA448E72F0B5C9B0E46745017BE383679255B`。本页性能与CLI收据均绑定此身份，不能套用于旧329-r2包或历史367 exe。
- 修改运行器5个源文件：[lib.rs](../../crates/qi_app_runner/src/lib.rs)、[main.rs](../../crates/qi_app_runner/src/main.rs)、[artifact.rs](../../crates/qi_app_runner/src/artifact.rs)、[local_io.rs](../../crates/qi_app_runner/src/local_io.rs)、[publication_races.rs](../../crates/qi_app_runner/src/publication_races.rs)。新增3份集成测试见下文。Qi业务main.qi、共享语言源、清单/锁文件均未变；5840条历史保护记录哈希匹配，建设日志原40620字节前缀匹配，见[最终源审计](../../target/verification/continuation-pt18-30-source-audit.json)。
- [最终事实](../../target/verification/continuation-pt18-30-facts.json)、[完整证据索引](../../target/verification/continuation-pt18-30-evidence.json)及[索引校验值](../../target/verification/continuation-pt18-30-evidence.json.sha256)连接源码、exe、收据、原始流和本页。没有新打包、提交、部署或远程操作。

## 实际验证统计

| 范围 | 通过 | 失败 | 忽略 | 警告 | 收据 |
| --- | ---: | ---: | ---: | ---: | --- |
| Qi frontend/CLI/runner，debug | 178 | 0 | 7 | 0 | [Qi](../../target/verification/continuation-pt18-30-qi-verified1.json) |
| 指定8份runner集成测试，release | 38 | 0 | 0 | 0 | [release](../../target/verification/continuation-pt18-30-release-verified1.json) |
| 共享语言7个核心包 | 464 | 0 | 0 | 0 | [shared](../../target/verification/continuation-pt18-30-shared-verified1.json) |

共680次通过执行，按测试suite和名称去重为**646项**；release包含34项重复、4项额外大样例。debug的忽略含4个在release显式执行的大样例、2个由父测试启动的lib helper，以及1个实际比较helper。比较helper在release外层使用`--skip golden_comparator_child`，由父测试单独启动；不能把孤立无上下文helper算成验收。定点收据、失败尝试和最终日志全部保留，不能把历史627项或99案计入本轮新增数量。

## PT-18：特殊合法路径和参数

[新增参数测试](../../crates/qi_app_runner/tests/config_checker_cli_arguments.rs)4个测试、40案：8组成功映射/顺序/重复目标，19组业务参数usage优先级，2组预检拒绝，11组宿主参数/能力路径拒绝。实际OS进程使用独立argv向量，覆盖中文、空格、emoji、组合字符、标点和字面shell样式值；包含v11工件模式、单独`--`边界、以`--`开头的业务值、重复输入及等价显式路径。

每案保留命令、stdout/stderr、OS退出和固定报告，或精确拒绝结果；原输入与规则完整字节、volume/file index保持，无错误目标写入、额外成功报告或命令执行标记。拒绝样例把“不支持的能力路径”与“Windows可以创建的文件名”分别记录，不声称支持全部Windows合法命名。

同argv额外库调用提供gateway/local计量，不能冒充CLI内部计量。usage案无业务读/预检；预检拒绝案有一次预检、无读取。base构造自身可查询元数据，不把“零业务I/O”扩大为进程完全无文件系统操作。40个实际目录均由最终release日志解析并收录[事实文件](../../target/verification/continuation-pt18-30-facts.json)。

## PT-21/23：故障、来源与退出码

[新增故障集成测试](../../crates/qi_app_runner/tests/config_checker_fault_controls.rs)8个测试通过，含真实Qi断言、索引越界、无限循环指令预算、启动前零期限和VM中500ms期限、6组非法控制CLI、6组产品路径预检及实际自有junction拒绝。断言/越界/预算/VM期限均通过verified程序和v11实际CLI链验证；VM中期限要求真实Execution类别、非空span和正指令耗用，不能用加载前超时替代。

正式CLI新增通用选项，位于首个独立`--`之前：`--max-instructions N`范围0..100000000，`--deadline-ms N`范围0..30000。默认仍为100000000指令/30000ms，只允许收紧；原始argv先计量，重复/缺值/非法或超上限值按宿主参数失败70。旧LaunchConfig/LaunchCommand及parse_launch/parse_command接口保留；需要控制项的调用者使用新增ControlledLaunchCommand/parse_controlled_command。

运行器按实际阶段与发布事实映射错误。门限前控制取消/期限、Run中的Execution及约定的运行/导出故障为2；普通编译/工件/宿主参数及程序/能力/生命周期不变量仍为70。畸形AppResult/缺OutputPreflightRequired等宿主契约错误没有扩大为运行错误。Published或PublicationUnknown及终端写失败保持70，不声称报告已撤回。嵌入源码仅在SourceId与UTF-8跨度有效时给可信行列；外部工件只给转义、有界的`untrusted artifact-declared`标签、源编号与byte span，不回读声明路径，也不伪造行列。

以下4个父测试都启动独立**cfg(test)子进程**，先执行实际产品Qi，再安排发布阶段故障并检查真实OS出口。正式exe没有隐藏故障入口。这些不是“生产CLI自然撤权”实测。

| cfg(test)子进程 | OS出口 | WriteFile OS错误 | Cleanup OS错误 | 残留tmp数 | 逐案原始证据 |
| --- | ---: | ---: | ---: | ---: | --- |
| write-clean | 2 | 5 | — | 0 | [parent](../../target/verification/continuation-pt18-30-fault-test-child-write-clean-28200-1794634485507974000/parent-evidence.json)／[child](../../target/verification/continuation-pt18-30-fault-test-child-write-clean-28200-1794634485507974000/child-evidence.json)／[Qi usage](../../target/verification/continuation-pt18-30-fault-test-child-write-clean-28200-1794634485507974000/vm-usage.json) |
| write-residual | 2 | 5 | 5 | 1 | [parent](../../target/verification/continuation-pt18-30-fault-test-child-write-residual-28200-1794634485507961200/parent-evidence.json)／[child](../../target/verification/continuation-pt18-30-fault-test-child-write-residual-28200-1794634485507961200/child-evidence.json)／[Qi usage](../../target/verification/continuation-pt18-30-fault-test-child-write-residual-28200-1794634485507961200/vm-usage.json) |
| cancel-before-gate | 2 | — | — | 0 | [parent](../../target/verification/continuation-pt18-30-fault-test-child-cancel-before-gate-28200-1794634485507953500/parent-evidence.json)／[child](../../target/verification/continuation-pt18-30-fault-test-child-cancel-before-gate-28200-1794634485507953500/child-evidence.json)／[Qi usage](../../target/verification/continuation-pt18-30-fault-test-child-cancel-before-gate-28200-1794634485507953500/vm-usage.json) |
| deadline-before-gate | 2 | — | — | 0 | [parent](../../target/verification/continuation-pt18-30-fault-test-child-deadline-before-gate-28200-1794634485508031900/parent-evidence.json)／[child](../../target/verification/continuation-pt18-30-fault-test-child-deadline-before-gate-28200-1794634485508031900/child-evidence.json)／[Qi usage](../../target/verification/continuation-pt18-30-fault-test-child-deadline-before-gate-28200-1794634485508031900/vm-usage.json) |

WriteFile5发生于已创建的同一临时文件真实只读句柄，独立记录OS原码；产品映射仍是Output(Denied)，没有为测试修改生产错误类型。清理失败真实保留一个自有、同identity、空临时文件；没有谎报清洁退出。测试额外句柄峰值1单列，不伪称纳入业务meter。所有案原件完整字节和volume/index保持。创建ACL拒绝、Published后stdout断管道、stderr失败，以及门限两侧取消/目标竞争、三阶段kill均随本轮指定回归重新通过；kill与合作取消分别记录。

实测覆盖当前路径/链接/权限/写入失败及发布竞争；没有测试设备sync故障、磁盘掉电，未用创建拒绝冒充write/sync失败。

## PT-28：当前release全进程性能

[测量脚本](../../target/verification/continuation-pt18-30-performance.ps1)对同一最终exe启动3个独立进程，各用新目录。32份输入各8192字节，共262144字节，规则135字节，与历史容量夹具相同；每次报告固定2881字节并逐字比较。计时从启动前持续至进程退出及stdout/stderr双EOF，覆盖嵌入源码编译、lower/prepare、Qi执行、报告发布和终端输出。

| 次数 | 完整耗时（秒） | 采样峰值working set（B） | MiB | 业务正确性 |
| --- | ---: | ---: | ---: | --- |
| 1 | 0.2597786 | 8388608 | 8.0000 | 0／黄金逐字一致／原件身份与哈希不变 |
| 2 | 0.2273569 | 8396800 | 8.0078 | 0／黄金逐字一致／原件身份与哈希不变 |
| 3 | 0.2295341 | 8437760 | 8.0469 | 0／黄金逐字一致／原件身份与哈希不变 |

平台：Microsoft Windows NT 10.0.26300.0，X64，32个逻辑处理器。默认限额：100000000指令、30000ms、单文件65536B、总读取1179648B、报告1048576B、执行workspace268435456B、stored nodes33554432。详见[性能结果](../../target/verification/continuation-pt18-30-performance.json)。计量为进程存活时采样OS PeakWorkingSet64，只保证观察范围内峰值，不能当精确最终峰值或VM内存预算；不编造CLI指令数。

三次均在5秒候选值以内。**完成了当前构建测量，但5秒尚未确认为正式产品阈值，PT-28仍部分；不写“性能整项通过”。** 同机独立进程不能替代独立Windows机器。

## PT-30：错误业务反例被实际验收检出

[新增反例测试](../../crates/qi_app_runner/tests/config_checker_negative_controls.rs)有3个父测试和1个专用比较helper。生产Qi文本在内存作唯一受控变异，经相同compile/lower/prepare/v11工件和真实CLI执行；不把生产源码或变异源码写成副本，不修改黄金。每组用同一固定比较程序依次验嵌入正常、工件正常、错误工件、恢复原工件：

| 反例 | 实际比较子进程出口序列 | 逐案父验收 |
| --- | --- | --- |
| app-result-exit | 0 → 0 → 101 → 0 | [实际父验收](../../target/verification/continuation-pt18-30-negative-app-result-exit-95972-1794634559084662900-2/parent.json) |
| business-result | 0 → 0 → 101 → 0 | [实际父验收](../../target/verification/continuation-pt18-30-negative-business-result-95972-1794634559084651600-1/parent.json) |
| report-export-fault | 真实checked export失败；无CLI OS出口 | [实际父验收](../../target/verification/continuation-pt18-30-negative-report-export-fault-95972-1794634559084489300-0/parent.json) |

business-result反例把范围超限判定改成不报，实际少一条诊断（4而非黄金5）；report_bytes比较真实panic、OS101。app-result-exit反例保留正确1251字节报告，却把业务出口1改0；exit_code比较独立真实panic、OS101。恢复原工件后均重新通过。父测试仅接受预定比较维度的实际失败，不把任意崩溃、CLI失败或合成红标当反例成功；原始comparison stderr/failure.txt、CLI流和完整工件/夹具身份均保留。

另案将max_report_bytes设0，经真实checked执行触发export_list_bytes限额，记录usage/根因/Pending、无最终报告，无宿主报告兜底；这是库级故障，明确没有CLI OS出口。Rust没有重新解析产品输入、修复诊断或替算正确业务结果。两组反例的红色比较出口101属于预期反例证据，最终父验收套件仍为零失败。

## 首次失败与验收边界

- [targeted attempt1](../../target/verification/continuation-pt18-30-targeted-attempt1.log)是新测试编译问题（SchemaLimits字段与整数类型）；修复后重新编译。
- [targeted attempt2](../../target/verification/continuation-pt18-30-targeted-attempt2.log)暴露循环夹具误用list_len；改为实际支持的list_length后，[attempt3](../../target/verification/continuation-pt18-30-targeted-attempt3.json)15通过/1 helper忽略。
- [lib定点attempt1](../../target/verification/continuation-pt18-30-lib-targeted-attempt1.log)暴露断言未匹配真实Denied映射；保留生产类型并在cfg(test)独立捕获raw OS5后，[attempt2](../../target/verification/continuation-pt18-30-lib-targeted-attempt2.log)4通过/1 helper忽略。最终完整回归使用修正后同一源码库存。

未完成范围仍是：正式性能数值确认；第二台独立Windows/干净VM及缺依赖环境验收；与本轮身份对应的新交付包及独立结果引用；设备sync/掉电故障。没有把旧包、同机搬移、源码存在、忽略或测试计划数当作这些项目通过。
