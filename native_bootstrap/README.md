# Pure-Qi + Pure-Jin Zero-Rust Native Qi v2.2 (`native_bootstrap/`)

100% Rust-free, zero-CRT production toolchain uniting **Pure-Qi Self-Hosted Bilingual Compiler (`qic_v2.lybc` + Native x86-64 AOT `qic_v2_aot.dll`)**, **Pure-Jin Native Runtime (`qi-native.exe` + `qi_runtime_jin.dll`)**, and the **Real 3-Tier Chinese Five-State Engine (`HZ52` / `hanzi5_full.hz5`: 73,566 CJK chars + 104,794 CC-CEDICT words)** — verified end-to-end with `cargo`/`rustc` stripped from `PATH` and PE Import Address Tables strictly limited to `['kernel32.dll', 'shell32.dll']`.

> **Option A Legacy Rust Archive Policy**: Legacy Rust crates under `crates/*.rs` are frozen and tagged as **`v1.9-rust-final`** (`b857bb0`) solely as an offline verification oracle and historical reference. Daily builds, tests, execution, and embedding run 100% on the Zero-Rust Native Qi v2.2 stack below.

## Directory Layout

### 1. Pure-Qi Self-Hosted Bilingual Compiler (`qi_compiler/src/`) + Native x86-64 AOT (`qic_v2_aot.dll`)
- [`qi_compiler/src/01_data_and_lexer.qi`](qi_compiler/src/01_data_and_lexer.qi) — UTF-8 bilingual lexer with O(1) length/char0 keyword dispatch (`策略表`/`函数`/`结构体`/`枚举`/`接口`/`整数`/`浮点`/`布尔`/`文本`/`字节视图`/`字典`/`当`/`且`/`或`/`默认`, fullwidth punctuation, scientific floats, `r"..."`, `f"..."`, hex/bin/oct literals).
- [`qi_compiler/src/02a_ac_and_utf8.qi`](qi_compiler/src/02a_ac_and_utf8.qi) — RFC 3629 UTF-8 encoder and O(1) row-chunked compile-time Byte-Class Aho-Corasick DFA (`AcDfaV1`) builder for `.lybc v17` Section 5 `.rodata_tbl`.
- [`qi_compiler/src/02b_desugar_modules.qi`](qi_compiler/src/02b_desugar_modules.qi) — Multi-module linker (O(1) 64-bucket `StrSet64` symbol qualifier + `IMP_START`/`IMP_END` imported-module scope markers for true cross-module DCE), `policy table` BSP tree lowerer, `impl`/`interface` lowerer, `@repr(c)` fixed-array `[T; N]` POD desugarer, iterative generic monomorphizer, `if let` lowerer.
- [`qi_compiler/src/03_compiler_core.qi`](qi_compiler/src/03_compiler_core.qi) — Type checker and `.lybc v17` bytecode compiler with demand-driven reachable compilation, Auto-AC `>= 2` fusion on both `String` and `BytesView` -> `ScanRodataAc (105)`, `@repr(c)` `[T; N]` constant & dynamic POD array access, full `match`, closures, `Map<K, V>`, structural `==`/`!=`, on-demand generic inference.
- [`qi_compiler/src/04_emit_and_tools.qi`](qi_compiler/src/04_emit_and_tools.qi) — True imported-module BFS DCE, `.lybc v16`/`v17` encoder, bilingual `fmt --lang preserve|zh|en`, real `lyi.exe`-compilable RFC-QI-02 dual-track `bindgen --lang jin-bridge`, `check --json`.
- [`jin_runtime/qi_lybc_aot_to_jin.lyi`](jin_runtime/qi_lybc_aot_to_jin.lyi) → **`out/qi_lybc_aot_to_jin.exe`** (`593 KiB`, PE IAT `['kernel32.dll', 'shell32.dll']`) → generates `qic_v2_native_aot.lyi` → compiled by Jin `0.42.0` to **`out/qic_v2_aot.dll`** (`1.63 MiB`, PE IAT `['kernel32.dll', 'shell32.dll']`):
  - Full `.lybc -> .lyi -> native x86-64` AOT compiler featuring embedded deduplicated string pool, symbolic leaf folding, `StoreLocal`/`Cmp+JumpIfFalse` fusion, single-predecessor flat-if CFG reconstruction, O(1) zero-copy ASCII slices, inline struct/list/string-eq fast paths, and SRWLOCK-guarded 64-slot lock-free per-thread warm TLS workspaces.
  - **Bit-Exact 3-Stage VM + Native AOT Fixpoint (`out/qic_v2.lybc`, `780,590 B`, `159` fns, `42,782` insts)**:
    `SHA-256(AOT_self_compile) == SHA-256(C2) == SHA-256(C3) == ad7f15ce28251219a1310786df546809efad4d3cf817bd6a21971094725759c8` (283.6 ms native x86-64 self-compile vs 934.2 ms v2.0 VM = **`3.29×` ↑↑↑**; `--vm-compiler` retained for oracle cross-checking).

