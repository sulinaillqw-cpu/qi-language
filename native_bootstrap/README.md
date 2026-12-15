# Pure-Qi + Pure-Jin Zero-Rust Native Qi v2.4 (`native_bootstrap/`)

100% Rust-free, Python-free, zero-CRT production toolchain & verification suite uniting **Modern x86-64 Hardware-Accelerated W^X Cryptography (`CPUID+XGETBV` + `SHA-NI` + BMI2 `SHA-512` + `BMI2/ADX 4×64` + Zen 5 `AVX-512 IFMA` zero-spill Ed25519 + Randomized Batch Ed25519 `11.18–11.52 µs/sig`, beating Frozen Rust `.qicart v2` by `1.21×`)**, **Pure-Qi Self-Hosted Bilingual Compiler (`qic_v2.lybc` + Native x86-64 AOT `qic_v2_aot.dll`)**, **Pure-Jin Native Runtime (`qi-native.exe` + `qi_runtime_jin.dll`)**, **Pure-Jin Zero-Python Verification, Parity, Benchmark & Audit Suite (`qi_verify_native.exe` + `bench_capi_head2head.exe` + `qi_harness_workers.dll`)**, and the **Pure-Jin-Built Unicode 18.0 Chinese Five-State Engine & User Intent Runtime (`qi_build_hanzi5.exe` → `hanzi5_full.hz5`: 103,575 CJK chars + 127,673 real 2–8 char words)** — verified end-to-end with `cargo`/`rustc` AND `python` stripped from `PATH`, with all 8 native binaries' PE Import Address Tables strictly limited to `['kernel32.dll', 'shell32.dll']`.

> **Option A Legacy Rust Archive Policy**: Legacy Rust crates under `crates/*.rs` are frozen and tagged as **`v1.9-rust-final`** (`b857bb0`) solely as an offline verification oracle and historical reference. Daily builds, tests, execution, and embedding run 100% on the Zero-Rust Native Qi v2.4 stack below.

## Directory Layout

