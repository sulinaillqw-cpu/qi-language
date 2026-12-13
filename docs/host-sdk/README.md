# Qi 宿主 SDK (`qi_host_sdk`, v1.9.0)

`qi_host_sdk`（强制 `#![forbid(unsafe_code)]`）提供可复用 Typed 编译（内置 `DcePolicy::PruneQiStd` Tree-Shaking DCE 与 `Program::from_typed_program` 单遍构建）、多租户 RCU 治理与 Ed25519 签名热切、双层零 JSON 二进制调用通道（定长 `QI_JIN_POD_ABI_V1` + 批量 `Frame` + 变长 `QI_BIN_ABI_V1`）、受控能力网关、以及原生算法与非矩阵数学路由引擎。

## v1.9.0 核心能力补充（接续下文基础架构）
- **零 `unsafe` 编译与执行加速**：`Program::compile_sources` / `Program::compile_with_std` 自动对嵌入 `qi_std` 执行可达函数 Tree-Shaking DCE，自动接入 `qi_jit`（x86-64 / AArch64 标量 + 无箱 Frame/POD JIT + 16 MiB LRU `ResidentCodeCache`）。
- **多租户治理（`MultiTenantRuleRegistry`）**：纪元 RCU 预绑定热路径、Ed25519 根信任 `keys.json` 验签与防回滚、Shadow 影子双跑与一键 Promote、SIEM JSONL/Webhook 审计与 Prometheus 指标导出。
- **双层零 JSON 通道**：定长 `@layout(c)` / `@repr(c)` 帧调用（`invoke_pod` / `invoke_frame_batch`）与变长二进制值线协议 `QI_BIN_ABI_V1`（`invoke_bin`）。
- **算法原生引擎与 Qi↔Jin 协同**：`CompiledDecisionTree`、`AdaptiveGuardChain`、`NodeVault`（工况自适应 + 2 阶马尔可夫预取）、`SemanticVaultRouter`（L1 纳秒热层 + 2-bit SWAR + 精确 FP32 重排）、`non_matrix_math`（5 大零 `unsafe` 引擎 + 异构路由）以及 `CapabilityGateway` / `JinBinaryBridge`（`lyi-cabi/1.0` + `JTP-1` 离线 SHA-256 录播回放）。

---

## 基础编译与调用契约

`Program::compile(name, source)` 编译一个可信源码单元。`compile_sources(files)` 接受完整项目源码与文件名，保留 SourceMap。两者复用 qi_frontend、lyi_bytecode lowering/verifier 与 lyi_vm。

`bind_function(name, parameters, result)` 同时核对名称和完整参数/返回签名，返回绑定当前 Program 身份的 BoundFunction。将其交给另一 Program 会在绑定阶段拒绝。`bind_module_function(namespace, name, ...)` 使用完整逻辑模块名称。根入口可从 verified program 的 entry 获取。

`Program::invoke` 接收 BoundFunction、OperationLimits、输入构造闭包和输出解码闭包。闭包使用公共 ValueContext。输入、VM与输出分别记账，并共享同一取消 token 与绝对 deadline。返回 Measured，错误保留阶段、原始 typed kind、可得源码位置和失败前用量。

`Program::compile_application` 与 `run_application` 提供完整 Application 入口。`services::application::HostServices`适配日期、JSON、HTTP及已注册SQLite数据库，并转发原有文件backend。default_application_limits与new_control提供明确的实验配置。

普通 Typed 的 `main` 保留零参数 Unit 契约。invoke 面向返回值函数。需要直接运行 Unit 入口的宿主可以从 `verified()` 使用公共 checked VM 入口。

默认实验 profile 的 stdout 上限为0，宿主需要缓冲输出时可显式配置 execution.max_stdout_bytes。编译复用现有普通 Typed 前端的实际控制边界。

## 按名称构造值

`values::SchemaBindings` 缓存当前 schema 的类型、字段和 variant 名称。

- named_type、raw_type、named_list 返回本 schema 的类型身份。
- function_type 按完整参数及返回类型解析当前 schema 中已有的函数签名，供 bind_function 绑定高阶参数及函数返回值。
- module_type 使用 qi_frontend::schema_type_name 解析模块类型身份。
- check_struct 与 check_enum 校验完整成员契约及 payload 类型。
- structure 接收带字段名的受检值，转换到声明顺序并拒绝未知或重复字段。
- enumeration、field、is_variant 按名称执行。读取成员先核验所属 nominal type。

普通数据在重新编译后通过 DTO 重建。名称绑定和函数缓存与当前 Program/schema 身份一致。Qi 返回的闭包可通过 ValueContext::copy 保留，在原调用上下文释放后传回同一 Program 的后续 invoke。函数值及嵌套捕获保有已验证程序身份，交给其他 Program 时会受检拒绝。

