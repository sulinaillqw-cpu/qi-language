# Qi、Lua 与 Wasmtime 的嵌入式业务规则对照

核对日期为 2026-11-17。本文比较 Qi 前端、共享 VM 和 Rust 宿主 SDK 的组合、Lua 5.4 嵌入方案，以及 Wasmtime 嵌入方案。Wasmtime 提供 WebAssembly、WASI 和 Component Model 运行时，规则源码语言及其编译器属于接入方案的一部分。Lua 采用本轮选定的 5.4 系列核对，官方源码页面当前标示 5.4.9。[Lua 5.4 手册](https://www.lua.org/manual/5.4/manual.html) · [Lua 5.4 源码](https://www.lua.org/source/5.4/ldebug.c.html) · [Wasmtime 介绍](https://docs.wasmtime.dev/)

Qi 当前源码审阅时的 HEAD 为 `c3ac8b1ab0dcd1cafcbd7fc0cd245c3bf599813f`。431 报告中的最终验收代码为 `e94b7117b38e285d9eaa02c4ae74df92f1411734`，Windows r3 构建来源另有明确基线和最终组件绑定。下文的源码事实、431 既有实测和架构判断各自标明来源。[431 交付报告](F:/qi语言/docs/CONTINUATION_431_RESULTS.md)

Wasmtime 官方最新发布入口在核对时指向 `50.0.1`，发布日期为 2026-10-29。本文 API 依据固定的 `50.0.1` 文档。`docs.wasmtime.dev/api` 当时标示 `52.0.0-dev`，其 API 内容未用于确定稳定版本能力。平台支持表和中断指南采用当日官网快照。[50.0.1 发布页](https://github.com/bytecodealliance/wasmtime/releases/tag/v50.0.1) · [50.0.1 Store API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Store.html)

## 相同业务需求

以现有巡检业务为共同模型。宿主把 `Snapshot`、`Command` 和规则配置传给规则，规则返回候选状态或业务拒绝，再由宿主承担持久化和提交。当前 Qi Engine 绑定 `inspection_validate_snapshot`、`inspection_apply`、`inspection_apply_with_rule` 等完整签名。其 `configure_rules` 会受限构造新回调，成功后替换配置。[当前 Engine](F:/qi语言/crates/qi_inspection_core/src/engine.rs)

共同验收目标包括输入与输出契约、错误规则的资源终止、用户取消、可核对的规则版本、明确的宿主 I/O 授权，以及失败后的状态一致性。把这一业务改接 Lua 或 Wasmtime，需要保留相同的 DTO、候选提交和失败语义。这是本文的架构比较条件。

## 类型与程序身份

| 核对项 | Qi 与共享 VM、SDK | Lua 5.4 嵌入 | Wasmtime 50.0.1 嵌入 |
| --- | --- | --- | --- |
| 业务数据契约 | 普通 Typed 具有静态检查和名义 struct、enum。`SchemaBindings` 按类型、字段和 variant 名称核验契约，`bind_function` 核对完整参数与结果签名。[SDK](F:/qi语言/docs/host-sdk/README.md) | 动态类型由值携带，table 可表示业务记录。宿主通过 C API 与辅助库完成字段、参数及返回值校验，业务 schema 需要接入层定义。[手册](https://www.lua.org/manual/5.4/manual.html#2.1) · [辅助库源码](https://www.lua.org/source/5.4/lauxlib.c.html) | Core Wasm 的 `get_typed_func` 按导出名和 Wasm 签名绑定。采用 Component Model 时，可用 WIT 与 `component::bindgen!` 生成更高层的数据和调用契约。业务约束由所选源码语言、接口定义和宿主共同实现。[Instance API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Instance.html#method.get_typed_func) · [bindgen API](https://docs.rs/wasmtime/50.0.1/wasmtime/component/macro.bindgen.html) |
| 缓存与规则替换 | `BoundFunction` 绑定当前 `Program` 身份，交给另一 Program 会在 Input 前拒绝。函数值及捕获也保有程序身份。重新编译后需重新绑定，普通 DTO 可重建为新 schema 的受检值。[program.rs](F:/qi语言/crates/qi_host_sdk/src/program.rs) · [SDK](F:/qi语言/docs/host-sdk/README.md) | Lua 函数和 registry 引用由对应 state 管理。规则版本、引用缓存和业务 DTO 迁移需要宿主约定，协程共享所属全局状态。[手册](https://www.lua.org/manual/5.4/manual.html#4.3) | Wasm 实例、函数和内存等对象属于 Store，跨 Store 的对象使用受 API 归属约束。宿主需要把业务规则版本与 Module、Instance、Store 的生命周期关联。[Store API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Store.html#cross-store-usage-of-items) |

## 可配置预算与计量范围

| 核对项 | Qi 与共享 VM、SDK | Lua 5.4 嵌入 | Wasmtime 50.0.1 嵌入 |
| --- | --- | --- | --- |
| 指令或执行工作 | `ExecutionLimits.max_instructions` 与 checked VM 的 work、调用深度、operand/frame slots 可配置。[limits.rs](F:/qi语言/crates/qi_host_sdk/src/limits.rs) | 宿主可设置 `LUA_MASKCOUNT` hook，按 Lua 指令间隔累计预算并检查控制条件。观察粒度由 count 决定。[调试实现](https://www.lua.org/source/5.4/ldebug.c.html) | 启用 `consume_fuel` 后设置 Store fuel，耗尽可 trap。50.0.1 还公开 `operator_cost`，支持操作符固定成本及按字节、元素、页变化的成本。[Config API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Config.html#method.consume_fuel) |
| 值与空间 | `ValueLimits` 计量逻辑节点、槽、字符串字节、深度，以及累积 stored、reference copies 和 work。`ListPolicy` 约束元素数和数组申请量。workspace 等计数按实现口径解释。[limits.rs](F:/qi语言/crates/qi_host_sdk/src/limits.rs) | `lua_newstate` 接受自定义 allocator，宿主可按实际分配请求计账和拒绝分配。业务节点数、深度及阶段用量需要宿主另行定义。[手册](https://www.lua.org/manual/5.4/manual.html#lua_newstate) · [分配实现](https://www.lua.org/source/5.4/lmem.c.html) | `StoreLimitsBuilder` 可限制每个线性内存、每个 table、实例与内存/table 数量。多个内存各受自己的上限，嵌入者还需选择适用的总量策略。Wasm 栈另有配置。[StoreLimitsBuilder API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.StoreLimitsBuilder.html) · [Config API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Config.html#method.max_wasm_stack) |
| 字符串与跨边界数据 | 可分别配置单 String、逻辑字符串总量、累积 stored string bytes。Input、Run、Output 使用独立计量上下文。[SDK](F:/qi语言/docs/host-sdk/README.md) | 字符串为字节序列。单字符串、输入输出和 UTF-8 业务要求由宿主协议校验，Lua 内部字符串分配还受 allocator 策略约束。[手册](https://www.lua.org/manual/5.4/manual.html#2.1) · [分配实现](https://www.lua.org/source/5.4/lmem.c.html) | Component Model 的 `set_hostcall_fuel` 限制每次 guest→host 调用引起的传输分配，额度约对应字节数。host→guest、跨调用保留数据和单个业务字符串需要额外策略。另可限制同时存活的 component handles。[Store API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Store.html#method.set_hostcall_fuel) |
| 输入输出与服务 | VM 有 stdout 字节限额。Application 另有 argv、文件、输出计划及 I/O 额度，SDK 服务有 JSON、HTTP、SQL 等各自上限。巡检 wire 层另设 import/envelope/response 字节上限。[控制矩阵](F:/qi语言/docs/EXECUTION_CONTROL_MATRIX_401.md) · [产品 limits](F:/qi语言/crates/qi_inspection_core/src/limits.rs) | 宿主 C 函数和输出回调可实施字节与操作数计量。默认 `print` 的实际实现写向输出流，受限产品接入时需要采用自己的输出策略。[基础库实现](https://www.lua.org/source/5.4/lbaselib.c.html) | WASI 支持自定义 stdin/stdout/stderr，业务宿主函数也可实施限长与操作配额。默认 builder 关闭 stdin、丢弃 stdout/stderr，输入输出协议仍由产品接入层定义。[WasiCtxBuilder API](https://docs.rs/wasmtime-wasi/50.0.1/wasmtime_wasi/struct.WasiCtxBuilder.html) |

上述计数对应不同层次。Qi 的逻辑节点与累积工作、Lua allocator 的分配账目、Wasmtime 的 fuel 与线性内存上限，需要分别解释。用相同数字直接比较，会掩盖计量单位和覆盖范围的差异。这一判断依据各 API 的计量定义。[Qi 控制矩阵](F:/qi语言/docs/EXECUTION_CONTROL_MATRIX_401.md) · [Lua allocator](https://www.lua.org/source/5.4/lmem.c.html) · [Wasmtime limits](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.StoreLimitsBuilder.html)

### Qi 当前公开配置

`OperationLimits::default()` 为实验 profile，宿主可以调整。其执行指令上限为 50,000,000，建立对象时生成 60 秒绝对 deadline，stdout 为 0 B，单 String 为 65,536 B，调用深度为 64，operand/frame slots 各为 4,096。每个值的逻辑 nodes/slots 各为 100,000、逻辑字符串为 16 MiB、深度为 32。List 元素上限为 10,000，数组申请量为 256 MiB。[limits.rs](F:/qi语言/crates/qi_host_sdk/src/limits.rs)

Input、Run、Output 各阶段重新计量，共享同一 token 和绝对 deadline。下一次 invoke 重新计量，继续使用旧控制对象会同时保留其 deadline 与取消状态。巡检 `product_profile()` 把执行指令调整为 100,000,000，并提高若干 work 与 stored 配额。产品 wire 层的 import、envelope、response 上限分别为 16、4、20 MiB。[SDK 调用实现](F:/qi语言/crates/qi_host_sdk/src/program.rs) · [产品 limits](F:/qi语言/crates/qi_inspection_core/src/limits.rs)

SDK `Program::compile*` 接受可信源码，编译调用使用普通前端，lowering 与 preparation 有固定有限策略。调用者可配置的编译控制由另一条 `qi_app_runner::compile_application(source, AppLimits, AppControl)` 入口提供。编译入口、运行入口和制品 codec 的控制范围需要分别核对。[控制矩阵](F:/qi语言/docs/EXECUTION_CONTROL_MATRIX_401.md)

## 取消、deadline 与宿主调用

Qi 的受检调用在阶段边界、VM 指令及部分计费访问观察 token 和绝对 deadline。Rust 输入输出闭包、文件系统操作及依赖库调用按其实际检查点合作。SDK 文件服务按 8,192 B 分块检查，SQLite progress 按每 1,000 个 VM 操作观察，HTTP 使用连接、读取和全程超时。已进入一次阻塞调用时，实际返回时机还由对应系统或库决定。[控制矩阵](F:/qi语言/docs/EXECUTION_CONTROL_MATRIX_401.md)

Lua 宿主可在 count hook 中检查取消标记和单调时钟，并通过错误路径或合适的协程 yield 返回控制。count hook 发生于 Lua 函数的指令执行，C 宿主函数、I/O 和耗时库操作需要自身的控制机制。采用错误终止的接入方案，还需核对脚本 `pcall` 的捕获路径，并由宿主维护耗尽后的控制状态。解析、加载和本地调用也要纳入产品整体 deadline 的设计。[Lua hook 契约](https://www.lua.org/manual/5.4/manual.html#lua_sethook) · [受保护调用](https://www.lua.org/manual/5.4/manual.html#pdf-pcall) · [hook 实现](https://www.lua.org/source/5.4/ldebug.c.html)

Wasmtime 提供 fuel 和 epoch 中断，可选择 trap 或异步 yield。epoch deadline 需要嵌入者配置 Store 期限并推动 Engine epoch。fuel/epoch 作用于执行中的 Wasm，阻塞宿主调用需要由宿主处理。异步 WASI 可配合 Future timeout，后端取消及已发生的外部操作仍需按具体服务核对。批量复制等操作的 epoch 观察粒度也受单条操作工作量影响。[中断指南](https://docs.wasmtime.dev/examples-interrupting-wasm.html) · [50.0.1 中断边界](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Config.html#method.epoch_interruption)

同业务接入时，取消结果应与候选状态发布、数据库事务和文件替换共同定义。现有 Qi 巡检和 SDK 已有相应协议及定向验收，Lua、Wasmtime 接入也需要保留这些产品约束。这属于架构判断。[Qi 控制矩阵](F:/qi语言/docs/EXECUTION_CONTROL_MATRIX_401.md) · [431 业务与清理结果](F:/qi语言/docs/CONTINUATION_431_RESULTS.md)

## 能力授权

- Qi 的普通 Typed 通过宿主注入受检值。Application 的文件操作经过 backend，SDK `NoFileServices` 默认返回拒绝，HTTP 默认 origin allowlist 为空，数据库按宿主注册名访问。直接调用 SDK 通用文件服务时，路径授权由调用它的宿主承担。授权范围随公开入口而变化。[SDK](F:/qi语言/docs/host-sdk/README.md) · [服务适配实现](F:/qi语言/crates/qi_host_sdk/src/services/application.rs)
- Lua 可为加载的源码设置 `_ENV`，并由宿主选择开放的标准库和 C 函数。可达的函数、userdata、加载器和环境共同决定实际能力。宿主需要据此建立业务白名单和加载策略。[环境契约](https://www.lua.org/manual/5.4/manual.html#2.2) · [库初始化源码](https://www.lua.org/source/5.4/linit.c.html)
- Wasmtime 按导入链接宿主能力。采用 WASI 时可配置 preopened directory 与权限、环境、标准流和网络地址检查。默认 builder 的 preopens 为空、环境为空、网络地址全部拒绝，时钟和随机源有各自默认实现。自定义 import 的权限由实现该 import 的宿主负责。[WasiCtxBuilder API](https://docs.rs/wasmtime-wasi/50.0.1/wasmtime_wasi/struct.WasiCtxBuilder.html)

## 规则更新、版本与包信任

Qi CLI 已有 semver 解析、`qi.lock`、源码内容摘要及离线包。431 的远程包流程增加 Ed25519 根签密钥目录、签名密钥自动轮换与撤销、有效期和已知最高版本记录。接收者先持久保存已验证的新目录状态，再处理包，离线撤销信息通过新快照送达。本地可信时钟、根公钥和状态保护是该流程的前提。[包契约](F:/qi语言/docs/language-toolchain/PACKAGES_417.md) · [431 密钥生命周期](F:/qi语言/docs/language-toolchain/REMOTE_KEY_LIFECYCLE_431.md)

这些能力位于 CLI 依赖发布与安装流程。直接调用 `Program::compile` 的宿主需要自己选择已授权的源码字节。当前巡检默认业务源码由 `include_str!` 嵌入，`configure_rules` 更新已有程序中的规则回调。把完整远程规则包更新接入该产品，还需要连接验签、编译绑定、候选验证、版本选择和状态迁移。[SDK 编译实现](F:/qi语言/crates/qi_host_sdk/src/program.rs) · [业务源码入口](F:/qi语言/crates/qi_inspection_core/src/lib.rs) · [规则配置](F:/qi语言/crates/qi_inspection_core/src/engine.rs)

Lua 的 `load` 支持文本或二进制模式，嵌入者可把来源策略收窄到文本模式。官方手册说明恶意构造的字节码可使解释器崩溃。业务包签名、版本拒绝、撤销、原子更新与状态迁移需要由发布和宿主系统实现。[加载契约](https://www.lua.org/manual/5.4/manual.html#pdf-load)

Wasmtime 的 Wasm 验证和实例化检查解决模块执行契约，发布者身份和业务版本由分发层管理。预编译 `serialize` 产物的 `deserialize` 是 unsafe API，要求来源为可信、未改动的既有序列化输出，并检查版本兼容。规则交付采用普通 Wasm 或预编译缓存时，分别需要明确验证路径、签名与缓存身份。[Module API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Module.html#method.validate) · [deserialize 契约](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Module.html#method.deserialize)

## 错误定位

| 方案 | 可直接取得的信息 | 产品接入仍要关联的信息 |
| --- | --- | --- |
| Qi | `HostError` 保留 Compile、Lower、Prepare、Bind、Input、Run、Output 阶段，原始 typed kind、可得源码位置和失败前用量。运行错误可映射到编译时保存的 SourceMap。[program.rs](F:/qi语言/crates/qi_host_sdk/src/program.rs) | 请求 ID、业务 revision、规则包摘要、实际运行 profile。`category()` 的兜底值为 `source_failure`，细分原因应结合 stage 与 kind。[控制矩阵](F:/qi语言/docs/EXECUTION_CONTROL_MATRIX_401.md) |
| Lua | `lua_pcall` 提供受保护错误返回，`luaL_traceback` 可生成源码名、行号和调用栈。保留的调试信息决定可呈现范围。[辅助库实现](https://www.lua.org/source/5.4/lauxlib.c.html) · [手册](https://www.lua.org/manual/5.4/manual.html#lua_pcall) | 结构化阶段、预算类别、当前包身份及业务字段路径，需要宿主错误协议统一。 |
| Wasmtime | trap/error 可携带 `WasmBacktrace`，frame 提供模块、函数索引和可得偏移。源文件与行号依赖可用的 DWARF 信息。[Backtrace API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.WasmBacktrace.html) · [FrameInfo API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.FrameInfo.html) | 原始业务源码、guest 编译器及参数、模块摘要、ABI/WIT 版本、宿主服务错误与请求上下文，需要分发与宿主层关联。 |

## Windows 与 Android 当前适配

| 方案 | 可确认的平台事实 | 同一巡检业务的证据范围 |
| --- | --- | --- |
| Qi | 431 已交付 Windows x64 CLI、VSIX 和双 ABI Android APK。Windows r3 CLI 11 项、真实编辑器 6 阶段通过，普通安装升级和关闭验收通过。Android 自动 UI 完成 16 阶段，独立完整制品核验通过 928 项。[431 报告](F:/qi语言/docs/CONTINUATION_431_RESULTS.md) | Windows 使用本轮现有 x64 环境。Android 实际运行设备为 API 35、x86_64、4 KiB 页 AVD，双 ABI native 库有 16 KiB ELF 对齐记录。arm64 真机和不同 Android 页大小的运行验证仍需对应设备证据。[431 报告](F:/qi语言/docs/CONTINUATION_431_RESULTS.md) |
| Lua 5.4 | 官方以源码分发，采用 ISO C，支持在具备相应 C 编译器的平台构建。[官方构建说明](https://www.lua.org/manual/5.4/readme.html) | 本次材料覆盖官方嵌入 API 与构建方式。Windows 产品打包、Android NDK/JNI、ABI 和生命周期接入属于同业务实现与验收工作。这是基于源码分发方式的接入判断。 |
| Wasmtime | 当日官方表把 `x86_64-pc-windows-msvc` 列为 Tier 1，把 `aarch64-linux-android`、`x86_64-linux-android` 列为 Tier 3，后两者缺少表中列出的 CI testing 与 full-time maintainer 条件。[官方支持层级](https://docs.wasmtime.dev/stability-tiers.html) | 表中层级是上游项目支持范围。当前巡检采用 Wasmtime 的 Windows/Android 包体、安装、调用、页面交互和业务持久化验证均留待实际接入。 |

431 的核心 CI、共享 VM 与 Android 数量为既有验收记录。本次比较完成源码审阅和官方资料核对，Lua、Wasmtime 的同业务执行、资源消耗和交付包数据仍待测量。当前证据支持讨论已有集成与需补工程，运行速度和整体安全等级需要各自的可比验收数据。[431 报告](F:/qi语言/docs/CONTINUATION_431_RESULTS.md)

## 接入工作的架构判断

- 延续现有 Qi 巡检时，可复用已接入的签名绑定、分阶段计量、DTO 转换和候选状态协议。完整规则远程更新仍需把 CLI 包信任连接到产品的加载、迁移与发布流程。[SDK](F:/qi语言/docs/host-sdk/README.md) · [431 包信任](F:/qi语言/docs/language-toolchain/REMOTE_KEY_LIFECYCLE_431.md)
- 采用 Lua 时，接入重点是把动态值、allocator、hook、受保护调用与所选宿主库组合成同一业务契约。对外报告应计入这部分适配、调试与更新系统的工作。[Lua 手册](https://www.lua.org/manual/5.4/manual.html) · [Lua 分配实现](https://www.lua.org/source/5.4/lmem.c.html)
- 采用 Wasmtime 时，接入重点是 guest 语言与编译工具链、Core ABI 或 WIT、fuel/epoch/内存与数据传输配置，以及平台构建。现成运行时原语可以承担多项控制，业务发布和持久化协议继续由产品实现。[Instance API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Instance.html) · [Store API](https://docs.rs/wasmtime/50.0.1/wasmtime/struct.Store.html) · [支持层级](https://docs.wasmtime.dev/stability-tiers.html)

## 来源与复核入口

官方网页原文已按核对时点保存为 19 份 HTML。清单记录 URL、最终 URL、HTTP 状态、抓取时间、字节数与 SHA256，同时记录 12 份公开本地输入的摘要。原文位于 `target/verification/advantage-evidence-20261117/research/`，文件名前缀为 `runtime-comparison-`。[来源及摘要清单](F:/qi语言/target/verification/advantage-evidence-20261117/research/runtime-comparison-sources.json)

| 来源组 | 用途与主要入口 |
| --- | --- |
| Qi SDK 与调用源码 | 编译信任边界、Program 身份、值契约、运行预算和结构化错误。[SDK](F:/qi语言/docs/host-sdk/README.md) · [program.rs](F:/qi语言/crates/qi_host_sdk/src/program.rs) · [limits.rs](F:/qi语言/crates/qi_host_sdk/src/limits.rs) |
| Qi 控制和历史实测 | 401 的分入口控制审计及组合验收，431 的 Windows、Android、CI 和包信任结果。[401 矩阵](F:/qi语言/docs/EXECUTION_CONTROL_MATRIX_401.md) · [431 报告](F:/qi语言/docs/CONTINUATION_431_RESULTS.md) |
| Lua 官方资料 | 5.4 手册、readme，以及 ldebug、lmem、linit、lbaselib、lauxlib 的 5.4.9 官方源码。[手册](https://www.lua.org/manual/5.4/manual.html) · [构建说明](https://www.lua.org/manual/5.4/readme.html) · [源码入口](https://www.lua.org/source/5.4/)
| Wasmtime 官方发布与指南 | 50.0.1 发布身份，中断机制与当日平台支持状态。[发布页](https://github.com/bytecodealliance/wasmtime/releases/tag/v50.0.1) · [中断指南](https://docs.wasmtime.dev/examples-interrupting-wasm.html) · [支持层级](https://docs.wasmtime.dev/stability-tiers.html) |
| Wasmtime 50.0.1 官方生成 API | 固定版本的 Config、Store、StoreLimitsBuilder、Module、Instance、WasmBacktrace、FrameInfo、component bindgen 和 WasiCtxBuilder。[运行时 API](https://docs.rs/wasmtime/50.0.1/wasmtime/) · [WASI API](https://docs.rs/wasmtime-wasi/50.0.1/wasmtime_wasi/struct.WasiCtxBuilder.html) |
