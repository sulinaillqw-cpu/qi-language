# Pure-Qi + Pure-Jin Zero-Rust Native Qi v2.3 (`native_bootstrap/`)

100% Rust-free, zero-CRT production toolchain uniting **Pure-Qi Self-Hosted Bilingual Compiler (`qic_v2.lybc` + Native x86-64 AOT `qic_v2_aot.dll`)**, **Self-Authored W^X x86-64 JIT Ed25519 (`.qicart v2` `93.3 µs`)**, **Pure-Jin Native Runtime (`qi-native.exe` + `qi_runtime_jin.dll`)**, and the **Full Unicode 18.0 Chinese Five-State Engine & User Intent Runtime (`hanzi5_full.hz5`: 103,557 CJK chars + 127,673 real 2–8 char words)** — verified end-to-end with `cargo`/`rustc` stripped from `PATH` and PE Import Address Tables strictly limited to `['kernel32.dll', 'shell32.dll']`.

> **Option A Legacy Rust Archive Policy**: Legacy Rust crates under `crates/*.rs` are frozen and tagged as **`v1.9-rust-final`** (`b857bb0`) solely as an offline verification oracle and historical reference. Daily builds, tests, execution, and embedding run 100% on the Zero-Rust Native Qi v2.3 stack below.

## Directory Layout

### 1. Pure-Qi Self-Hosted Bilingual Compiler (`qi_compiler/src/`) + Native x86-64 AOT (`qic_v2_aot.dll`)
- [`qi_compiler/src/01_data_and_lexer.qi`](qi_compiler/src/01_data_and_lexer.qi) — UTF-8 bilingual lexer with fast single-char delimiter dispatch + O(1) length/char0 keyword dispatch (`策略表`/`函数`/`结构体`/`枚举`/`接口`/`整数`/`浮点`/`布尔`/`文本`/`字节视图`/`字典`/`当`/`且`/`或`/`默认`/`布局`/`大小`, fullwidth punctuation, scientific floats, `r"..."`, `f"..."`, hex/bin/oct literals).
- [`qi_compiler/src/02a_ac_and_utf8.qi`](qi_compiler/src/02a_ac_and_utf8.qi) — RFC 3629 UTF-8 encoder, 256-entry `hex2` balanced-tree encoder, and O(1) row-chunked compile-time Byte-Class Aho-Corasick DFA (`AcDfaV1`) builder for `.lybc v17` Section 5 `.rodata_tbl`.
- [`qi_compiler/src/02b_desugar_modules.qi`](qi_compiler/src/02b_desugar_modules.qi) — Multi-module linker (O(1) 64-bucket `StrSet64` symbol qualifier + `IMP_START`/`IMP_END` imported-module scope markers for true cross-module DCE), `policy table` BSP tree lowerer, `impl`/`interface` lowerer, `@repr(c)` fixed-array `[T; N]` POD desugarer, iterative generic monomorphizer, `if let` lowerer.
- [`qi_compiler/src/03_compiler_core.qi`](qi_compiler/src/03_compiler_core.qi) — Type checker and `.lybc v17` bytecode compiler with O(1) 128-bucket `find_fn` & 64-bucket `find_struct` hash tables, demand-driven reachable compilation, Auto-AC `>= 2` fusion on both `String` and `BytesView` -> `ScanRodataAc (105)`, `@layout(c)`/`@布局(c)` POD validation, closures, `Map<K, V>`, structural `==`/`!=`, on-demand generic inference.
- [`qi_compiler/src/04_emit_and_tools.qi`](qi_compiler/src/04_emit_and_tools.qi) — True imported-module BFS DCE, `hex2`-accelerated `.lybc v16`/`v17` encoder, zero-emit `check_qi_json`, bilingual `fmt --lang preserve|zh|en`, RFC-QI-02 dual-track `bindgen --lang jin-bridge`.
- [`jin_runtime/qi_lybc_aot_to_jin.lyi`](jin_runtime/qi_lybc_aot_to_jin.lyi) → **`out/qi_lybc_aot_to_jin.exe`** (`598 KiB`, PE IAT `['kernel32.dll', 'shell32.dll']`) → generates `qic_v2_native_aot.lyi` → compiled by Jin `0.42.0` to **`out/qic_v2_aot.dll`** (`1.97 MiB`, PE IAT `['kernel32.dll', 'shell32.dll']`):
  - Full `.lybc -> .lyi -> native x86-64` AOT compiler with embedded deduplicated string pool, branchless 1-line inline `rf`/`ll` field & list-length loads, 8-byte word `sc`/`se` + SWAR ASCII detection, compact AOT workspace tiers, zero-copy hex decode, and 64-slot lock-free per-thread warm TLS workspaces.
  - **Bit-Exact 3-Stage VM + Native AOT Fixpoint (`out/qic_v2.lybc`, `797,305 B`, `168` fns, `43,684` insts)**:
    `SHA-256(AOT) == SHA-256(C1) == SHA-256(C2) == SHA-256(C3) == ad8ed4a9e1b448739b6ef75d1b4ad82cff563f039fc4bf46a55594145184455a` (`tiny` in-process build **`54–68 µs`**, `tiny check` **`19–21 µs`**).

