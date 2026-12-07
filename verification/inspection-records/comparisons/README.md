# Go 与 C# 共用夹具对照

两份实现分别解析原始 UTF-8 JSON、校验字段与编号、维护内存快照，并执行新增、编辑、AND 筛选、导出、恢复替换和取消草稿。夹具入口直接读取上一层 `fixtures/manifest.json` 及其中指定的静态 `expected` 文件。Go 与 C# 各自实现业务代码和夹具适配器。

## 验证范围

本轮覆盖 74 个快照输入与四组 25 个操作步。每个拒绝结果核对具体错误码及 input/business 层，每个操作步核对完整已提交状态。筛选和导出核对独立期望输出。字符串按 Unicode scalar 计数，保留中文、emoji、组合字符、前后空格和 CRLF。JSON 解析拒绝重复键、未知字段、缺字段、坏 UTF-8、孤立 surrogate、非法数字和未来版本。

需求382的内存基线使用Go标准库与.NET基础类库。需求385在两份业务实现上增加真实SQLite持久化，结果见下方新阶段。当前对照覆盖CLI业务、静态夹具和SQLite存储，宿主异步会话、进程中断、Windows/Android界面与安装包属于后续阶段。Qi产品已有独立的平台、存储与GUI证据，完整产品成本比较需对齐这些阶段。

`cancel_draft` 验证已提交状态保持。需求385另外验证真实COMMIT失败与双存储实例revision冲突，宿主异步取消和预览绑定按对应阶段登记。

## 实际工具环境

