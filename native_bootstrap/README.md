# Pure-Qi + Pure-Jin Zero-Rust Native Qi v2.4 (`native_bootstrap/`)

100% Rust-free, zero-CRT production toolchain uniting **Modern x86-64 Hardware-Accelerated W^X Cryptography (`CPUID+XGETBV` + `SHA-NI` + BMI2 `SHA-512` + `BMI2/ADX 4×64` + Zen 5 `AVX-512 IFMA` zero-spill Ed25519 + Randomized Batch Ed25519 `12.68 µs/sig`, beating Frozen Rust `.qicart v2` by `1.42×`)**, **Pure-Qi Self-Hosted Bilingual Compiler (`qic_v2.lybc` + Native x86-64 AOT `qic_v2_aot.dll`)**, **Pure-Jin Native Runtime (`qi-native.exe` + `qi_runtime_jin.dll`)**, and the **Full Unicode 18.0 Chinese Five-State Engine & User Intent Runtime (`hanzi5_full.hz5`: 103,557 CJK chars + 127,673 real 2–8 char words)** — verified end-to-end with `cargo`/`rustc` stripped from `PATH` and PE Import Address Tables strictly limited to `['kernel32.dll', 'shell32.dll']`.

> **Option A Legacy Rust Archive Policy**: Legacy Rust crates under `crates/*.rs` are frozen and tagged as **`v1.9-rust-final`** (`b857bb0`) solely as an offline verification oracle and historical reference. Daily builds, tests, execution, and embedding run 100% on the Zero-Rust Native Qi v2.4 stack below.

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

### 2. Pure-Jin Zero-Rust Native Runtime, Modern x86-64 Hardware Crypto & Full 103,557-Char Chinese Five-State Intent Runtime (`jin_runtime/`)
- [`jin_runtime/qi_sha_jit_x64.lyi`](jin_runtime/qi_sha_jit_x64.lyi) — Runtime `CPUID + XGETBV` hardware capability probe (`0x1FF` on Zen 5) + strict W^X (`RW -> RX`) native x86-64 JIT **Hardware `SHA-NI` `SHA-256`** (`sha256rnds2`/`sha256msg1`/`sha256msg2`, 20 KB **`8.59–10.23 µs`**, `2.38 GB/s`, `4.79×`↑ vs W^X scalar / `5.86×`↑ vs `std/sha256`) + **W^X BMI2 `rorx` `SHA-512`** (256 B **`661–923 ns`**, `8.9×–12.5×`↑ vs `std/sha512`) with non-SHA-NI / non-BMI2 fallbacks (77/77 NIST boundary digests bit-exact).
- [`jin_runtime/qi_ed25519_jit_x64.lyi`](jin_runtime/qi_ed25519_jit_x64.lyi) + [`jin_runtime/qi_qicart_fast.lyi`](jin_runtime/qi_qicart_fast.lyi) — 3-tier hardware-dispatched strict W^X (`RW -> RX`) x86-64 JIT RFC 8032 Ed25519 verifier:
  - **Tier 0** (Scalar `5×51` baseline): `40.89 µs`;
  - **Tier 1** (`BMI2 mulx + ADX adcx/adox` dual carry-chain `4×64` repeated squaring): **`36.60 µs`** (`1.12×–1.15×`↑ vs Tier 0);
  - **Tier 2** (Zen 5 native 256-bit **`AVX-512 IFMA + VL` `ymm0..ymm31`** zero-spill register-resident Curve25519 + 2-lane parallel `ge_frombytes_2x(A, R)` + zero-`fe_inv` projective identity check + W^X BMI2 `SHA-512`): **`20.16–23.78 µs`** (`1.74×–2.05×`↑↑ vs v2.3 `41.3 µs`);
  - **Randomized Batch Ed25519** (128-bit SHA-512 randomizers `z_i ∈ [2^127, 2^128-1]` + 4-way `AVX-512 IFMA` `ge_frombytes_4x` + Shared-Doubling Straus + zero `fe_inv` + automatic fault isolation): **`12.68 µs/sig`** at `N=64` (**`78,864 sigs/s`** single-core, DLL C ABI Batch 64 **`12.91 µs/sig`**, `3.26×`↑↑↑ vs v2.3);
  - **Zero-copy `.qicart v2` cold verify+load (`SHA-NI` + `AVX-512 IFMA`)**: **`109.8 µs` (`9,106 RPS`)** vs Frozen Rust AVX2 `156.4 µs` (**`1.42×` faster than Frozen Rust ↑↑**, `live_handles == 0`).
