# 实施312：真实Qi配置检查器结果

2026-11-13。需求312确认的四项源码工作已完成：List V1完整前端/HIR/受检字节码/VM链路；独立application入口及本地文件服务与预检B；真实Qi跨记录UTF-8报告分块；实际计数及完整显式实验AppLimits。

## 可运行交付

[实验交付目录](../../dist/config-checker-312/README.md)包含exe、四份合成规则/输入和启动脚本。在PowerShell运行：

```powershell
powershell -NoProfile -File 'F:\qi语言\dist\config-checker-312\run-demo.ps1'
```

每次使用新的报告名。演示预期退出1：一份passed、两份failed、五条诊断；这表示完整检查得到业务错误。规则中的retries上界由10改12后变为四条诊断，无需重编译。数据文件分别为`.qrules`、`.qcfg`；语言源文件仍为`.qi`。

发布构建SHA256为`4677F5888625E8826C85B01145F6532A2706481E0900795247D25833EA645196`。本轮编译输出使用独立`target/verification/application-build`；同机新目录交付运行逐字匹配1251B黄金报告，见[交付证据](../../target/verification/config-checker-delivery.json)。已有报告再次请求时退出2、stderr为AlreadyExists，原文件SHA256不变，见[不覆盖证据](../../target/verification/config-checker-existing.json)。

## 实际修改及职责

完整路径登记见[实施登记](APPLICATION_IMPLEMENTATION_REGISTRY.md)和[原28路径List登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)。原74个源码/manifest/lock输入中修改19个：16个List生产文件、frontend lib/lexer控制增量和Qi Cargo.lock。新增List独立测试12个；新增共享application模块与测试、Qi runner、controlled frontend测试、实际Qi业务与产品测试和合成fixtures。最终SHA256清单见`target/verification/config-checker-final-evidence.json`，只记录哈希，不保存源码副本。

规则、配置解析、键/值类型和范围、重复/缺失、顺序、计数、JSONL编码与分块全部位于[真实业务main.qi](../../apps/config-checker/src/main.qi)。Rust侧仅提供类型/受检执行、有限通用文本操作、能力、UTF-8读取及提交。规则变更对照与复用同一Qi分块器的长记录测试均已执行，未用宿主重新解释业务或补写JSONL。

新List采用独立显式策略，immutable append、同schema身份、缓存逻辑规模和累计不退款计量；复制前预检包括内部checkpoint费用。旧五个VM入口新增50次动态拒绝断言，拒绝List四操作、五种有限SystemCall和Application profile；原v10写入与固定黄金回归通过，没有添加wire opcode。完整codec仍为独立后续范围。

编译三个阶段、值/VM、I/O与发布使用同一AppControl及原绝对deadline；controlled前端按扫描和节点观察，lower/prepare按计量观察。系统服务失败保留root cause、真实调用span及value/execution/List/I/O usage；结果导出失败也保留累计快照。取消门与发布状态独立保留Pending/Publishing/Published/Failed/PublicationUnknown，晚到取消不能回滚已发布结果。

## 回归结果

| 命令范围 | 结果 | 证据 |
| --- | --- | --- |
| shared七包，显式包名，`test --locked --all-targets` | 433 passed，0 failed | [完整日志](../../target/verification/application-shared-final-tests.log) |
| Qi frontend/CLI/runner三个包，`test --locked --all-targets` | 116 passed，0 failed，两个release边界显式ignored | [完整日志](../../target/verification/application-qi-final-tests.log) |
| 实际产品测试，`test --release --locked -p qi_app_runner --test config_checker -- --include-ignored --nocapture --test-threads=1` | 5 passed，0 failed，含前述两个边界 | [最终release日志](../../target/verification/config-checker-release-final.log) |

合并去重为551项通过。release中重复执行的三项常规产品测试只计一次。失败日志保留：首次前端联编时源文件正在写入而缺内部函数；首轮Windows发布缺UTF-16末NUL；首轮产品测试的摘要字段和补齐字节数断言错误；原节点20,000,000预算在极端纯LF批次真实耗尽。各问题均修复后重跑，不删除失败历史。

## 产品与资源实测

