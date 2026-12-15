# Qi v2.7.0-native (`lianyi code` / 涟漪天工上游能力包) 纯原生验收报告

- **版本标识**：`qi 2.7.0-native (0% Rust, 0% CRT, QIOS v6 UI Workbench + Agent Core + WaveTool PTX Bridge + Web Anti-Pollution + Universal AVX-512F DLUT1 + Live .jinpcc + HZ54-Turbo v5, latest artifact v17)`
- **验收环境**：Windows x64 (Ryzen 9 9955HX 16C/32T, AVX-512F + AVX-512 IFMA + SHA-NI + BMI2/ADX)
- **纯净度红线**：**0% Rust · 0% Python（零 `.py` 脚本）· 0% CRT**，8 枚原生二进制 PE IAT 严格仅导入 `["kernel32.dll", "shell32.dll"]`，`live_handles == 0`，100K 稳态内存漂移 **`0.0 KB RSS / 0.0 KB Priv`**。
- **双语言底层增量**：升级 [`native_bootstrap/jin_runtime/qi_dlut_simd_jit.lyi`](../../native_bootstrap/jin_runtime/qi_dlut_simd_jit.lyi) 支持 **列间比较（`COL op COL`，寄存器对寄存器 `EVEX VPCMPQ`）**，使全部 **7/7 新增 `policy table`** 均直出无分支 AVX-512F `DLUT1` SIMD + 实时 Ed25519 签名 `.jinpcc` 数学证明证书。

---

## 一、交付清单（4 大需求全量落地）

### 【P0-1】确定性声明式桌面 UI 状态树与 QIOS v6 增量 Diff 协议
- 目录：[`libraries/qi_ext/ui_workbench/`](../../libraries/qi_ext/ui_workbench/)
  - [`qi.toml`](../../libraries/qi_ext/ui_workbench/qi.toml)
  - [`src/lib.qi`](../../libraries/qi_ext/ui_workbench/src/lib.qi) — 4 大工作区、双可折叠侧栏、虚拟滚动窗口（`compute_virtual_window`）、自动折叠思考链、代码 Diff、斜杠面板、纯函数节点树（`build_workbench_tree`）、最小增量补丁（`diff_ui_trees`）、QIOS v6 零 JSON 二进制帧编解码（`encode_qios_v6_diff_frame`，魔数 `"QIO6"` + 64B `UiPatchOp64`）与静态穷尽 `pub policy table guard_ui_mutation`（`generation` 代际单调递增 + 跨会话隔离 + `DraftOwner` 未保存草稿硬隔离）。
  - [`src/zh.qi`](../../libraries/qi_ext/ui_workbench/src/zh.qi) — 纯中文镜像 API（`工作台状态` / `裁决界面变更` / `构建丹顶鹤节点树` / `计算增量补丁` / `编码界面补丁帧`）。
  - [`golden_ui_workbench.jsonl`](../../libraries/qi_ext/ui_workbench/golden_ui_workbench.jsonl)（14 条黄金回放用例）+ [`tests/ui_workbench_test.qi`](../../libraries/qi_ext/ui_workbench/tests/ui_workbench_test.qi)。

### 【P0-2】官方 AI Agent 核心治理外库（中英双语一等支持）
- 目录：[`libraries/qi_ext/agent_core/`](../../libraries/qi_ext/agent_core/)
  - [`qi.toml`](../../libraries/qi_ext/agent_core/qi.toml)
  - [`src/lib.qi`](../../libraries/qi_ext/agent_core/src/lib.qi) — 4 套静态穷尽 `pub policy table` + 确定性状态机：
    1. **任务图与写入所有权裁决器**：`detect_dag_cycle`（Kahn 拓扑环检测）、`check_write_ownership_conflict`（多并发文件写入冲突静态拦截）、11 态生命周期 `pub policy table transition_task_state`（含重启强制 `interrupted` 零重放）；
    2. **五档物理思考强度 × 本地/云端混合调度**：`make_model_route_from_machine`（直读 Jin 128B `MachineProfileFrame`）+ `pub policy table route_thinking_tier`（`L0 反射` .. `L4 极智会商`）+ `resolve_model_id_strict`（显式指定外部模型原样保留 ID，绝不静默降级）；
    3. **任务边界感知动态上下文压缩**：`pub policy table decide_context_compression`（80%–94% 步骤中途遇未完成任务/活跃报错栈/正在编辑文件强制延后至安全边界，全程锁定 4 大活体锚点 `protect_mask=15`）；
    4. **视觉/语音桌面操控（CUA）安全护栏**：`pub policy table guard_cua_action`（屏幕坐标越界硬拒、删除/支付/发帖/提权强审批门、进程重启后未完成动作强制 `FORCE_INTERRUPTED` 且 `allow_replay == 0`）。
  - [`src/zh.qi`](../../libraries/qi_ext/agent_core/src/zh.qi) — 纯中文镜像 API（`检测任务环` / `检查写入冲突` / `裁决任务流转` / `路由思考档位` / `保留模型标识` / `裁决上下文压缩` / `护栏桌面操控`）。
  - [`golden_agent_core.jsonl`](../../libraries/qi_ext/agent_core/golden_agent_core.jsonl)（20 条黄金回放用例）+ [`tests/agent_core_test.qi`](../../libraries/qi_ext/agent_core/tests/agent_core_test.qi)。

