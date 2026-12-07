# Qi、Go 与 C# 同业务性能和开发成本测量方案

2026-11-17，Asia/Shanghai。本文件状态为设计完成、测量待执行。目标是用同一巡检业务回答调用、启动、持久化和规则维护的具体问题，并使每个数字能追溯到输入、程序、环境和原始样本。本轮产物为本方案。

## 1. 已有依据与本次测量基线

| 依据 | 已确认内容 | 后续用途 |
| --- | --- | --- |
| 共同夹具 | 原 manifest 含 74 个快照、4 组共 25 个操作步，2026-11-17 只读核对 SHA256 为 `e33031e14a0fba8d9a51339511bf5a7f72c180717ce07667d12a1eaf163abd77` | 用原静态 expected 建立正确性门槛 |
| Qi 产品夹具 | `product_fixtures.rs` 通过实际 Engine、Qi 源码及产品 codec 执行相同快照和操作 | 复用业务入口与错误映射，提取未来测量适配器的调用方式 |
| 385 Go/C# | 各 3 轮，每轮 74 快照、25 操作与 4 个 SQLite 专项，合计 618 检查及 6 次新进程重开，历史人工工时为空 | 复用独立业务与存储实现，逐项读取历史收据 |
| 388 比较 | 整理了同业务范围、各实现与平台职责，未取得跨语言完整性能或人工成本结论 | 沿用范围说明与证据关联 |
| 431 最终代码 | 历史交付结果登记提交 `e94b7117b38e285d9eaa02c4ae74df92f1411734`、499 项源码摘要 `ebf7f1e609e5506f8a72f24e85b60ece85c4bbc8a2c3a29ec75cc909fbeb85b5`，核心 401 通过、0 失败、10 忽略 | 作为已有产品能力与身份依据，各平台验收继续关联原收据 |
| 当前工作副本 | 设计时只读获取的 HEAD 为 `c3ac8b1ab0dcd1cafcbd7fc0cd245c3bf599813f` | 真正执行时重新登记具体提交、工作树差异和文件摘要，明确与 431 发布身份的关系 |

历史 Go/C# 的 `fixtures` 内部计时包含文件读取、JSON、业务和结果对照。`sqlite-fixtures` 还包含存储、重开和故意持锁等待。现有 C# CLI 提供 `fixtures`、`sqlite-fixtures`、`sqlite-inspect`，Go 另有 `validate`、`apply`。三语言长驻纯调用、按请求端到端分段、统一 CPU/内存采样仍需后续实现测量适配器。已有时间只按原范围引用。[共用夹具](../verification/inspection-records/fixtures/manifest.json) · [Qi 产品夹具](../crates/qi_inspection_core/tests/product_fixtures.rs) · [Go/C# 说明](../verification/inspection-records/comparisons/README.md) · [385 原始结果](../target/verification/continuation-385-sqlite-comparison-first/result.json) · [388 对照](LANGUAGE_COMPARISON_388.md) · [431 结果](CONTINUATION_431_RESULTS.md)

## 2. 问题、成功判据与结论范围

测量分项回答以下问题。

1. 已准备好业务代码和内存状态时，一次相同巡检操作的宿主可观察延迟、CPU、吞吐量和进程内存是多少。
2. 从启动新进程到输出同一业务结果需要多久，其中准备运行环境、Qi 源码编译、绑定、C# 首次 JIT、JSON 和业务各占怎样的已测范围。
3. 保存、关闭重开、独立进程重开、旧 revision 冲突及锁失败重试是否满足相同持久化契约，各阶段耗时多少。
4. 规则替换、失败保留旧规则、预览失效和预算耗尽，分别覆盖了哪些需求，为达到这些需求实际投入多少人工活动时间。

成功判据包括全部原夹具逐项通过，三方对同一业务场景返回相同语义状态和错误类别，新增用例的 oracle 已独立核对，样本达到预登记数量，全部身份和配置完整，原始记录可重新汇总，保护输入前后摘要一致。缺少对等实现的单元格登记 `unimplemented` 或 `not_comparable`，报告其需求覆盖与缺口。只有满足同一计时边界、功能、数据、部署和存储配置的单元格才计算比值。

性能输出限定为具体实现、固定版本、数据规模、边界和机器上的观测。预设研究问题不含语言总排名。每组同时输出绝对值、样本数、失败数、置信区间与配置差异。设计阶段所有实测结果字段为空。

## 3. 可比任务矩阵