### 1. Pure-Qi Self-Hosted Bilingual Compiler (`qi_compiler/src/`) + Native x86-64 AOT (`qic_v2_aot.dll`)
- [`qi_compiler/src/01_data_and_lexer.qi`](qi_compiler/src/01_data_and_lexer.qi) — UTF-8 bilingual lexer with fast single-char delimiter dispatch + O(1) length/char0 keyword dispatch (`策略表`/`函数`/`结构体`/`枚举`/`接口`/`实现`/`自身`/`整数`/`浮点`/`布尔`/`文本`/`字节视图`/`字典`/`当`/`且`/`或`/`默认`/`布局`/`大小`, fullwidth punctuation, scientific floats, `r"..."`, `f"..."`, hex/bin/oct literals).
- [`qi_compiler/src/02a_ac_and_utf8.qi`](qi_compiler/src/02a_ac_and_utf8.qi) — RFC 3629 UTF-8 encoder, 256-entry `hex2` balanced-tree encoder, and O(1) row-chunked compile-time Byte-Class Aho-Corasick DFA (`AcDfaV1`) builder for `.lybc v17` Section 5 `.rodata_tbl`.
- [`qi_compiler/src/02b_desugar_modules.qi`](qi_compiler/src/02b_desugar_modules.qi) — Multi-module linker (O(1) 64-bucket `StrSet64` symbol qualifier + `IMP_START`/`IMP_END` imported-module scope markers for true cross-module DCE), `policy table` BSP tree lowerer, collision-free bilingual `impl`/`interface` lowerer (`impl Iface for Type` / `实现 接口 为 类型`, `Unit`-returning methods, `Self` substitution), `@repr(c)` fixed-array `[T; N]` POD desugarer, iterative generic monomorphizer (preserving generic `fun`/`struct`/`enum` templates for on-demand instantiation), `if let` lowerer.
- [`qi_compiler/src/03_compiler_core.qi`](qi_compiler/src/03_compiler_core.qi) — Type checker and `.lybc v17` bytecode compiler with O(1) 128-bucket `find_fn` & 64-bucket `find_struct` hash tables, demand-driven reachable compilation, Auto-AC `>= 2` fusion on both `String` and `BytesView` -> `ScanRodataAc (105)`, `@layout(c)`/`@布局(c)` POD validation, closures, `Map<K, V>` & `Set<T>` (both primitive O(1) key index and composite structural equality), qualified `Result::Ok`/`Err` & `Option::Some`/`None` shorthand (expressions, `match`, `if let`, `?`, `==`), full `String` (`.upper()`/`.lower()`/`.equals()`/...) & `List` chainable methods, automatic implicit interface boxing (`coerce_to_expected`) across all expression/statement/collection sites, and full on-demand generic `fun`/`struct`/`enum` type inference.
- [`qi_compiler/src/04_emit_and_tools.qi`](qi_compiler/src/04_emit_and_tools.qi) — True imported-module BFS DCE, `hex2`-accelerated `.lybc v16`/`v17` encoder, zero-emit `check_qi_json`, bilingual `fmt --lang preserve|zh|en`, RFC-QI-02 dual-track `bindgen --lang jin-bridge`.
- [`jin_runtime/qi_lybc_aot_to_jin.lyi`](jin_runtime/qi_lybc_aot_to_jin.lyi) + [`jin_runtime/qi_aot_runtime_slim.lyi`](jin_runtime/qi_aot_runtime_slim.lyi) → **`out/qi_lybc_aot_to_jin.exe`** (`631.5 KiB`, PE IAT `['kernel32.dll', 'shell32.dll']`) → generates `qic_v2_native_aot.lyi` → compiled by Jin `0.42.0+` to **`out/qic_v2_aot.dll`** (`1.83 MiB` / `1,915,904 B`, PE IAT `['kernel32.dll', 'shell32.dll']`):
  - Full `.lybc -> .lyi -> native x86-64` AOT compiler with embedded deduplicated string pool, slim standalone AOT runtime (decoupled from full VM/JSON/Net/Pattern/Crypto), BFS reachable-only emission, batched `s8`/`s4`/`p8` field & pool writes, 8-byte word `sc`/`se` + SWAR ASCII detection, compact AOT workspace tiers, zero-copy hex decode, and 64-slot lock-free per-thread warm TLS workspaces.
  - **Bit-Exact 3-Stage VM Fixpoint + AOT Parity (`out/qic_v2.lybc`, `886,524 B`, `180` fns, `48,660` insts, 30/30 `libraries/qi_std` parity)**:
    `SHA-256(C1) == SHA-256(C2) == SHA-256(C3) == 9cafae4abab6467385a720a38eefb93f83532a1f9b7d7ac4458eaefd23678c91`.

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
- [`jin_runtime/qi_hanzi5_soa.lyi`](jin_runtime/qi_hanzi5_soa.lyi) + [`../libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.lyi`](../libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.lyi) (`out/qi_build_hanzi5.exe` → `hanzi5_full.hz5`, `10.91 MiB`, IEEE CRC-32 verified, 0% Python) + [`../libraries/qi_ext/hanzi5/src/intent_policy_zh.qi`](../libraries/qi_ext/hanzi5/src/intent_policy_zh.qi) — **Full Unicode 18.0 3-Tier Chinese Five-State Engine & End-to-End Intent Runtime**:
  - **103,575 real CJK chars** (`L1` BMP `20,992` + `L3` Ext A–J & Compat `82,583`, 100.00% of Unicode 18.0 Unihan `102,999` + Rime Wubi86) + **127,673 real 2–8 char Chinese words/idioms** (`109,643` CC-CEDICT + `18,030` unique Rime Wubi86, 0 synthetic data).
  - **5-Stage Chinese User Intent Runtime (`qi-native intent` / `intent-bench` / DLL `qi_runtime_hanzi5_intent`)**: Security Normalize (`157 ns`) → Zero-Copy 127K-Word Tokenize/Disambig → Five-State Homophone/Tone/Wubi86/Radical Slot Aligner (`0%` hallucination `ASK_CLARIFY` on ambiguous/conflicting input) → `@布局(c, 大小 = 64)` `IntentFrame64` directly into pure-Chinese `公开 策略表 裁决中文意图` executing on **W^X x86-64 JIT in `18–20 ns` (`12.4–13.7 µs` full 5-stage end-to-end)**.