### 2. Pure-Jin Zero-Rust Native Runtime & Real 3-Tier `HZ52` Engine (`jin_runtime/`)
- [`jin_runtime/qi_vm_kernel_fast.lyi`](jin_runtime/qi_vm_kernel_fast.lyi) — `.lybc v11–v17` Fast VM (`SI_LOAD_READ_FIELD`, cached heap/list metadata, inline 8B-word `StringEq`/`StringConcat`, O(1) ASCII `StringLength`, 8B SWAR `StringContains`, direct-buffer `ScanRodataAc (105)`, AOT runtime helpers, cooperative instruction/deadline/cancel gates; **`961–1,043 MIPS`** scalar Pure-VM, 0% JIT).
- [`jin_runtime/qi_v17_jit_x64.lyi`](jin_runtime/qi_v17_jit_x64.lyi) — Strict W^X (`PAGE_READWRITE -> PAGE_EXECUTE_READ`) x86-64 JIT covering POD frames (256B SSE2 `movdqu` unroll, direct epilogue `*out_len_written` store, `CANCEL_STRIDE = 64` sampling, 4-slot leaf scalar register allocation `r8..r11` + 5 exact-budget peepholes) + `.lybc v17` hardware-checked `BytesView` + `ScanRodataAc` (`AcDfaFast16` / Dual-Loop 512B L1 Root-Fast-Path) + 16 MiB bounded LRU cache.
- [`jin_runtime/qi_hanzi5_soa.lyi`](jin_runtime/qi_hanzi5_soa.lyi) + [`../libraries/qi_ext/hanzi5/data/hanzi5_full.hz5`](../libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.py) (`9.17 MiB`, `CRC32=0xc54149db`) — **Real 3-Tier Chinese Five-State Engine (`HZ52`)** compiled from authoritative **Unihan 18.0 + Rime Wubi86 + CC-CEDICT**: **L1 = 20,992 BMP chars**, **L2 = 104,794 real 2–4 char words with real glosses & domains**, **L3 = 52,574 Ext A–I chars** (**73,566 real CJK chars total**). Powers Projected-SoA + 4-way 64-bit SWAR scans, real Chinese Five-State typo diagnostics in `qi-native check`, zero-alloc security normalization (`hanzi5 normalize` & DLL `qi_runtime_hanzi5_normalize`), and zero-copy `TextSpan` maximal-match tokenization + contextual polyphone/sense disambiguation (`hanzi5 disambig`, honestly preserving `AMBIGUOUS_POLYPHONE`).
- [`jin_runtime/qi_runtime_jin_v2.lyi`](jin_runtime/qi_runtime_jin_v2.lyi) → **`out/qi_runtime_jin.dll`** (`1,103.0 KiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): 45+ C ABI exports wired to `qic_v2_aot.dll` for microsecond in-process compilation (`qi_runtime_compile_source`), W^X direct-store stubs, 64-slot lock-free RCU tenant cache, per-thread TLS pools (`+0.0 KB` steady-state drift, `live_handles == 0`), `qi_runtime_hanzi5_normalize`, and 16-thread parallel replay/test workers.
- [`jin_runtime/qi_native_cli_v2.lyi`](jin_runtime/qi_native_cli_v2.lyi) → **`out/qi-native.exe`** (`4.51 MiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): full standalone CLI (`eval`, `check` with real Hanzi5 Chinese typo diagnostics, `build` with `--vm-compiler` fallback, `run`, `run-artifact`, 16-thread AOT `test`, parallel raw-JSONL `replay`, `bench`, `audit`, `fmt --lang zh|en`, `bindgen`, `cartridge verify`, `hanzi5 bench|lookup|disambig|normalize`, `daemon start|stop|status|ping|bench|serve` + `--daemon` over zero-socket `ShmNsRing`, `sha256`).