- [`jin_runtime/qi_vm_kernel_fast.lyi`](jin_runtime/qi_vm_kernel_fast.lyi) — `.lybc v11–v17` Fast VM (`SI_LOAD_READ_FIELD`, cached heap/list metadata, inline 8B-word `StringEq`/`StringConcat`, 8B SWAR ASCII scan & `StringContains`, direct-buffer `ScanRodataAc (105)`, compact AOT workspace initializer, cooperative instruction/deadline/cancel gates; **`672–917 MIPS`** scalar Pure-VM, 0% JIT).
- [`jin_runtime/qi_v17_jit_x64.lyi`](jin_runtime/qi_v17_jit_x64.lyi) — Strict W^X x86-64 JIT covering POD frames (256B SSE2 `movdqu` unroll, direct epilogue `*out_len_written` store, `CANCEL_STRIDE = 64` sampling, 4-slot leaf scalar register allocation `r8..r11` + 5 exact-budget peepholes) + `.lybc v17` hardware-checked `BytesView` + `ScanRodataAc` (`AcDfaFast16` / Dual-Loop 512B L1 Root-Fast-Path) + 16 MiB bounded LRU cache.
- [`jin_runtime/qi_hanzi5_soa.lyi`](jin_runtime/qi_hanzi5_soa.lyi) + [`../libraries/qi_ext/hanzi5/data/hanzi5_full.hz5`](../libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.py) (`10.75 MiB`, `CRC32=0xbc17c9ba`) + [`../libraries/qi_ext/hanzi5/src/intent_policy_zh.qi`](../libraries/qi_ext/hanzi5/src/intent_policy_zh.qi) — **Full Unicode 18.0 3-Tier Chinese Five-State Engine & End-to-End Intent Runtime**:
  - **103,557 real CJK chars** (`L1` BMP `20,992` + `L3` Ext A–J & Compat `82,565`, 100.00% of Unicode 18.0 Unihan `102,999` + 558 Wubi86) + **127,673 real 2–8 char Chinese words/idioms** (`109,643` CC-CEDICT + `18,030` unique Rime Wubi86, `5.36 MB` real UTF-8 glosses, 0 synthetic data).
  - **5-Stage Chinese User Intent Runtime (`qi-native intent` / `intent-bench` / DLL `qi_runtime_hanzi5_intent`)**: Security Normalize (`225 ns`) → Zero-Copy 127K-Word Tokenize/Disambig → Five-State Homophone/Tone/Wubi86/Radical Slot Aligner (`0%` hallucination `ASK_CLARIFY` on ambiguous/conflicting input) → `@布局(c, 大小 = 64)` `IntentFrame64` directly into pure-Chinese `公开 策略表 裁决中文意图` executing on **W^X x86-64 JIT in `27 ns` (`19.1 µs` full 5-stage end-to-end)**.
- [`jin_runtime/qi_runtime_jin_v2.lyi`](jin_runtime/qi_runtime_jin_v2.lyi) → **`out/qi_runtime_jin.dll`** (`1,598.0 KiB` / `1.56 MiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): 49+ C ABI exports (including `qi_runtime_cpu_caps`, `qi_runtime_ed25519_tier`, `qi_runtime_verify_ed25519_batch`, `qic_v2_aot.dll` in-process compiler, `SHA-NI` + `AVX-512 IFMA` `.qicart v2`, 64-slot lock-free RCU tenant cache, per-thread TLS pools, `qi_runtime_hanzi5_normalize`, `qi_runtime_hanzi5_intent`, `+0.0 KB` steady-state drift, `live_handles == 0`).
- [`jin_runtime/qi_native_cli_v2.lyi`](jin_runtime/qi_native_cli_v2.lyi) → **`out/qi-native.exe`** (`6.12 MiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): full standalone CLI (`eval`, `check`, `build`, `run`, `run-artifact`, 16-thread AOT `test`, parallel raw-JSONL `replay`, `bench`, `audit`, `fmt --lang zh|en`, `bindgen`, `cartridge verify`, `crypto-bench`, `hanzi5 bench|lookup|disambig|normalize`, `intent`, `intent-bench`, `daemon` over `ShmNsRing`, `sha256` on `SHA-NI`).

