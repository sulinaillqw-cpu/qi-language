# Qi、Go、C# 巡检业务先导测量

2026-11-17，Windows x64，需求445。三份长驻适配器已构建并执行，第二轮24个进程全部通过。三方各通过原74快照、4组25步操作，共297个共同用例。9个长驻进程的90个场景结果均经外部完整字段核对，保存450条有效批次样本，另有9次单次新进程和3次真实Store诊断。全部原始事件、命令、标准输出、错误输出和失败尝试均有收据。[第二轮总结果](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/result.json)

在当前适配路径上，Qi 的新增、编辑、筛选和导入调用耗时均高于 Go/C#。其余差异需要结合下面的状态复制、输入准备和计时外校验范围解释。本轮能确认共同业务正确性、采样入口及实际开销，性能结论适用于这些实现与本机先导条件。[分组统计](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/summary.json)

## 实现与复跑

- Qi 适配器使用生产 `Engine::new`、真实巡检 `.qi` 业务与公共SDK，每进程编译和绑定一次。Store诊断使用生产持久化入口。Rust 1.95.0 release构建，rusqlite 0.42.0与既有锁定依赖。[Qi适配器](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/qi/src/main.rs) · [构建收据](F:/qi语言/target/verification/pilot-comparison-20261117/build/qi-second/result.json)
- Go 1.27.4复用原业务、严格JSON和Store。构建暂存副本只将原 `main` 接成 `legacyMain`，新入口承接原夹具。原源码逐字保留，依赖沿用原go.mod/go.sum与modernc.org/sqlite v1.40.1。[Go适配器](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/go/Adapter.go) · [构建收据](F:/qi语言/target/verification/pilot-comparison-20261117/build/go-second/result.json)
- C#沿用.NET SDK 9.0.311、运行时9.0.13和Microsoft.Data.Sqlite 9.0.13。暂存工程选择新StartupObject，并把原SnapshotValue从private改为internal以直接复用导入校验及排序。原Program.Main与原文件副本均保留。[C#适配器](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/csharp/Adapter.cs) · [构建收据](F:/qi语言/target/verification/pilot-comparison-20261117/build/csharp-first/result.json)

三个暂存构建与实际argv见构建收据。控制器需要Windows、Python和三份已构建入口，输出目录须新建。将下列命令的末尾目录换成新的绝对路径即可复跑。[契约及结果格式](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/CONTRACT.md)

```powershell
& 'C:\Users\Xiao Lin\AppData\Local\Python\pythoncore-3.14-64\python.exe' -B 'F:\qi语言\verification\inspection-records\comparisons\pilot-20261117\run-pilot.py' --qi 'F:\qi语言\target\verification\pilot-comparison-20261117\caches\qi-target\release\qi-inspection-pilot.exe' --go 'F:\qi语言\target\verification\pilot-comparison-20261117\build\go-second\inspection-go-pilot.exe' --csharp 'F:\qi语言\target\verification\pilot-comparison-20261117\build\csharp-first\stage\bin\Release\net9.0\InspectionComparison.dll' --dotnet 'C:\Program Files\dotnet\dotnet.exe' --output 'F:\qi语言\target\verification\pilot-comparison-20261117\pilot-new' --requirements-version 445
```

## 正确性与诊断

| 核验 | Qi | Go | C# |
| --- | --- | --- | --- |
| 原74快照及25操作步 | 99/99 | 99/99 | 99/99 |
| 长驻完整场景结果 | 30/30 | 30/30 | 30/30 |
| 单次新进程结果 | 3/3 | 3/3 | 3/3 |
| Store保存、重开及完整payload | 通过 | 通过 | 通过 |

原静态期望用于共同夹具。Qi的完整字段还由控制器外部核对，Go/C#完整state/output由保留的原runner内部核对，外层核对其用例身份、状态和错误。采样使用额外独立构造的数学/字段oracle，三方均在外层核对完整state、output、拒绝字段、旧状态标记与每次调用消费值的累计checksum。[Qi夹具](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/fixtures-qi.json) · [Go夹具](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/fixtures-go.json) · [C#夹具](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/fixtures-csharp.json) · [独立预期](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/inputs/oracle.json)

Qi保留生产codec原生错误，并按实际错误类别和消息投影公共夹具错误码。首轮98/99中，孤立surrogate已被正确拒绝，原生InvalidJson消息为unexpected end of hex escape，公共期望为InvalidUnicodeScalar。修复仅在新适配器中识别完整未配对escape，验证替换后的整份JSON语法后投影，原生code、message、行列完整保留。4组13个针对性输入回归全部通过，包含合法pair、坏hex、残缺escape、字面反斜杠与缺失闭合符。第二次Qi预检及完整第二轮均99/99。[首次失败](F:/qi语言/target/verification/pilot-comparison-20261117/fixture-precheck-first/qi.json) · [针对性回归](F:/qi语言/target/verification/pilot-comparison-20261117/qi-regressions-second/stdout.log) · [投影实现](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/qi/src/main.rs)