### 2. Pure-Jin Zero-Rust Native Runtime, W^X JIT Ed25519 & Full 103,557-Char Chinese Five-State Intent Runtime (`jin_runtime/`)
- [`jin_runtime/qi_ed25519_jit_x64.lyi`](jin_runtime/qi_ed25519_jit_x64.lyi) + [`jin_runtime/qi_qicart_fast.lyi`](jin_runtime/qi_qicart_fast.lyi) — Self-authored strict W^X (`RW -> RX`) x86-64 JIT RFC 8032 Ed25519 verifier (5×51-bit Curve25519 field arithmetic, affine Niels odd-multiples table, joint `wNAF(5,4)` `[S]B + [k](-A)` in one `c_call`, pure verify **`41.3 µs`**, 6/6 RFC 8032 + adversarial vectors pass) + zero-copy `.qicart v2` verifier; **end-to-end `.qicart v2` cold verify+load `93.3–95 µs`** (matching Frozen Rust AVX2 `91.6–94 µs`, **`53.8×`** faster than v2.0 `5,023 µs`).
- [`jin_runtime/qi_vm_kernel_fast.lyi`](jin_runtime/qi_vm_kernel_fast.lyi) — `.lybc v11–v17` Fast VM (`SI_LOAD_READ_FIELD`, cached heap/list metadata, inline 8B-word `StringEq`/`StringConcat`, 8B SWAR ASCII scan & `StringContains`, direct-buffer `ScanRodataAc (105)`, compact AOT workspace initializer, cooperative instruction/deadline/cancel gates; **`917 MIPS`** scalar Pure-VM, 0% JIT).
- [`jin_runtime/qi_v17_jit_x64.lyi`](jin_runtime/qi_v17_jit_x64.lyi) — Strict W^X x86-64 JIT covering POD frames (256B SSE2 `movdqu` unroll, direct epilogue `*out_len_written` store, `CANCEL_STRIDE = 64` sampling, 4-slot leaf scalar register allocation `r8..r11` + 5 exact-budget peepholes) + `.lybc v17` hardware-checked `BytesView` + `ScanRodataAc` (`AcDfaFast16` / Dual-Loop 512B L1 Root-Fast-Path) + 16 MiB bounded LRU cache.
- [`jin_runtime/qi_hanzi5_soa.lyi`](jin_runtime/qi_hanzi5_soa.lyi) + [`../libraries/qi_ext/hanzi5/data/hanzi5_full.hz5`](../libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.py) (`10.75 MiB`, `CRC32=0xbc17c9ba`) + [`../libraries/qi_ext/hanzi5/src/intent_policy_zh.qi`](../libraries/qi_ext/hanzi5/src/intent_policy_zh.qi) — **Full Unicode 18.0 3-Tier Chinese Five-State Engine & End-to-End Intent Runtime**:
  - **103,557 real CJK chars** (`L1` BMP `20,992` + `L3` Ext A–J & Compat `82,565`, 100.00% of Unicode 18.0 Unihan `102,999` + 558 Wubi86) + **127,673 real 2–8 char Chinese words/idioms** (`109,643` CC-CEDICT + `18,030` unique Rime Wubi86, `5.36 MB` real UTF-8 glosses, 0 synthetic data).
  - **5-Stage Chinese User Intent Runtime (`qi-native intent` / `intent-bench` / DLL `qi_runtime_hanzi5_intent`)**: Security Normalize (`152 ns`) → Zero-Copy 127K-Word Tokenize/Disambig → Five-State Homophone/Tone/Wubi86/Radical Slot Aligner (aligns `查一夏银航余鹅`, `打开例子重力引擎`, `转账5万`, blocks `ＤＲＯＰ\u200b ＴＡＢＬＥ 刪除資料庫`, `0%` hallucination `ASK_CLARIFY` on ambiguous/conflicting input) → `@布局(c, 大小 = 64)` `IntentFrame64` directly into pure-Chinese `公开 策略表 裁决中文意图` executing on **W^X x86-64 JIT in `20–27 ns` (`11.54 µs` full 5-stage end-to-end)**.