- [`bench/qi_verify_native.lyi`](bench/qi_verify_native.lyi) + [`bench/qi_verify_bench.lyi`](bench/qi_verify_bench.lyi) + [`bench/qi_verify_audit.lyi`](bench/qi_verify_audit.lyi) + [`bench/bench_capi_head2head.lyi`](bench/bench_capi_head2head.lyi) + [`bench/qi_harness_workers.lyi`](bench/qi_harness_workers.lyi) + [`bench/qi_harness_common.lyi`](bench/qi_harness_common.lyi) → **`out/qi_verify_native.exe`**, **`out/bench_capi_head2head.exe`**, **`out/qi_harness_workers.dll`** (all PE IAT strictly `['kernel32.dll', 'shell32.dll']`): 100% Pure-Jin zero-Python PE purity checker, C ABI SDK gate, 2×2 cross-engine oracle parity suite, 6-category H2H benchmark, and 8-dimension comprehensive audit.
- [`jin_runtime/qi_runtime_jin_v2.lyi`](jin_runtime/qi_runtime_jin_v2.lyi) → **`out/qi_runtime_jin.dll`** (`1,598.0 KiB` / `1.56 MiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): 49+ C ABI exports (including `qi_runtime_cpu_caps`, `qi_runtime_ed25519_tier`, `qi_runtime_verify_ed25519_batch`, `qic_v2_aot.dll` in-process compiler, `SHA-NI` + `AVX-512 IFMA` `.qicart v2`, 64-slot lock-free RCU tenant cache, per-thread TLS pools, `qi_runtime_hanzi5_normalize`, `qi_runtime_hanzi5_intent`, `+0.0 KB` steady-state drift, `live_handles == 0`).
- [`jin_runtime/qi_native_cli_v2.lyi`](jin_runtime/qi_native_cli_v2.lyi) → **`out/qi-native.exe`** (`6.12 MiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): full standalone CLI (`eval`, `check`, `build`, `run`, `run-artifact`, 16-thread AOT `test`, parallel raw-JSONL `replay`, `bench`, `audit`, `fmt --lang zh|en`, `bindgen`, `cartridge verify`, `crypto-bench`, `hanzi5 bench|lookup|disambig|normalize`, `intent`, `intent-bench`, `daemon` over `ShmNsRing`, `sha256` on `SHA-NI`).

## Verification, Head-to-Head Benchmark & 8-Dimension Audit Commands (0% Rust, 0% Python, Windows x64)

