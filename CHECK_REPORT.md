# 奇语言 Qi 3.2.1-native 修复与实测

> **版本说明（历史快照）**：本文件保留 `3.2.1-native`（2026-12-17）原始实测记录（当时 `qic_v2.lybc` 为 `961,512 B`、`C3D7EBEBF897AA59...`）。截至当前 **Qi v3.3 无声 CV3 协作包（`prosody_intent` + `qi.manifest/1` `missing_value`/`min`/`max` + `pcc-bench --export-table`）**（`3.2.3-native` 引擎 + 锁定 Jin `0.55.2-self-dev / v51.2`；已实测 Jin `0.58.0-self-dev / v54.0` 触发 `qi_runtime_jin_v2.lyi:122` `D_UNSAFE_REQUIRED` 与上游 `stdlib\jin_qi_v16_json_net.lyi:1507` `D_TABLE_LIMIT: token`，暂维持 `0.55.2` 锁定；新增第 17 外库 [prosody_intent](libraries/qi_ext/prosody_intent/)（`语韵意图裁决48` / `参考音兼容裁决48` 双 48B 零拷贝契约、`26/26` 回放 + `.qicart v3` + 2/2 `DLUT1` `388M/456M RPS` + `policy-report --strict`）、`qi.manifest/1` 顶层 `"missing_value":0` 及 `i8/u8/i16/u16/i32/u32` 字段 `"min"`/`"max"`、`pcc-bench --export-table <out.tsv>`（导出 73 行边界/伪随机三路对账 TSV + 首错 `inputs=[...]` 诊断）；含此前第 16 外库 [rel_query_guard](libraries/qi_ext/rel_query_guard/)、[gen_stop_guard.qi](libraries/qi_ext/code_lint/src/gen_stop_guard.qi)、`QI4803` 常量四则与 `if/else` 双分支静态证明、真实只读 `1.40 GiB` `parquet_v45_30day.jqcr` `jqc1 verify` **`240.7 MB/s`**、`qi_std.qlib` `954,465 B`、WSL2 Ubuntu 6.6 `72/72` 导出；全量 **`23/23` 门禁 + `177/177` 正确性检查**），`qic_v2.lybc` 为 **`1,134,934 B`**（`C2 == C3` SHA-256 `72C7D5C1852D359774AB3A5DCD3DEFC5D53330CC51C3EFE83A50AFEBFD6B7149`），锁定工具链摘要见 [toolchain.lock.json](native_bootstrap/toolchain.lock.json)。

2026-12-17 · 基于本地 3.2.0-native（49eca91）· Windows x64 · AMD Ryzen 9 9955HX

**Qi 有独立的语言语义、字节码和用 Qi 写成的自举编译器。** 这次把 Rust、Cargo、Python 从 PATH 移除，从无旧输出的源码副本完成原生构建。启动种子来自仓库的 AOT 源码。重建本机程序依赖 PowerShell 7、Jin 0.53.0-self-dev 编译器及其标准库。CLI、VM、JIT 和部分中文处理仍由 Jin 实现。[工具链锁文件](native_bootstrap/toolchain.lock.json) 覆盖编译器、标准库包和 30 个源码模块。打好的 Windows 包在 PATH 里也没有 Jin 的环境中可以编译和运行 Qi。Python SDK 和独立计时程序只用于宿主接入或验证。当前机器的同级 Jin 在测试期间曾多次原地更新，版本号不变。本地保留了本次核验通过的构建缓存 `target/jin-0.53.0-self-dev-88D99CD4F16C`，未把 Jin 编译器放入 Git 或交付包。

## 重新自举和验收