## Verification, Head-to-Head Benchmark & 8-Dimension Audit Commands (Windows x64)

```powershell
# 1. Run full Zero-Rust end-to-end gate (strips cargo/rustc from PATH!)
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1

# 2. Run 2x2 Oracle Cross-Parity Suite (Native <-> Rust)
python native_bootstrap/verify_oracle_parity.py

# 3. Run reproducible 6-category Head-to-Head Benchmark (Pure Qi+Jin vs Frozen Rust v2.0-M2)
python scripts/bench/verify-pure-qi-vs-rust.py

# 4. Run 8-dimension comprehensive audit (resources, 1T..32T scaling, 12/12 traps, 16T soak, 374/374 parity, intelligence, coding)
python scripts/bench/verify-v20-comprehensive.py

# 5. Real 3-Tier Chinese Five-State CLI showcase
native_bootstrap/out/qi-native.exe hanzi5 bench
native_bootstrap/out/qi-native.exe hanzi5 lookup 银行
native_bootstrap/out/qi-native.exe hanzi5 disambig 我在银行行走听音乐感到快乐重复测量重量
native_bootstrap/out/qi-native.exe hanzi5 normalize "ＤＲＯＰ　ＴＡＢＬＥ 刪除資料庫"
```

## Measured Head-to-Head & 8-Dimension Audit Summary (Windows x64, AMD Ryzen 9 9955HX 16C/32T)

Full machine-readable JSON evidence:
- [`../verification/releases/pure_qi_v20_vs_rust_benchmark.json`](../verification/releases/pure_qi_v20_vs_rust_benchmark.json)
- [`../verification/releases/qi_v20_comprehensive_audit.json`](../verification/releases/qi_v20_comprehensive_audit.json)

- **Footprint & Purity**: All 4 native binaries (`qi-native.exe`, `qi_runtime_jin.dll`, `qic_v2_aot.dll`, `qi_lybc_aot_to_jin.exe`) import strictly `['kernel32.dll', 'shell32.dll']`; `qi_runtime_jin.dll` **`1,103.0 KiB`** vs Rust `qi_runtime_capi.dll` `7.58 MiB` (**`7.04×` smaller ↑↑**); 100k-op steady-state memory drift **`+0.0 KB RSS / +0.0 KB Private`**, `live_handles == 0`.
- **Native x86-64 AOT Compilation (`qic_v2_aot.dll`)**:
  - **29-file `libraries/qi_std` true cold `--no-cache`**: **`204.23 ms`** (down from v2.0 `1,297 ms` / v2.1 `674.4 ms` = **`3.30×` ↑↑↑**, **beating Frozen Rust `714.99 ms` by `3.50×` ↑↑↑**); warm `.qi-cache` **`59.01 ms`** (`1.05×` ↑ vs Rust `62.06 ms`).
  - **Single-file true cold `--no-cache` CLI**: `check_dec` **`23.43 ms`** (`3.04×` vs v2.1 ↑↑↑), `build_dec` **`29.05 ms`** (`2.53×` ↑↑), `build_ai_pack` (134.5 KB) **`79.58 ms`** (`3.18×` vs v2.1 ↑↑↑, narrowing vs Rust LLVM `41.47 ms` from `7.2×` down to `1.9×`).
  - **In-Process DLL `qi_runtime_compile_source` (0% OS spawn)**: tiny policy **`160–165 µs`**, native Chinese `策略表` **`311–322 µs`** (true microsecond compilation ↑↑↑); `ShmNsRing` daemon `eval` **`9 µs`**, `check dec.qi` **`713 µs`**, `run dec.qi` **`1.00 ms`**.
  - **Self-compile `qic_v2.qi` (377 KB)**: **`283.6 ms`** native AOT (`3.29×` vs v2.0 VM `934.2 ms` ↑↑↑, bit-exact `SHA-256` match).