```powershell
# 1. Run full Zero-Rust Zero-Python 8-gate verification (strips cargo/rustc & python from PATH!)
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1

# 2. Run 2x2 Oracle Cross-Parity Suite (Native <-> Rust, incl. .qicart v2 cold load — 0% Python!)
native_bootstrap/out/qi_verify_native.exe oracle-parity

# 3. Run reproducible 6-category Head-to-Head Benchmark (Pure Qi+Jin vs Frozen Rust v2.0-M2 — 0% Python!)
native_bootstrap/out/qi_verify_native.exe bench-h2h

# 4. Run 8-dimension comprehensive audit (resources, 1T..32T scaling, 12/12 traps, 16T soak, 374/374 parity, intelligence, coding — 0% Python!)
native_bootstrap/out/qi_verify_native.exe audit

# Or run oracle-parity + bench-h2h + audit in a single 0%-Rust 0%-Python command (~20s total):
native_bootstrap/out/qi_verify_native.exe all

# 5. Live Modern Hardware Crypto & Real 103,575-Char Chinese Five-State / Intent showcase
native_bootstrap/out/qi-native.exe crypto-bench
native_bootstrap/out/qi-native.exe hanzi5 bench
native_bootstrap/out/qi-native.exe hanzi5 lookup 可持续发展
native_bootstrap/out/qi-native.exe hanzi5 disambig 我在银行行走听音乐感到快乐重复测量重量
native_bootstrap/out/qi-native.exe intent "查一夏银航余鹅"
native_bootstrap/out/qi-native.exe intent-bench

# 6. Rebuild hanzi5_full.hz5 from raw Unicode 18.0 + CC-CEDICT + Rime Wubi86 (0% Python!)
native_bootstrap/out/qi_build_hanzi5.exe
```

## Measured Head-to-Head & 8-Dimension Audit Summary (0% Python Harness, Windows x64, AMD Ryzen 9 9955HX 16C/32T)

Full machine-readable JSON evidence (generated directly by `qi_verify_native.exe`):
- [`../verification/releases/pure_qi_v20_vs_rust_benchmark.json`](../verification/releases/pure_qi_v20_vs_rust_benchmark.json)
- [`../verification/releases/qi_v20_comprehensive_audit.json`](../verification/releases/qi_v20_comprehensive_audit.json)

- **Footprint & Purity**: All 8 native binaries (`qi-native.exe`, `qi_runtime_jin.dll`, `qic_v2_aot.dll`, `qi_lybc_aot_to_jin.exe`, `qi_verify_native.exe`, `bench_capi_head2head.exe`, `qi_harness_workers.dll`, `qi_build_hanzi5.exe`) import strictly `['kernel32.dll', 'shell32.dll']`; `qi_runtime_jin.dll` **`1.56 MiB`** vs Rust `qi_runtime_capi.dll` `7.58 MiB` (**`4.86×` smaller ↑↑**); 100k-op steady-state memory drift **`+0.0 KB RSS / +0.0 KB Private`**, `live_handles == 0`.
- **Modern x86-64 Hardware W^X Cryptography (`.qicart v2` + `crypto-bench`)**:
  - `SHA-256` 20 KB: Hardware `SHA-NI` **`8.46–8.55 µs`** (`2.42 GB/s`) vs W^X Scalar `31.44 µs` (**`3.72×` ↑↑**) & `std/sha256` `50.32 µs` (**`5.95×` ↑↑↑**);
  - `SHA-512` 256 B: W^X BMI2 `rorx` **`696–701 ns`** vs `std/sha512` `8.24 µs` (**`11.8×` ↑↑↑**);
  - Single Ed25519 verify: Tier 0 `35.92 µs` → Tier 1 (`BMI2+ADX 4×64`) **`34.26 µs`** → Tier 2 (`AVX-512 IFMA` + zero-`fe_inv`) **`20.16–23.39 µs` (`1.77×–2.05×` vs v2.3 ↑↑)**;
  - Randomized Batch Ed25519 (128-bit randomizers + 4-way `AVX-512 IFMA` + Shared-Doubling Straus): **`11.18–11.52 µs/sig`** at `N=64` (**`86.8k–89.4k sigs/s` single-core**, **`3.69×` vs v2.3 ↑↑↑**);
  - **`.qicart v2` cold verify+load**: Native **`104.5 µs` (`9,562 RPS`)** vs Frozen Rust AVX2 `126.6 µs` (**`1.21×` faster than Frozen Rust ↑**, **`48.1×` faster than v2.0 `5,023 µs` ↑↑↑**).