- 自举产物为 961,512 字节，C2 与 C3 逐字节一致，SHA-256 为 `C3D7EBEBF897AA59EF449912B2020C6A926AFE65D7BB3E2CBAC3B487FEC04ACE`。脚本还检查了合并源码和重新生成的 AOT 源码。CLI 会给源码补一个换行，C2 和 C3 使用相同的原始输入。
- 14/14 组[原生验收](native_bootstrap/verify_zero_rust_v20.ps1)通过。其中包括标准库 32 个、10 个扩展包合计 15 个测试，7 组回放共 204 行，原生 SDK 退出时存活句柄数为 0。每组都校验预期数量。8 个核心 PE 文件的导入表只列出 kernel32.dll 和 shell32.dll。
- [专项检查](native_bootstrap/verify_correctness.ps1) 119 项通过，含单线程与四线程、两条编译路径和有意改错的反例。解压后再次校验清单，中文程序输出“免运费，应付金额为105元”，四线程 AI 策略回放 26/26。源码目录和解压包的 [Python 调用测试](sdk/python/test_native.py) 均通过。
- 本地包为 `qi-enterprise-3.2.1-native-windows-x64.zip`，SHA-256 为 `ec0cb418d29091f48a0af6e7f017daf7e05d4250170b0ac628a36a4f96f47e8e`。未发布、未运行远程 CI。流水线使用 `JIN_TOOLCHAIN_URL` 取得已授权的工具链，仍需在远端配置。未证明跨平台、无 AVX-512 机器、其他宿主 SDK 或长期生产负载的表现。

## 已修复的问题

| 范围 | 修改与验证 |
|---|---|
| 类型 | [编译器](native_bootstrap/qi_compiler/src/03_compiler_core.qi) 在接口装箱后检查实际类型。返回、声明、重新赋值、结构体、参数、运算、列表和分支的不匹配在编译阶段报告 `QI4102`。中英文负例通过 AOT 与 VM 编译路径复核。 |
| 回放 | [共用比较器](native_bootstrap/jin_runtime/qi_replay.lyi) 严格解析 JSONL 并递归核对类型、字段和数组顺序。逐个改错 6 个字段，每次均拒绝全部 26 行。错误给出行号、可用的样例 ID 和嵌套路径。空集、损坏行、重复键以及缺失预期值会失败。仅执行须显式使用 `--execute-only`。 |
| 性能 | 重复输入复用解码数据，每行仍执行策略并核对输出。未转义字符串直接写入二进制缓冲区。Windows 并行读取直接写入工作线程可访问的共享内存，完成后释放。策略表的列缓冲区按 64 字节对齐。汉字扫描将 4 个字符的命中位同时累加，并用逐字参考实现复核。 |
| 编译运行 | 禁止静默接受未知产物版本，CLI 和 runner 的 v16/v17 产物头均复核。测试目录没有入口或没有文件会失败。中文示例用断言判断成败。指令超限时丢弃半成品输出。`bench` 不再把失败轮次当成功，`pcc-bench` 区分每批项数和重复轮数，报告总时间与分母。 |
| 构建和接入 | [构建脚本](native_bootstrap/build-native.ps1)、[原生 CI](.github/workflows/qi-native.yml) 和[打包脚本](scripts/package-native.ps1) 替换旧构建入口。旧 Rust 工作流归档。Python 默认查找本版本原生 DLL，验证编译、调用、取消、错误、产物与释放。旧版签名和多文件等专用接口仍需匹配的旧库。 |
| 中文编程 | [中文购物示例](examples/中文购物.qi) 可以直接运行。[中文句式](native_bootstrap/qi_compiler/src/02c_chinese_sentences.qi) 支持声明、更新、算术、条件、输出和断言。能区分“达到”和“超过”，保留引号中的原文。用法与限制见[快速入门](docs/QUICKSTART.md)。含义不确定会提示 `QI4802`，尚不支持任意口语或自动推断业务规则。 |

当前回放上限为单行 65,535 字节，编码后请求 32 KiB，预期与响应各约 16 KiB。身份信息仅在解析成功且 ID 为字符串时显示。常规返回整数不会决定进程状态，需要判断测试成败时使用断言。

## 微秒、纳秒与皮秒实测

外部 [Stopwatch 计时程序](scripts/QiTiming.cs) 直接调用原生 DLL，检查返回码、输出和批大小。硬件计时器频率 10 MHz，每个计时刻度 100 纳秒。每组预热后测 11 轮，表中取每轮均值的中位数。JIT、VM、预编码扫描和策略表的内部时间来自 CLI 热循环，另用外部计时器实测 DLL 调用和 CLI 全进程。每次计时包含许多循环，单个皮秒无法用该时钟直接读出。全部测量均为本机结果，不能推导线上延迟分位数。

