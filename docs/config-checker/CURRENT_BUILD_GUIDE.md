# 当前配置检查器使用与交付准备

2026-11-14。当前exe已验证下列正常、配置问题、报告已存在三个示例，Windows PowerShell 5.1实测退出码为0、1、2。上一轮完整回归去重646项通过，当前34项状态为30项限定完整、2项部分、2项未验。[本次运行收据](../../target/verification/current-build-guide-demo.json) · [完整验收结果](CONTINUATION_PT18_30_RESULTS.md)

## 直接运行当前exe

本节使用项目公开合成输入。先复制下面整段到PowerShell，创建本次独立示例目录。每次执行准备段都会生成一个新目录。路径示例采用当前项目位置`F:\qi语言`。

```powershell
$project = 'F:\qi语言'
$exe = Join-Path $project 'target\verification\continuation-pt18-30-build\release\qi-config-check.exe'
$expectedExeHash = '8760206CAD6594FDAD6118273EAFA448E72F0B5C9B0E46745017BE383679255B'
if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $expectedExeHash) {
    throw '当前exe与本指南记录的身份不一致'
}
$fixtures = Join-Path $project 'verification\config-checker\fixtures'
$sample = Join-Path $project ('target\verification\current-build-guide-user-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $sample -ErrorAction Stop | Out-Null
foreach ($name in @('rules.qrules', 'good.qcfg', 'bad-values.qcfg', 'missing.qcfg')) {
    Copy-Item -LiteralPath (Join-Path $fixtures $name) -Destination (Join-Path $sample $name)
}
$runner = @('--app-base', $sample, '--allow-read-file', 'rules.qrules')
$sample
```

正常文件的命令生成`passed.jsonl`，预期退出0，summary为1个passed、0条诊断。

```powershell
& $exe @runner --allow-read-file 'good.qcfg' --allow-new-utf8 'passed.jsonl' -- --rules 'rules.qrules' --report-new 'passed.jsonl' 'good.qcfg'
$passedExit = $LASTEXITCODE
$passedExit
Get-Content -LiteralPath (Join-Path $sample 'passed.jsonl') -Encoding UTF8
```

三文件命令生成`three.jsonl`，预期退出1，summary为1个passed、2个failed、5条诊断，complete为true。

```powershell
& $exe @runner --allow-read-file 'good.qcfg' --allow-read-file 'bad-values.qcfg' --allow-read-file 'missing.qcfg' --allow-new-utf8 'three.jsonl' -- --rules 'rules.qrules' --report-new 'three.jsonl' 'good.qcfg' 'bad-values.qcfg' 'missing.qcfg'
$threeExit = $LASTEXITCODE
$threeExit
Get-Content -LiteralPath (Join-Path $sample 'three.jsonl') -Encoding UTF8
```

再次执行正常文件命令时，已有`passed.jsonl`会触发退出2，stderr为`output preflight failed: AlreadyExists`，报告内容和文件身份保持。继续检查时选用新的报告名，并同步修改`--allow-new-utf8`和`--report-new`。

宿主参数位于首个独立`--`之前，业务参数位于其后。规则及每份输入都需要精确的`--allow-read-file`授权。报告父目录需已存在，报告文件名需全新。当前exe的相关选项如下。

| 选项 | 使用方式 |
| --- | --- |
| `--max-instructions N` | 宿主参数，0..100000000，默认100000000 |
| `--deadline-ms N` | 宿主参数，0..30000，默认30000 |
| `--artifact <绝对路径>` | 宿主参数，显式选择已有v11 Application工件 |
| `--rules <相对路径>` | 业务参数，规则路径按固定base解析 |
| `--report-new <相对路径>` | 业务参数，需对应同一次输出授权 |

规则示例使用`.qrules`，配置输入使用`.qcfg`，生成的报告使用`.jsonl`。Qi语言源码扩展名为`.qi`。标准规则和正常输入如下。[公开规则](../../verification/config-checker/fixtures/rules.qrules) · [正常输入](../../verification/config-checker/fixtures/good.qcfg)

```text
rules 1
unknown error
app_name | String | required | 1 | 40
enabled  | Bool   | required | - | -
retries  | Int    | required | 0 | 10
```