- **Pure-VM (0% JIT, 5/5 sweep over Rust)**: `lcg_10k` **`924 MIPS`** vs Rust `409 MIPS` (**`2.26×` ↑↑**); `W3` struct/enum/list **`3,745` / `47,686 RPS`** (`1.81×` / `1.98×` ↑↑); `interface` dispatch **`4,884` / `52,538 RPS`** (`1.81×` / `1.86×` ↑↑).
- **W^X Native JIT (12/12 clean sweep over Rust, 0% Python GIL overhead)**: `lcg_10k` 1T **`10.99 µs` (`1.33×` ↑)** / 32T **`2.02M RPS` (`1.95×` ↑↑)**; `pod80` single 1T **`149.43 ns` (`1.10×` ↑)** / batch 1T **`17.33 ns` (`57.68M RPS`, `6.24×` ↑↑↑)** / 32T **`1.59 ns` (`626.52M RPS`, `4.63×` ↑↑↑)** / 32T scaling peak **`703.45M RPS` (`4.07×` ↑↑↑)**; `policy64` 1T **`143.82 ns` (`1.12×` ↑)** / 32T **`1.08 ns` (`921.48M RPS`, `7.74×` ↑↑↑)**; `compute_policy` 1T **`138.29 ns` (`1.26×` ↑)** / 32T **`446.53M RPS` (`3.00×` ↑↑↑)**; `curriculum` 1T **`159.25 ns` (`1.05×` ↑)** / 32T **`130.15M RPS` (`1.58×` ↑↑)**; `.lybc v17` 50-rule Auto-AC `BytesView` 1T **`191.78 ns` (`5.21M RPS`, `1.29×` ↑)**.
- **C ABI, Replay & Full 103,575-Char Chinese Five-State + Intent Runtime**: `registry_invoke_pod` 1T **`207.85 ns` (`1.24×` ↑)**; `invoke_bin` guard 1T **`1,338.59 ns` (`1.05×` ↑)**; 10,010-row 6-domain AI Security Pack `replay --jobs auto` **`77.89 ms` (`128,507 RPS`, `1.40×` ↑ vs Rust `109.53 ms`)**; Full `103,575`-char + `127,673`-word `HZ52` Hanzi5: 16-char encode **`49–52 ns`**, Q1 **`0.200–0.207 ns/char` (5.0B chars/s ↑↑↑)**, Q2 **`0.776–0.801 ns/char` ↑↑**, security normalize **`157 ns`**, End-to-End 5-Stage Chinese User Intent Runtime **`12.4–13.7 µs`** with pure-Chinese `策略表` W^X JIT at **`18–20 ns`**, 5th-State `SenseSpan` **12/12 (`100.0%`, `0.00%` hallucination)**.
- **Robustness & Precision**: **12/12 adversarial traps** 100% parity with Rust (`cancel_preempt` **`31.2 µs`** vs Rust `47.4 µs` ↑); **16T 102,400-op mixed soak (with live rollback)** **`7.05 ms` (`14.51M RPS`)**, `0` errors (`0.000%`), `live_handles == 0`; **374/374 bit-exact oracle parity** (`0.0000%` loss rate, banking Decimal drift `0.0`); **EN == ZH executable `.lybc v17` SHA-256 identical**.
- **Known Honest Trade-Offs (`↓`)**:
  - Single-file cold `--no-cache` CLI for large 134.5 KB multi-module bundles (`build_ai_pack` `74.11 ms` vs Rust LLVM `-O3` `54.25 ms`, `0.73× ↓`) still trails Rust because Pure-Qi `qic_v2` runs immutable-list token passes without LLVM optimization passes; meanwhile `build_ac50_v17` (`32.57 ms` vs `74.58 ms`, `2.28×` ↑↑) and multi-file cold `qi_std` (`256.4 ms` vs `704.0 ms`, `2.74×` ↑↑) beat Rust, warm `check_dec` (`23.79 ms` vs `26.65 ms`, `1.12×` ↑) beats Rust, and in-process AOT compiles small policies in `54–68 µs`.