| 场景 | 一次操作或一批的中位耗时 | 计时范围 |
|---|---:|---|
| [运费函数](native_bootstrap/bench/latency.qi) 内部 JIT | 22.2 纳秒/次 | 200 万次循环，固定输入，排除编译和绑定 |
| 同一函数内部 VM | 63.6 纳秒/次 | 20 万次循环，固定输入 |
| 宿主调用已绑定函数 | 169.4 纳秒/次 | 外部计时，50 万次，逐次换输入并检查返回值 |
| 同一函数批量调用 | 1.92 微秒/批 | 1,024 条预打包整数，平均 1.87 纳秒/条 |
| 拼音扫描 | 14.80 微秒/轮 | 65,536 个预编码汉字，含 DLL 输入复制，约 226 皮秒/字 |
| 拼音或五笔扫描 | 39.16 微秒/轮 | 同样长度，约 597 皮秒/字。每轮检查命中数 |
| 中文意图 | 31.71 微秒/次 | DLL 解析“查一下银行余额”，含语义修正。内部 6 句基准的解析和决策为 24.98 微秒/句，其中仅决策部分约 18 纳秒/句 |
| 任务状态策略表 | 12.11 微秒/批 | 8,192 项，AVX-512 热循环，约 1.48 纳秒/项。覆盖 73 行三引擎对照 |
| 新进程直接运行源码 | 10.52 毫秒/次 | 含启动、读取、无缓存编译、执行与退出 |
| 新进程运行字节码 | 12.47 毫秒/次 | 含启动、加载、执行与退出。该极小样例中启动成本和调度波动很明显 |

内部汉字基准分别报 180 和 467 皮秒/字。它连续扫描同一段由 16 字短语重复组成的数据 200 轮，不含首次读词库、编码或宿主复制。同一字节序列的外部测量包含复制。两者都只能用于说明密集批量扫描吞吐。批量数据就绪前的等待也未计入。

[Python 宿主实测](sdk/python/bench_native.py) 使用 9 轮中位数，已绑定相同的运费函数。单条 POD 调用含结果检查约 1.85 微秒，1,024 条预打包整数一次调用约 4.19 微秒，折合 4.09 纳秒/条。策略表用另一条公开 DLL 接口，每次都提取策略、生成机器码、复制列并释放。它实测 1 条约 28.9 微秒，8,192 条约 66.1 微秒。覆盖了 1、7、8、9、73、8,192 行并逐列核对结果。实际服务应把绑定及可复用的机器码保留在请求循环外。

## 新旧版本对照

回放使用旧版编译出的同一份策略字节码。每次处理 26,000 行，两个版本交替运行，预热一次后各测 11 次。外部计时从进程启动到退出，含文件读取，每轮严格断言通过 26,000 行。相同规则下旧版只核对 allow，新版核对全部字段。计时进程限定在同一组逻辑处理器上。

| 回放输入 | 并行数 | 3.2.0 行/秒 | 3.2.1 行/秒 | 变化 |
|---|---:|---:|---:|---:|
| 原始 26 例重复 | 1 | 42,805 | 45,316 | +5.9% |
| 原始 26 例重复 | 4 | 99,836 | 100,893 | +1.1% |
| 每行用不同样例 ID | 1 | 42,080 | 43,938 | +4.4% |
| 每行用不同样例 ID | 4 | 97,811 | 102,395 | +4.7% |
| 每行用不同 SQL | 1 | 33,991 | 34,998 | +3.0% |
| 每行用不同 SQL | 4 | 50,181 | 46,617 | −7.1% |
| 不同 SQL 单独复测 31 轮 | 4 | 88,132 | 88,404 | +0.3% |

策略表 transition_task_state 的同轮对照为每秒 5.17 亿项和 5.94 亿项，提升 14.9%。另以同一份字节码固定单个逻辑处理器、三个版本轮换测 15 轮，原版、对齐前、对齐后分别为每秒 5.46 亿、5.66 亿、6.55 亿项。它是批量吞吐，不代表每秒可处理相同数量的独立用户请求。

不同 SQL 的单独复测逐行核对过输入。两次结果显示调度和系统负载会影响计时。不能据此保证每一种负载、每一次请求都不退化。另一组独立 DLL 对照在两个逻辑处理器上分别测量，拼音扫描总耗时降低 7.9% 和 18.2%，双条件扫描降低 27.1% 和 33.2%。首次测量的单次调用、批调用和意图解析中位耗时分别增加 4.8%、3.6%、4.5%，换核后变化为 −30.4%、−4.1%、−4.9%。这些波动不宜解读成稳定的改进。原版 CLI 的 SHA-256 为 `5DF0A8F17A0623CB19A86F33499F314A3E89AD4F6EDA2602A066F4C08A205314`。

