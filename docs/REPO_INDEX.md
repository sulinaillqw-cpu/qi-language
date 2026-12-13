# Qi 仓库导览（已验证生产代码 vs 历史归档文档）

为避免新开发者或评审者混淆当前主线代码与早期过程档案，本索引明确区分各目录身份：

## 一、当前活跃主线（`v1.9.0`，已编译验证）

| 路径 | 角色 | 状态 |
| --- | --- | --- |
| `crates/qi_frontend`、`crates/qi_cli`、`crates/qi_jit`、`crates/qi_wasm` | Qi 编译器前端（含可达函数 Tree-Shaking DCE、进程级 `qi_std` AST 缓存、`const` / `@layout(c)` / 一等 `policy table` / 编译器自动 AC 融合）、CLI/LSP/DAP/MCP（含默认 SHA-256 `.qi-cache` 磁盘缓存、按需 300s 自动退出 `qi daemon`、`lto="thin"+strip` 瘦身）、原生 x86-64/ARM64 无箱 Frame JIT 与 WASM 运行时（含 `qi_std.jin_abi` & `qi_std.math`） | ✅ 活跃主线 (`v1.9.0`) |
| `crates/qi_host_sdk`、`crates/qi_runtime_capi`、`crates/qi_runtime_napi`、`crates/qi_runtime_jni` | 嵌入式宿主 SDK（含 `non_matrix_math`、`NodeVault` 二阶马尔可夫预取 + `SemanticVaultRouter` 热冷联动 & Jin v30.1 `lyi-cabi/1.0`）与 C ABI / N-API（含 `qi_runtime_jin_*` 动态加载实机 Jin DLL 与 `qi_runtime_math_route_frame`，Python/Node SDK 全面齐平，零句柄泄漏） | ✅ 活跃主线 |
| `libraries/qi_std/` | 官方标准库（`decimal` 含 `from_cents`/`format`/`unwrap_or`/`add_or`/`sub_or`、`math` 含 `Point3D`/`Motor3D::from_rotation_{x,y,z}`/`Ball64::from_interval`、`json`/`pattern`/`bytes`/`hash`/`codec`/`jwt`/`datetime`/`net`/`text`/`list`/`set`/`jin_abi`，已内嵌进 `qi.exe` 与 `qi_wasm` 自动挂载） | ✅ `qi test` 29/29 全绿 |
| `libraries/qi_ext/` | 官方领域外库（`code_lint`、`curriculum`、`guardrails`，与核心 VM 解耦） | ✅ 活跃主线 |
| `examples/jin_tier2_math_bridge/`、`scripts/verify-jin-tier2-interop.ps1` | Qi v1.9.0 ↔ Jin v30.1 5 大 Tier-2 数学库（`pga3d`/`spectral_ops`/`tensor_net`/`symplectic_lie`/`ball_linalg`）实机零 JSON 联调 + 离线 SHA-256 录播回放 | ✅ 实机 6/6 全绿 |
| `sdk/` | Python (`ctypes`)、Node (`N-API`)、Go (`cgo`)、Java (`JNI`)、C99 宿主绑定与回归测试（含批量零拷贝 Frame、`route_math_op` 与 `JinLibrary`/`JinBoundSymbol`） | ✅ 活跃主线 |
| `docs/language-reference/REFERENCE.md` | 与 `v1.9.0` 严格同步的完整语言与 CLI 参考手册 | ✅ 最新权威文档 |
| `scripts/bench/` | 与 `README.md` 逐项对应的一键可复现基准测试套件（区分“进程内常驻”、“冷启动/缓存/Daemon”与“CLI 含冷启”三口径） | ✅ 一键复现 |
| `dist/qi-toolchain-1.9.0-windows-x64/` | 与 `v1.9.0` 对齐的最新可执行发行包（详见 `dist/README.md`） | ✅ 最新发行包 |
| `native_bootstrap/` | 零 Rust / 零 CRT 纯 Jin + 纯 Qi 自举底座（PE 仅导入 `kernel32.dll + shell32.dll`，`SHA-256(C2) == SHA-256(C3)`，支持 `enum`/`match`/`Float`/`const`/`@layout(c)` 并零 Rust 编译实机运行 `policies/packs/jin_snap_guard.qi`） | ✅ 6/6 全绿（零 Rust 路线） |

## 二、历史冻结归档与早期过程文档（2026-11-12 ~ 11-17，只读留档）

根目录下的以下文档属于早期 `v0.1–v0.3` 迭代期的设计稿、需求状态机和历史验收记录，**保留以供审计回溯，不代表当前 `v1.9.0` 行为**（请以 `README.md` 和 `docs/language-reference/REFERENCE.md` 为准）：

- `SPEC.md`、`SPEC_RECOVERY.md`、`REQUIREMENTS.md`、`REQUIREMENTS_CHANGELOG.md`、`REQUIREMENTS_STATE.json`
- `CHECK_REPORT.md`、`CONSTRUCTION_LOG.md`、`CODEX_CONTEXT.txt`、`EXECUTION_BRIEF.en.md`
- `DATACORE_*.md`、`DECISION_OPTIONS.md`、`DESKTOP_BOUNDED_PLAN.md`、`LOCAL_SNAPSHOT_PLAN.md`、`OPERATOR_LOWERING.md`、`PRACTICAL_TOOL_*.md`、`QI_CAPABILITY_AUDIT.md`、`QI_PRACTICAL_ROADMAP.md`、`QI_SYSTEM_CONTRACT_DRAFT.md`、`SHARED_COMPATIBILITY.md`
- `dist/*-312` .. `*-431*`（早期 `v0.3.0` 交付快照，详见 `dist/README.md`）