```text
app_name = 候选
enabled = true
retries = 3
```

## 独立Windows验收三字段

目标采用现有Windows AMD64物理机或已就绪干净VM。将以下三行填好即可生成目标机专用命令。

```text
目标 = 物理机/现成干净VM，标签___，Windows版本/build___，AMD64，来源或VM配置身份___，与开发机关系___。
执行入口 = 我在目标自行运行 / Codex使用现有连接或会话___，若为VirtualBox，已有.vbox路径或VM标识___，进入Windows客户系统的方式___。
目标目录 = 客户系统内本地NTFS，全新包解压目录___，尚不存在且在包外的证据目录___，普通用户可列父目录并读写这些自有文件，各级路径无reparse/junction。
```

“自行运行”模式可在目标执行下方命令后取回完整证据目录。“现有连接”模式需要一个已经能进入目标Windows的入口。机器标签、系统版本和来源用于记录目标独立性。现成VM的客户系统入口应随VM标识一起填写。[原三字段约定](INDEPENDENT_WINDOWS_MINIMUM.md)

现成验收包为329-r2，包内exe的SHA256为`4342C4D34A4008F3A1944A3BC2B0D91181B0BA7630F9CB6DDF4B5BECC7333712`。其结果绑定该冻结构建。将ZIP通过现有渠道传入目标，再把下面示例路径和标签替换为三字段中的实际值。[冻结ZIP](../../dist/config-checker-329-r2.zip) · [包收据](../../dist/config-checker-329-r2.package.json)

```powershell
$zip = 'C:\QiAcceptance\config-checker-329-r2.zip'
$package = 'C:\QiAcceptance\329-r2-package'
$evidence = 'C:\QiAcceptance\329-r2-evidence-01'
$label = '<填写目标字段中的真实标签>'
$trustedHash = '9F34EFB104BB8FFE262470F9959433082FCC7B770AF709C0EF986D95C17DFE10'
if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $trustedHash) {
    throw 'ZIP SHA256 mismatch'
}
if ((Test-Path -LiteralPath $package) -or (Test-Path -LiteralPath $evidence)) {
    throw 'Package and evidence directories must both be fresh'
}
Expand-Archive -LiteralPath $zip -DestinationPath $package
& (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') `
    -NoProfile -ExecutionPolicy Bypass `
    -File (Join-Path $package 'independent-check.ps1') `
    -EnvironmentLabel $label `
    -RunKind independent-machine `
    -PackageZipPath $zip `
    -ExpectedZipSha256 $trustedHash `
    -EvidenceRoot $evidence