| 组别 | 输入与输出边界 | Qi 路径 | Go/C# 路径 | 对等要求 |
| --- | --- | --- | --- | --- |
| `business_resident` | 内存 DTO/已恢复状态和命令进入，到完整候选 DTO 或业务拒绝返回 | 启动阶段 `Engine::new` 编译一次并绑定，复用同一 Program、闭包和 EngineState，正式计时调用 `apply`、`filter`、`validate_snapshot`、`preview_import` | 启动阶段读入一次，长驻进程直接调用已有业务函数，复用规则和状态 | 相同不可变已提交状态契约、相同排序、相同字段和编号校验、相同输出物化 |
| `codec_resident` | 相同 UTF-8 字节到完整规范化业务结果或错误 | 产品严格 codec 与 Engine | 各实现严格 JSON 与业务 | 把 74 个快照的输入错误保留在此组，逐个核对具体错误与层 |
| `cold_process` | 控制器发起进程到同一结果可读并成功退出 | 新 Rust 宿主执行一次准备和请求，分段报告源码编译及绑定 | 新 Go EXE 或 `dotnet` 加固定 DLL 执行同一请求，保留运行时启动和 JIT 成本 | 一次输入、一次输出、相同文件读取与格式化范围，记录完整进程时间与结果就绪时间 |
| `sqlite_save` | 内存候选进入已打开 Store，到提交结果返回 | 原产品 Store | 原独立 SQLite Store | 相同 payload、revision、事务和耐久参数，结果核验在计时外 |
| `sqlite_reopen` | 已关闭同一库后再次打开，到完整 DTO 可用 | Store open/load | 各 Store open/load | 包含连接、配置、quick_check、读取和解码，各阶段可另记 |
| `sqlite_fresh_process` | 新进程启动，到重开相同库的完整结果可读 | 未来 Qi 适配器 | 复用 `sqlite-inspect` 的独立读回逻辑 | 三方统一独立只读连接，启动成本与重开总成本均保留 |
| `sqlite_conflict` | 两个已打开实例持相同 revision，按屏障顺序写入 | Store 或 Session | 独立连接实例 | 首写成功，旧 revision 拒绝，重新载入后重试仅增加一次 |
| `rules_contract` | 同一规则序列、候选和失败注入，到规则及提交状态可观察 | `configure_rules`、`preview_import`、Session 预览 | 后续对等适配器 | 先验收需求覆盖，达到同等层后再选可比延迟 |
| `resource_contract` | 指定预算或取消条件，到受控拒绝及原状态可观察 | 原 OperationLimits 和取消控制 | 后续预算/取消执行边界 | 分别登记指令、值操作、应用工作量、deadline、取消和外部强杀的覆盖 |

`business_resident` 保留 Qi SDK 的输入构造、受检调用、额度记账、输出解码与候选物化成本。Go/C# 同样物化完整输出，并按已有业务契约保留可再次访问的旧快照。通过在控制器外预建状态避免把每次初始化放进纯调用。新增、编辑、导入分别从同一基态重放，测完丢弃候选，单独测量状态重置。筛选返回完整记录集合。导出 JSON 属于 `codec_resident` 或端到端范围。

可额外采集 Qi 的 `OperationUsage` 和 SDK 输入、执行、输出用量，但其计量单位保持自身身份。三方共同比较以完整调用耗时和 OS 进程资源为准。Qi VM 内部执行时间若经专门探针获得，作为 Qi 内部剖析记录。[Engine 真实调用](../crates/qi_inspection_core/src/engine.rs) · [SDK 编译与调用](host-sdk/README.md) · [产品资源配置](../crates/qi_inspection_core/src/limits.rs)

### 3.1 冷启动与编译分项

| 场景 ID | Qi 源码编译 | C# JIT | 构建和依赖 | 必记内容 |
| --- | --- | --- | --- | --- |
| `cold_process_source` | 每个新宿主内包含，`Engine::new` 确实调用编译 | 默认框架依赖发布下包含运行期间发生的 JIT，可能存在框架 ReadyToRun | 事先构建完成 | 进程发起、main/入口、编译开始结束、绑定/首规则完成、请求开始结束、输出 flush、退出 |
| `resident_first_request` | 进程准备阶段完成，单记编译和绑定时间 | 记录准备与首次业务请求所在阶段，首次请求仍可能触发新 JIT | 事先构建完成 | ready 后第一次请求与预热后请求分别记录，保留进程准备至首结果总时间 |
| `build_from_source` | 单记宿主编译，运行时 Qi 编译仍在对应运行项登记 | C# build 与运行时 JIT 各自登记 | 分已还原依赖的干净构建、复用构建缓存、依赖还原三个阶段 | 编译器命令、缓存目录、网络、包身份及机器时间，单独报告 |
| `artifact_load_optional` | 仅当未来宿主具有受支持的已验证制品加载路径才启用 | 部署选择照实登记 | 单独构建身份 | 先验证签名、兼容性、Program/schema 与业务输出，再独立成组 |

“预编译复用”在主方案中指同一活进程已编译好的 Program 重复调用。当前 `Engine::new` 的新进程测量按实际包含源码编译登记。C# 主组使用现有 Release、`net9.0`、框架依赖 DLL，记录 `DOTNET_TieredCompilation`、`DOTNET_TieredPGO`、`DOTNET_TC_QuickJit`、`DOTNET_TC_QuickJitForLoops`、`DOTNET_ReadyToRun` 和实际 runtimeconfig。默认设置保留，并将未设置与显式设置区别记录。ReadyToRun、Native AOT、禁用分层编译若后续研究，均建立独立部署组。[编译入口](../crates/qi_inspection_core/src/engine.rs) · [.NET 官方编译配置，2026-11-17 访问](https://learn.microsoft.com/en-us/dotnet/core/runtime-config/compilation)

