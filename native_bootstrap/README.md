# Pure-Qi + Pure-Jin Zero-Rust Native Qi v2.0 (`native_bootstrap/`)

100% Rust-free, zero-CRT production toolchain uniting **Pure-Qi Self-Hosted Bilingual Compiler (`qic_v2.lybc`)** and **Pure-Jin Native Runtime (`qi-native.exe` + `qi_runtime_jin.dll`)**, verified end-to-end with `cargo`/`rustc` stripped from `PATH` and PE Import Address Tables strictly limited to `['kernel32.dll', 'shell32.dll']`.

> **Option A Legacy Rust Archive Policy**: Legacy Rust crates under `crates/*.rs` are frozen and tagged as **`v1.9-rust-final`** (`b857bb0`) solely as an offline verification oracle and historical reference. Daily builds, tests, execution, and embedding run 100% on the Zero-Rust Native Qi v2.0 stack below.

## Directory Layout

### 1. Pure-Qi Self-Hosted Bilingual Compiler (`qi_compiler/src/`)
- [`qi_compiler/src/01_data_and_lexer.qi`](qi_compiler/src/01_data_and_lexer.qi) — UTF-8 bilingual lexer (`策略表`/`函数`/`结构体`/`枚举`/`接口`/`整数`/`浮点`/`布尔`/`文本`/`字节视图`/`字典`/`当`/`且`/`或`/`默认`, fullwidth punctuation, scientific floats, `r"..."`, `f"..."`, hex/bin/oct literals).
- [`qi_compiler/src/02a_ac_and_utf8.qi`](qi_compiler/src/02a_ac_and_utf8.qi) — RFC 3629 UTF-8 encoder and O(1) row-chunked compile-time Byte-Class Aho-Corasick DFA (`AcDfaV1`) builder for `.lybc v17` Section 5 `.rodata_tbl`.
- [`qi_compiler/src/02b_desugar_modules.qi`](qi_compiler/src/02b_desugar_modules.qi) — Multi-module linker, `policy table` BSP tree lowerer, `impl`/`interface` lowerer, iterative generic monomorphizer, `if let` lowerer.
- [`qi_compiler/src/03_compiler_core.qi`](qi_compiler/src/03_compiler_core.qi) — Type checker and `.lybc v17` bytecode compiler (Auto-AC fusion -> `ScanRodataAc (105)`, full `match`, closures, `Map<K, V>`, structural `==`/`!=`, on-demand generic inference).
- [`qi_compiler/src/04_emit_and_tools.qi`](qi_compiler/src/04_emit_and_tools.qi) — Reachable-function BFS DCE, `.lybc v16`/`v17` encoder, bilingual `fmt --lang preserve|zh|en`, RFC-QI-02 zero-drift `bindgen --lang jin-bridge`, `check --json`.
- **Self-Hosting Fixpoint (`out/qic_v2.lybc`, `722,438 B`)**:
  - `SHA-256(qic_v2_c2.lybc) == SHA-256(qic_v2_c3.lybc) == 443feb6cadbb3c8c0445080049b6c394cfc6f2c85cdffd83ac6f4bf48a3764e7` (byte-for-byte identical, 0% Rust).