## Verification, Head-to-Head Benchmark & 8-Dimension Audit Commands (Windows x64)

```powershell
# 1. Run full Zero-Rust 8-gate verification (strips cargo/rustc from PATH!)
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1

# 2. Run 2x2 Oracle Cross-Parity Suite (Native <-> Rust, incl. .qicart v2 cold load)
python native_bootstrap/verify_oracle_parity.py

# 3. Run reproducible 6-category Head-to-Head Benchmark (Pure Qi+Jin vs Frozen Rust v2.0-M2)
python scripts/bench/verify-pure-qi-vs-rust.py

# 4. Run 8-dimension comprehensive audit (resources, 1T..32T scaling, 12/12 traps, 16T soak, 374/374 parity, intelligence, coding)
python scripts/bench/verify-v20-comprehensive.py

# 5. Live Modern Hardware Crypto & Real 103,557-Char Chinese Five-State / Intent showcase
native_bootstrap/out/qi-native.exe crypto-bench
native_bootstrap/out/qi-native.exe hanzi5 bench
native_bootstrap/out/qi-native.exe hanzi5 lookup 可持续发展
native_bootstrap/out/qi-native.exe hanzi5 disambig 我在银行行走听音乐感到快乐重复测量重量
native_bootstrap/out/qi-native.exe intent "查一夏银航余鹅"
native_bootstrap/out/qi-native.exe intent-bench
```

## Measured Head-to-Head & 8-Dimension Audit Summary (Windows x64, AMD Ryzen 9 9955HX 16C/32T)

Full machine-readable JSON evidence:
- [`../verification/releases/pure_qi_v20_vs_rust_benchmark.json`](../verification/releases/pure_qi_v20_vs_rust_benchmark.json)
- [`../verification/releases/qi_v20_comprehensive_audit.json`](../verification/releases/qi_v20_comprehensive_audit.json)

- **Footprint & Purity**: All 4 native binaries (`qi-native.exe`, `qi_runtime_jin.dll`, `qic_v2_aot.dll`, `qi_lybc_aot_to_jin.exe`) import strictly `['kernel32.dll', 'shell32.dll']`; `qi_runtime_jin.dll` **`1.56 MiB`** vs Rust `qi_runtime_capi.dll` `7.58 MiB` (**`4.86×` smaller ↑↑**); 100k-op steady-state memory drift **`+0.0 KB RSS / +0.0 KB Private`**, `live_handles == 0`.
- **Modern x86-64 Hardware W^X Cryptography (`.qicart v2` + `crypto-bench`)**:
  - `SHA-256` 20 KB: Hardware `SHA-NI` **`8.59 µs`** (`2.38 GB/s`) vs W^X Scalar `41.18 µs` (**`4.79×` ↑↑**) & `std/sha256` `50.32 µs` (**`5.86×` ↑↑↑**);
  - `SHA-512` 256 B: W^X BMI2 `rorx` **`661–923 ns`** vs `std/sha512` `8.24 µs` (**`8.9×–12.5×` ↑↑↑**);
  - Single Ed25519 verify: Tier 0 `40.89 µs` → Tier 1 (`BMI2+ADX 4×64`) **`36.60 µs` (`1.12×` ↑)** → Tier 2 (`AVX-512 IFMA` + zero-`fe_inv`) **`20.16–23.78 µs` (`1.74×–2.05×` vs v2.3 ↑↑)**;
  - Randomized Batch Ed25519 (128-bit randomizers + 4-way `AVX-512 IFMA` + Shared-Doubling Straus): **`12.68 µs/sig`** at `N=64` (**`78,864 sigs/s` single-core**, DLL C ABI Batch 64 **`12.91 µs/sig`**, **`3.26×` vs v2.3 ↑↑↑**);
  - **`.qicart v2` cold verify+load**: Native **`109.8 µs` (`9,106 RPS`)** vs Frozen Rust AVX2 `156.4 µs` (**`1.42×` faster than Frozen Rust ↑↑**, **`45.7×` faster than v2.0 `5,023 µs` ↑↑↑**).