新进程冷启动分为 `process_cold_os_cache_uncontrolled` 和专门重启机器后采集的 `reboot_first_launch`。主方案采用前者，记录第几次启动和缓存可知状态。程序新开、数据库新建、构建缓存隔离分别有独立字段。操作系统文件缓存状态未知时填 `unknown`。

## 4. 数据集与 oracle

### 4.1 冻结原夹具

原 `fixtures` 全树逐文件记录相对路径、字节数和 SHA256，manifest 再单记。原输入包括 Unicode scalar、中文、emoji、组合字符、空白、CRLF、重复键、未知/缺失字段、坏 UTF-8、surrogate、数字和版本拒绝。原 manifest 中的历史 pending 元数据沿用，以新结果表记录本轮通过状态。每项失败保存原始字节、用例 ID、实际码及 input/business 层，Qi 产品错误适配规则逐项说明并保留原错误。

原 25 步保持各 suite 顺序和中间状态，计时前后都核对完整 snapshot、next_id、输出及拒绝后的已提交状态。输入解析失败用例保留在字节边界组，能形成合法 DTO 的业务拒绝可进入纯业务组。每个新测量条目携带 `origin_fixture_id`。[原 manifest](../verification/inspection-records/fixtures/manifest.json) · [夹具验证器](../verification/inspection-records/fixtures/validate_fixtures.py)

### 4.2 扩展规模数据

后续在新测量目录生成独立派生数据，生成器和种子一起冻结。选择 `0 / 10 / 100 / 999 / 1000` 条，记录 id、next_id、状态比例、查询命中比例、字段 scalar 长度和 UTF-8 字节数。每种规模包含短字段与长备注两个配置，长备注为 2000 scalar，标题与类别保持合法边界。模板明确中文、emoji、组合字符、空格和 CRLF 的字面内容，以固定模板和编号生成，避免依赖不同语言的随机算法。

| 操作 | 规模与约束 | 独立期望 |
| --- | --- | --- |
| 新增 | 基态最多 999 条，另在 1000 条测试拒绝 | 原记录保留，新 id 等于旧 next_id，状态 open，next_id 加 1 |
| 编辑 | 10/100/999/1000 条中的首、中、末记录 | id 与 next_id 保持，指定字段改变，其他记录逐字段保持 |
| AND 筛选 | 固定 0%、约 10%、100% 命中，含空查询 | 依据生成模板直接列出命中 id 与完整记录，输出顺序固定 |
| 校验与导入 | 合法有序、编号有间隙及逆序输入 | 恢复后的排序、字段和 next_id 可由生成清单独立核对 |
| 超容量 | 1001、10000 条 | 记录明确的容量拒绝和失败层，单列需求覆盖 |

oracle 由固定数学/字段变换及原静态 expected 建立，执行前独立审阅生成清单和边界。JSON 语义比较采用精确 i64、Unicode scalar 与字符串内容，避免浮点数解析误差。数据库 payload 同时保存原字节摘要和解码后的语义摘要，字节不一致时记录原因及格式差异。三方互相一致与独立 oracle 一致分别记账。

Qi 主组固定产品 `product_profile()` 的完整配置和明确 deadline，原默认 profile 可另建分组。规模达到预算上限时记录资源失败，保留用量与状态，跨语言延迟比值留空。1001 与 10000 的拒绝路径单独报告。后续若扩大上限，建立新需求版本和新 profile。[容量要求 IR-17](inspection-records/SPEC.md) · [当前 profile](../crates/qi_inspection_core/src/limits.rs)

## 5. SQLite 对等范围

沿用单行 `inspection_snapshot`、slot=1、storage_version=1、revision 非负和严格 UTF-8 JSON payload。三方登记实际 `sqlite_version()`、`sqlite_source_id()`、`PRAGMA compile_options`、journal_mode、synchronous、foreign_keys、trusted_schema、busy_timeout、command timeout、连接池、page_size 和 cache_size。使用同一磁盘卷、相同数据规模和新建独占数据库目录，保存完成后关闭连接再由独立只读连接核对 quick_check、完整 payload 和 revision。

| 案例 ID | 操作及计时 | 正确性门槛 |
| --- | --- | --- |
| `save_success` | 已开连接提交一个候选，另记 encode、BEGIN、检查旧 revision、UPDATE、COMMIT、确认返回 | 提交后仅递增一次，旧状态在成功前保持可观察，完整候选一致 |
| `reopen_same_process` | 明确关闭连接后重开已提交库 | 配置和 quick_check 后读取同一版本与内容 |
| `reopen_fresh_process` | 写进程退出，再由新进程独立读回 | 记录父子 PID、退出码、读回状态与内容，区别同进程重连 |
| `revision_conflict` | 两个实例读 revision 0，A 提交 1，B 使用旧 0 提交，B 重新载入并重试 | B 旧写拒绝，A 数据保持，重试后 revision 2 |
| `commit_busy_retry` | 外部读连接 BEGIN/SELECT 持 SHARED 锁，使写方 UPDATE 后 COMMIT 真实失败，再释锁重试 | 回滚及独立核验旧 payload/revision，草稿保留，重试只加 1，状态类别完整 |
| `storage_version_reject` | 在独占测试库改为未知存储版本再开 | 返回 UnsupportedStorageVersion，文件字节保持 |
| `corrupt_payload_reject` | 在独占测试库写入坏 JSON 再开 | 返回 CorruptPayload，文件字节保持 |