## 如何选择快路径

- 目标在 1 微秒以内时，把固定布局的数值规则提前编译、绑定，常驻进程中复用句柄和缓冲区。单条请求用 POD。已有大量输入且可接受等待时用批处理。
- 中文指令先完成分词、纠错和语义检查。业务中已确定的结构化输入可以直接传给决策函数，省掉反复解析。涉及权限和金额的决定仍需根据当前状态重新计算。
- 统计扫描的皮秒口径只适用于预编码、连续内存的每字平均耗时。需要更低的端到端延迟时，先测读取、解析、业务规则和通信各自耗时。不要用吞吐倒数承诺一次用户请求的时延。

## 复跑

以下从仓库根目录运行。`$env:QI_BASELINE` 指向保留的原版 CLI，其 DLL 和编译器产物需与它同目录。最后两条命令是可选的 Python 宿主测试。

```powershell
./native_bootstrap/build-native.ps1 -Verify
./scripts/package-native.ps1
./scripts/measure-latency.ps1 -Samples 11 | ConvertTo-Json -Depth 8
./scripts/compare-native.ps1 -Baseline $env:QI_BASELINE -Samples 11
python -B sdk/python/test_native.py
python -B sdk/python/bench_native.py
```

[原始计时与验收记录](verification/releases/qi_v321_native/) 保留了每轮采样，包括慢样本。最终包与 `latency.json` 对应的 CLI 和 DLL 哈希一致。

| 记录 | 读法 |
|---|---|
| `verification.txt` | 自举和验收输出，本地路径已缩写 |
| `latency.json`、`pyship.json` | 逐次样本、外部宿主与 CLI 计时。前者固定在逻辑处理器 24，后者由系统调度 |
| `compare.json`、`distinct31.json` | 11 轮对照和 31 轮单独复测，亲和性掩码 0x55000000。0 代表旧版，1 代表新版 |
| `host-pairs.json`、`host-repeat.json` | 同份字节码，分别固定在逻辑处理器 18 和 30，每块 5 轮，版本顺序 0110 和 01101001 |
| `jitpair.json` | 固定逻辑处理器 24，0 为旧版，1 为对齐前，2 为开启对齐的实验构建。正式包保留对齐，同时修复并行回放的共享内存生命周期 |

下方为修复前的原始检查，版本号、行号和结论仅对应当时的快照。

<details>
<summary>展开 3.2.0-native 修复前的检查报告</summary>

# 奇语言 Qi v3.2.0-native 项目检查

2026-12-17 · 本地 `master` / `49eca91` · Windows x64 · Ryzen 9 9955HX（16 核 32 线程）

## 结论

**适合在有回退手段的内部项目中试用，尤其适合中文规则编写、批量决策和离线回放。** 自举编译、双语语法、原生运行时和宿主调用都能实际工作。现阶段不建议让 Qi 独立承担不可逆操作的最终裁决。编译器能让类型错误静默产生错误结果，且回放工具会漏掉多字段差异。优先修这两项，再解决外部开发者构建和 SDK 接入。

## 实测依据

| 检查 | 结果 | 能证明什么 |
|---|---|---|
| 本机原有产物 | 官方脚本 14/14，SDK 检查结束时 `live_handles=0`，v3 卡带负载改动被拒绝 | 本机受测链路可用。第 6 组直接测 DLL，第 12 组的裸机部分是生成源码并检查禁用符号 |
| 从源码手动重建 | 校验 `git archive HEAD` 的 796 个文件，另用本机 Jin 构建 CLI、运行时、编译器 AOT 等组件，设 `QI_NO_CACHE=1` 后 14/14 | 可在已有 Jin 工具链的 Windows 环境重建。原工作区仍在同一台机器上，未证明完全隔离安装 |
| 编译器自举 | 从原始 `qic_v2.qi` 连续自编译两轮，每轮 928,489 字节，与原有种子 SHA-256 相同。新构建的 runner 也得到同一结果 | 同一输入下自举稳定。五个分片用 LF 连接与合并源码逐字节相同 |
| 测试执行 | 关闭缓存，按文件逐个运行，标准库 32/32、10 个扩展包合计 15/15 | 排除了这 47 个文件仅因缺少入口而被目录统计为通过的可能 |
| AI 策略样例 | 临时将 26 条输入写成直接调用 `check_tool_call` 的 Qi 程序，逐项比较 6 个字段，156 项一致。故意改错首条规则编号后，能报告差异 | 这批样例的策略返回值正确。此检查独立于 JSONL 比较器，未覆盖任意输入或所有宿主 |
| 英文与中文 | 两种语法均可编译。错误实参能报 `QI4102`，未知变量被拒绝，短路求值样例通过 | 已有部分静态检查，但存在下述缺口 |

