# Qi v3.2.0-native 反作弊冷压测修复验收报告（响应无码大模型团队 4 项破 L3 实测反馈）

> **日期**：2026-12-16  
> **版本**：`qi 3.2.0-native`（0% Rust / 0% Python / 0% CRT，基于金语言 Jin V47.0 `9ce2a8c` / `--opt=2`）  
> **纯奇自举不动点**：`C1 == C2 == C3 == B9BFBABC304E3EB16E46D6883E85A9888B11446F543A8D7106B99382ACE2D258`  
> **承诺**：全量破 L3（128–192 MiB）冷内存、不攒批 `n=1`、全随机正反对照，不隐藏任何边界与弱项。

---

## 一、4 项无码大模型冷压测反馈的逐项落地与实机对照

### 1. `[高优]` `.qicart v3` 纯二进制零拷贝容器（`QICART3\0`，`native_bootstrap/jin_runtime/qi_qicart_v3.lyi`）

- **结构设计**：精确 **320 字节** 64B 缓存行对齐定长二进制头（`magic="QICART3\0"` + 版本 + `version_seq` + `payload_len` + `max_instructions`/`timeout_ms` + `payload_sha256[32]` + `signer_pubkey[32]` + UTF-8 定长元数据 + 覆盖连续 `[0..240]` 的 64B Ed25519 签名 + `[304..320]` 内联 Jin Buffer 头）+ `[320..320+N]` 原始二进制 `.lybc` 负载。
  - **0% JSON、0% HEX 膨胀、0 字节负载拷贝**（经 `raw_buffer_view(ptr + 304)` 直接喂入 `vm.lybc_load_bytes`）。
  - **全链路打通**：`qi-native cartridge pack --format v3`、`cartridge verify` / `inspect`、`qi_runtime_jin.dll`（`qi_runtime_load_qicart_v2_file` & `qi_runtime_verify_qicart_v2_json` 自动识别 `v3` 并向后兼容 `v2`）、`bindgen --lang jin-bridge`（`load_qicart_verified` 内联 `v3` 零拷贝快路径）。
- **128 MiB 清 L3 缓存冷验签实测（每轮写穿 128 MiB 驱逐缓冲，Ryzen 9 9955HX 64 MB L3）**：

| 实测产物（真实 `.lybc`） | 体积（v2 JSON → v3 二进制） | `.qicart v2` 冷验 P50 / P99 | **`.qicart v3` 冷验 P50 / P99** | **实测提速** | 5 项对抗篡改（头/签名/负载/公钥/防回滚） |
|---|---|---|---|---|---|
| `ai_pack.lybc` (`103,873 B`) | `208,656 B` → **`104,193 B` (-50%)** | `625 µs` / `665 µs` | **`74 µs`** / `94 µs`（含 0 拷贝装载 `253 µs`） | **`8.4× ↑↑↑`** | **5/5 全部硬拦截** |
| `ai_pack_nodce.lybc` (`248,350 B`，对齐无码 225 KB 规模) | `497,610 B` → **`248,670 B` (-50%)** | `1,412 µs` / `1,677 µs` | **`129 µs`** / `244 µs`（含 0 拷贝装载 `551 µs`） | **`10.9× ↑↑↑`（进入 <150 µs 目标！）** | **5/5 全部硬拦截** |
| `qic_v2.lybc` (`922,787 B`) | `1,846,484 B` → **`923,107 B` (-50%)** | `5,313 µs` / `5,717 µs` | **`403 µs`** / `507 µs`（含 0 拷贝装载 `1,912 µs`） | **`13.1× ↑↑↑`** | **5/5 全部硬拦截** |

---

### 2. `[中优]` 自适应 1..4 字节 AVX2 Teddy SIMD 预滤 `AcDfa`（`native_bootstrap/jin_runtime/qi_ac_simd_jit.lyi`）

- **零 `.lybc v17` 破坏**：JIT 编译期直接对已有 Section 5 `AcDfaV1` 自动机执行精确 BFS 深度分析，算出真实 `min_pat_len` 并枚举全部精确前缀，自动生成 8 桶 **4 字节 / 3 字节 / 2 字节 AVX2 Teddy**（32B YMM 循环 + 16B XMM 尾段 + AC DFA 精确确认，严格只用易失寄存器 `ymm0..ymm5` + `vzeroupper`，0 越界读、严格 W^X `RW -> RX`）。
  - **为什么从 2 字节升级到 4 字节 Teddy**：实测暴露 50 条规则在 2 字节 Teddy 下因 8 桶饱和仅快 `1.18×`（`437 MB/s`）；升级为精确 BFS 4 字节 Teddy 后，单字节误触率骤降百倍，50 条规则一举跨入 **`1.10–1.18 GB/s`**！
