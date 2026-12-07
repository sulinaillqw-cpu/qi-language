# Java 系统 I/O 诊断

需求 394，变更事件 392。2026-11-15 实采使用 11 个新 JVM，完成 13 轮、367 项原断言，全部通过。独立只读审计通过 342 个静态 expected 数据库及 4 个存储专项数据库。历史约 75 秒延迟在本批未复现，物理原因继续登记为未定。人工有效工时为 null。[结果](../../../../target/verification/continuation-394-java-system-io-recovered-first/result.json)、[数据库审计](../../../../target/verification/continuation-394-java-system-io-recovered-first/database-audit.json)

## 样本恢复与保全

原采样发生于 UTC 2026-11-15 10:08:54.746067 至 10:09:06.491786。前缀对照及同 JVM 三轮在 10:09:04.686949 前完成，随后执行完整 A 基线。接手时原输出只有新数据库及 native 文件，归档收尾缺失，采样进程已经退出。C 盘临时目录保留 11 份 exit 0 进程收据、Windows 自有进程 I/O、PDH、逐 case 与 SQL 记录及 4 份完整 JFR。

[recover.py](recover.py) 将临时证据和原新建数据库复制到新恢复目录，逐文件核对大小与 SHA256，随后调用原独立数据库审计。恢复期间运行了 JDK 自带 jfr 导出工具。原采样停止原因没有留存记录。[归档收据](../../../../target/verification/continuation-394-java-system-io-recovered-first/archive-receipt.json)

本次恢复继续使用 prepare-r3 生成的类文件。原 388/391 runner、Java 源码、依赖、fixtures、准备时记录的工具和类文件身份均通过核对。原 C 盘记录及 first 数据库保留。恢复新增脚本的身份另存于保护收据。[保全记录](../../../../target/verification/continuation-394-java-system-io-recovered-first/preservation.json)

## 对照与反馈条件

A 使用原 388 的 FixtureMain、SqliteStore、InspectionContract 和 JsonCodec，由新 SystemIoProbe 入口调用原方法。B 使用保留原方法体和断言的 391 阶段计时副本，JFR SQL 事件开关关闭。C 在 B 的相同类文件上开启 JFR。三组采用 ABC、CBA、BCA 顺序，各执行前 22 个快照，每次使用新 JVM、新数据库和初始为空的 native 目录。之后 C 在同一 JVM 连做三轮，每轮使用新数据库，最后 A 执行原 103 项完整断言。

功能断言和性能反馈分别核验。前缀墙钟至少 30000ms 且至少 5 个 case 达到 1000ms，才触发本工具的历史尺度反馈码 10。该条件是本轮诊断阈值。实际结果为 functional_passed=true、historical_scale_reproduced=false、feedback_exit_code=0。[准备结果](../../../../target/verification/continuation-394-java-system-io-prepare-r3/prepare-result.json)

| 样本 | JVM 进程墙钟 ms | 22 项内部墙钟 ms |
| --- | --- | --- |
| cycle-1-A | 764.6025 | 556.3891 |
| cycle-1-B | 818.4024 | 553.3736 |
| cycle-1-C | 1167.4176 | 627.1187 |
| cycle-2-C | 1168.8056 | 614.9788 |
| cycle-2-B | 816.7760 | 569.3162 |
| cycle-2-A | 770.4180 | 567.2020 |
| cycle-3-B | 866.9452 | 578.6179 |
| cycle-3-C | 1120.0780 | 618.1529 |
| cycle-3-A | 714.7857 | 531.1461 |
| same-jvm-C 第 1/2/3 轮 | 1626.7130，含三轮 | 613.5061 / 266.2492 / 244.2343 |
| full-baseline-A，103 项 | 1779.4148 | 1573.6213，完整 103 项 |

三组新 JVM 的内部中位数分别为 A 556.3891ms、B 569.3162ms、C 618.1529ms。B−A 为 12.9271ms，C−B 为 48.8367ms。进程中位数分别为 764.6025、818.4024、1167.4176ms。C 的记录启动单独耗时 180.1423–200.7263ms，停止和 dump 为 19.0912–38.3105ms。差值同时包含插桩、事件记录、入口及运行波动。