### 【P1-3】非 Token 波态工具调用协议 & PTX 语法受限 Logits 掩码桥
- 文件：
  - [`libraries/qi_std/src/wave_tool.qi`](../../libraries/qi_std/src/wave_tool.qi) — 与 Jin `stdlib/jin_llm_engine.lyi` 逐位对齐：
    - `mask_words_for_vocab` / `build_ptx_mask_words_u32` / `pack_ptx_mask_bytes_le`（严格 `(vocab_size + 31) / 32` 个小端 `u32` 位图，直供 Bare PTX 8.7 `jin_v33_apply_logit_mask_f32` / `jin_v33_masked_argmax_f32`）；
    - `pub policy table step_grammar_mask_rules` + 48B POD `step_grammar_mask`（语法 DFA 状态机 + 严禁特殊控制 Token 逃逸）；
    - Track A `JQN1-Binary`（`"JQN1"` + 64B `WaveToolCallPod64` `"WTC1"` 零 JSON 编解码）；
    - Track B 严格防重复键走私 JSON Function Calling（复用 `qi_std.json`）；
    - 双轨离线 SHA-256 确定性复现摘要（`verify_dual_track_replay_digest`）。
  - [`libraries/qi_std/zh/zh_wave_tool.qi`](../../libraries/qi_std/zh/zh_wave_tool.qi)（`导入 标准库.波态工具`）。
  - [`libraries/qi_std/tests/wave_tool.qi`](../../libraries/qi_std/tests/wave_tool.qi)（已纳入 `qi_std` 全量 31/31 测试套件）。

### 【P1-4】联网检索防污染与纯中文工程校验标准模块
- 文件：
  - [`libraries/qi_ext/guardrails/src/lib.qi`](../../libraries/qi_ext/guardrails/src/lib.qi) — 新增 64B `WebSourceSignalPod64` → 32B `WebSourceDecision32`、`pub policy table classify_web_source_trust`（SSRF + 脏数据/提示词注入 + 多源冲突标记 + 可信度 0..3 分级）、零拷贝 `BytesView` `scan_web_pollution_view`（编译期自动融合入 `.lybc v17` Section 5 `.rodata_tbl AcDfaV1`，实测产出 `2` 张编译期 DFA 表、`36,786 B`）与端到端 `screen_web_source_full`。
  - [`libraries/qi_ext/guardrails/golden_web_source_guard.jsonl`](../../libraries/qi_ext/guardrails/golden_web_source_guard.jsonl)（8 条黄金回放用例）+ [`libraries/qi_ext/guardrails/tests/web_source_and_sandbox_test.qi`](../../libraries/qi_ext/guardrails/tests/web_source_and_sandbox_test.qi)。
  - [`libraries/qi_std/zh/zh_sandbox.qi`](../../libraries/qi_std/zh/zh_sandbox.qi)（`导入 标准库.工程校验` / `路径` / `补丁` / `沙箱`）：纯中文路径沙箱规范化（保留中文与空格、拦截 NUL / `../` 越界 / UNC / 盘符根 / 系统目录）+ Unified Diff 补丁严格结构校验（`---`/`+++`/`@@` 行数核验 + 沙箱路径校验）。

---

## 二、全原生实测证据（100% 实机跑出，0% Rust / 0% Python）

### 1. 全部 7/7 新增 `policy table` 通用 AVX-512F `DLUT1` SIMD + 实时 `.jinpcc` 压测（单核 1T）

| 策略表（模块） | 维度 / 规则 / 谓词 | AVX-512F `DLUT1` 单核 | 标量 W^X JIT 单核 | 相对标量加速 | 三引擎对拍 (`lyi_vm`==JIT==SIMD) | `.jinpcc` 3 项对抗篡改 |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `guard_ui_mutation` (`ui_workbench`, 含 `COL op COL`) | 8→4 / 15 规则 / 35 谓词 | **512M RPS (1.95 ns/op)** | 68M RPS (14.68 ns) | **7.52× ↑↑↑** | **73/73 PASS** | **3/3 PASS** |
| `transition_task_state` (`agent_core`) | 4→4 / 16 规则 / 34 谓词 | **580M RPS (1.72 ns/op)** | 56M RPS (17.83 ns) | **10.35× ↑↑↑** | **73/73 PASS** | **3/3 PASS** |
| `route_thinking_tier` (`agent_core`) | 8→6 / 17 规则 / 39 谓词 | **358M RPS (2.79 ns/op)** | 105M RPS (9.48 ns) | **3.39× ↑↑** | **73/73 PASS** | **3/3 PASS** |
| `decide_context_compression` (`agent_core`, 含 `COL op COL`) | 8→4 / 9 规则 / 21 谓词 | **693M RPS (1.44 ns/op)** | 199M RPS (5.02 ns) | **3.47× ↑↑** | **73/73 PASS** | **3/3 PASS** |
| `guard_cua_action` (`agent_core`, 含 `COL op COL`) | 8→4 / 12 规则 / 16 谓词 | **596M RPS (1.68 ns/op)** | 148M RPS (6.73 ns) | **4.01× ↑↑** | **73/73 PASS** | **3/3 PASS** |
| `step_grammar_mask` (`qi_std.wave_tool`) | 6→4 / 13 规则 / 21 谓词 | **944M RPS (1.06 ns/op)** | 76M RPS (13.14 ns) | **12.41× ↑↑↑** | **73/73 PASS** | **3/3 PASS** |
| `classify_web_source_trust` (`guardrails`) | 8→4 / 10 规则 / 18 谓词 | **586M RPS (1.71 ns/op)** | 193M RPS (5.17 ns) | **3.03× ↑↑** | **73/73 PASS** | **3/3 PASS** |

