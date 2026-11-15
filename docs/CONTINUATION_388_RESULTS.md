# Qi需求388交付与验证结果

2026-11-15。正式需求388，变更事件386。按用户选择完成四项：语言选择对照、Java业务与SQLite对照、稳定发布缺口表、Windows双击验收入口。使用真实巡检软件验证。

## 四项交付

| 交付 | 文件 | 已完成的验证 |
| --- | --- | --- |
| Qi与C、Rust、Go、Java、C#/.NET选择对照 | [语言对照](LANGUAGE_COMPARISON_388.md) | 依据当前实现、385/388实测和官方一手资料，分别说明表达、资源控制、平台、工具与生态 |
| Java独立业务与SQLite实现 | [Java说明与复现方法](../verification/inspection-records/comparisons/JAVA_388.md) | 原74快照、25操作及每轮4项存储专项，三轮309通过、0失败，3次新JVM重开 |
| 距离稳定发布的缺口与验收条件 | [发布缺口](STABLE_RELEASE_GAPS_388.md) | 区分已实现、部分实现、缺失、用户暂缓，列出P0–P2优先级、源码与验收依据 |
| Windows双击入口与环境预检 | [最终验收ZIP r2](../dist/qi-inspection-windows-acceptance-388-r2.zip) | 本机实际无参数Shell关联启动20步、指定Python的可见窗口启动20步，均exit0 |

Qi当前有价值的方向是让自有软件嵌入可配置、可限制资源的业务规则，并由团队掌握语法、编译与运行契约。巡检软件已实际使用Qi规则闭包。通用服务、完整应用框架和第三方生态方面，成熟语言通常能减少维护成本。现有证据支持这个取舍，不支持Qi在所有场景优于其他语言，也不支持用本轮用例耗时给语言作性能排名。

## Java业务和存储对照

Java实现独立处理原冻结manifest的74个快照和四组共25个操作，静态expected仅用于断言。每轮另执行真实提交锁竞争、旧revision冲突、未知存储版本拒绝、损坏payload拒绝，共103项，三轮309项全部通过。

三个新JVM进程重开读取均成功。Python只读审计核对234个静态expected数据库和12个存储专项数据库。另一次独立审查重开全部246个实库，核对quick_check、单slot、版本、revision、payload及文件身份，未发现影响声明范围的阻塞问题。[执行结果](../target/verification/continuation-388-java-sqlite-first/result.json)、[数据库审计](../target/verification/continuation-388-java-sqlite-first/independent-database-audit.json)、[独立审查](../target/verification/continuation-388-java-independent-review.json)

复用本机Microsoft OpenJDK17.0.14+7；固定sqlite-jdbc3.50.3.0（实际SQLite3.50.3）、Jackson Core2.18.2、SLF4J2.0.17，保留下载校验、SHA256锁、编译和进程命令。Java源码共785行，业务四类、锁文件、专用runner及说明共7个新增文件。旧Go/C#实现、共享fixture和期望值不变。

首次依赖下载约20.016秒，三轮完整进程墙钟分别约75.098、1.830、1.868秒。首轮明显较长，原因尚未定位；保留原始采样，不归因为JIT或杀毒软件。人工有效工时未计量，CSV保持空值。此对照覆盖夹具业务和SQLite协议；完整V1请求API、规则配置、UI、任意DDL、WAL损坏、CommitUnknown及强杀恢复不在本次覆盖内。

复现命令：

```powershell
py -3 verification/inspection-records/comparisons/run-java-sqlite-comparisons.py --output target/verification/java-new-run
```

## Windows一键入口

解压最终r2验收ZIP，双击“开始验收.cmd”。入口先核对包身份、Windows x64交互桌面、PowerShell7与Python3的sqlite3，再执行通用12步和规则8步。缺依赖时输出缺失信息、安装页面和便携工具路径，退出码2；预检完成不计UI通过。测试期间保持桌面解锁，并让验收窗口完成操作。PowerShell7和Python是验收工具依赖，产品程序仍为385交付身份。