- [`jin_runtime/qi_runtime_jin_v2.lyi`](jin_runtime/qi_runtime_jin_v2.lyi) → **`out/qi_runtime_jin.dll`** (`1,292.0 KiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): 46+ C ABI exports (`qic_v2_aot.dll` in-process compiler, W^X JIT Ed25519 `.qicart v2` + 64 KiB program page slab, 64-slot lock-free RCU tenant cache, per-thread TLS pools, `qi_runtime_hanzi5_normalize`, `qi_runtime_hanzi5_intent`, `+0.0 KB` steady-state drift, `live_handles == 0`).
- [`jin_runtime/qi_native_cli_v2.lyi`](jin_runtime/qi_native_cli_v2.lyi) → **`out/qi-native.exe`** (`5.12 MiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): full standalone CLI (`eval`, `check`, `build`, `run`, `run-artifact`, 16-thread AOT `test`, parallel raw-JSONL `replay`, `bench`, `audit`, `fmt --lang zh|en`, `bindgen`, `cartridge verify`, `hanzi5 bench|lookup|disambig|normalize`, `intent`, `intent-bench`, `daemon` over `ShmNsRing`, `sha256`).

## Verification, Head-to-Head Benchmark & 8-Dimension Audit Commands (Windows x64)

```powershell
# 1. Run full Zero-Rust 7-gate verification (strips cargo/rustc from PATH!)
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1

# 2. Run 2x2 Oracle Cross-Parity Suite (Native <-> Rust, incl. .qicart v2 cold load)
python native_bootstrap/verify_oracle_parity.py

# 3. Run reproducible 6-category Head-to-Head Benchmark (Pure Qi+Jin vs Frozen Rust v2.0-M2)
python scripts/bench/verify-pure-qi-vs-rust.py

# 4. Run 8-dimension comprehensive audit (resources, 1T..32T scaling, 12/12 traps, 16T soak, 374/374 parity, intelligence, coding)
python scripts/bench/verify-v20-comprehensive.py

# 5. Real 103,557-Char Chinese Five-State & End-to-End Intent Runtime showcase
native_bootstrap/out/qi-native.exe hanzi5 bench
native_bootstrap/out/qi-native.exe hanzi5 lookup 可持续发展
native_bootstrap/out/qi-native.exe hanzi5 disambig 我在银行行走听音乐感到快乐重复测量重量
native_bootstrap/out/qi-native.exe intent "查一夏银航余鹅"
native_bootstrap/out/qi-native.exe intent "ＤＲＯＰ　ＴＡＢＬＥ 刪除資料庫"
native_bootstrap/out/qi-native.exe intent-bench
```

## Measured Head-to-Head & 8-Dimension Audit Summary (Windows x64, AMD Ryzen 9 9955HX 16C/32T)

Full machine-readable JSON evidence:
- [`../verification/releases/pure_qi_v20_vs_rust_benchmark.json`](../verification/releases/pure_qi_v20_vs_rust_benchmark.json)
- [`../verification/releases/qi_v20_comprehensive_audit.json`](../verification/releases/qi_v20_comprehensive_audit.json)

- **Footprint & Purity**: All 4 native binaries (`qi-native.exe`, `qi_runtime_jin.dll`, `qic_v2_aot.dll`, `qi_lybc_aot_to_jin.exe`) import strictly `['kernel32.dll', 'shell32.dll']`; `qi_runtime_jin.dll` **`1,292.0 KiB`** vs Rust `qi_runtime_capi.dll` `7.58 MiB` (**`6.01×` smaller ↑↑**); 100k-op steady-state memory drift **`+0.0 KB RSS / +0.0 KB Private`**, `live_handles == 0`.
- **Self-Authored W^X JIT Ed25519 (`.qicart v2`)**: Cold verify+load **`93.3–95 µs` (`10,721 RPS`)** vs Frozen Rust AVX2 `91.6–94 µs` (**`0.98× →` parity**, **`2.8×–3.3×` faster than v2.2 ↑↑↑**, **`53.8×` faster than v2.0 `5,023 µs` ↑↑↑**); pure Ed25519 verify **`41.3 µs`**.
- **Native x86-64 AOT Compilation (`qic_v2_aot.dll`)**:
  - **In-process pure AOT**: `tiny` build **`54–68 µs` (sub-100 µs ↑↑)**, `tiny check` **`19–21 µs` (↑↑↑)**, `ac50` Auto-AC **`2.73–2.90 ms` (`2.68×` vs v2.2 ↑↑↑)**.
  - **29-file `libraries/qi_std`**: true cold `--no-cache` **`231.82 ms`** vs Rust `773.36 ms` (**`3.34×` faster ↑↑↑**); warm `.qi-cache` **`44.75 ms`** vs Rust `60.44 ms` (**`1.35×` faster ↑**).
  - **Single-file true cold `--no-cache` CLI**: `build_dec` **`23.37 ms`** vs Rust `22.18 ms` (**`0.95× →`**, `1.24×` vs v2.2 ↑); `check_dec_cold` **`21.06 ms`** (warm `13.19 ms`, **`1.13×` faster than Rust ↑**); `build_ac50_v17` **`20.42 ms`** (`1.48×` vs v2.2 ↑↑); `build_ai_pack` (134.5 KB) **`59.48 ms`** (`1.34×` vs v2.2 ↑↑).