Float使用FiniteFloat及ValueContext::float/as_float。构造与解析要求finite，数值比较及Hash将正负零视为相等，v12保存原始位模式。具体转换和错误契约见FLOAT_V12.md。

## 显式宿主服务

| 模块 | 能力与实际控制 |
| --- | --- |
| services::clock | UTC系统时间、RFC3339解析、固定时区、Unix毫秒与受检时间加法，复用 chrono |
| services::files | 有界字节/UTF-8读取，Replace/CreateNew/Append写入，8192字节分块检查控制，失败返回已写字节及路径 |
| services::json | 严格UTF-8通用JSON，重复键拒绝，节点/深度/字节预算，保留标准JSON数据类型 |
| services::sqlite | typed SQL参数、只读查询、事务回调、行/单元/字节上限，以及每1000个SQLite VM操作的合作式检查 |
| services::http | 显式origin授权的GET，响应头/正文上限、连接/每次读取/全程期限、分块取消观察 |

以上模块可由Rust宿主显式调用并通过受检值注入Qi。Application源码可通过sys_now_millis、sys_json_get、sys_http_get、sys_db_query调用HostServices适配器。共享协议及有类型结果见APPLICATION_EXTENSIONS.md。

HTTP默认允许origin集合为空。HttpConfig::allow_origin 接受 scheme、host及可选port，并按 URL origin 规则归一化。请求关闭自动跳转，3xx响应由调用者处理。代理配置不从环境继承。读取阻塞期间取消的观察延迟由配置的传输超时限定。

文件写入返回实际成功字节数，部分失败返回 bytes_written。完整写入和sync成功后返回实际成功。SQLite execute对已成功的语句返回实际修改数，transaction回调失败进行回滚。COMMIT失败时确认回滚返回CommitFailedRolledBack，结果待确认返回CommitUnknown，回滚待确认返回RollbackUnknown。待恢复连接停止受理SQL，recover显式重新打开持久数据库，随后由调用者核对业务结果。巡检产品的revision/负载核对继续由其专用快照store承担。

SQLite query需要只读且产生结果集，BEGIN、ATTACH等0列控制操作在执行前返回ExpectedReadQuery。SQL写入通过宿主SDK的execute/transaction完成。日期解析与格式化、普通文件写入方式同样由宿主SDK显式调用。

## 两个实际消费者

巡检产品的 Engine 编译链、函数绑定、运行控制和通用 schema/值操作已迁移到 qi_host_sdk。原来的公共错误和 limits 类型通过 reexport 兼容。

第二个消费者是 libraries/qi_std/examples/summary.qi，以及 SDK 的 json_summary Rust 示例。宿主读取 amounts JSON、构造 List<Int>，Qi 计算 count/total，宿主取得UTC时间并写入SQLite。SDK集成测试执行同一条真实文件、JSON、Qi和数据库链路。

libraries/qi_std/examples/services.qi与application_services示例直接从Qi调用时间、JSON、HTTP和数据库。对应测试使用测试进程创建的loopback服务器及注册的SQLite数据库，检查实际返回与AppUsage。

示例命令为 `cargo run -p qi_host_sdk --example json_summary -- input.json summary.sqlite3`。输入形如 `{"amounts":[10,20,-3]}`，结果为 count=3、total=27。

## 验证

通过 `cargo test -p qi_host_sdk --offline`、`cargo test --workspace --offline`、`python scripts/verify-no-regression.py --with-release-perf` 及 `pwsh -NoProfile -File scripts/bench/run-all.ps1` 验证全量函数签名、跨程序身份、多租户 RCU 热切、双层零 JSON ABI、算法原生引擎、Jin `lyi-cabi/1.0` 离线 SHA-256 回放与零句柄泄漏（`live_handles = 0`）。

## 当前适用范围

普通Typed通过宿主注入受检值。Application公开的语言服务由当前9项SystemOperation与对应AppServices回调确定。新增任意语言服务继续需要同步前端签名、共享验证/dispatch及制品版本契约。

Rust SDK源码目前通过相邻工作区的path依赖集成。Qi示例与本地库目录提供可运行的复用入口，公开registry、第三方包采用和跨组织维护记录仍需对应的实际发布与使用证据。

实现采用的API依据见 [chrono](https://docs.rs/chrono/0.4.45/chrono/)、[rusqlite](https://docs.rs/rusqlite/0.42.0/rusqlite/struct.Connection.html)、[ureq配置](https://docs.rs/ureq/3.5.2/ureq/config/struct.ConfigBuilder.html)。实际依赖版本由仓库 Cargo.lock 锁定。
