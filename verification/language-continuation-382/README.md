# 需求 382 的语言运行基线

正式需求版本为 382，变更事件为 381。本目录保存新建 Map 测量程序、只读旧 CLI 测量入口及当前真实证据位置。

## 旧 v12 CLI 与 Map

测量使用 `dist/qi-inspection-379/qi.exe`，版本输出为 `qi 0.3.0 (shared lyi VM, latest artifact v12, reads v10/v11/v12)`。该文件 SHA256 为 `1db2578283b82150d6ec43c7191b91599a39a919cfa18ae055ecba77072d1388`，执行前后核对一致。

`map-cases/map-10`、`map-100`、`map-1000` 分别包含同形程序。程序通过 `map_put` 逐条构造 `Map<Int,Int>`，成功时断言长度、首项、末项和不存在键的回退值。默认 profile 为 100000 条 VM 指令、1000 ms deadline、10000000 execution work、10000000 value work 和 64 MiB workspace。其余字符串、调用栈、值节点和复制预算在实际 `result.json` 的 `profile` 中完整登记。

PowerShell 7 执行以下命令，输出目录须不存在。

```powershell
& 'F:\qi语言\verification\language-continuation-382\capture-map-baseline.ps1' `
    -OutputDirectory 'F:\qi语言\target\verification\language-continuation-382-map-v12-new'
```

脚本启动真实旧 CLI 的 `run --bounded --metrics` 和 `build --out`，分别保存完整 stdout、stderr、退出码、进程耗时、源码 SHA256、v12 制品及身份 sidecar。每个制品都核对实际 magic、header 版本、sidecar 版本与 SHA256。程序通过时必须完成正确性断言，资源失败必须携带实际 LYI5021、LYI5023 或 LYI5025 诊断。

## 已执行结果

最终证据位于 `target/verification/language-continuation-382-map-v12-final/result.json`，初始批次 `language-continuation-382-map-v12-first` 同时保留。两个批次 VM 计数和三份制品 SHA256 完全一致。

| 条目数 | 运行结果 | VM 指令 | execution work | value work | 最终批次进程 ms |
| --- | --- | --- | --- | --- | --- |
| 10 | ok，正确性断言完成 | 2134 | 7394 | 11590 | 21.8933 |
| 100 | LYI5021，Instructions 超限 | 100000 | 334169 | 876116 | 36.7837 |
| 1000 | LYI5021，Instructions 超限 | 100000 | 334169 | 876116 | 36.1481 |

三份实际 v12 制品均已成功构建。

| 文件 | SHA256 |
| --- | --- |
| `map-10-v12.lybc` | `be2635e9563c6409236245d2c0bb186beeecbd3c580a960773c5fcdaffbd61d3` |
| `map-100-v12.lybc` | `3007f42d7103783727d49aff3780098873a0d38e6d680f856ef25bc788b8f94b` |
| `map-1000-v12.lybc` | `bf60b8319629c90d0754307ccdc0b3531b73640a5aba532738a315b009fb2f0c` |

制品及对应 `.qi.json` 均在最终证据目录，可供新运行时直接回放原始 v12 程序。重新编译同一源码后可测新 Map 降低策略，报告需同时保留 CLI 与 SDK 的具体 profile、制品版本、源码身份及实际资源结果。

进程耗时包括启动、源码分析和 VM 执行。构建进程单独计时，最终批次 10、100、1000 条分别为 1444.5772、107.0725、43.1476 ms。初始批次的构建和执行样本也在原始报告中。源码行为和 VM 资源计数可逐项对照，机器墙钟样本应按完整进程范围解释。

## SDK 制品测量与新版 CLI

新增例程 `crates/qi_host_sdk/examples/map_profile.rs`。它有界读取真实制品，通过共享 `decode_artifact` 完成解码、schema 校验和 bytecode preparation，再使用新建的 `OperationLimits::default()` 调用 `run_checked_with_lists`。执行入口为制品已验证的 Typed entry。

SDK 默认配置保持原值，当前包括 50000000 条指令、60 秒执行 deadline、100000000 execution work、200000000 value work、256 MiB workspace、10000 个 List 元素，以及 256 MiB List 累计数组请求。默认 stdout 容量为 0，本目录 Map 程序通过断言验证结果。完整实际预算由每次 JSON 中的 `profile` 字段登记。

制品 codec 提供显式 policy 参数。例程采用与 CLI 相同的有限配置，最大文件 32 MiB、100000000 codec work、256 MiB codec workspace，并附加独立的 30 秒解码 deadline。SDK 的默认执行控制在解码成功后创建，解码和执行分别计时。

根构建批次执行以下命令。

```powershell
cargo build --locked -p qi_host_sdk --example map_profile
```

构建产物可直接读取保留的旧制品。

```powershell
& '<实际构建目录>\debug\examples\map_profile.exe' `
    'F:\qi语言\target\verification\language-continuation-382-map-v12-final\map-10-v12.lybc'
```