控制器在采样前补充严格JSON解析，拒绝NaN、Infinity、-Infinity、指数溢出及高低孤立surrogate，事件仍保留raw_base64。最终复核直接执行这6种解析负控，结果随复核保存，修复前控制器源码逐字留存。[控制器历史](F:/qi语言/target/verification/pilot-comparison-20261117/controller-history/run-pilot.pre-strict-json.66af83fe9088fabf.py)

## 先导参数与延迟

实际环境为Windows-11-10.0.26300-SP0、AMD64、Python 3.14.3。每种实现3个新长驻进程，采用Qi→Go→C#、Go→C#→Qi、C#→Qi→Go轮换。每进程执行10个场景，规模为10与100条记录，操作为新增、编辑、筛选、导出快照和替换导入。每场景预热10次、5批、每批10次，共4500次计时调用和900次预热调用。[固定输入及计划](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/inputs/resident-plan.json)

下表单位为微秒，单元格为p50 / p95。每格来自3个进程的15个批平均值，每批总时间除以10，分位数使用线性插值。该统计单位为批平均调用耗时。正式方案中的30进程、长批次校准和聚类置信区间仍属后续完整测量范围。[450条原始样本](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/samples.jsonl) · [原测量方案](F:/qi语言/docs/QI_GO_CSHARP_MEASUREMENT_PLAN_20261117.md)

| 操作与记录数 | Qi p50 / p95 | Go p50 / p95 | C# p50 / p95 |
| --- | ---: | ---: | ---: |
| 新增10 | 487.600 / 505.755 | 0.920 / 1.009 | 2.690 / 3.173 |
| 编辑10 | 523.520 / 534.606 | 0.410 / 0.426 | 2.780 / 3.242 |
| 筛选10 | 161.130 / 175.070 | 0.720 / 1.387 | 1.640 / 1.985 |
| 导出快照10 | 1.400 / 1.420 | 0.030 / 0.033 | 0.220 / 0.450 |
| 替换导入10 | 1416.240 / 1437.450 | 3.270 / 4.808 | 24.440 / 25.557 |
| 新增100 | 4348.510 / 4475.603 | 2.470 / 4.771 | 6.050 / 8.186 |
| 编辑100 | 4797.090 / 4860.214 | 2.440 / 3.182 | 5.930 / 7.991 |
| 筛选100 | 1570.130 / 1629.825 | 8.220 / 49.408 | 9.170 / 9.980 |
| 导出快照100 | 13.420 / 13.902 | 0.030 / 0.030 | 0.220 / 0.478 |
| 替换导入100 | 16570.680 / 17019.878 | 18.030 / 20.328 | 212.060 / 226.380 |