### 性能如何理解

用现有 v3.2 CLI 把 `policies/ai_agent_security_pack.qi` 预编译成 103,873 字节的 v17 产物。把仓库的 26 条样例按相同顺序重复 1,000 次，单次命令处理 26,000 行。每组预热 1 次，测 5 次。用外部计时器覆盖进程启动、文件读取、JSONL 解析、执行和退出，不含编译或网络。

| 并发参数 | 墙钟中位数 | 实测吞吐中位数 | CLI 自报执行阶段中位数 |
|---|---:|---:|---:|
| `--jobs 1` | 591.9 ms | 43,925 行/秒 | 45,171 行/秒 |
| `--jobs 4` | 232.4 ms | 111,859 行/秒 | 119,359 行/秒 |

这里的四线程吞吐约为单线程的 2.55 倍。样本重复、工作集小，且对象比较有漏检，不能据此预测线上请求延迟或完整六字段校验后的吞吐。另一次官方测试中，`transition_task_state` 在 AVX-512 批处理下达到约 5.5 亿项/秒。该数字是同一批内存数据的算子吞吐，不能用作服务每秒请求数。

## 按影响排序的问题

### P0 · 类型声明与实际值可以不一致，运行时仍成功退出

最小样例如下。

```qi
pub fun score() -> Int { return "hello" }
pub fun main() { print(score() + 1) }
```

`check --no-cache --json` 输出 `ok=true`，`build` 成功。原 CLI 的 `run` 和 `run-artifact` 都以 0 退出，标准输出为十六进制 `00 68 65 6C 6C`。重建 CLI 的 `run` 结果相同。把返回值改为整数 8 后正确输出 9。中文的 `-> 整数 { 返回 "文本" }` 也通过检查。显式初始化 `let x: Int = "hello"` 和先赋整数再赋文本都能成功打印文本。

**根因与修改**　[编译器核心](native_bootstrap/qi_compiler/src/03_compiler_core.qi) 第 607–628、5773、5917、5978 行附近。`coerce_to_expected` 负责接口装箱，不匹配时可以原样返回。声明、赋值、返回路径缺少装箱后的兼容性检查。统一在发射指令前校验，保留合法接口装箱。同步更新合并源码、自举字节码与 AOT，避免只修一份。

**验收**　错误样例在中英文、AOT 和 VM 编译路径均须令 `check`、`build` 失败，指出期望类型、实际类型和位置。合法样例、接口与泛型测试、自举不动点继续通过。

### P0 · 黄金回放能放过整批错误字段或空数据

以 [官方 26 条样例](policies/golden_ai_agent_security_pack.jsonl) 为基准，仅改临时副本。单线程和四线程结果一致。

| 对照操作 | 输出 | 退出码 |
|---|---|---:|
| 全部改错 `risk_level`、`rule_id`、`reason`、`policy_version`、`computed_total_usd`，保留 `allow` | 26 通过，0 失败 | 0 |
| 仅反转全部 `allow` | 0 通过，26 失败 | 1 |
| 仅一行非 JSON 文本，另测单线程和双线程 | `ok=true, rows=0` | 0 |

**根因与修改**　[CLI](native_bootstrap/jin_runtime/qi_native_cli_v2.lyi) 第 1735、1758–1775、1849–1919 行与 [并行运行时](native_bootstrap/jin_runtime/qi_runtime_jin_v2.lyi) 第 4235、4262、4357–4434 行。对象预期只提取 `allow`，没有逐字段核对。非对象行可能直接跳过。建议两条路径共用按名称、类型、值递归比对的实现。需要只比一个字段时显式指定。没有预期值的性能数据集可以单设执行模式。