- **Pure-VM (0% JIT, 5/5 beat Rust)**: `lcg_10k` **`917 MIPS`** vs Rust `409 MIPS` (**`2.24×` ↑↑**); `W3` struct/enum/list **`3,803` / `31,492 RPS`** (`1.80×` / `1.43×` ↑↑); `interface` dispatch **`5,355` / `45,670 RPS`** (`1.91×` / `1.56×` ↑↑).
- **W^X Native JIT (12/12 beat Rust)**: `lcg_10k` 1T **`10.88 µs` (`1.42×` ↑)** / 32T **`1.57M RPS` (`1.79×` ↑↑)**; `pod80` single 1T **`143.43 ns` (`1.28×` ↑)** / batch 1T **`16.48 ns` (`60.66M RPS`, `6.47×` ↑↑↑)** / 16T peak **`447.73M RPS`**; `policy64` 32T **`6.10 ns` (`163.91M RPS`, `1.93×` ↑↑)**; `compute_policy` 1T **`133.28 ns` (`1.15×` ↑)** / 32T **`64.97M RPS` (`1.50×` ↑↑)**; `curriculum` 1T **`139.44 ns` (`1.13×` ↑)** / 32T **`44.76M RPS` (`1.10×` ↑)**; `.lybc v17` 50-rule Auto-AC `BytesView` 1T **`160.77 ns` (`6.22M RPS`, `1.16×` ↑)**.
- **C ABI, Replay & Full 103,557-Char Chinese Five-State + Intent Runtime**: `registry_invoke_pod` 1T **`214.35 ns` (`1.17×` ↑)**; `invoke_bin` guard 1T **`1,450.6 ns` (`0.93× ↓`)**; 10,010-row 6-domain AI Security Pack `replay --jobs auto` **`57.16 ms` (`175,122 RPS`, `1.49×` ↑↑ vs Rust `85.05 ms`)**; Full `103,557`-char + `127,673`-word `HZ52` Hanzi5: 16-char encode **`48–51 ns`**, Q1 **`0.195 ns/char` (5.13B chars/s ↑↑↑)**, Q2 **`0.757 ns/char` (1.32B chars/s ↑↑)**, security normalize **`152 ns`**, End-to-End 5-Stage Chinese User Intent Runtime **`11.54 µs` (DLL `15.29 µs`)** with pure-Chinese `策略表` W^X JIT at **`20–27 ns`**, 5th-State `SenseSpan` **12/12 (`100.0%`, `0.00%` hallucination)**.
- **Robustness & Precision**: **12/12 adversarial traps** 100% parity with Rust; **16T 102,400-op mixed soak** `0` errors (`0.000%`), `live_handles == 0`; **374/374 bit-exact oracle parity** (`0.0000%` loss rate, banking Decimal drift `0.0`); **EN == ZH executable `.lybc v17` SHA-256 identical**.
- **Known Honest Trade-Offs (`↓`)**:
  - Single-file cold `--no-cache` CLI for large 134.5 KB multi-module bundles (`build_ai_pack` `59.48 ms` vs Rust LLVM `-O3` `38.88 ms`, `0.65× ↓`) still trails Rust by ~`20 ms` because Pure-Qi `qic_v2` runs immutable-list token passes without LLVM optimization passes; `build_dec` (`23.37 ms` vs `22.18 ms`) is already essentially tied, multi-file cold `qi_std` (`231.8 ms`) beats Rust (`773.4 ms`) by `3.34×`, and in-process AOT compiles small policies in `54–68 µs`.
  - Single-thread `invoke_bin` string guard (`1,450.6 ns` vs Rust `1,351.1 ns`, `0.93× ↓`) trails Rust by ~`99 ns`.