- **Native x86-64 AOT Compilation (`qic_v2_aot.dll`)**:
  - **In-process pure AOT**: `tiny` build **`54–68 µs`**, `tiny check` **`19–21 µs`**.
  - **29-file `libraries/qi_std`**: true cold `--no-cache` **`244.3 ms`** vs Rust `838.1 ms` (**`3.43×` faster ↑↑↑**); warm `.qi-cache` **`49.7 ms`** vs Rust `73.6 ms` (**`1.48×` faster ↑**).
  - **Single-file CLI**: `check_dec_warm` **`12.69 ms`** vs Rust `17.18 ms` (**`1.35×` faster ↑**); true cold `build_dec` `28.96 ms` vs `24.05 ms`, `build_ac50_v17` `25.82 ms` vs `16.03 ms`, `build_ai_pack` (134.5 KB) `85.43 ms` vs `48.79 ms`.
- **Pure-VM (0% JIT, 5/5 beat Rust)**: `lcg_10k` **`672 MIPS`** vs Rust `409 MIPS` (**`1.64×` ↑↑**); `W3` struct/enum/list **`2,823` / `34,538 RPS`** (`1.73×` / `1.53×` ↑↑); `interface` dispatch **`3,078` / `45,316 RPS`** (`1.36×` / `1.70×` ↑↑).
- **W^X Native JIT (10/12 lead/tie Rust)**: `lcg_10k` 1T **`13.02 µs` (`1.55×` ↑)** / 32T **`1.59M RPS` (`1.71×` ↑↑)**; `pod80` single 1T **`174.71 ns` (`1.03×` ↑)** / batch 1T **`22.12 ns` (`45.21M RPS`, `5.97×` ↑↑↑)** / 32T scaling peak **`379.65M RPS` (`2.11×` ↑↑)**; `policy64` 1T **`176.85 ns` (`1.38×` ↑)** / 32T **`7.60 ns` (`131.61M RPS`, `1.58×` ↑↑)**; `compute_policy` 32T **`47.54M RPS` (`1.30×` ↑)**; `curriculum` 32T **`31.99M RPS` (`1.14×` ↑)**; `.lybc v17` 50-rule Auto-AC `BytesView` 1T **`267.77 ns` (`1.00× →`)**.
- **C ABI, Replay & Full 103,557-Char Chinese Five-State + Intent Runtime**: 10,010-row 6-domain AI Security Pack `replay --jobs auto` **`64.82 ms` (`154,427 RPS`, `1.46×` ↑↑ vs Rust `94.74 ms`)** & `replay --jobs 1` **`365.38 ms` (`1.05×` ↑ vs Rust `382.92 ms`)**; Full `103,557`-char + `127,673`-word `HZ52` Hanzi5: 16-char encode **`59 ns`**, Q1 **`0.257 ns/char` (3.89B chars/s ↑↑↑)**, Q2 **`1.040 ns/char` ↑↑**, security normalize **`225 ns`**, End-to-End 5-Stage Chinese User Intent Runtime **`19.1 µs`** with pure-Chinese `策略表` W^X JIT at **`27 ns`**, 5th-State `SenseSpan` **12/12 (`100.0%`, `0.00%` hallucination)**.
- **Robustness & Precision**: **12/12 adversarial traps** 100% parity with Rust; **16T 102,400-op mixed soak** `0` errors (`0.000%`), `live_handles == 0`; **374/374 bit-exact oracle parity** (`0.0000%` loss rate, banking Decimal drift `0.0`); **EN == ZH executable `.lybc v17` SHA-256 identical**.
- **Known Honest Trade-Offs (`↓`)**:
  - Single-file cold `--no-cache` CLI for large 134.5 KB multi-module bundles (`build_ai_pack` `85.43 ms` vs Rust LLVM `-O3` `48.79 ms`, `0.57× ↓`) still trails Rust because Pure-Qi `qic_v2` runs immutable-list token passes without LLVM optimization passes; meanwhile multi-file cold `qi_std` (`244.3 ms`) beats Rust (`838.1 ms`) by `3.43×`, warm `check_dec` (`12.69 ms`) beats Rust (`17.18 ms`) by `1.35×`, and in-process AOT compiles small policies in `54–68 µs`.
  - Single-thread C ABI per-call overhead on `registry_invoke_pod` (`368.9 ns` vs `298.1 ns`, `0.81× ↓`) and `invoke_bin` (`1,972.3 ns` vs `1,910.7 ns`, `0.97× ↓`) has minor per-call dispatch jitter; batch mode (`invoke_pod_batch`) leads Rust by `5.97×`.