> 合计：**511/511** 三引擎比特级对等、`21/21` `.jinpcc` 篡改拒收（1-bit 代码翻转 `-4` / 签名翻转 `-3` / 合法签名伪造 BCE 边界 `-5`），全部单核跑进 **1.06–2.79 纳秒/次**。

### 2. 零修改 `qi-native bindgen --lang jin-bridge` → 真金 `lyi 0.48.0 --opt=2` 实机直编联调
- 生成文件：`ui_workbench_bridge.lyi`、`agent_core_bridge.lyi`、`guardrails_bridge.lyi`（**0 字节手工修改**）。
- 真金编译器 `F:\lianyi编程语言\bin\lyi.exe build --opt=2` 一次通过，4/4 W^X JIT 编译成功（`jit_ok=4/4`）。
- 实机验证 4 大策略裁决精确命中（DraftOwner 拦截 `action=3, reason=103`、外部锁定模型 `tier=4, backend=2, preserve=1`、CUA 重启禁重放 `verdict=3, reason=401`、SSRF 拦截 `trust=0, reason=601`）。
- 进程内热路径 **1,000,000 次连续调用耗时 `43 ms`（`43 ns/次` ≈ `23.2M RPS` 单核，0 B 稳态漂移）**。

### 3. 全量回归门禁、离线黄金回放与 8 维审计（0% Rust / 0% Python）
- **`pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1`**（PATH 彻底剥离 `cargo`/`rustc`/`python`）：**11/11 全部绿灯**：
  - `[1/11]` 全部 8 枚原生二进制 PE IAT 严格 `["kernel32.dll", "shell32.dll"]`；
  - `[3/11]` `libraries/qi_std` 全量 **`31/31 PASS`（88 ms）**；
  - `[4/11]` `libraries/qi_ext/*` 全部 **`7/7` 官方外库测试全绿**（含 `ui_workbench`、`agent_core`、`guardrails` `2/2`）；
  - `[5/11]` 6 大域 AI 安全包黄金回放 **`26/26 PASS`**；
  - `[6/11]` 纯金零 Python DLL 生命周期与取消门禁 **`live_handles == 0`**；
  - `[9/11]` Jin == Qi 统一 `HZ54-Turbo (ver=5)` SHA-256 精确一致（`b9ac3d07...`）+ 原生 `.hzdoc` 直编比特级一致；
  - `[11/11]` v2.7 专项离线黄金回放 **`42/42 PASS`**（`ui_workbench` `14/14` + `agent_core` `20/20` + `web_source_guard` `8/8`）+ 7/7 `DLUT1` AVX-512F + `.jinpcc` 全过。
- **`native_bootstrap/out/qi_verify_native.exe all`**（0% Python，全自动对拍 + 6 大类压测 + 8 维审计）：
  - `374/374` 比特级对拍冻结 Rust Oracle **`0.0000%` 偏差**，`Decimal` 零漂移；
  - `qi_std` 31 文件真冷 `--no-cache` 测试：Native **`159.08 ms`** vs Rust **`1,114.37 ms`**（**快 `7.00×` ↑↑↑**）；
  - W^X JIT 32T 峰值：`policy64` **`890.7M RPS`（`1.12 ns`, `5.62×` ↑↑↑）**、`compute_policy` **`768.2M RPS`（`1.30 ns`, `4.76×` ↑↑↑）**、`pod80` **`546.7M RPS`（`1.82 ns`, `3.28×` ↑↑）**；
  - 100K 稳态内存漂移 **`0.0 KB RSS / 0.0 KB Priv`**、`16T 102,400` 混合压测 **`0` 错误（`0.000%`）**、`12/12` 对抗陷阱 100% 对等、`live_handles == 0`。
  - 原始 JSON 证据：[`pure_qi_v20_vs_rust_benchmark.json`](pure_qi_v20_vs_rust_benchmark.json)、[`qi_v20_comprehensive_audit.json`](qi_v20_comprehensive_audit.json)。