## 四个可证伪假设的实际观测

### 同步提交与 I/O 等待

全部 B/C 前缀的最长 SQL COMMIT 为 6.9696ms。4 份 JFR 中每份单轮有 54 个 COMMIT，同 JVM 三轮合计 162 个，单份 COMMIT 墙钟合计为 146.2001、151.9782、152.5798、447.9456ms。sqlite.exec 达到 250ms 的事件数为 0。391 曾出现的 718.1619ms 建库 COMMIT 在本批未复现。

Windows 自有进程 handle 每约 50ms 读取一次 GetProcessIoCounters。A 单轮观察到约 1.432MB 写入，B 约 1.646MB，C 约 2.292–2.295MB，同 JVM C 三轮约 3.795MB。该统计包含进程文件、设备及其他 I/O，覆盖 native 提取和诊断活动。首次读取之前发生的 I/O 通过 final_cumulative 单独保留。

PDH 每约 100ms 采集物理磁盘 0 C/D/E、1 F/G 及 Total 的队列、写延迟、写操作和字节速率，另采集整机 CPU。所有 11 个 JVM 的 F/G 磁盘队列观测最大值为 1，100ms 窗口的 Avg. Disk sec/Write 最大值为 0.0076917286。速率型计数器初次样本缺少差分基点，按无效值保存。短 COMMIT 的持续时间小于采样间隔，最近样本和时间偏差保存在 commit_observation_alignment 中。

这些观测覆盖本批正常耗时。物理磁盘计数器聚合其他进程活动，SQLite JNI 的实际写入、flush 和文件系统内部等待仍需要对应异常时段的证据。JFR FileForce 事件数为 0，Java FileRead/FileWrite 的范围由 JDK Java 层插桩决定。

### GC 与 safepoint

每份 JFR 捕获 2 个 GCPhasePause，单次最长 3.0615ms，每份合计 4.9146–5.4038ms。SafepointBegin 每份 4–5 个，记录的进入阶段最长 0.6537ms。此配置覆盖 safepoint 进入阶段，完整 safepoint 区间还需要相应结束事件。每份约 481–512ms 的 JavaMonitorWait 均属于 Common-Cleaner 在线程 ReferenceQueue.remove 中等待，线程身份及栈保存在 JFR JSON 导出。

### 首次 native 提取与连接

每个 C JVM 的 JFR 均记录向其专用 SQLite DLL 写入 148 次，共 992768 字节。新 JVM 的 C 首次 jdbc.connect 为 228.0092–239.6332ms，同 JVM 三轮的首次连接为 232.0555、0.4232、0.2770ms。首次连接的范围包含 native 准备、驱动工作和数据库连接。新 JVM 约数百毫秒的首次成本与本批 JVM 内后续轮下降同时出现。历史前 22 个 case 的 71868.3458ms 需要其发生时的对应记录。

### 调度与竞争

4 份 JFR 的 main native 样本主要位于 NativeDB.step、_open_utf8、_close 及 Windows 文件 API。main 采样状态均为 STATE_RUNNABLE。Windows 线程 CPU 仍以约 15.625ms 的粒度变化。运行状态、CPU 零值和整机负载能够描述本批上下文，精确的就绪等待、抢占和物理 I/O 归属仍未采集。保持历史物理原因未定。

## 复用

以下命令恢复已有样本，输出目录须尚未创建。

```powershell
py -3 verification/inspection-records/comparisons/java-system-io/recover.py `
  --temporary 'C:\Windows\Temp\qi-system-io-394-spf0wssu' `
  --prepared target/verification/continuation-394-java-system-io-prepare-r3 `
  --sampled-output target/verification/continuation-394-java-system-io-first `
  --output target/verification/continuation-394-java-system-io-recovered-new
```

[run.py](run.py) 提供 prepare 和 sample。新采样先编译并核对原输入，在 root 安排的安静窗口执行。数据库位于新 F 盘输出目录，JFR repository、原始报告和监测日志位于 C 盘临时目录，采样完成后再归档及审计。操作系统缓存和其他系统活动继续按实际状态保留。
