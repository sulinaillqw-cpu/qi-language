# Qi v3.1.0-native 实测验收报告（无声 Wusheng 语音大模型 3 项一线需求 + 严苛 Replay 修复）

> **日期**：2026-12-16  
> **版本**：`qi 3.1.0-native`（0% Rust / 0% Python / 0% CRT，基于金语言 Jin V47.0 `9ce2a8c` / `--opt=2`）  
> **纯奇自举不动点**：`C1 == C2 == C3 == 177641A6168117621ABD7EF8ED340D05FD2D822FE927E039D4868003E4956E95`  
> **承诺**：全量正反实测、透明区分 Pure-VM 与 Native AOT 耗时，不隐瞒任何缺陷与边界。

---

## 一、三项无声（Wusheng）生产需求落地实测

### 1. `[P0]` 官方中文 TTS 文本规范化与重写引擎：`libraries/qi_ext/zh_tn/`

- **源码与回归集**：
  - `libraries/qi_ext/zh_tn/src/lib.qi`（纯奇零 unsafe，含 AVX-512F `DLUT1` 入口安全门禁 `公开 策略表 裁决规范化入口` + 确定性流式规范化重写器 `normalize_zh_tts` / `normalize_zh_tts_with_py`）
  - `libraries/qi_ext/zh_tn/tests/zh_tn_100_test.qi`（100 条中文 TTS 地狱句全量单元测试）
  - `libraries/qi_ext/zh_tn/golden_zh_tn_100.jsonl`（100 条黄金回放数据集，覆盖年份/日期/时间/小数/百分比/分数/负数/货币/电话/型号字母串/全量科技与物理单位/儿化音合音与非儿化保护/多音字语境消歧/纯标点与控制字符与 BiDi 反转攻击硬拦截/零宽字符清理/全角归一化）
- **实测结果**：
  - **`qi-native test libraries/qi_ext/zh_tn`**：`passed=1 failed=0`（100/100 地狱句全过，`ZH_TN_100_HELL_SENTENCES_OK`）
  - **严格逐字节字符串 `qi-native replay`（100/100）**：
    - 1T Pure-VM（`--jobs 1`）：`passed=100 failed=0`，`exec_us=2,993 µs` → **`29.93 µs/句`（`33,411 RPS`）**（纯解释器单线程即远低于 `< 50 µs` 目标！）
    - 4T DLL 多核 Worker（500 句，`--jobs 4`）：`passed=500 failed=0`，`exec_us=7,407 µs` → **`14.81 µs/句`（`67,503 RPS`）**
    - **Native Baremetal AOT 1T（`--target baremetal`，`0 imports / 0 buffer_new / 0 externs`，5,000 句实跑）**：**`2.658 µs/句`（`376,098 RPS`）**
    - **负向篡改校验**：将 `tn_001` 预期串 `二零二六年` 改为 `两千零二十六年` → 1T 与 4T 均精确检出 `failed=1, rc=1`
  - **入口门禁 AVX-512F `DLUT1` + `.jinpcc`（`裁决规范化入口`）**：**`1,148M RPS (0.870 ns/op)`**、`tamper_3of3=PASS`、`parity_3way=73/73`
  - **诚实边界**：当前内置多音字语境消歧表覆盖 30+ 高频 TTS 歧义词组（`银行/行走`、`音乐/快乐`、`重复/重量`、`长短/成长`、`便宜/方便`、`调整/强调`、`露水/露面` 等），并可无缝接入 `HZ54-Turbo v5` 127,904 词全量消歧；极罕见古文/专名生僻多音字需继续按业务词表扩充。

### 2. `[P0]` LLM-TTS 自回归语音 Token 采样护栏：`libraries/qi_ext/speech_guard/`

- **源码与回归集**：
  - `libraries/qi_ext/speech_guard/src/lib.qi`（与 `qi_std.wave_tool` 契约对齐，纯中文 `公开 策略表 语音采样护栏裁决` 64B POD → 32B POD + 裸 PTX `u32` 位图掩码构造器 `构造词表位图掩码` + 滑动窗口状态推进器 `推进采样步`）
  - 覆盖 3 大核心护栏 + 2 项硬件防线：
    1. **防提前吞尾（Min-Duration EOS Lock）**：`已生成帧 < 最少帧下界` 时强制 `MASK_EOS_NEG_INF`
    2. **防卡带鬼畜（Repeat-Window Anti-Stutter）**：连续同 Token `A-A-A-A` 或周期循环 `A-B-A-B-A-B` 实时触发 `MASK_REPEAT_AND_PENALIZE` 并输出梯度 `entropy_penalty_bps`（+200/+350/+500 bps）
    3. **防尾部幻觉拖尾（Max-Duration / Trailing-Silence Force EOS）**：超上限或连续静音超阈强制 `FORCE_EOS_ONLY`
    4. **取消令牌 / NaN Logits 硬熔断**：立即 `ABORT_GENERATION`（reason `8001` / `8002`）