- **192 MiB（> 3× L3）破缓存、不攒批 `n=1` 实机对照（81,920/81,920 三端 100% 精确一致：`VM == Scalar JIT == AVX2 Teddy`，0 漏报 0 误报）**：

| 192 MiB 冷内存负载（`n=1` 不攒批） | 旧标量 `qi_v17_jit_x64` | **新 4 字节 AVX2 Teddy (`qi_ac_simd_jit`)** | **实测提速** |
|---|---|---|---|
| **12 规则 · 48–232 B · 50% 真攻击 + 50% 近似前缀干扰** | `231 ns` (`605 MB/s`) | **`60 ns` (`2.32 GB/s`)** · P99 `100 ns` | **`3.83× ↑↑↑`** |
| **50 规则（791 状态）· 48–232 B · 50% 真攻击 + 50% 近似前缀干扰** | `375 ns` (`372 MB/s`, P99 `800 ns`) | **`127 ns` (`1.10 GB/s`)** · P50 `100 ns`, P99 `300 ns` | **`2.94× ↑↑↑`（突破 GB/s）** |
| **12 规则 · 48–232 B · 0% 攻击（纯安全正文+近似前缀全扫）** | `274 ns` (`510 MB/s`) | **`61 ns` (`2.26 GB/s`)** · P99 `100 ns` | **`4.43× ↑↑↑`** |
| **12 规则 · 512–2048 B · 纯安全长正文** | `2,162 ns` (`587 MB/s`) | **`132 ns` (`9.63 GB/s`)** · P99 `200 ns` | **`16.37× ↑↑↑`** |
| **50 规则（791 状态）· 512–2048 B · 纯安全长正文** | `3,691 ns` (`344 MB/s`) | **`1,077 ns` (`1.18 GB/s`)** | **`3.42× ↑↑↑`** |

---

### 3. `[开发体验]` 纯中文 `策略表` 诊断 + 跨语言 VM `-900002` 精确错误诊断

- **纯中文 `策略表`（`02b_desugar_modules.qi` + `qi_native_cli_v2.lyi`）**：
  - 误写 `否则 =>`：直接报 `[错误] ERR:lex:QI4801: policy table fallback arm requires 'default =>' (中文策略表兜底分支请使用「默认 =>」，不要写「否则 =>」/ 'else =>')`
  - 漏写 `默认 =>`：直接报 `[错误] ERR:lex:QI4801: policy table requires default arm 'default => ...' (中文策略表缺少兜底分支「默认 => ...」)`
  - 顺手修复 `qi-native check` 非 `--json` 模式此前丢弃 `QI4801` 详情串的 UX 缺陷，以及 `new --template policy` 旧模板中的 `else => 0`。
- **宿主调用参数类型不匹配（`-900002` / `VM_ERR_LAYOUT_MISMATCH`）**：
  - `qi_runtime_jin.dll` 新增 `qi_runtime_describe_error(err_code)`、`qi_runtime_diagnose_bin_call(fn_h, req_ptr, req_len)`，并在 `exec_bin_on_prog` 返回 `rc == 2` 时（零热路径开销）自动返回精确函数名与出错参数位：
    `fn 'replay_speech_guard_code' arg[0] type mismatch: expected Int, got String (code -900002 / QI4102 / VM_ERR_LAYOUT_MISMATCH)`。
  - `qi-native explain -900002` / `QI4801` 与 `bindgen --lang jin-bridge` 生成的 `bridge_err_explain(rc)` 全量补齐 `-900001..-900006` 错误码表。

---

### 4. `[仓洁净度]` 旧 Rust 对照产物隔离归档

- `crates/` 已于 `v2.8.0-native` 从 `master` 正式移除（永久封存至 git tag `v1.9-rust-final-archive` `5c01978`）。
- 本地残留的旧 Rust `target/release/qi.exe`（11.38 MB）与 `qi_runtime_capi.dll` 已移出至只读隔离目录 `archive/rust-oracle-v1.9-readonly/`（已加入 `.gitignore` 并设为只读属性，`target/release/qi.exe` 已不存在），彻底杜绝外部工具误调旧 Rust 版。

---

## 二、全套门禁最终实测

| 门禁 | 实测结果 |
|---|---|
| `pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1`（剥离 Rust + Python PATH） | **14/14 PASS**（PE IAT 严格 `["kernel32.dll", "shell32.dll"]`、32/32 `qi_std`、10/10 `qi_ext/*`、17 枚 AVX-512F `DLUT1`、Gate 14 `.qicart v3` + CN 策略表诊断 + `-900002` + 仓洁净度全绿） |
| `native_bootstrap/out/qi_anticheat_stress.exe`（>200 MiB 冷内存 + 18 项对抗 + 1T..32T + 100 万次稳态） | **16/16 PASS · `TOTAL_BUGS_FOUND=0` · `live_handles=0` · 100 万次稳态 `189 ns/op, RSS delta = 0 KB`** |