**验收**　任一预期字段改错都要报行号、样例 ID 和字段路径。严格模式拒绝坏行、零有效行和缺失预期。门禁同时断言退出码、预期总数、实际执行数、失败数。

### P1 · 外部构建和发布流程仍依赖已移除的旧工程

在重建前的源码副本中，[README 第七节](README.md) 指定的 `python scripts/bootstrap-source-build.py` 退出 2，文件缺失。默认 [CI 准备脚本](scripts/ci-prepare-shared.ps1) 退出 1，结果文件报告缺 `_ci/shared-source`。根目录没有 `Cargo.toml`，[发布工作流](.github/workflows/qi-release.yml) 第 62–87 行仍调用 Cargo 和缺失的打包脚本。[原生验收脚本](native_bootstrap/verify_zero_rust_v20.ps1) 第 39 行直接调用未随源码提供的 `qi_verify_native.exe`，自身不构建。

用本机 Jin 手动构建后能跑通。[CLI](native_bootstrap/jin_runtime/qi_native_cli_v2.lyi) 第 368、388、792、2487、5893、5902 行附近仍会回退到开发机绝对路径。README 首页写 v2.7、快速入门写 v1.9、`--help` 写 2.7.1、`--version` 写 3.2.0。

**建议**　锁定 Jin 编译器和标准库版本、摘要与获取位置，提供一个从空输出目录开始的构建入口。CI 用无开发机目录、无旧缓存的 Windows 环境执行构建、测试、打包和安装后试跑。历史 Rust 文档和工作流标明适用标签。帮助文本与发布版本共用一个版本源。

### P1 · 仓库里的 Python SDK 不能直接连接新版 DLL

[Python SDK](sdk/python/README.md) 标注 v1.9，默认在本机找到 `target/debug/qi_runtime_capi.dll`。干净副本里 `QiRuntime()` 找不到旧库。将 `QiRuntime(lib_path)` 明确指向原有或重建的 `qi_runtime_jin.dll`，均在 [client.py 第 123 行](sdk/python/qi_runtime/client.py) 报 `AttributeError: function 'qi_runtime_invoke' not found`。第 6 组门禁使用原生接口，不能证明 Python 绑定可用。

**建议**　明确 v1.9 与 v3.2 的 SDK 支持矩阵。先适配一个完整的 Python 调用链，显式验证 DLL 路径、ABI、编译、调用、异常和释放，禁止验收时静默加载旧调试库。其他语言绑定需分别验证。

### P1 · 测试统计和中文示例存在漏报

- 只有 `pub fun sanity() { assert(false) }` 的文件，按目录测试得到 `passed=1 failed=0`，按单文件测试退出 5，提示找不到 `main`。空目录也以 0 退出。见 [CLI](native_bootstrap/jin_runtime/qi_native_cli_v2.lyi) 第 2263–2273、2435–2445 行和 [并行运行时](native_bootstrap/jin_runtime/qi_runtime_jin_v2.lyi) 第 4638–4651 行。将仅编译、执行、跳过分开计数，严格模式要求至少执行一个入口。
- `公开 函数 主函数() -> 整数 { 返回 1 }` 的 `run`、`test` 退出码均为 0。即使语言规定退出码只反映 VM 状态，[第 9 组检查](native_bootstrap/verify_zero_rust_v20.ps1) 第 125–130 行也无法用 `返回 1` 表示断言失败。改用 `断言(甲 == 42)`，并验证故意改错时门禁会失败。

### P1 · 受限执行失败时仍会输出部分结果

在循环前打印 `hello`，循环后打印 `ok`。正常执行得到 `hellook`。设 `--max-instructions 15` 后进程退出 14，标准错误为 `ERR_VM rc=4 insts=16`，标准输出仍有 `hello`。在自动化管道中，只消费标准输出的下游可能误用半成品。

[CLI](native_bootstrap/jin_runtime/qi_native_cli_v2.lyi) 第 2019–2030、2086–2105 行先输出再检查返回码。源码运行路径还会对所有 `rc=4` 重新分配更大工作区并重跑，指令预算耗尽也返回这个码。建议区分内存不足和预算耗尽，受限模式仅在成功后提交输出。调用方在此之前必须同时检查退出码。此处实测仅涉及 CLI。

