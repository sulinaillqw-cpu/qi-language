# Qi 仓库导览（已验证生产代码 vs 历史归档文档）

为避免新开发者或评审者混淆当前主线代码与早期过程档案，本索引明确区分各目录身份：

## 一、当前活跃主线（`v1.9.0`，已编译验证）

| 路径 | 角色 | 状态 |
| --- | --- | --- |
| `crates/qi_frontend`、`crates/qi_cli`、`crates/qi_jit`、`crates/qi_wasm` | Qi 编译器前端（含 `.lybc v17` 一等不可逃逸 `BytesView`、编译期 `.rodata_tbl` Auto-AC 降级、可达函数 Tree-Shaking DCE、进程级 `qi_std` AST 缓存、`const` / `@layout(c)` / 一等 `policy table`）、CLI/LSP/DAP/MCP（含 `--artifact-version 16|17`、默认 SHA-256 `.qi-cache` 磁盘缓存、按需 300s 自动退出 `qi daemon`、`qi bindgen` 泛型 `rust-bridge` 与双轨零漂移 `jin-bridge`）、原生 x86-64/ARM64 无箱 Frame JIT（含 `.lybc v17` `BytesView` + `AcDfaFast16` / `ADRP+ADD` `.rodata_tbl` Auto-AC DFA）与 WASM 运行时 | ✅ 活跃主线 (`v2.0-M2`) |
| `crates/qi_host_sdk`、`crates/qi_runtime_capi`、`crates/qi_runtime_napi`、`crates/qi_runtime_jni` | 嵌入式宿主 SDK（含 `v2.0` `cartridge_v2` / `agent_loop` / `jqn_client` / `invoke_view_pod`、`non_matrix_math`、`NodeVault` 二阶马尔可夫预取 + `SemanticVaultRouter` 热冷联动 & Jin `lyi-cabi/1.0`）与 C ABI / N-API（含 `qi_runtime_invoke_view`、`qi_runtime_*_qicart_v2_*`、`qi_runtime_agent_*`、`qi_runtime_jin_*` 与 `QiMachineProfile128`，严格 `live_handles = 0`） | ✅ 活跃主线 |
| `examples/psr_typed_workflow_v2/`、`examples/wuma_v44_unified_v2/` | `v2.0-M1/M2` 双旗舰下游即插即用落地套件：PSR-Ziyan 6 域零 JSON 强类型工作流 + `psr_liucheng_dropin.qi`（泛型 `Result`/`Option`/`Map` 彻底替换位打包），以及 Wuma v44/v45 单源双轨网关（Track A `MachineProfileFrame` W^X JIT + Track B `QI_BIN_ABI_V1` SSRF，实测 `lyi.exe build --opt=2` 外部目录零修改 100 万次双轨 `0 B` 漂移） | ✅ 实机全绿 |
| `libraries/qi_std/` | 官方标准库（`decimal`、`math`、`jin_abi` 含 128B `MachineProfileFrame` / `TensorView128` / `SnapGuardPod64`、`json`/`pattern`/`bytes`/`hash`/`codec`/`jwt`/`datetime`/`net`/`text`/`list`/`set`，已内嵌进 `qi.exe` 与 `qi_wasm` 自动挂载） | ✅ `qi test` 29/29 全绿 |
| `libraries/qi_ext/` | 官方领域外库（`code_lint`、`curriculum`、`guardrails`、新增 `compute_policy` 硬件无关异构算力路由 20 画像 20/20 命中，0 字节内嵌核心/WASM） | ✅ 活跃主线 |
| `examples/jin_tier2_math_bridge/`、`scripts/verify-jin-tier2-interop.ps1` | Qi v1.9.0 ↔ Jin v30.1 5 大 Tier-2 数学库（`pga3d`/`spectral_ops`/`tensor_net`/`symplectic_lie`/`ball_linalg`）实机零 JSON 联调 + 离线 SHA-256 录播回放 | ✅ 实机 6/6 全绿 |
| `sdk/` | Python (`ctypes`)、Node (`N-API`)、Go (`cgo`)、Java (`JNI`)、C99 宿主绑定与回归测试（含批量零拷贝 Frame、`route_math_op` 与 `JinLibrary`/`JinBoundSymbol`） | ✅ 活跃主线 |
| `docs/language-reference/REFERENCE.md` | 与 `v1.9.0` 严格同步的完整语言与 CLI 参考手册 | ✅ 最新权威文档 |
| `scripts/bench/` | 与 `README.md` 逐项对应的一键可复现基准测试套件（区分“进程内常驻”、“冷启动/缓存/Daemon”与“CLI 含冷启”三口径） | ✅ 一键复现 |
| `dist/qi-toolchain-1.9.0-windows-x64/` | 与 `v1.9.0` 对齐的最新可执行发行包（详见 `dist/README.md`） | ✅ 最新发行包 |
| `native_bootstrap/` | 零 Rust / 零 CRT / 零 OpenSSL 纯 Jin + 纯 Qi 自举底座（PE 仅导入 `kernel32.dll + shell32.dll`，`SHA-256(C2) == SHA-256(C3)`，内置纯 Jin RFC 8032 Ed25519 `verify-qicart` / `run-qicart` 8/8 对抗全绿并现场 `5.36 ms` 验签 Wuma `wuma_v45_policy.qicart`） | ✅ 全绿（零 Rust 路线） |

## 二、受保护的回归夹具与历史归档

- **`verification/`（仅保留被自动化测试、CI 与治理契约保护的核心验证套件）**：`verification/compatibility/`（v10–v17 兼容策略与冻结夹具）、`verification/artifact-v10/`、`verification/config-checker/`、`verification/for-semantics/`、`verification/inspection-records/`（含 SQLite 崩溃/v1→v2 迁移夹具与 Android 16 KiB 检查脚本）、`verification/releases/`（历史冻结发布证据，按 `GEMINI.md` 永久保留）、`verification/benchmark_10k_soak.py`、`verification/ci-394/`、`verification/ci-424/`、`verification/shared-inputs/`、`verification/gomoku-budget/`、`verification/snapshot-preview/`。
- **`dist/`**：本地发行包目录（Git 中仅跟踪 [dist/README.md](../dist/README.md) 索引，二进制归档按 `GEMINI.md` 保留在本地磁盘），最新发行包为 `dist/qi-toolchain-1.9.0-windows-x64.zip`。
- **已清理**：早期 `v0.1–v0.3` 遗留的 24 个根目录过程文档/AI 上下文转储、92 个 `docs/` 早期迭代日志以及 2,652 个零引用旧压测碎片已从工作区与 GitHub 仓库彻底移除，避免误导新开发者。