$acceptanceExitCode = $LASTEXITCODE
$acceptanceExitCode
```

预期验收脚本退出0，六案七次CLI的OS退出顺序为`1,0,2,0,2,2,2`。返回完整证据目录，其中包含`acceptance-result.json`、各次命令、原字节stdout/stderr、报告和文件身份。PT-31独立Windows和PT-32缺依赖环境仍待实测，当前目标三字段仍待填写。

目标信息需确认包目录、证据目录所在卷的NTFS属性及各级父目录的链接属性。现有脚本自动检查证据卷、包根和包内部分对象，包所在卷及全部父链属性仍依赖目标端确认。[既有验收说明](../../verification/config-checker/INDEPENDENT_ACCEPTANCE.md) · [脚本路径检查](../../dist/config-checker-329-r2/independent-check.ps1)

## 当前构建与旧包差异

下表按ZIP内清单、构建记录和当前源码库存核对。旧ZIP共14条目，其中13个payload的大小和哈希均匹配清单。当前程序的静态PE为AMD64/PE64，10个直接import DLL和空delay-import表与旧构建相同。完整传递依赖及独立机器启动仍待实测。[旧构建结果](CONTINUATION_329_RESULTS.md) · [当前构建事实](../../target/verification/continuation-pt18-30-facts.json)

| 项目 | 329-r2 | 当前构建 |
| --- | --- | --- |
| exe大小 | 1195520字节 | 1339392字节 |
| exe SHA256 | `4342C4D34A4008F3A1944A3BC2B0D91181B0BA7630F9CB6DDF4B5BECC7333712` | `8760206CAD6594FDAD6118273EAFA448E72F0B5C9B0E46745017BE383679255B` |
| 源码库存 | 86项 | 95项 |
| 库存SHA256 | `D5A2B22EE3800E10EB2B183FC07A41C2F6F28D834B83B12C33A31F40CC54D730` | `0EC013958D70749DABA59BB53C72383C6C5EC04967FE78B2728E04E307142887` |
| 累积回归去重通过 | 602项 | 646项 |
| 交付记录 | 现成329-r2 ZIP及本机演练 | 当前exe、逐案验收及性能证据，新交付包待生成 |

累计变化包括v11 Application工件入口、工件持有生命周期、报告checkpoint修复、输出创建失败出口2、阶段与发布状态对应的错误处理、向下预算/期限控制、可信源位置及工件声明标签。新增实证覆盖规则76案、业务边界23案、特殊路径/参数40案、运行故障和错误业务反例。[工件入口结果](CONTINUATION_364_RESULTS.md) · [报告及规则修复](CONTINUATION_PT15_27_RESULTS.md) · [最新验收](CONTINUATION_PT18_30_RESULTS.md)

旧库存到当前库存有7项哈希变化、9项新增。变化项为共享codec测试、Qi业务main.qi、runner的Cargo.toml及lib/local_io/main/publication_races。新增项为artifact.rs，以及artifact_arguments、artifact_cli、failure_acceptance、config_checker_rules_rejection、config_checker_policy_edges和本轮三份config_checker测试。共享codec测试追加的时点见329结果中的库存说明。

后续更新交付物需要协调下列范围。

| 文件或产物 | 更新内容 |
| --- | --- |
| `verification/config-checker/package-independent.ps1` | 新revision名称、当前收据与库存schema、构建身份读取、包收据字段 |
| `verification/config-checker/independent-check.ps1` | 当前包身份与schema，按交付声明纳入工件、控制参数及报告边界案例 |
| `verification/config-checker/INDEPENDENT_ACCEPTANCE.md` | 当前exe、库存、证据入口、revision及验收范围 |
| `verification/config-checker/README.md` | 当前直接exe命令、工件入口和控制参数 |
| 新revision目录和ZIP | exe、BUILD_INFO.json、SHA256SUMS.json、ZIP校验值、package.json及本revision实际演练收据 |

现打包脚本固定读取329构建schema和库存schema。后续更新需要适配当前`qi-pt18-30-test-run`收据及95项库存，再生成对应的包身份。PT-34仍部分，待当前构建交付物及独立运行引用齐备。[现打包脚本](../../verification/config-checker/package-independent.ps1) · [当前release收据](../../target/verification/continuation-pt18-30-release-verified1.json)

## 5秒性能阈值评估

建议将5秒作为指定代表批次的验收阈值候选。当前三次完整进程耗时为0.2597786、0.2273569、0.2295341秒，平均0.2388899秒，最慢0.2597786秒。最慢样本距5秒有4.7402214秒余量，5秒约为其19.25倍。三次2881字节报告均与黄金逐字一致。[原始性能证据](../../target/verification/continuation-pt18-30-performance.json)

建议采纳的条款如下，正式确认后再登记到SPEC及PT-28。

> 对登记的release构建，在Windows 10.0.26300 x64、32逻辑处理器环境，使用32份各8192字节的指定合成输入和135字节规则，按默认100000000指令、30000ms等profile，在三个全新目录分别启动独立进程。每次端到端耗时均应≤5.000秒，且退出0、报告与2881字节golden逐字一致。计时从进程启动前持续至进程退出及stdout/stderr双EOF，覆盖嵌入源编译、lower/prepare、VM执行、发布和终端输出。记录实际exe及源码库存SHA256、平台与配置。

当前数据来自同一开发机的三个进程。其他机器的适用性能基线需要在目标环境补测。三个样本用于这里的平均值和最大值评估，p95/p99尚无可用测量。采样OS PeakWorkingSet64约8.00～8.05MiB，精确最终峰值仍待相应测量。5秒性能验收值与CLI合作式执行期限各自使用原有口径。PT-28目前仍为部分，正式阈值采纳待确认。

本轮记录包括实际命令、报告、原始输出、文件身份、构建及历史保护核对。[本轮证据索引](../../target/verification/current-build-guide-evidence.json)