历史原栈中 Go 使用 modernc.org/sqlite v1.40.1、SQLite 3.50.4，C# 使用 Microsoft.Data.Sqlite 9.0.13、SQLite 3.46.1。Qi 的 rusqlite 0.42.0 与 bundled libsqlite3-sys 0.40.0 由当前 Cargo.lock 锁定，实际 SQLite 身份在后续执行时读出。此原栈组可以回答这些组合在产品耐久要求下的表现，各单元格明确带 provider 和引擎版本。只有后续选择并验证同一 SQLite 引擎身份与相同等待策略后，才新增对齐存储组。[原实现与历史参数](../verification/inspection-records/comparisons/README.md) · [Qi Store](../crates/qi_inspection_core/src/store.rs) · [Cargo 锁](../Cargo.lock)

历史各实现设置 250ms 原生 busy_timeout，C# 另有 1 秒 command timeout，provider 自动重试影响实际等待。`commit_busy_retry` 默认作为可靠性和恢复覆盖记录，保留实际等待，独立于正常成功保存分位数。对齐存储组须先用持锁屏障和实际超时记录验证等待语义，未对齐时该项跨实现比值为 `null`。普通保存组要求无主动锁争用。[Microsoft 官方锁与超时行为，2026-11-17 访问](https://learn.microsoft.com/en-us/dotnet/standard/data/sqlite/database-errors)

## 6. 规则替换、预览与资源失败

主规则沿用 `require_resolution_notes`，同一请求序列须在三方产生相同业务可观察结果。后续适配器补齐下表后，才把对应子集纳入性能比较。Go/C# 当前 74/25 通过状态与新增规则层状态分别登记。

| ID | 序列 | 验收状态 |
| --- | --- | --- |
| `R1` | 关闭规则，新增传 resolved 草稿，实际新增归一为 open | 状态与原规则一致 |
| `R2` | 启用规则，编辑为 resolved，备注为空或 ASCII 空格/Tab/CR/LF | ResolutionNotesRequired，草稿、已提交快照、revision 保留 |
| `R3` | 用中文、emoji、组合字符备注重试，再关闭规则重试空备注 | 合法备注保留，关闭后遵循原字段限制，保存成功只递增一次 |
| `R4` | 启用规则后导入多条记录，候选中有违规项 | 按现有排序定位记录 id 和 notes，原库及 revision 保留 |
| `R5` | 旧预览建立后成功替换规则，再提交旧 preview_id | PreviewExpired，重新预览按新规则判断，configure 本身不增 revision |
| `R6` | 当前启用规则，尝试关闭时注入预取消或零指令预算 | 替换失败，旧规则仍拒绝空备注，成功配置之前的预览身份按实际契约核对 |
| `R7` | 读取、导出、重载已保存的旧 resolved 空备注，再重开会话 | 历史记录可读，普通重开默认关闭，显式初始规则可另测 |
| `R8` | 注入业务调用输入、执行或输出阶段额度耗尽，另测 deadline/取消 | 保留已提交状态、旧闭包、候选与数据库的一致性，记录失败阶段及可用用量 |

Qi 当前 configure 先成功构造新闭包才替换捕获，Session 成功配置后清除预览。已有测试覆盖指令 0、预取消保留旧捕获和成功切换使旧预览失效。新规则用例引用这些真实入口，具体层级分别记录。[规则说明](inspection-records/RULE_CALLBACKS_385.md) · [引擎回归](../crates/qi_inspection_core/tests/engine_roundtrip.rs) · [会话回归](../crates/qi_inspection_core/tests/persistence_sessions.rs)

资源需求表每行记录 `requirement_id`、`control_kind`、`unit`、`configured_limit`、`observation_point`、`actual_outcome`、`state_preserved`、`support_status` 和证据。Go/C# 若只实现操作计数或 cooperative cancellation，其覆盖按实际单位登记。Qi 的指令/值操作额度、跨 Program/schema 身份与 Go/C# 的应用计数分别呈现。控制器进程超时、OS 强杀、GC 内存设置各有独立行。相同外部墙钟期限可用于端到端响应要求，不能据此填写其他内部控制的通过格。

431 还包含删除、编辑器、依赖发布与平台交付等能力。跨语言业务适配器尚未覆盖的当前需求进入 `coverage.csv`，原 74/25 的通过用于其确定范围。后续维护任务若选择删除功能，先新增对等用例和基线身份。[当前删除回归](../crates/qi_inspection_core/tests/delete_operations.rs) · [431 能力依据](CONTINUATION_431_RESULTS.md)

## 7. 采样、计时和统计

### 7.1 固定运行环境