默认结果写入`%LOCALAPPDATA%\Qi\Acceptance\388\run-时间-GUID`。可传`-OutputDirectory`、`-PowerShellPath`、`-PythonPath`，直接Python解释器通过本次运行专用adapter使用；不自动下载安装工具，不永久修改PATH或系统执行策略。仅需预检时可传`-Preflight -NoPause`。

| 实际运行 | 通用 | 规则 | 结论与证据 |
| --- | --- | --- | --- |
| 初388，显式Python、命令管道 | 12 | 8 | 全部通过，保留[原结果](../target/verification/一键验收%20388%20实测/result.json)；子进程stdout中文编码问题另有字节探针 |
| 初388，无参数Shell关联启动 | 9 | 8 | exit1，Open按钮呈现Pane且无InvokePattern，保留[失败结果](../target/verification/oneclick-388-default-first-return/result.json) |
| 最终388-r2，无参数Shell关联启动 | 12 | 8 | exit0，[实际结果副本](../target/verification/oneclick-388-r2-default-return/result.json)、[启动收据](../target/verification/continuation-388-r2-doubleclick-start.json)、[独立审计](../target/verification/continuation-388-oneclick-r2-default-audit.json) |
| 最终388-r2，显式Python、命令管道 | 8 | 8 | exit1，导出前无法切换验证过的对话框到前台；尚未键入或调用保存，保留[失败结果](../target/verification/一键验收%20388%20r2%20实测/result.json) |
| 最终388-r2，显式Python、可见窗口 | 12 | 8 | exit0，[实际结果](../target/verification/一键验收%20388%20r2%20可见窗口/result.json)、[启动收据](../target/verification/continuation-388-r2-explicit-start.json)、[独立审计](../target/verification/continuation-388-oneclick-r2-explicit-audit.json) |

两次最终通过均在当前开发机Windows（内核10.0.26300）x64执行；本轮未在云电脑重新执行388入口。385在用户提供的CLOUDCOMPUTER / Windows10.0.19045完成的通用12项与规则8项仍作为独立目标历史证据，见[385结果](CONTINUATION_385_RESULTS.md)。不将当前开发机标为独立目标，也不将前台激活失败推断为产品或Python故障。

最终r2增加`windows-check-388.ps1`兼容副本：优先原Invoke，遇到UIA类型为Pane但原生class为Button的控件，严格核对PID、父对话框、HWND、id、名称、enabled后只调用一次有时限的BM_CLICK。默认实测确实执行并通过该Open分支。原三份验收脚本仍按385身份保留。包装器将兼容副本装入独立证据harness，同时在子PowerShell中明确UTF-8编码，安全传递包含中文、引号和字面量`$()`的参数。[包独立审计](../target/verification/continuation-388-oneclick-r2-package-audit.json)

最终ZIP共49个文件，外层MANIFEST列48项payload；40个产品文件与385产品ZIP逐字节相同。ZIP为6,758,144字节，SHA256：

```text
37277b436b394743091d903baf7c37c2eef3723edc2a62caff7dedb4b0fb6a86
```

解压后直接入口：[开始验收.cmd](../dist/qi-inspection-windows-acceptance-388-r2/开始验收.cmd)。原388候选ZIP、原385/382/379制品和各次失败记录均保留。

## 稳定发布边界和保全

缺口表是后续工作的验收清单，本轮没有把它列出的所有稳定发布工程算作已实现。例如现有CI只覆盖部分包和旧门禁，385全部七包与平台专项尚未持续接入；版本兼容政策、长期维护和完整生态仍需继续建设。Android arm64物理手机验收按用户安排暂缓，既有API35 x86_64模拟器九阶段结果单列。

本轮没有修改语言前端、共享VM或巡检产品二进制，沿用385已完成的317通过、0失败、9项默认ignored产品回归证据，不计作388重新执行。139项受保护历史文件在收尾重新核对；施工日志保留原54,701字节前缀，追加本轮过程。最终源码库存是385的1,053项选定源码与本轮新增文件的明确并集，并不宣称涵盖整个磁盘。[总证据索引](../target/verification/continuation-388-evidence.json)、[施工日志](../CONSTRUCTION_LOG.md)