- **Pure-VM (0% JIT, 5/5 beat Rust)**: `lcg_10k` **`961 MIPS`** vs Rust `409 MIPS` (**`2.35×` ↑↑**); `W3` struct/enum/list **`4,025` / `38,973 RPS`** vs Rust `2,163` / `24,370 RPS` (**`1.86×` / `1.60×` ↑↑**); `interface` dispatch **`5,342` / `52,098 RPS`** vs Rust `2,768` / `33,214 RPS` (**`1.93×` / `1.57×` ↑↑**).
- **W^X Native JIT (12/12 beat Rust)**: `lcg_10k` 1T **`12.30 µs` (`1.27×` ↑)** / 32T **`1.34M RPS` (`1.61×` ↑↑)**; `pod80` single 1T **`156.18 ns` (`1.14×` ↑)** / batch 1T **`19.45 ns` (`6.21×` ↑↑)** / 16T peak **`474.51M RPS` (`4.27×` ↑↑↑)**; `policy64` 32T **`6.01 ns` (`166.37M RPS` `1.80×` ↑↑)**; `compute_policy` 1T **`152.51 ns` (`1.24×` ↑)** / 32T **`65.47M RPS` (`1.66×` ↑↑)**; `curriculum` 1T **`184.65 ns` (`1.06×` ↑)** / 32T **`42.46M RPS` (`1.30×` ↑)**; `.lybc v17` 50-rule Auto-AC `BytesView` 1T **`176.76 ns` (`5.66M RPS`, `1.29×` ↑)**.
- **C ABI, Replay & Real 3-Tier `HZ52` Hanzi5**: `registry_invoke_pod` 1T **`268.93 ns` (`1.23×` ↑)**; `invoke_bin` guard 1T **`1,774.5 ns` (`1.03×` →)**; 10,010-row 6-domain AI Security Pack `replay --jobs auto` **`64.91 ms` (`154,213 RPS`, `1.39×` ↑ vs Rust `90.38 ms`)**; Real 73,566-char + 104,794-word `HZ52` Hanzi5: 16-char encode **`54–76 ns`**, Q1 **`0.251–0.262 ns/char` (3.8–3.98B chars/s)**, Q2 **`0.790–0.905 ns/char`**, security normalize **`213–519 ns`**, sentence disambig **`44.1 µs`**, 5th-State `SenseSpan` **12/12 (`100.0%`, `0.00%` hallucination)**.
- **Robustness & Precision**: **12/12 adversarial traps** 100% parity with Rust; **16T 102,400-op mixed soak** `0` errors (`0.000%`), `live_handles == 0`; **374/374 bit-exact oracle parity** (`0.0000%` loss rate, banking Decimal drift `0.0`); **EN == ZH executable `.lybc v17` SHA-256 identical**.
- **Known Honest Trade-Offs (`↓`)**:
  - Cold single-file `--no-cache` CLI (`23–80 ms`) is now within `1.6×–2.5×` of Rust LLVM `-O3` (`12–41 ms`, `↓`), due to `qic_v2` being written in immutable-list Pure-Qi without LLVM optimizations and Windows CLI process spawn overhead (`~8.7 ms`); multi-file cold `qi_std` (`204 ms`) already beats Rust (`715 ms`) by `3.50×`, in-process DLL compiles small policies in `160–322 µs`, and `ShmNsRing` daemon runs in `0.009–1.00 ms`.
  - Pure-Jin Ref10/wNAF Ed25519 `.qicart v2` cold verification + load (`260–305 µs`) is `0.43× ↓` vs Rust AVX2 `ed25519-dalek` (`103–130 µs`; paid once at cartridge cold load).