例程 stdout 输出一份 JSON。成功退出码为 0，读取、解码、profile 或执行失败为 1，用法错误为 2。实际运行失败也保留资源计数。

| JSON 字段 | 内容 |
| --- | --- |
| `measurement_format_version` | 测量报告格式，目前为 1 |
| `requirements_version`、`change_event` | 正式需求 382 与变更事件 381 |
| `artifact_format_version`、`bytecode_version` | 实际制品 header 与解码后的程序版本 |
| `schema` | schema 是否存在、声明数、List 类型数与版本来源 |
| `decoder_policy`、`profile` | 解码控制与 SDK 实际完整执行预算 |
| `stage`、`outcome`、`error` | 阶段、成功或失败结果、错误种类、代码及源码字节 span |
| `usage.codec` | 输入、输出、文本、workspace 和 work |
| `usage.execution` | 指令、work、workspace、各栈峰值和 stdout 字节 |
| `usage.values` | 节点、slot、字符串、引用复制和 work |
| `usage.lists` | 累计数组请求字节和 checkpoint 次数 |
| `elapsed_ms` | read、decode、run 与 total 实测墙钟 |

当前公开 Schema API 没有单独版本字段，因此 `schema.version` 为 null，并通过 `version_source` 明确编码由制品格式版本决定。解码前失败的阶段，其后续运行计数字段为 null。

完整新版测量使用以下 PowerShell 7 命令，参数指向主批次实际构建的两个可执行文件。

```powershell
& 'F:\qi语言\verification\language-continuation-382\capture-map-current.ps1' `
    -QiPath '<实际构建目录>\debug\qi.exe' `
    -MapProfilePath '<实际构建目录>\debug\examples\map_profile.exe' `
    -OutputDirectory 'F:\qi语言\target\verification\language-continuation-382-map-current-new'