首阶段限定同一台 Windows x64、同一账户与电源状态、同一工作目录规则和磁盘卷。记录 OS 完整版本、CPU 型号/核心与逻辑处理器、RAM、磁盘型号/空闲量、电源计划、AC/电池、虚拟化、时区、locale、后台负载及开始结束时间。业务并发为 1，三个被测进程串行执行，控制器另记自身 CPU/内存。保持系统既有正常调度，进程亲和性和优先级照实登记。

冻结运行顺序种子并轮换六种语言顺序，每个轮次包含三种实现，三方在同一轮使用同一数据和操作顺序。第二独立时段复测，相同配置下共 30 个新长驻进程/实现/场景，两个时段各 15 个。跨机器或平台复测采用独立分组。

### 7.2 预热与样本量

| 模式 | 预登记样本 | 统计范围 |
| --- | --- | --- |
| 长驻单次延迟 | 每个进程至少预热 5 秒且完成 100 次完整场景，每个操作/数据形状正式记录 100 次，共 30 进程 | 每形状 3000 个调用，保留 process_id 与顺序 |
| 长驻吞吐量 | 独立 pilot 为每形状选共同批长 K，使最快三方单批至少 100ms，K 冻结后每进程 30 批 | batch 总时间、K、平均 ns/op、ops/s，批次分位数标记为批平均分位数 |
| 冷启动 | 每实现/场景 100 个新进程，两个时段各 50 个 | p50、p95 与全部原样本，p99 留空至有 1000 个新进程 |
| 正常 SQLite | 每实现/操作/数据形状 30 个独立数据库，每库 100 次独立候选或重开操作 | 保存和重开分别统计，保留数据库内顺序与 revision |
| 冲突、Busy 与损坏拒绝 | 各 30 份新库和独立连接组 | 成功率、错误类别、恢复结果和耗时分布，主动等待独立报告 |

预热逐窗口保留数据。先满足至少 5 秒和 100 次完整场景，再检查最后 5 个一秒窗口的完整场景延迟变异系数。尚未收集到 5 个有调用完成的窗口或变异系数超过 5% 时，最多再预热 30 秒，规则对三方相同。达到延长上限仍不稳定则记 `warm_unstable`，保留样本并暂停该单元格稳态比值。pilot 对高耗时场景设置足以完成最低预热的单次期限，冻结后执行。pilot 只确定 K、期限与记录开销，单独归档。正式测量配置在 pilot 结束后冻结，改变参数即开始新 run。

C# 分层编译可能在后台优化，预热的实际次数、时间和设置随每个进程保存。Go 与 .NET 的正常 GC 持续启用，正式样本保留 GC 造成的暂停与 CPU。保存 Go 的 GOGC/GOMEMLIMIT/GOMAXPROCS 和 C# 的 GC 模式、堆限制配置及收集计数。若额外启用 tracing、强制 GC 或限制核心，则独立成组并登记开销。[.NET 编译配置](https://learn.microsoft.com/en-us/dotnet/core/runtime-config/compilation) · [Go GC 官方指南，2026-11-17 访问](https://go.dev/doc/gc-guide) · [.NET GC 官方说明，2026-11-17 访问](https://learn.microsoft.com/en-us/dotnet/standard/garbage-collection/fundamentals)

### 7.3 墙钟、CPU、内存与日志开销

每个实现使用单调时钟。Qi/Rust 用 Instant，Go 用携带单调分量的 time.Now/time.Since，C# 用 Stopwatch。记录时钟实现、频率/分辨率和空计时开销，耗时以整数 ns 保存，单位换算仅用于展示。计时区间返回后立即取结束时间，完整结果断言与日志 flush 在区间外执行。结果物化和使结果实际可观察的必要工作包含在区间内，逐次错误及状态断言全部保留。[Rust Instant](https://doc.rust-lang.org/std/time/struct.Instant.html) · [Go time](https://pkg.go.dev/time)

CPU 以 Windows GetProcessTimes 的 user/kernel 增量为共同度量，单独报告两者和合计，保留原 100ns 计数。单次业务 CPU 过短时按正式 batch 计量，再除以实际成功/尝试操作数并同时保存分母。冷启动保留子进程句柄直到取完退出 CPU。若有工作子进程，明确进程树纳入范围。CPU 时间包含运行时线程实际消耗，墙钟与 CPU 各自呈现。[GetProcessTimes](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getprocesstimes)

内存记录 ready、预热后、每批结束、结果返回后和退出前的 WorkingSetSize、PrivateUsage、PeakWorkingSetSize、PeakPagefileUsage，统一 bytes。控制器每 10ms 尝试采样 PrivateUsage/WorkingSetSize，保存实际间隔、漏采及采样器 CPU。`sampled_peak_private_bytes` 与 OS 生命周期峰值分别登记，短进程漏采填缺失原因。报告进程绝对峰值、ready 基线及增量，GC 堆/分配字节作为各运行时附加字段。内存采样开销用开启/关闭采样的独立 pilot 检查，正式配置一致。[Windows 内存计数字段](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex)

### 7.4 汇总与排除规则

