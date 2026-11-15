# Java首轮耗时诊断

需求391，变更事件389。2026-11-15完成两批测量，每批使用9个新JVM执行12轮原103项断言，共1236通过、0失败。两批合计2472通过、0失败。最终阶段计时见[r2结果](../../../target/verification/continuation-391-java-latency-r2/result.json)，首批数据见[first结果](../../../target/verification/continuation-391-java-latency-first/result.json)。

## 历史耗时的位置

需求388首轮进程墙钟75097.5028ms，Java内部execute计时74805.7900ms，103个case计时合计74708.2442ms。Class.forName(org.sqlite.JDBC)位于execute计时之前，首次连接内部还可能包含native库提取与加载。

前22个快照用例合计71868.3458ms，相比第二轮同22项额外71284.6449ms，占全部case额外73112.0270ms的97.50%。首轮74个快照总74155.9493ms，25个操作118.9606ms，4个存储专项433.3343ms。历史异常主要集中于连续创建和重开快照数据库的阶段。[历史分析](../../../target/verification/continuation-391-java-latency-r2/historical-analysis.json)

历史收据提供逐case墙钟，SQL阶段、线程CPU、系统I/O与调度记录需要由新增诊断采集。约75秒的异常在本次两批测量中均未复现，其物理原因仍未确定。

## 诊断入口和采样条件

[runner](run-java-latency.py)读取388冻结源码和依赖锁，编译原版控制组，并在本次输出目录生成仅添加计时包装的Java副本。原case断言、业务判断、SQL和expected文件直接参与执行。[LatencyTrace](java-latency/src/LatencyTrace.java)记录嵌套阶段的墙钟、当前线程CPU、父阶段、用例和迭代编号。[LatencyProbe](java-latency/src/LatencyProbe.java)调用同一FixtureMain构造器和execute方法。

每批交错执行三组“原版新JVM → 插桩新JVM”，随后执行三个JVM内各两轮。每个JVM使用初始为空的专用native目录，JVM内第二轮使用已加载的依赖和新数据库目录。操作系统文件缓存、其他应用与系统负载由实际环境决定。root在记录的计时窗口暂停Cargo、GUI和大范围哈希。数据库只读审计及保护集哈希在采样窗口之后执行。

最终r2采样窗口为UTC 2026-11-15 08:31:58.312440至08:32:18.848169。使用现有Microsoft OpenJDK17.0.14+7、SQLite JDBC3.50.3.0及原锁定jar。源码、编译类、依赖和命令身份保存在证据目录。诊断源快照位于r2/diagnostic-sources，首批源快照位于continuation-391-java-latency-first-source。

| 样本 | JVM外部ms | 第一次内部ms | JVM内第二次内部ms | 前22快照第一次ms |
| --- | --- | --- | --- | --- |
| control-1 | 1676.7987 | 1542.8706 | — | 521.4611 |
| fresh-trace-1 | 1751.6028 | 1561.5912 | — | 517.9283 |
| control-2 | 1675.8817 | 1552.9027 | — | 535.0847 |
| fresh-trace-2 | 1712.1975 | 1533.1308 | — | 515.3746 |
| control-3 | 1682.0851 | 1552.1305 | — | 514.6119 |
| fresh-trace-3 | 1732.4409 | 1539.5116 | — | 516.3211 |
| same-jvm-1 | 3044.7106 | 1586.6962 | 1225.3420 | 523.7250 |
| same-jvm-2 | 3782.6380 | 2359.8518 | 1195.6989 | 1284.7358 |
| same-jvm-3 | 3176.8182 | 1706.7023 | 1255.4745 | 547.8216 |

控制进程中位1676.7987ms，插桩新JVM进程中位1732.4409ms，差55.6422ms。该差额包含计时包装、诊断入口、trace输出与运行间波动。单轮trace有3696个事件，最终JSON序列化11.9793–25.0332ms，Files.write为27.4984–29.4860ms。两轮trace有7391个事件，序列化18.8059–23.1625ms，写入57.0694–59.2706ms。单独计时见各样本latency-overhead.json。Files.write计时覆盖写入调用，持久化flush的范围见各收据scope。

case和SQL墙钟使用System.nanoTime。当前线程CPU采样通过ThreadMXBean记录，Windows数据中正值以约15.625ms步进出现，因此短操作的CPU零值需要结合墙钟和阶段读取。嵌套阶段同时提供inclusive和self墙钟，汇总时按相应字段计算。

## 已捕获的COMMIT尖峰

r2的same-jvm-2第一次迭代内部2359.8518ms，其中valid-empty用例973.2044ms。其建库store.open内部的一次SQL COMMIT调用耗时718.1619ms，当前线程CPU采样为0ms，首次jdbc.connect耗时208.3139ms。fresh-trace-1的首次连接为187.6974ms，Class.forName为19.2586ms。新的阶段记录将本轮这次波动缩小到COMMIT调用等待区间。[same-jvm-2 trace](../../../target/verification/continuation-391-java-latency-r2/same-jvm-2/latency-trace.json)

Busy专项另有刻意持有SHARED读锁的提交等待，例如fresh-trace-1为364.9731ms。其用例编号为commit-busy-preserves-old-store-and-retries。该预期锁竞争在分析中保留独立用例身份。当前718ms尖峰属于正常初始建库COMMIT，历史约73秒额外case耗时的物理归因仍需对应时刻的阶段记录。

## 断言、审计和复现

每批原74快照、25操作及4项SQLite专项全部通过。Python使用原独立审计逻辑，以mode=ro和query_only读取936个静态expected库及48个存储专项库，核对payload、revision和quick_check。两批各有独立数据库审计和源身份保全收据。原388七份源与说明、fixture、依赖缓存和历史收据按记录身份核对。人工有效工时保持null。[r2数据库审计](../../../target/verification/continuation-391-java-latency-r2/database-audit.json)、[r2保护集](../../../target/verification/continuation-391-java-latency-r2/preservation.json)

在仓库根目录执行，使用新的输出目录。

```powershell
py -3 verification/inspection-records/comparisons/run-java-latency.py `
  --output target/verification/java-latency-new-run
```

参数还提供--java-home和--cache，依赖使用锁文件指定的已有jar。每次结果保存原版控制组、生成副本、编译收据、JVM参数、stdout/stderr、每case结果、SQL trace、trace输出成本和独立数据库核验。