### 2. Pure-Jin Zero-Rust Native Runtime (`jin_runtime/`)
- [`jin_runtime/qi_vm_kernel_fast.lyi`](jin_runtime/qi_vm_kernel_fast.lyi) — `.lybc v11–v17` Fast VM (O(1) append-only persistent 64-element chunked vector, dual UTF-8 cursors, cooperative instruction/deadline/cancel gates; **`956 MIPS`** scalar Pure-VM, 0% JIT).
- [`jin_runtime/qi_v17_jit_x64.lyi`](jin_runtime/qi_v17_jit_x64.lyi) — Strict W^X (`PAGE_READWRITE -> PAGE_EXECUTE_READ`) x86-64 JIT covering POD frames + `.lybc v17` `BytesView` + `ScanRodataAc` (`AcDfaFast16` for `<= 127` states / Dual-Loop 512B L1 Root-Fast-Path for `> 127` states) + 16 MiB bounded LRU cache.
- [`jin_runtime/qi_hanzi5_soa.lyi`](jin_runtime/qi_hanzi5_soa.lyi) — Official Chinese Five-State Engine (**Projected-SoA + 4-way 64-bit SWAR** encoder/scanners + 5th-State dynamic `SenseSpan`, paired with [`../libraries/qi_ext/hanzi5/`](../libraries/qi_ext/hanzi5/)).
- [`jin_runtime/qi_runtime_jin_v2.lyi`](jin_runtime/qi_runtime_jin_v2.lyi) → **`out/qi_runtime_jin.dll`** (`925.5 KiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): 44 C ABI exports with lock-free 64-slot per-thread TLS JIT/VM/buffer pools (`0 B` steady-state Arena drift, `live_handles == 0`).
- [`jin_runtime/qi_native_cli_v2.lyi`](jin_runtime/qi_native_cli_v2.lyi) → **`out/qi-native.exe`** (`3.44 MiB`, PE IAT strictly `['kernel32.dll', 'shell32.dll']`): full standalone CLI (`eval`, `check`, `build`, `run`, `run-artifact`, multi-core `test`, multi-core `replay`, `bench`, `audit`, `fmt --lang zh|en`, `bindgen`, `cartridge verify`, `hanzi5 bench`, `daemon ping`, `sha256`).

## Verification & Head-to-Head Benchmark Commands (Windows x64)

```powershell
# 1. Run full Zero-Rust end-to-end gate (strips cargo/rustc from PATH!)
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1

# 2. Run reproducible 6-category Head-to-Head Benchmark (Pure Qi+Jin vs Frozen Rust v2.0-M2)
python scripts/bench/verify-pure-qi-vs-rust.py
```

## Measured Head-to-Head Summary (Windows x64, AMD Ryzen 9 9955HX 16C/32T)

Full machine-readable JSON evidence: [`../verification/releases/pure_qi_v20_vs_rust_benchmark.json`](../verification/releases/pure_qi_v20_vs_rust_benchmark.json).

- **Footprint**: `qi_runtime_jin.dll` **`925.5 KiB`** vs Rust `qi_runtime_capi.dll` `7.58 MiB` (**`8.39×` smaller ↑↑**); `qi-native.exe + qic_v2.lybc` **`4.13 MiB`** vs Rust `qi.exe` `10.85 MiB` (**`2.63×` smaller ↑↑**).
- **Pure-VM (0% JIT, 1T & 32T)**: `lcg_10k` **`956 MIPS`** vs Rust `409 MIPS` (**`2.34×` ↑↑**); `W3` struct/enum/list **`3,352` / `37,199 RPS`** vs Rust `2,079` / `22,792 RPS` (**`1.61×` / `1.63×` ↑↑**); `interface` dispatch **`4,837` / `40,352 RPS`** vs Rust `2,764` / `30,009 RPS` (**`1.75×` / `1.34×` ↑↑**).
- **W^X Native JIT**: `policy64` 32T **`8.75 ns` (`114.31M RPS` ↑)** vs Rust `10.82 ns` (`92.41M RPS`); `pod80` batch 1T **`27.29 ns` (`36.64M RPS` `5.52×` ↑↑)** / 32T **`11.89 ns` (`84.14M RPS` ↑)**; `compute_policy` 1T **`172.55 ns` ↑** / 32T **`18.15 ns` (`55.11M RPS` `1.31×` ↑)**; `.lybc v17` 50-rule Auto-AC `BytesView` 1T **`247.70 ns` (`4.04M RPS`)** vs Rust `225.95 ns` (`0.91× ↓`).
- **End-to-End 10,010-Row 6-Domain AI Security Pack `replay --jobs auto`**: Native **`93.43 ms` (`107,139 RPS`)** vs Rust `89.95 ms` (`111,284 RPS`, **`0.96× →`**).
- **Chinese Five-State Engine (`hanzi5`)**: 16-char encode **`51 ns`**, Q1 SWAR **`0.392–0.459 ns/char`**, Q2 dual SWAR **`1.320–1.486 ns/char`**, 5th-State `SenseSpan` deterministic disambiguation (`10`/`11`/`0`).
- **Known Honest Trade-Offs (`↓`)**:
  - Cold source compilation runs Pure-Qi `qic_v2.lybc` on Pure-VM (`~79–118 ms` small files vs Rust native x86-64 `13–19 ms`, `↓↓`), while pre-compiled `run-artifact` is **`14.38 ms`** vs Rust `13.54 ms` (`0.94× ↓`).
  - Tight numerical JIT loop (`lcg_10k`) is `36.3 µs` vs Rust register-allocated `qi_jit` `16.0 µs` (`0.44× ↓↓`).
  - Pure-Jin scalar Ed25519 `.qicart v2` cold verification is `5.02 ms` vs Rust `ed25519-dalek` AVX2 `0.10 ms` (`0.02× ↓↓`, paid once at cartridge load time, not per invocation).