同一计时边界、操作、数据规模、字段形状、成功/拒绝结果、规则配置和存储配置内分别汇总。输出 n、最小值、最大值、均值、标准差、p50、p95、p99、吞吐量、CPU 和内存。分位数采用排序后第 `ceil(p*n)` 项，序号从 1 开始，方法写入元数据。单次调用与批平均分别统计。样本不足的百分位填 `null` 和原因。

长驻样本按新进程为独立聚类，SQLite 按数据库/连接组聚类。进程内 100 次调用用于描述尾延迟，置信区间通过 30 个进程/库的聚类 bootstrap 获得，冷启动则对 100 个独立进程重采样。冻结种子、10000 次重采样和汇总代码 SHA256。跨实现比值按同轮配对的进程汇总值计算，原绝对值同时呈现。p99 只描述已采样负载，不推算未采集的生产尾延迟。

| 情况 | 记录及后续处理 |
| --- | --- |
| 结果错、契约错、崩溃、超时、资源拒绝 | 原样保留为失败，计入尝试数和失败率，成功延迟另列，性能比值按对等性规则判定 |
| 中途编译/源文件/输入/二进制变化 | 该轮记 invalid_identity，保留所有日志，稳定后建立新 run |
| 机器睡眠、系统重启、控制器丢失记录、磁盘错误 | 附 OS/控制器证据，标记受影响区间，追加新轮补足预登记样本 |
| 慢样本、正常 GC、正常调度或正常磁盘抖动 | 保留正式样本，随时间轴与诊断数据解释 |
| 必填资源字段采集失败 | 填 null、collector_error 与原异常，补采资源轮，完整性状态为 partial |

原始样本不覆盖。任何排除都追加 `exclusions.jsonl`，含 sample_id、事先规则、证据、操作者、时间和补采样本 ID。最终输出全部尝试和符合统计条件的样本两张汇总，给出缺失数。诊断导致的配置或代码修改建立新 run。

## 8. 开发成本采集

采用真实操作者活动记录。计时从可识别任务开始，到暂停、转任务或活动结束，记录实际活动分钟。区分人类操作者与 AI 工具，记录工具辅助方式、任务说明、输入需求、提交和验证结果。AI 执行/等待时间、构建时间、下载时间、源码行数和 token 各有独立字段。历史人工投入缺少可核实的活动记录时，`active_human_minutes` 填 `null`，CSV 留空，原因填 `not_recorded`。[历史成本记录](../target/verification/continuation-385-sqlite-comparison-first/sqlite-cost-record.csv)

| 成本栏 | 纳入的真实活动 | 单列的机器时间 |
| --- | --- | --- |
| `integration` 接入 | 安装配置、业务接口与 DTO 映射、严格 JSON、宿主/运行时和 SQLite 接入 | 下载、依赖还原、编译、自动验证、无人值守等待 |
| `maintenance` 维护 | 升级依赖/工具链、兼容旧数据、发布配置、修复构建与日常维护 | CI 和打包运行时间 |
| `debugging` 调试 | 复现、阅读诊断、定位、修复及人工验证 | 调试器/trace/测试运行时间 |
| `rule_change` 规则修改 | 理解新规则、修改逻辑、配置/版本切换、失败回退和结果验收 | 自动编辑、生成和回归耗时 |
| `shared_harness` 共用验收 | oracle、测量器、统一报告和独立审计 | 三方共用控制器成本 |

一次活动只归一个主栏，关联多个标签。共用验收成本保持独立总额，如需分摊必须公开分摊口径。建立“业务接入与存储”“规则/预算需求补齐”“完整产品平台”三份交付范围，不把 UI、JNI、编辑器或发行工作隐入业务成本。

前瞻规则任务采用同一验收需求，先做已处理备注规则及失败回退，再选择一个经确认的新规则。记录开始时已有的代码、规则层能力和复用库，验收用例在实现前冻结。操作者经验、语言熟悉度、AI 工具/模型和修改顺序随任务保存。同一人连续实现三种语言时记录学习顺序，使用平衡顺序或独立任务复测。成本结果带样本人数和任务数，逐任务列完整与未完成范围。

历史 385/388 可读取的构建、下载、代码规模及执行耗时，连同原证据路径登记。人工工时继续为空。当前 Qi 工具链、宿主与平台建设的历史投入也按有据记录，无法还原的项留空。代码行数用于规模库存，成本汇总从活动记录求和。

## 9. 机器可读记录契约

未来每个 run 使用新目录，例如 `target/verification/advantage-evidence-20261117/measurement-runs/<run_id>/`。本轮设计核对证据写入 `target/verification/advantage-evidence-20261117/measurement-plan/`。所有 JSON 使用 UTF-8，ns/bytes/count 使用整数，未知值使用 null，CSV 空值保持空字段。时间戳采用 UTC RFC3339 并另记本地时区，命令使用 argv 数组。