正常三文件报告逐字匹配[1251B黄金](../../verification/config-checker/fixtures/original-three.expected.jsonl)，规则上界变更逐字匹配[1106B黄金](../../verification/config-checker/fixtures/upper12.expected.jsonl)。BOM/CRLF/末行无LF合法输入、缺失文件、坏/截断UTF-8、i64上下端点及溢出、坏规则不读输入且不发布、结果导出预算失败不发布均通过。

| 场景 | 实际结果 |
| --- | --- |
| 32文件、总256KiB，本机release独立进程全流程三次 | 0.293/0.180/0.172秒；含启动、嵌入源编译、准备、执行、发布及终端输出；32 passed |
| 总量首次超过1MiB，18份64KiB输入 | 前16份processed/passed，超额探测及之后两份not_checked；partial、退出2 |
| 64输入：16份65536个LF，加48空文件；总1MiB | 64份完整failed，192个missing；最大split65537段；release约2.52秒；24,574,430累计节点 |
| 128规则，1001条未知键输入 | 只输出1000条完整诊断；partial、退出2；无半条JSONL |
| 单条JSONL记录超过64KiB，后接第二记录 | 140,026B、3块，逐字匹配 |
| 恰好1MiB报告，首条记录跨多块 | 1,048,576B、17块；每块UTF-8有效，非末块65533–65536B；逐字匹配 |

独立进程原始命令/输出/SHA256/采样内存见[三次过程测量](../../target/verification/config-checker-capacity-125272-0/release-process-20261113-155947-501.json)。采样OS peak working set约6.45–6.58MiB，调用Process.Refresh；这是过程中的采样值，不称最终RSS精确峰值。早一份未Refresh的测量未用于内存结论。可用[测量脚本](../../verification/config-checker/measure-release.ps1)复现。

完整政策数值与计量边界见[实验AppLimits](APPLICATION_LIMITS_EXPERIMENTAL.md)。本轮因极端实测将累计节点20,000,000调至33,554,432，相对已测24,574,430余约36.5%；指令与VM累计workspace请求相对该场景分别余约24.5%/30.5%。其它显式维度保持有限开发ceiling，不据这几个输入保证任意上限组合完成。lower/prepare实际work暂无返回计数API，只记录其独立显式政策及控制/预算测试，未将未知费用填0。

各场景的`*-usage.json`保存value/execution/List、gateway I/O和backend生命周期账本。gateway快照在发布前，backend在发布后，后者open_handles=0；两者work包含不同通用文本/路径与发布阶段，存在重叠，不能相加或当成相互大小上界。累计workspace/数组/请求字节均不是RSS。

## 验收边界

本结果新增证据，保留原[34项验收草稿](../../PRACTICAL_TOOL_ACCEPTANCE.md)的历史状态，不直接把整张表改为通过。

| 验收范围 | 本轮状态 |
| --- | --- |
| PT-01/02/03/14/17/19/25/29 | 本轮对应合成场景与职责证据通过 |
| PT-08/10/15/16/18/20/23/26/27/28/30 | 已覆盖部分编码/读取/规则/参数/保护/预算/边界/性能/拒绝宿主替代场景；未执行整行要求的全部矩阵或故障注入 |
| PT-33 | 同机新目录交付通过，仅为补充证据 |
| PT-31/32/34 | 独立Windows机器/干净VM及对应交付一致性尚未验证 |
| 其余PT项 | 部分实现和已有样例可能涉及，但尚无完整独立验收断言，不记整项通过 |

Windows后端当前仅支持明确受限的本地NTFS路径集合，保守拒绝reparse、UNC、ADS、潜在8.3别名及非ASCII大小写变化路径。真实后端14项测试已通过：授权缺失/未授权零metadata、严格UTF-8与大小、真实预检、卷GUID父链、硬链接保护及无覆盖发布。完整目录替换/抢先目标/门限两侧竞态、ACL/终端/清理失败注入、崩溃与独立机器仍未验。不得据此声称任意Windows竞态安全、硬实时超时或全产品验收通过。

最终核对原24保护文档、28历史证据引用、既有产物及黄金哈希；不修改原语言SPEC、C0/C1、业务SPEC、原黄金和旧可执行文件。源码实现、实测软件和实验交付已完成，剩余环境/竞态验收单列，不以测试数量替代。