```

对每种数据规模，runner 运行新版 CLI 的既有 `run --bounded --metrics` profile，生成并校验真实 v13 或更新格式的制品，再分别以 SDK 默认 profile 执行旧 v12 制品与新版制品。旧 v12 回放可观察相同 bytecode 的新运行时行为，重新编译同一源码可观察新降低策略。三种输入的源码 SHA256 必须与旧基线一致。

每个测量进程保留原始 stdout、stderr、退出码和墙钟，聚合结果保留完整报告及新旧制品和可执行文件的 SHA256。输出目录须新建，SDK 进程外层有 120 秒超时。10 条需完成全部正确性断言，100 与 1000 条记录实际成功或资源失败结果。

## 新版正式采样结果

根构建批次已于2026-11-14实际运行完整 runner，结果为 `passed`，原始报告为 [language-continuation-382-map-current-first/result.json](../../target/verification/language-continuation-382-map-current-first/result.json)。下表直接采用报告中的 `current_cli`、`sdk_old_artifact` 与 `sdk_current_artifact`，三个规模均使用与旧基线相同的源码。采集流程允许记录真实资源拒绝，表中的旧制品1000条失败保持原结果。

### CLI：既有100000指令 / 1000 ms预算

新版继续使用 `run --bounded --metrics`，报告的 `cli_profile` 与旧基线完整一致，包括100000条指令、1000 ms期限、10000000 execution work、10000000 value work和64 MiB workspace。10、100、1000条均完成全部正确性断言。旧CLI对应结果已在前表保留，其中100与1000条达到指令预算。

| 条目数 | 新CLI结果 | VM指令 | execution work | value work | 整个进程 ms |
| --- | --- | --- | --- | --- | --- |
| 10 | ok | 499 | 1939 | 3003 | 22.6996 |
| 100 | ok | 4189 | 16249 | 52773 | 22.7457 |
| 1000 | ok | 41089 | 159349 | 3226404 | 76.7711 |

### SDK：原值OperationLimits::default()

以下六次执行采用相同SDK默认配置：50000000条指令、60秒执行期限、100000000 execution work、200000000 value work、20000000引用复制、256 MiB workspace、10000个List元素和256 MiB累计数组请求。解码另有30秒控制；profile中的实际剩余期限在每次执行前采集，其他字段逐项一致。CLI与SDK的预算不同，结果分别解释。

| 条目数 | 制品格式 | SDK结果 | VM指令 | execution work | value work | 执行阶段 ms |
| --- | --- | --- | --- | --- | --- | --- |
| 10 | 旧v12 | ok | 2134 | 7394 | 11590 | 1.9136 |
| 10 | 新v13 | ok | 499 | 1939 | 3003 | 0.5929 |
| 100 | 旧v12 | ok | 133129 | 444569 | 1215466 | 105.9999 |
| 100 | 新v13 | ok | 4189 | 16249 | 52846 | 3.8762 |
| 1000 | 旧v12 | LYI5025，ReferenceCopies | 2895523 | 9624981 | 71001293 | 2673.5990 |
| 1000 | 新v13 | ok | 41089 | 159349 | 3238128 | 56.2545 |

SDK旧v12的1000条真实错误种类为 `Value { error: LimitExceeded { kind: ReferenceCopies } }`，退出码1。失败时已登记19999805次引用复制、147978088字节List累计数组请求；新v13完成相同源码断言，登记520532次引用复制、4004000字节累计数组请求。完整节点、slot、workspace、栈峰值和checkpoint数据保存在各份报告中。

表中SDK耗时为 `elapsed_ms.run`，不含解码与进程启动。10、100、1000条的旧v12整个进程分别为152.7288、126.4316、2695.1041 ms，新v13分别为21.8199、24.2831、79.7893 ms。解码、读取及total分别保存在JSON。当前执行器来自 `debug` 构建目录，墙钟为单次样本；这些数据用于记录本次输入的实际成本与预算结果，不能据此推算发布版吞吐或其他Map键类型的复杂度。

### 采样身份核对

独立复核已重新计算3份源码、6份制品、旧CLI、新CLI、SDK例程执行器与例程源码的SHA256，均与保存报告一致。三个源码哈希及三份旧v12制品哈希与旧基线一致；六份sidecar中的实际制品版本、制品哈希、嵌入源码文本/哈希和manifest文本/哈希也与磁盘一致。9份执行JSON与保存的原始stdout逐项一致。旧基线报告当前SHA256为 `501d7c2cafc8c64dba9d7f1778b69ddcac5c176695e826c655c5439c04c011f5`。

| 本批次执行器 | SHA256 |
| --- | --- |
| 新CLI `qi.exe` | `7e7086d745fcca2918a6e7e0d28935751cee6f3391217afb4732b592ff17b209` |
| SDK `map_profile.exe` | `749ce459b17f57b5cf598537973a26afdac6e9eb35917fca464c84ff8005eff5` |
| SDK例程源码 | `b8b4962d6f7a774300e9a9f4cc5980663842d84e6eb20641399da00edce9d4cc` |

| 新制品 | 格式 | SHA256 |
| --- | --- | --- |
| `map-10-current.lybc` | 13 | `4fbcaf34d05dca34b80a4e7f783055cee91cc94b44e9976536f48ed76875b38e` |
| `map-100-current.lybc` | 13 | `3522198a1ee41b413d74cecbde8641903bdad6f3469f7b193ca87cdccbd35f8e` |
| `map-1000-current.lybc` | 13 | `810ad02a87efd210c51c7fe78a4fbc20b6c9f4bcf3c27f590c559ea71fcdfcde` |

## 函数值 CLI 回归

新增 `crates/qi_cli/tests/function_values_cli.rs`，共有14项真实子进程测试，包括 `fun(Int)->Int`、函数返回与传参、struct/enum/List/Map 存取、高阶 compose、按值捕获、函数绑定重赋、callee 与参数求值顺序、Unit callback、指定错误诊断和实际 v13 制品在项目外运行。追加入口覆盖标准库普通函数引用、相邻path依赖返回closure的普通 `qi run`、`qi test` 替换入口后保留函数类型helper，以及普通 `qi run` 对函数值的受检执行选择。

该测试文件通过独立 `rustfmt --check`。根验收批次已实际运行全部14项，结果14 passed、0 failed，测试执行0.45秒，原始日志为 [continuation-382-function-cli-first.log](../../target/verification/continuation-382-function-cli-first.log)。SDK Map采样状态仍按上一节登记，函数值回归结果不替代性能测量。