| 文件 | 必填字段 |
| --- | --- |
| `plan-lock.json` | schema_version、plan_sha256、run_id、scenario_ids、sample_targets、seeds、time_limits、percentile_method、exclusion_rules_sha256、locked_at_utc |
| `environment.json` | host_id、os、cpu、ram_bytes、disk、power、background_load、affinity、priority、timezone、locale、timer、collector_version、runtime_env |
| `identities.json` | role、path、bytes、sha256、git_commit、dirty_state、parent_receipt_sha256、source_tree_scope、dependency_locks、binary_kind、cache_state |
| `datasets.json` | dataset_id、origin_fixture_id、generator_sha256、seed、record_count、scalar_lengths、input_bytes、input_sha256、oracle_sha256、review_evidence |
| `coverage.csv` | requirement_id、implementation、boundary、status、control_kind、unit、limit、actual_outcome、state_preserved、evidence、gap |
| `processes.jsonl` | process_id、pid、parent_pid、implementation、runtime、argv、cwd、env_allowlist、start_utc、ready_ns、first_result_ns、exit_ns、exit_code、timeout、stdout_path、stderr_path |
| `samples.jsonl` | sample_id、run_id、process_id、round_id、order、phase、scenario_id、operation、dataset_id、rule_id、limits_id、expected_outcome、actual_outcome、success、attempt_count、elapsed_ns、batch_size、cpu_user_100ns、cpu_kernel_100ns、output_sha256、state_before_sha256、state_after_sha256、revision_before、revision_after、error_code、error_layer、usage、excluded、collector_error |
| `memory.jsonl` | process_id、sample_id、timestamp_ns、working_set_bytes、private_bytes、peak_working_set_bytes、peak_commit_bytes、poll_interval_ns、collector_error |
| `storage.jsonl` | sample_id、database_id、database_path、provider、sqlite_version、sqlite_source_id、compile_options_sha256、pragmas、lock_barrier_times、command_timeout_ms、transaction_outcome、reopen_process_id、quick_check、payload_sha256、semantic_sha256 |
| `activity.csv` | activity_id、task_id、implementation、phase、actor_id、actor_type、experience、tool_assistance、start_utc、end_utc、active_human_minutes、unattended_wait_ms、machine_time_ms、evidence、commit、acceptance_status、missing_reason |
| `summary.csv` | grouping_fields、n_attempted、n_success、n_failed、n_excluded、n_missing、p50_ns、p95_ns、p99_ns、mean_ns、stddev_ns、ops_per_second、cpu_ns_per_attempt、cpu_ns_per_success、peak_memory_bytes、ratio、ratio_ci_low、ratio_ci_high、comparability_status |
| `exclusions.jsonl` / `audit.json` | 原始排除及补采关联，计数、身份前后对照、oracle 对照、日志存在性、汇总重算及最终状态 |

`processes.jsonl` 分段事件保存原始单调时间，以对应进程内 duration 呈现，禁止直接相减不同进程的本地时钟原点。控制器的启动至输出/退出全部使用同一控制器时钟。C# JIT 是否包含按计时边界登记，JIT 精确耗时若没有 trace 证据填 null。Qi 编译、绑定若现有 API 无单独探针，则保留真实 Engine 准备总段并把细分字段标为 `not_instrumented`。

`success` 表示结果与该用例的独立期望一致，合法接收、预期业务拒绝和预期存储失败通过 `expected_outcome`、`actual_outcome` 区别。`n_failed` 表示契约不符、异常或未预期失败。成功接收和预期拒绝使用不同汇总行。CPU 原始计数乘 100 得 ns，`cpu_ns_per_attempt` 使用全部尝试区间的 CPU 除以尝试数，`cpu_ns_per_success` 使用契约通过区间的 CPU 除以通过数。无法从批次分离失败 CPU 时后者填 null，保留批次原值。

每个源码、锁文件、运行器、原始 stdout/stderr、结果 JSON、数据库和汇总代码纳入 run manifest。只采集运行所需环境变量白名单，路径与工具身份明确。原始日志先按字节保存，再生成可读 UTF-8 视图。所有保护输入在开始与结束核验摘要。

## 10. 分阶段执行步骤

以下命令供后续实施轮使用。设计核对只读取文件和分析结构。现有 runner 能直接重放 Go/C# 全套夹具，但它固定登记 385/384、复用旧缓存路径，输出属于兼容性/历史边界复现，未来汇总须附当前方案 run 身份。

### 阶段 A，锁定输入和环境

先创建全新 run 目录并登记计划摘要，明确当前 checkout 还是经身份核对的 431 来源。用选定文件清单记录当前 Qi 项目与实际 path 依赖的相邻共享 VM 源码、Cargo.lock、业务 Qi 文件、Go/C# 全部源码和锁文件。相邻 workspace 的 Cargo 依赖需要有实际源码摘要，单一 Qi 提交号不足以代表全部运行输入。版本检查、下载和恢复分开留痕。

```powershell
$projectRoot = 'F:\qi语言'
$manifestPath = Join-Path $projectRoot 'verification\inspection-records\fixtures\manifest.json'
$manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256
$manifest.snapshot_cases.Count
$manifest.operation_suites.Count
($manifest.operation_suites.steps | Measure-Object).Count
git -C $projectRoot rev-parse HEAD
& 'F:\qi语言\target\verification\tools\go1.27.4\go\bin\go.exe' version
& 'C:\Program Files\dotnet\dotnet.exe' --list-sdks
& 'C:\Program Files\dotnet\dotnet.exe' --list-runtimes
rustc -Vv
cargo -V
```