### P2 · 构建参数和性能口径需要校正

- `build --artifact-version 16` 和 `17` 产物头正确。传 `18` 或 `abc` 也退出 0，日志原样报告该版本，文件与 v17 完全一致。[CLI](native_bootstrap/jin_runtime/qi_native_cli_v2.lyi) 第 6871、6956 行及 [编译入口](native_bootstrap/qi_compiler/src/04_emit_and_tools.qi) 第 1078–1087 行应拒绝未知版本并核对产物头。另测 `qi_bootstrap_runner compile ... 16 1` 仍产出 v17。
- [门禁脚本](native_bootstrap/verify_zero_rust_v20.ps1) 第 184、209、244 行给 `pcc-bench` 传 `--iters 100000`。该命令只解析 `--items`，默认每批 8,192 项，SIMD 轮数固定 2,000，标量轮数固定 200。见 [CLI](native_bootstrap/jin_runtime/qi_native_cli_v2.lyi) 第 5649–5699、7338–7363 行。分开定义批大小和重复轮数，打印实参并拒绝未知参数。

## 复现记录与边界

在项目根目录，使用本机编译产物可复跑下列检查。输出写入独立临时目录。

```powershell
$q = (Resolve-Path native_bootstrap/out/qi-native.exe).Path
$d = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1
'pub fun score() -> Int { return "hello" } pub fun main() { print(score() + 1) }' |
    Set-Content "$d/type.qi" -Encoding utf8NoBOM
& $q check --no-cache --json "$d/type.qi"
& $q run --no-cache "$d/type.qi"
Get-Content policies/golden_ai_agent_security_pack.jsonl |
    ForEach-Object { $_ -replace '"rule_id":"[^"]+"', '"rule_id":"WRONG"' } |
    Set-Content "$d/changed.jsonl" -Encoding utf8NoBOM
& $q replay --source policies/ai_agent_security_pack.qi --dataset "$d/changed.jsonl" --jobs 1 --json
```

**本次手动重建顺序**　在同级 Jin 仓库调用 `bin/lyi.exe`，版本为 `0.53.0-self-dev`，参数 `--opt=2`，输入输出用绝对路径。用 `build` 将 `qi_native_cli_v2.lyi` 构建为 `qi-native.exe`，用 `library` 将已跟踪的 `qic_v2_native_aot.lyi` 构建为 `qic_v2_aot.dll`。回到 Qi 副本用新 CLI 的 `build --no-cache` 编译合并源码到 `out/qic_v2.lybc`。再用 Jin 构建运行时、验证器与辅助程序。

| Jin 命令 | 源码（相对 `native_bootstrap/`） | 产物（位于 `native_bootstrap/out/`） |
|---|---|---|
| `library` | `jin_runtime/qi_runtime_jin_v2.lyi` | `qi_runtime_jin.dll` |
| `build` | `jin_runtime/qi_lybc_aot_to_jin.lyi` | `qi_lybc_aot_to_jin.exe` |
| `build` | `bench/qi_verify_native.lyi`、`bench/bench_capi_head2head.lyi` | 同名 .exe |
| `library` | `bench/qi_harness_workers.lyi` | `qi_harness_workers.dll` |
| `build` | `../libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.lyi` | `qi_build_hanzi5.exe` |
| `build --arena-cap-mb 4096` | `jin_runtime/qi_bootstrap_runner.lyi` | `qi_bootstrap_runner.exe` |

**自举口径**　`qi_bootstrap_runner compile <seed> <原始合并源码> <新产物> 17 1` 连续两轮 SHA-256 均为 `B9BFBABC304E3EB16E46D6883E85A9888B11446F543A8D7106B99382ACE2D258`。CLI 打包源码会多补一个 LF，所得字节码仅偏移 176 不同，源长度从 451338 变为 451339。给 runner 输入补同一 LF 即得到与 CLI 相同的哈希。两条路径比较时需固定输入字节。本机新旧 CLI 和运行库二进制哈希不同，未证明跨工具链逐字节复现。

**范围**　本次从命令行和本地 SDK 检查编译前端、VM、原生库的调用及返回，网络与浏览器不在这条调用链中。未运行远程 CI、公开安装包、其他平台、网页、真机裸机或长期生产负载。未改动实现、测试数据或工作流。

</details>