- **实测结果**：
  - **`qi-native test libraries/qi_ext/speech_guard`**：`passed=1 failed=0`（`SPEECH_GUARD_V31_OK`）
  - **严格整数 `qi-native replay`（20/20 + 负向篡改拦截）**：`passed=20 failed=0`（`exec_us=1,003 µs`），1 位整数篡改（`8001` → `8002`）精确检出 `failed=1, rc=1`
  - **AVX-512F `DLUT1` + `.jinpcc`（`语音采样护栏裁决`，16 规则 / 23 谓词含 `COL op COL`）**：**`520M RPS (1.921 ns/op)`**（较标量 W^X JIT 快 `6.23×`）、`tamper_3of3=PASS`、`parity_3way=73/73`

### 3. `[P1]` `qi-native bindgen --lang jin-bridge` 中文原生 + 防篡改开箱即用化

- **编译器升级（`native_bootstrap/qi_compiler/src/04_emit_and_tools.qi`）**：
  - 全面切至金 V46/V47 单源 7 核标准库（`std/qi_vm_kernel_fast.lyi`、`std/qi_v17_jit_x64.lyi`、`std/qi_sha_jit_x64.lyi`、`std/qi_qicart_fast.lyi`）
  - 原生识别纯中文 `公开 结构体` / `公开 策略表` / `公开 函数`：自动清洗为合法金 ASCII 标识符（`zh_st_N` / `fK` / `zh_fn_N`），同时在 `vm.lybc_find_function(prog, "...")` 中精确保留原始 UTF-8 中文符号名
  - 自动生成 3 枚零胶水工程原语：
    - `load_lybc_file_sha256(path, expected_sha256_hex)`（硬件 SHA-NI/JIT SHA-256 32B 恒定时间比对，篡改拒载）
    - `load_qicart_v2_verified(cart_path, trusted_pubkey_hex, min_version_seq)`（Ed25519 验签 + SHA-256 + 防回滚单调用直载）
    - `bridge_init_slots(prog)` / `bridge_slot_fid(slots, idx)` / `bridge_all_resolved(slots)`（单次调用解析全部函数槽位，彻底消灭手工维护 `lybc_find_function` 数组与 POD 字节偏移）
- **零修改端到端实机验证**：
  - 对 `speech_guard/src/lib.qi`（Track A 纯中文 POD，6 槽）与 `zh_tn/src/lib.qi`（双轨 Track A POD + Track B String，11 槽）直接生成 `.lyi` 桥文件，**0 行手改**经 `lyi.exe build --opt=2` 一次性编译通过
  - 实机运行 `wusheng_bridge_smoke.exe`：
    - `WUSHENG_ZERO_GLUE_ZH_BRIDGE_OK slots=6 sha256_tamper=REJECT ed25519_qicart_tamper=REJECT wx_jit_avg_ns=36`
    - PE IAT 严格 `["kernel32.dll", "shell32.dll"]`

---

## 二、反作弊自查顺手根治的 2 处底层真 Bug

1. **`qi-native replay` 严格值校验补齐（1T `qi_native_cli_v2.lyi` + MT `qi_runtime_jin_v2.lyi`）**：
   - 在对 `zh_tn` 执行负向篡改自测时发现：旧版 `replay` 仅比对 `Bool` 与 `{"allow": bool}`，会静默跳过 `"expected": "字符串"` 与 `"expected": 整数` 且未解码 `\uXXXX`。
   - 已在单线程 CLI 与多核 DLL Worker 双端同步修复：支持 `\uXXXX` UTF-8 解码、`TAG_INT (3)` 精确 64 位整数比对与 `TAG_STRING (5)` 逐字节比对，经 1T + 4T 负向篡改复测确认 100% 检出（`failed=1, rc=1`），且全仓 224 条黄金回放（26 + 42 + 16 + 20 + 20 + 100）全绿通过。
2. **`qi_lybc_aot_to_jin.lyi` 通用 AOT `assert` / `print` 栈高度校验补齐**：
   - 补齐 `op 4/5/8` 的 `nsp = csp - 1` 栈高度追踪与 `op 8 (assert)` 陷阱发射，使包含断言的纯奇完整测试/业务代码可直接编成 `--target baremetal` 零依赖原生代码。

---

## 三、全套零 Rust / 零 Python 最终门禁实测

| 门禁 | 实测结果 |
|---|---|
| `pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1`（剥离 Rust + Python PATH） | **13/13 PASS**（PE IAT 全为 `["kernel32.dll", "shell32.dll"]`、32/32 `qi_std`、10/10 `qi_ext/*`、17 枚 AVX-512F `DLUT1` `.jinpcc` 证明全绿） |
| `native_bootstrap/out/qi_anticheat_stress.exe`（>200 MiB 冷内存 + 18 项对抗攻击 + 1T..32T + 100 万次稳态） | **16/16 PASS · `TOTAL_BUGS_FOUND=0` · `live_handles=0` · 100 万次稳态 `176 ns/op, RSS delta = 0 KB` · 32T 批处理 `361.38M RPS (2.7 ns/op)`** |