执行器使用固定绝对工具路径和 `GOTOOLCHAIN=local`。历史 Go 1.27.4、.NET SDK 9.0.311、运行时 9.0.13、global.json 的 `rollForward=disable` 作为可复现起点。实际版本缺失时记录版本缺口，单独完成工具准备并冻结新版本，随后重新正确性验证。

### 阶段 B，共同正确性与存储复现

下列为已有命令。每个输出目录必须不存在，Qi 构建使用新 CARGO_TARGET_DIR，保留所有测试 stdout/stderr。旧 runner 的依赖缓存作为已准备输入记录，计划新的隔离缓存时在新执行器中实现，避免写入冻结历史目录。

```powershell
$env:CARGO_TARGET_DIR = 'F:\qi语言\target\verification\advantage-evidence-20261117\measurement-runs\run-001\qi-build'
cargo test --manifest-path 'F:\qi语言\Cargo.toml' --locked --release -p qi_inspection_core --test product_fixtures
py -3 -B -X utf8 'F:\qi语言\verification\inspection-records\comparisons\run-sqlite-comparisons.py' `
  --output 'F:\qi语言\target\verification\advantage-evidence-20261117\measurement-runs\run-001\legacy-go-csharp' `
  --dependency-cache 'F:\qi语言\target\verification\advantage-evidence-20261117\measurement-runs\run-001\prepared-dependencies' `
  --samples 3
```

`prepared-dependencies` 在独立工具准备阶段由明确版本和哈希的缓存建立，包含 runner 预期的 `go-mod-cache`、`go-build-cache`、`nuget-packages`。执行前核对 runner 的实际参数和该目录内容，网络补取及缓存变化另记。此轮结果只进入正确性门槛与原边界复现表。再按第 5 节执行 Qi 相同 SQLite 专项并独立读库，完成三方覆盖矩阵。

### 阶段 C，补齐测量适配器与需求层

未来在独立 measurement harness 项目中实现三个命令契约，复用原 Engine/SDK、Go 业务和 C# 业务与 Store，构建产物全部进入该 run。Go/C# 的 CLI 入口与业务代码组织不同，适配时保持原 fixtures 行为，逐项记录少量接线改动。规则、预览和预算层按第 6 节补齐或明确缺项，实际人工作业从本阶段起记 activity。

| 拟定接口 | 参数 | 责任 |
| --- | --- | --- |
| `resident` | `--plan <locked-plan.json> --output <new-dir>` | 一次准备、内存装载、预热、逐次/批次调用、阶段事件与结果审计 |
| `once` | `--scenario <scenario.json> --output <new-result.json>` | 新进程执行一个固定输入，保存源码编译和首请求分段 |
| `storage` | `--plan <locked-plan.json> --data <new-dir> --output <new-result.json>` | 新库、保存、真实关闭重开、屏障冲突/Busy、独立进程读回 |

以上接口当前为待实施契约，执行阶段先实现并通过 smoke/oracle/旧入口回归，再提供实际二进制路径和命令。禁止把本表接口当作现有程序支持的参数。

### 阶段 D，pilot、冻结与正式采样

先用各规模一个场景检查结果可观察、计时区间、空计时、批长 K、CPU 和内存收集是否可用。pilot 留独立收据，锁定参数后按第 7 节顺序运行。下面为未来控制器必须生成的 argv 形状，实际程序路径由阶段 C 的 identities 清单提供。

```text
<qi_harness.exe> resident --plan <locked-plan.json> --output <new-qi-sample-dir>
<inspection-go-bench.exe> resident --plan <locked-plan.json> --output <new-go-sample-dir>
<dotnet.exe> <InspectionMeasurement.dll> resident --plan <locked-plan.json> --output <new-csharp-sample-dir>
<each_entry> once --scenario <same-scenario.json> --output <new-result.json>
<each_entry> storage --plan <locked-plan.json> --data <new-db-dir> --output <new-result.json>
```

控制器使用 argv 数组启动、明确 cwd、超时和进程树资源范围，逐次保存原始 stdout/stderr 与退出码。先等 ready 再安排长驻采样，冷启动总时间从控制器发起创建开始。达到预登记数量后关闭子进程，核对退出 CPU、内存、结果与文件身份。

### 阶段 E，独立审计与报告

从原始 JSONL 重新计算分位数、失败率、CPU、内存、比值和 CI，核对计数、排除与补采、所有 argv、输入身份及预登记规则。用独立只读 SQLite 查询核对真实数据库和静态 oracle。报告按矩阵逐格列通过范围、缺项、样本和配置，保留成功与失败路径。人工成本从 activity 聚合，历史空白保持。

设计可执行性检查要求原文件与入口存在，74/4/25 计数和 manifest 摘要成立，现有命令参数与代码吻合，待实现命令有明确标签，各字段可追溯，统计分母明确，数据库并发通过屏障复现，原始失败可保留。真正性能测量的完成条件还包括阶段 C 适配器和阶段 D/E 的真实收据。
