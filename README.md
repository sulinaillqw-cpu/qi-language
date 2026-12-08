# Qi（鳍） v1.0

> [English README](README_EN.md) · [AI 速查卡 (`llms.txt`)](llms.txt) · [在线 WASM Playground](https://sulinaillqw-cpu.github.io/qi-language/) · [3 分钟零环境上手](docs/QUICKSTART.md) · [最新版本下载](https://github.com/sulinaillqw-cpu/qi-language/releases/latest)

**Qi（鳍）** 是一门面向软件宿主与 AI Agent 的**确定性安全沙箱业务规则与策略引擎语言（Deterministic Sandboxed Policy & Business Cartridge Engine）**。

通过 `.qi` 编写清晰可审计的业务规则与安全策略，既可直接作为单文件工具运行，也可编译为 **Ed25519 签名的 `.lybc` 规则卡带**，以微秒级延迟、严格受控的资源预算安全嵌入 Python、Node.js/TypeScript、Go、C#/.NET、Java 与 Rust 宿主程序。

---

## 一、Qi（鳍）是什么？解决什么问题？

在金融定价、风控审批、运维变更门禁以及 **AI Agent 工具调用护栏（MCP / Function Calling）** 场景中，直接把脚本语言（如 Python/JS）嵌入主服务通常面临四大难题：**死循环拖垮宿主、正则表达式 ReDoS 攻击、隐式文件/网络副作用、以及规则热更新难以验证回滚**。

**Qi（鳍）的核心价值：**
1. **绝对可控，不失控不崩宿主**：每次执行均受指令数、工作量、槽位、调用深度、绝对 deadline 与取消令牌的协作式管控；超时或死循环毫秒级熔断，且不泄露中间态、不污染已提交数据。
2. **强确定性与零 `unsafe` 安全内核**：无隐式文件/网络/时钟副作用，内置线性时间防 ReDoS 正则（`qi_std.pattern`）、精确无漂移定点数（`qi_std.decimal`）、拒收重复键防走私的 JSON 解析器（`qi_std.json`）与 SSRF 出站识别（`qi_std.net`）。
3. **极轻运行、热切可回滚**：峰值内存 ~9 MiB、无 GC 抖动；支持 Ed25519 根信任签名、多租户隔离、**Shadow 影子双跑字段级 Diff 对比**、历史黄金数据集回放（`qi replay`）与连续故障自动回滚。
4. **全新电脑零环境开箱即用**：官方发布包中的 Windows `qi.exe` 采用静态 CRT（无需 VC++ 运行库），Linux `qi` 采用 `musl` 全静态链接（不依赖宿主机 glibc 版本），且整套 `qi_std` 标准库已内嵌在可执行文件中——**无需安装 Rust、Python 或 Node**。

---

## 二、全新电脑 30 秒零环境上手（Windows / Linux / macOS）

### 一键自动安装（带 `SHA256SUMS.txt` 强制校验）

**Windows（PowerShell）：**
```powershell
irm https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.ps1 | iex
```

**Linux x64 / macOS arm64（POSIX `sh`）：**
```bash
curl -fsSL https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.sh | sh
```

也可前往 **[GitHub Releases（Latest）](https://github.com/sulinaillqw-cpu/qi-language/releases/latest)** 手动下载对应系统压缩包并解压：

- **Windows x64**：`qi-enterprise-<version>-windows-x64.zip`（静态 CRT，无需 Rust 与 VC++ 运行库）
- **Linux x64**：`qi-enterprise-<version>-linux-x64.tar.gz`（`musl` 全静态主程序，任意主流发行版解压即跑）
- **macOS arm64**：`qi-enterprise-<version>-macos-arm64.tar.gz`（仅依赖系统自带基础库）

安装或解压后直接运行（无需任何额外依赖或 `qi.toml` 工程配置）：

```bash
# 1. 5 秒命令行即时求值 & 交互式终端 REPL
./bin/qi eval "[10, 20, 30][1] + 22"                  # -> 42
./bin/qi eval 'f"7 % 3 = {7 % 3}"'                    # -> 7 % 3 = 1
./bin/qi repl                                         # 交互式持久会话（自动挂载 qi_std）

# 2. 直接运行单文件 .qi 规则，或输出函数级指令热点剖析
./bin/qi run policies/packs/sql_readonly.qi
./bin/qi run policies/packs/sql_readonly.qi --profile

# 3. 启动零依赖本地交互式 Web Playground（Shadow 双跑 Diff + 热点条形图，http://127.0.0.1:8788）
./bin/qi playground

# 4. 离线回放与确定性指令预算基准测试（26 条官方 AI Agent 护栏用例）
./bin/qi replay \
  --source policies/ai_agent_security_pack.qi \
  --dataset policies/golden_ai_agent_security_pack.jsonl
./bin/qi bench \
  --source policies/ai_agent_security_pack.qi \
  --dataset policies/golden_ai_agent_security_pack.jsonl --iterations 20
```

> Windows PowerShell 下把 `./bin/qi` 替换为 `.\bin\qi.exe` 即可。想用 **Python 免编译 `.whl`** 或 **Node.js / Claude Desktop / Cursor MCP 安全护栏代理 `.tgz`**，详见 [3 分钟零 Rust 上手指南](docs/QUICKSTART.md)。

---

## 三、发布包内含能力全景

| 能力模块 | 包内对应位置 | 具体作用与适用场景 |
| --- | --- | --- |
| **零依赖单文件 `qi` 工具链** | `bin/qi` / `bin/qi.exe` | 单文件 `check`/`run`/`fmt`（词法等价校验+空格规范化格式化器）、`qi eval`、`qi repl`、`qi run --profile` 热点剖析、`qi run --trace [--json]` 决策调用树与 OpenTelemetry OTLP Span 导出、`qi test --filter/--metrics/--coverage/--json/--max-instructions` 确定性行/分支覆盖率、`qi fuzz` 确定性边界/对抗模糊测试、`qi spec --ai`（内嵌 `llms.txt`）、`qi fix` 自动修复导入/拼写/语法、`qi mcp` 原生零 `unsafe` 编程智能体 MCP Server（6 工具内存热缓存）、`qi bench`、`qi playground`、`qi replay`、`qi cartridge`、`qi hub serve`、`qi lsp`（Semantic Tokens 语义高亮 + Inlay Hints + 语义字段补全 + Quick Fix + 大工程无卡顿重命名）/`qi dap` |
| **内置标准库 `qi_std`** | 已内嵌于 `qi` 与 `libraries/qi_std/` | `decimal`（受检定点数，5 种舍入）、`pattern`（Thompson NFA 线性防 ReDoS 正则，支持 `(?i)`/`(?:...)`）、`json`（有界 RFC 8259 解析、拒收重复键、点路径提取与安全构造 Builder API）、`codec`（RFC 3629 UTF-8 / RFC 4648 Hex / Base64 / Base64URL / RFC 3986 URL 编解码）、`hash`（零 `unsafe` NIST FIPS 180-4 SHA-256、RFC 2104 HMAC-SHA256、固定时间 `constant_time_eq` 与 FNV-1a 32-bit 分片哈希；在共享字节码 v14 下由受检 VM 原生原语与位运算微秒级加速，按 64 字节块精确计量工作量并支持取消/超时）、`jwt`（零 `unsafe` RFC 7519 JWT 解析、强制 `alg=="HS256"` 验签/签发与 `exp`/`nbf` 校验，可在默认 10 万指令 `--bounded` 内直接完成）、`net`（URL/IPv4/CIDR/混淆 IP SSRF 防护）、`datetime`（纯逻辑 UTC/工作日/变更窗）、`text`（含 `split`/`replace_all`/`pad_left`/`pad_right`/`lines`）、`list`（含闭包 `map`/`filter`/`any`/`all`/`fold`/`flat_map`/`take_while`/`drop_while`/`slice`/`count_where`/`dedup`/`sort_int`/`sort_string`） |
| **开箱即用 AI 安全策略包** | `policies/` | 6 大安全域总策略包（SQL / SSRF / DLP / Shell / Finance / CMDB，26 条黄金用例）+ 4 个可独立组合的模块化策略包（`policies/packs/`） |
| **多语言原生 SDK** | `sdk/`、`native/`、独立 `.whl` / `.tgz` | Python (`ctypes` + `QiToolGuard` + 免 Rust 预编译 `.whl`)、Node.js/TS (`N-API` + `qi-mcp-guardrail` 预编译 `.tgz`)、Go (`cgo` 高并发网关)、C#/.NET 9 (`P/Invoke`)、Java (`JNI`) |
| **MCP 代理与 AI 框架集成** | `examples/mcp_guardrail_proxy/`、`examples/integrations/` | 零依赖 Stdio MCP 安全护栏代理、Streamable HTTP/SSE MCP 网关、Cursor / Claude Desktop 配置模板、OpenAI / Anthropic / LangGraph 适配器 |
| **VS Code 编辑器扩展** | `editors/vscode-qi/` | 语法高亮（含 `r"..."`/`f"..."`/`%`）、独立单文件与工程级 LSP、内置 `qi_std` 补全、格式化、跨文件重命名与 DAP 断点调试 |

---

## 四、技术架构与语言特性

```text
src/*.qi ──► qi_frontend（词法 / 语法 / 语义 / 模块 / 泛型单态化 / 拼写纠错 / 导航）
                │
                ▼
          lyi_hir::TypedProgram（共享 Typed IR）
                │
                ▼
          lyi_bytecode::VerifiedProgram（v10–v15 受检字节码）
                │
                ▼
          lyi_vm（受检虚拟机：内联标量 / 32路持久化分块 List / 扁平调用栈 / 协作额度控制）
                │
        ┌───────┼──────────────────┬──────────────────┬──────────────────┐
        ▼       ▼                  ▼                  ▼                  ▼
     qi_cli  qi_host_sdk    qi_runtime_capi / jni  qi_app_runner  qi_inspection_core
    (LSP/DAP (多租户治理      / napi (Python/Node  (Windows/Unix  (SQLite v1/v2迁移)
     replay   Schema JSON     /Go/C#/Java 原生绑定) 安全本地I/O)         │
     Hub/PG   计量与热切)                                           ┌────┼────┐
     Release)                                                      Win  And Apple
```

- **现代强类型语法**（[语言参考](docs/language-reference/REFERENCE.md)）：`Int`（受检 `i64`，支持 `%`/`%=`、受检 64 位位运算 `&`/`|`/`^`/`<<`/`>>`/`~` 及复合位赋值、`0xFF`/`0b1010`/`0o755`/`1_000_000`）、`Float`（有限 `f64`）、`Bool`、`String`（UTF-8、`r"..."`、`f"hello {name}"`）、`Unit`（支持无值早退 `return`）、内置泛型 `Option<T>` / `Result<T, E>`（自动推导返回类型，支持 `return Result::Ok(v)` / `Result::Err(e)` / `Option::None`）与后缀 `?` 错误传播（跨 `Result<T, E>`、`Option<T>`、`ResultInt`/`OptionInt` 及全部 `qi_std` 结果枚举无缝链式传播）、名义 `struct`/`enum` 与展开更新 `User(role: "admin", ..u)`、值表达式 `if` / `if let` 与穷尽 `match`（标量字面量 / `|` 多模式 / `if` 守卫）、不可变持久化 `List<T>` 与 `Map<K, V>`、`module`/`import` 与 `pub`/`priv` 封装、泛型单态化、闭包与词法等价规范化格式化器。
- **多租户受控治理**（[宿主 SDK](docs/host-sdk/README.md)）：`qi_host_sdk` 对输入构造、VM 执行与输出解码分阶段记账；`MultiTenantRuleRegistry` 支持 Ed25519 根信任 `keys.json` 密钥轮换与防回滚、`Arc` 原子热切、隔离预算 Shadow 双跑与一键 Promote、SIEM JSONL/Webhook 审计与 Prometheus 指标导出。
- **跨端共享业务与安全存储**（`qi_inspection_core`）：同一份 Qi 业务源码（[apps/inspection-records/src/main.qi](apps/inspection-records/src/main.qi)）经 Rust `qi_inspection_core`（SQLite `journal_mode=DELETE`、`synchronous=FULL`、孤儿 WAL 拒开、SHA-256 冷备与 `BEGIN IMMEDIATE` 原子 v1→v2 迁移及故障回滚）接入 Windows 桌面、Android（JNI/Kotlin）与 Apple（C ABI + Swift Package）。

---

## 五、性能优化实测（同口径 445 巡检先导基准）

在保持既有受检资源契约、99 项共同业务用例与全量回归测试 100% 通过的前提下，共享 VM 完成四项核心优化：**标量内联免堆分配**、**32 路结构共享持久化分块 `List`**、**扁平可复用调用帧槽位栈**、以及 **deadline 时钟检查节流（取消标志仍逐指令检查）**。

在 Windows x64 上使用与需求 445 相同的长驻基准控制器（3 进程 × 5 批 × 10 次调用）实测对比：

| 场景（批平均 p50，单位 µs） | 优化前（445 基线） | 优化后（446） | 加速比 |
| --- | ---: | ---: | ---: |
| `add-10` | 487.60 | **103.39** | **4.72×** |
| `edit-10` | 523.52 | **112.70** | **4.65×** |
| `filter-10` | 161.13 | **36.65** | **4.40×** |
| `import_replace-10` | 1,416.24 | **334.77** | **4.23×** |
| `add-100` | 4,348.51 | **1,038.22** | **4.19×** |
| `edit-100` | 4,797.09 | **1,130.33** | **4.24×** |
| `filter-100` | 1,570.13 | **368.25** | **4.26×** |
| `import_replace-100` | 16,570.68 | **4,052.51** | **4.09×** |
| 长驻整轮 CPU（`ready→done`） | 1,781–1,813 ms | **422–438 ms** | **~4.15×** |
| 长驻生命周期峰值内存 | 8.77 MiB | **8.98 MiB** | 持平 |

> 客观边界：Qi（鳍）当前采用受检字节码解释执行，绝对延迟仍高于原生编译的 Go / .NET JIT；其核心取舍在于极低内存（~9 MiB）、强确定性与细粒度指令/工作量/取消控制。完整对照见 [QI_COMPARISON_PILOT_20261117.md](docs/QI_COMPARISON_PILOT_20261117.md)。

### 决策系统吞吐、多租户压测与字节码 v14/v15 高频原语实测（v1.0.0，Windows x64 Release）

| 基准项目 | 实测规模与配置 | 确定性指令数 | 吞吐 / 延迟（P50 / P95） | 性能提升与隔离结果 |
| --- | --- | ---: | --- | --- |
| **v15 完整 JWT HS256 签发**（`jwt.sign_hs256`） | Header+Payload+HMAC-SHA256+Base64URL（30 轮） | **`61`** | **6 µs** / **8 µs**（~16 万次/秒） | 相比 v0.7 提速 **~3,000×**，比 v0.8 再快 **~25×** |
| **v15 完整 JWT HS256 验签**（`jwt.verify_hs256`） | 分段+Base64URL+防走私 JSON+`alg`+`exp`+定长验签 | **`8,315`** | **331 µs** / **341 µs** | 比 v0.8（1.05 ms / 36,341 指令）再快 **3.2×**，相比 v0.7 累计提速 **55.6×** |
| **v15 Base64URL / 文本切分** | `base64url_encode` / `base64url_decode` / `text.split` | `6` / `27` / `122` | **1 µs** / **2 µs** / **6 µs** | 提速 **57× ～ 145×**，64B 分块计量 + 零 `unsafe` |
| **v14 原生受检密码学**（`hash.*`） | `sha256("abc")` / `hmac_sha256` / `constant_time_eq` | `6` / `8` / `8` | **1 µs** / **2 µs** / **1 µs** | SHA-256 提速 **~4,600×** · HMAC-SHA256 提速 **~8,600×** |
| **10k 黄金决策回放**（`qi replay`） | 10,000 条规则用例（单线程） | `95,765,692`（均值 `9,576`） | **1,968–2,633 RPS** · **414–577 µs** | 10,000/10,000 全匹配，跨版本漂移 `±0` |
| **40k 多租户 C ABI 压测**（`benchmark_10k_soak.py`） | 40,000 次调用 · 8 并发 · 80 次签名热切 · 120 次死循环熔断 | 硬熔断精准隔离 | **9,920 RPS** · **758 µs** / **1.22 ms** | 稳态 RSS `~36 MiB`，**`live_handles = 0`** |
| **浏览器零安装 WASM Playground**（`qi_wasm.wasm`） | `wasm32-unknown-unknown`（1.73 MiB，纯前端无后端） | JWT 签发+验签+JSON 提取 `12,238` | 毫秒级浏览器沙箱执行 + Shadow 双跑 Diff | 100% 离线无 CDN，Node.js / 浏览器零环境运行 |

---

## 六、平台验证矩阵（如实声明边界）

| 平台 / 目标 | 当前已实现内容 | 已验证范围 | 仍需目标硬件/外部环境的验收项 |
| --- | --- | --- | --- |
| **Windows x64** | 静态 CRT 零依赖 `qi.exe`、C ABI / JNI / N-API 原生库、Python/Node/.NET 9/Java SDK、AI/MCP 样板、VS Code 扩展、桌面巡检应用、SQLite v1/v2 迁移 | 全工作区测试、`qi_inspection_core --release`、111 项兼容契约（v10–v14）、`qi_std` 23 项测试、四语言熔断与零泄漏、静态导入表与零环境隔离实测、10k/40k 压测与 v14 密码学基准 | Go cgo 本地未装 Go（已由 Ubuntu/macOS CI 实测）；商业 EV 代码签名 |
| **Linux x64 & macOS arm64** | Linux `musl` 全静态 `qi` + Ubuntu 22.04 兼容 `.so`、macOS arm64 `qi` + `.dylib`、Go cgo 网关、Python `.whl` / Node `.tgz`、`qi_inspection_apple` + Swift Package / XCFramework | GitHub Actions Ubuntu & macOS arm64 CI：全量原生构建、零环境包验证、`qi_std`、策略包回放、Python/Node/Java/Go cgo 网关、MCP 网关、预编译 wheel 独立验包、macOS `swift test` 与 XCFramework | iOS / iPadOS 真机签名与 SwiftUI 界面运行 |
| **Android** | JNI 桥接、Kotlin/Gradle 工程、16 KiB ELF 对齐、Release 签名与 ProGuard 配置、真机核验脚本 | API 35 x86_64 模拟器托管 CI 16 阶段 UI 验收、离线双 ABI 16 KiB 对齐核验 | 物理 arm64 手机与真实 16 KiB 页设备实机运行、正式 Release Keystore 签名归档 |
| **公共生态** | 自建签名 HTTP Registry（`qi deps publish/serve`）、`qi release sign/verify`、`qi self-update --check` | 本地真实 TCP/HTTP 端到端测试、防降级/防篡改测试、v1→v2 迁移与故障回滚测试 | 公网域名托管服务、PyPI/npm 官方源发布、外部长期生产数据 |

---

## 七、开发者源码构建（开源独立克隆一键构建）

外部开源贡献者克隆本仓库后，只需运行一行跨平台引导脚本即可从仓库内自带的 SHA-256 校验快照（`_ci/shared-source/MANIFEST.json`）初始化同级共享虚拟机目录 `../lianyi编程语言`，无需任何私有仓库权限：

```bash
git clone https://github.com/sulinaillqw-cpu/qi-language.git
cd qi-language

# 1. 跨平台校验并初始化同级共享运行时快照（Windows / Linux / macOS 通用）
python3 scripts/bootstrap-source-build.py

# 2. 直接编译并测试
cargo build --release -p qi_cli
cargo test --workspace
```

在 Windows PowerShell 上打包全套静态 CRT 零环境发布包与运行离线企业回归门禁：

```powershell
$env:PATH = (Join-Path $env:USERPROFILE '.cargo\bin') + ';' + $env:PATH

# 构建 qi CLI 与多语言动态库（静态 CRT 零 VC++ 依赖）
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release -j 2 -p qi_cli -p qi_runtime_capi -p qi_runtime_jni -p qi_runtime_napi --offline

# 运行全套离线企业回归门禁（含 qi_std 24/24、四语言 SDK、MCP 网关、预编译 wheel 验包）
.\scripts\verify-enterprise-suite.ps1 -Offline

# 打包并执行零环境裸机包验证
python scripts\stage-release-archive.py --version 1.0.1 --target windows-x64 --package-sdks --verify-wheel
python scripts\verify-zero-env-package.py --archive target\release-bundle\qi-enterprise-1.0.1-windows-x64.zip --target windows-x64
```

### 工作区目录与关键文档
- **核心 Crate**：`crates/qi_frontend`（前端）· `crates/qi_cli`（CLI/LSP/DAP/Hub/Playground）· `crates/qi_host_sdk`（嵌入式治理 SDK）· `crates/qi_runtime_{capi,jni,napi}`（多语言原生桥接）· `crates/qi_app_runner`（受限本地 I/O）· `crates/qi_inspection_{core,desktop,android,apple}`（跨端巡检业务与 SQLite 安全存储）
- **使用文档**：[3 分钟上手指南](docs/QUICKSTART.md) · [语言参考](docs/language-reference/REFERENCE.md) · [标准库 `qi_std`](libraries/qi_std/README.md) · [工具链指南](docs/language-toolchain/README.md) · [宿主 SDK 文档](docs/host-sdk/README.md) · [官方策略包](policies/README.md) · [AI 框架集成](examples/integrations/README.md) · [开源协议 MIT](LICENSE)