开发机已有 .NET SDK 9.0.311 和 Microsoft.NETCore.App 9.0.13。Go 使用项目 `target/verification/tools/go1.27.4` 下的官方 Windows amd64 压缩包，SHA256 为 `178ab98950ac69ab25069307dc6ade79f3816e414cce95b4da166a115cde1e7e`。官方下载和解压的实测记录保存在该目录 `setup.json`。固定版本和校验值来自 Go 官方发布元数据。[Go 发布元数据](https://go.dev/dl/?mode=json)

Go项目声明最低语言版本1.25.0，实际编译器为1.27.4。统一脚本通过GOTOOLCHAIN=local使用指定安装。需求382基线的两份程序仅使用语言基础库，需求385增加的provider及依赖锁见后文。

## 2026-11-14 实际结果

正式需求版本为 382，变更事件编号为 381。最终证据目录为 `target/verification/inspection-comparisons-381-final-second`，报告与成本表分别记录 `requirements_version=382` 和 `change_event=381`。Go 与 C# 各三个真实进程，每次均通过全部 74 快照和 25 操作步，共六份 99-case 报告。原始夹具前后 SHA256 一致，manifest 单文件 SHA256 为 `e33031e14a0fba8d9a51339511bf5a7f72c180717ce07667d12a1eaf163abd77`。manifest 中历史状态元数据保持原值，本轮执行状态以独立报告登记。

| 实现 | 构建进程 ms | 三次夹具进程 ms | 三次内部执行 ms | 新增源文件行数 |
| --- | --- | --- | --- | --- |
| Go 1.27.4 | 893.1511 | 153.5030 / 47.5066 / 44.6225 | 21.2815 / 21.9957 / 22.3264 | 610 |
| C# / .NET 9.0.13 | 1984.9317 | 134.3291 / 128.4521 / 127.1213 | 60.8311 / 61.4403 / 61.5864 | 430 |

环境为 Windows 10.0.26300、AMD Ryzen 9 9955HX、16 核 32 逻辑处理器、PowerShell 7.6.9 和 .NET SDK 9.0.311。表中构建和执行条件见对应 `environment.json`，原始样本全部保留。源码行数包括业务、夹具适配器及项目元数据，公共运行脚本单列为共用工具。

Go 首次冷缓存构建另测为 11059.6146 ms，记录在 `target/verification/inspection-comparisons-go-first-build.json`。官方 Go 工具包下载为 34111.6220 ms，包含校验和解压的准备合计为 89350.0743 ms。.NET 为开发机已有安装，其原始安装时间没有采集。活跃人工工时均留空。

最终 Go EXE SHA256 为 `9378ab88734bf0696cbc82505b871168907af12fd9d7ed4135263ae63ea142f3`，C# DLL 为 `5a55d0aadbe10048ba3ba5106e5e835077b4771c7e4254576b94a8a44274a165`。逐文件源码身份、构建参数和所有进程退出码保存在同一证据目录。

## 重复执行

在 PowerShell 7 中使用一个尚不存在的输出目录。

```powershell
& 'F:\qi语言\verification\inspection-records\comparisons\run-comparisons.ps1' `
    -OutputDirectory 'F:\qi语言\target\verification\inspection-comparisons-new-run'
```

默认构建两份程序，交替各启动三个真实进程。每个样本重新读取相同的 74 快照和 25 操作步，并要求 99 个 case 全部通过。测试进程的工作目录为 Windows 目录，夹具位置使用绝对路径。脚本验证原夹具树的执行前后 SHA256 一致。

参数 `GoPath`、`DotnetPath`、`CsharpProject`、`CsharpAssembly` 可指定已有工具或项目。`Samples` 范围为 1 至 20。`RequirementsVersion` 与 `ChangeEvent` 默认为 382 与 381。脚本拒绝覆盖已有证据目录，工具进程有明确超时并保留 stdout、stderr、命令参数和退出码。

也可直接运行 Go 程序。

```powershell
& 'F:\qi语言\target\verification\tools\go1.27.4\go\bin\go.exe' build `
    -trimpath -o 'F:\qi语言\target\verification\inspection-go.exe' .
& 'F:\qi语言\target\verification\inspection-go.exe' fixtures `
    'F:\qi语言\verification\inspection-records\fixtures\manifest.json' `
    'F:\qi语言\target\verification\inspection-go-result.json'
```

上述构建命令的工作目录为 `comparisons/go`。`validate <snapshot.json>` 读取并输出规范化的快照。`apply <snapshot.json> <step.json>` 执行一个操作并输出 `snapshot` 与 `output`，成功退出码为 0，拒绝为 1，命令用法错误为 2。`import_replace` 步骤中的相对路径按当前工作目录解析。夹具入口单独以 manifest 所在目录解析输入路径。

## 测量与成本

每轮输出包含以下文件。

| 文件 | 内容 |
| --- | --- |
| `result.json` | 全部进程退出、耗时、样本结果和共同夹具身份 |
| `go-fixtures-N.json`、`csharp-fixtures-N.json` | 逐条 case、错误分类、完整夹具计数和程序内部耗时 |
| `*.stdout.log`、`*.stderr.log` | 实际工具和测试进程输出 |
| `environment.json` | 操作系统、CPU、工具版本与缓存条件 |
| `source-identities.json` | 每个源文件和夹具的 SHA256、字节数、行数 |
| `binary-identities.json` | 本轮二进制身份 |
| `cost-record.csv` | 两种业务实现的阶段、构建、代码量和每个实测样本 |

进程耗时使用单调 `Stopwatch`，包括启动、运行和退出。程序内部耗时包括夹具读取、业务校验和静态结果对照。两个数值分别保留。样本覆盖文件 IO、JSON 和业务整体，具体业务函数的独立性能需另行测量。

Go 统一构建复用首次冷构建之后的本地缓存，C# 使用新的输出及中间目录。缓存条件随证据记录。下载、构建、进程等待和程序运行时间分别记录，活跃人工工时没有采集，CSV 留空。源码行数包含业务、夹具适配器和项目元数据，各文件明细可追溯。公共比较脚本单独列为共用验收工具，完整平台代码量与工时需在后续阶段登记。

本目录成本表独立于上一层 `COST_RECORD.csv`，供汇总时按实际完成阶段整合。

## 需求385的SQLite实现

正式需求版本为385，变更事件为384。Go和C#分别调用原有独立业务代码，并把相同74个快照与25步操作重放到本地SQLite文件。输入错误仍按原manifest的具体错误码和input/business层对照，状态与输出仍取原静态expected文件。

两份存储均采用Qi相同的单行表协议。

```sql
CREATE TABLE inspection_snapshot (
    slot INTEGER PRIMARY KEY CHECK(slot=1),
    storage_version INTEGER NOT NULL,
    revision INTEGER NOT NULL CHECK(revision>=0),
    payload BLOB NOT NULL
);
```

storage_version为1，payload为严格校验后的UTF-8快照JSON。打开时执行quick_check，配置DELETE journal、synchronous=FULL、foreign_keys=ON、trusted_schema=OFF。提交使用BEGIN IMMEDIATE，读取完整旧payload和revision，再以expected revision执行条件UPDATE。只有确认提交后才接受新状态。COMMIT失败时先ROLLBACK，再以独立只读连接确认旧值或新值，结果分为committed、failed、conflict与unknown。

add、edit和import_replace各提交一次并递增revision。filter、export、cancel_draft及被拒绝输入保持原payload和revision。所有快照与操作都实际关闭再打开数据库，六轮结束后各启动一个新进程再次读取结果。

## Provider与依赖

| 实现 | 固定provider | 实测SQLite | 锁定文件 |
| --- | --- | --- | --- |
| Go | modernc.org/sqlite v1.40.1，纯Go | 3.50.4 | go/go.mod与go/go.sum |
| C# | Microsoft.Data.Sqlite 9.0.13 | 3.46.1 | csharp/packages.lock.json，运行器使用locked-mode还原 |

Go provider通过database/sql提供SQLite，采用纯Go实现。Microsoft provider使用SQLitePCLRaw 2.1.10及其原生e_sqlite3库。版本和依赖内容哈希分别保存在Go模块锁与NuGet锁文件中。官方资料见[modernc项目文档](https://pkg.go.dev/modernc.org/sqlite)、[固定Go模块元数据](https://proxy.golang.org/modernc.org/sqlite/@v/v1.40.1.mod)和[Microsoft固定版本](https://www.nuget.org/packages/Microsoft.Data.Sqlite/9.0.13)。

原生busy_timeout均配置250ms。Microsoft.Data.Sqlite遇Busy会自动重试，命令超时按整秒配置，本实现显式设为1秒。因此Busy场景的实际等待不同，报告逐次保留耗时与配置。官方行为见[Microsoft锁与超时文档](https://learn.microsoft.com/en-us/dotnet/standard/data/sqlite/database-errors)。

工具沿用已有Go1.27.4、.NET SDK9.0.311和.NET运行时9.0.13。新依赖下载、官方模块元数据、NuGet nuspec、首次构建和调试失败记录保存在`target/verification/continuation-385-sqlite-setup-first`。Go依赖从官方Go代理下载，Microsoft依赖从api.nuget.org还原，进程使用本机系统HTTP代理。Go依赖下载实测121703.5938ms，隔离冷编译实测95162.2883ms。C#首次隔离包缓存还原实测17261.3566ms。

C#首次构建暴露了已有obj目录与外置中间目录的重复生成属性，项目现显式排除obj/bin。首次Busy测试的核验读取使用了过窄的FileShare，现采用只读FileAccess及ReadWrite共享读取数据库字节。首失败日志均保留，新三轮比较使用修正后的源码。

## 385实际结果

正式证据为[continuation-385-sqlite-comparison-first/result.json](../../../target/verification/continuation-385-sqlite-comparison-first/result.json)。Go与C#交替各运行三轮，每轮74快照、25步操作、4项存储边界，共103项，六轮合计618通过、0失败。另有6次独立新进程重开和两份旧fixtures入口各99项通过。manifest SHA256仍为`e33031e14a0fba8d9a51339511bf5a7f72c180717ce07667d12a1eaf163abd77`，整个夹具树执行前后身份一致。

| 存储边界 | 实际检查 |
| --- | --- |
| 读锁COMMIT失败与重试 | 独立只读连接BEGIN并SELECT持有SHARED锁，写入在COMMIT处真实Busy，ROLLBACK后旧数据库字节、完整payload、revision与候选草稿保持，释放锁后同候选只递增一次revision |
| 双实例revision冲突 | 两个独立连接基于revision0，首实例提交revision1，次实例旧revision被拒绝并保留首实例结果，重新加载后提交revision2 |
| 未知storage_version | 修改隔离数据库版本为2，重新打开得到UnsupportedStorageVersion，数据库字节保持 |
| 损坏JSON payload | 修改隔离数据库payload为坏JSON，重新打开得到CorruptPayload，数据库字节保持 |

独立Python只读SQLite审计逐一对照原静态expected文件，核验六轮共468份快照/操作数据库的quick_check、最终内容及revision。该审计仅读取真实数据库与既有expected，业务执行由两份Go/C#程序完成。结果见[independent-database-audit.json](../../../target/verification/continuation-385-sqlite-comparison-first/independent-database-audit.json)。

| 实现 | 本轮构建进程ms | 三轮完整进程ms | 三轮内部ms | 三轮Busy场景ms | 业务/存储/夹具源代码行 |
| --- | --- | --- | --- | --- | --- |
| Go | 3056.6506 | 1273.0785 / 1067.8834 / 1077.8307 | 1250.7495 / 1048.6700 / 1056.9361 | 271.7171 / 257.9728 / 257.8496 | 1233 |
| C# | 3157.4184 | 2730.2778 / 2305.4537 / 2365.8545 | 2580.1859 / 2228.1526 / 2272.3109 | 1376.2467 / 1407.6460 / 1378.0802 | 820 |

本轮Go构建复用已记录的首次冷缓存，C#使用新输出及中间目录、复用已还原包缓存。完整进程包括启动、夹具IO、业务、SQLite和故意等待Busy失败的边界场景。两个provider的SQLite版本及等待策略随结果记录，表中时间反映该完整范围。

新成本文件为[sqlite-cost-record.csv](../../../target/verification/continuation-385-sqlite-comparison-first/sqlite-cost-record.csv)，活跃人工工时留空。源代码行仅计.go/.cs文件，项目元数据单列，源码逐文件身份与Go EXE、C# DLL及原生SQLite DLL身份均保存于result.json。此轮成本范围为业务与SQLite存储夹具，宿主、UI和平台发行成本按后续实施采集。

## 重复SQLite比较

```powershell
py -3 -B -X utf8 'F:\qi语言\verification\inspection-records\comparisons\run-sqlite-comparisons.py' `
    --output 'F:\qi语言\target\verification\continuation-385-sqlite-new'
```

运行器接受go、dotnet、dependency-cache和samples参数。默认使用本轮隔离依赖缓存，输出目录必须是新路径。它保留全部构建与执行命令、退出码、墙钟和stdout/stderr，验证夹具、源码与二进制在采集期间的身份，并执行三个交替样本与独立进程重开。

程序入口为`sqlite-fixtures <manifest> <new-result.json> <new-data-directory>`与`sqlite-inspect <db> <new-result.json>`。既有`fixtures`命令保留。Go还保留validate和apply入口。sqlite-inspect采用独立只读连接，适合从另一进程验证已提交快照。