共同计时从准备好的输入进入实际业务路径开始，包含完整结果可访问及轻量checksum消费。文件读取、JSON解析、结果序列化、oracle和旧状态核对位于批计时外。导出场景返回完整快照，JSON编码耗时另属codec范围。Qi保留SDK输入构造、受检VM执行、资源记账和输出解码成本。[Qi批循环](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/qi/src/main.rs:451) · [Go批循环](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/go/Adapter.go:372) · [C#批循环](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/csharp/Adapter.cs:189)

本轮核对出的三项开销差异会影响解释。Qi准备typed Draft/Filter/Snapshot，Go/C#准备解析树，后两者在调用中提取字段并校验结构。Qi物化并克隆返回state，导出产生两份深拷贝，Go/C#筛选和导出保留可读取的旧状态引用。计时外旧状态核对采用不同方法和频率，C#每批JSON序列化，Go每批DeepEqual，Qi全部批次后比较。因此内部调用延迟保留这些实现差异，ready到done的CPU还包含不同验证成本。[Qi准备与结果构造](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/qi/src/main.rs:215) · [Go业务](F:/qi语言/verification/inspection-records/comparisons/go/inspection.go:305) · [C#业务](F:/qi语言/verification/inspection-records/comparisons/csharp/Program.cs:223)

首轮Go原time.Since使150批中的136批返回0，其余14批为506000–532700ns，单次进程有2个零批和2个零准备时间。原始业务结果正确，计时验收失败，控制器保存314条正值批次及所有原始结果。已将新适配器切换到Windows QPC，实测频率10,000,000Hz，每批保留tick差并按floor(ticks×10^9/frequency)换算。第二轮450批均为正值，raw tick与ns需逐项一致。Go准备时间从QPC初始化后的首读开始，外部进程启动时间覆盖该初始化。Rust使用Instant，C#Stopwatch实测频率同为10,000,000Hz。[首轮失败总结果](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-first/result.json) · [原Go时钟源码](F:/qi语言/target/verification/tools/go1.27.4/go/src/runtime/time_windows_amd64.s:11) · [QPC实现](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/go/Adapter.go:34)

Go导出场景中位批总耗时仅300ns，接近本机QPC的100ns单tick，读时钟开销没有扣除。其余短批也保留调度、GC和.NET预热/JIT的实际影响。当前15个批平均数和10次预热不足以估计单次调用尾延迟或稳定吞吐。[原始批次](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/samples.jsonl)

## 启动与进程资源

另执行每种实现3个新进程，各调用一次add-10，无预热，操作系统文件和页缓存状态未知。以下为3次实际范围，时长单位ms，峰值working set单位MiB，四舍五入展示，原整数保留在收据和汇总。create到ready由控制器接收事件计时，create到exit包含结果写出及控制器观察退出的开销。[启动与资源原整数](F:/qi语言/target/verification/pilot-comparison-20261117/observed-metrics.json)

| 范围 | Qi | Go | C# |
| --- | ---: | ---: | ---: |
| 单次新进程create→ready ms | 22.318–24.806 | 20.628–24.182 | 81.530–82.982 |
| 单次新进程create→观察退出 ms | 71.471–84.475 | 79.428–95.676 | 121.077–143.097 |
| 长驻内部准备 ms | 28.444–28.862 | 6.175–10.246 | 43.068–47.197 |
| 长驻ready→done CPU ms | 1781.250–1812.500 | 0–46.875 | 15.625–31.250 |
| 长驻生命周期峰值working set MiB | 8.766–8.777 | 13.652–13.766 | 42.531–42.574 |

Qi三次Engine::new实际为2.9070、2.6814、2.6368ms，包含于内部准备。C#准备及预热涉及JIT，10次预热后仍可能继续分层优化。CPU通过同一Windows GetProcessTimes在ready后和done后采集，包含预热、业务批次、校验、JSON输出和运行时线程。Go一次CPU增量为0，原值保留，观察粒度影响短会话。峰值working set来自同一GetProcessMemoryInfo，覆盖进程启动、准备及采样。资源数值按完整会话范围解释。[进程收据示例](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/resident-1-qi/receipt.json) · [统一OS计数实现](F:/qi语言/verification/inspection-records/comparisons/pilot-20261117/run-pilot.py)

## SQLite配置核对

三方在同一F盘的新目录用原Store保存一条合法记录，关闭并重开核对revision=1、storage_version=1、完整payload和quick_check=ok。本轮为存储配置及往返诊断。Qi、Go、C#记录标题分别为“持久化核对 😀”、“pilot storage probe”和“先导持久化检查😀”，分别核对自己的完整候选。此组记录内容和提供者版本有差异，存储吞吐比值保持空缺。[实际配置完整表](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/storage-configurations.json)

| 项目 | Qi | Go | C# |
| --- | --- | --- | --- |
| 提供者 | rusqlite 0.42.0 bundled | modernc.org/sqlite v1.40.1 | Microsoft.Data.Sqlite 9.0.13 |
| 实测SQLite | 3.54.1 | 3.50.4 | 3.46.1 |
| 观测连接 | Store关闭后的独立诊断连接 | 重开的原Store连接 | 提交及重开的原Store连接 |
| 实测journal_mode / synchronous | delete / 2 | delete / 2 | delete / 2 |
| 实测foreign_keys / trusted_schema | 1 / 1 | 1 / 0 | 1 / 0 |
| 实测busy_timeout ms | 5000 | 250 | 250 |
| 实测page_size / cache_size | 4096 / -2000 | 4096 / -2000 | 4096 / -2000 |
| provider命令超时 | 诊断连接未设置 | Background context无deadline | 命令及连接默认均1秒 |

Qi生产Store的私有连接无法通过公共API直接查询，源码配置为250ms、DELETE、FULL、foreign_keys ON、trusted_schema OFF。独立诊断连接的5000ms和trusted_schema=1有自己的观测身份。C#查询通过原Command入口执行，原生busy_timeout实读250ms，同时保留1秒provider重试/命令等待范围。三个sqlite_source_id及compile_options均完整保存，配置对等范围在此逐项记录。[Qi诊断及源码策略](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/storage-qi.json) · [Go诊断](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/storage-go.json) · [C#诊断](F:/qi语言/target/verification/pilot-comparison-20261117/pilot-second/storage-csharp.json)

## 交付与证据

一页项目介绍结合已有SDK、真实巡检应用及平台验收，说明可计量调用、类型与程序身份、规则切换和宿主责任。本轮性能结果按上述实际开销引用。活动人工工时缺少历史观测，保留unknown。[项目介绍](F:/qi语言/docs/QI_PROJECT_INTRO_20261117.md)

最终复核重新计算批次分位数、完整业务结果及checksum、Go原始tick换算，并独立只读检查两轮SQLite库、输入树、暂存改动、原499产品源码、旧交付和链接。新证据索引记录本轮文件身份，缓存目录按可再生构建输入处理，实际被测二进制单列冻结。[证据索引](F:/qi语言/target/verification/pilot-comparison-20261117/evidence-index.json) · [最终复核](F:/qi语言/target/verification/pilot-comparison-20261117/final-audit/result.json)
