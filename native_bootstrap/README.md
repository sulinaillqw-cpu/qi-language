# Qi v4.1 (`4.1.0-native`) 原生工具链

## 从干净源码构建

本分支使用 Windows x64（含交叉编译 WSL2 Linux x64 产物）、PowerShell 7、Jin `0.59.0-self-dev`（`v55.11`，基线 `120c1f6` + `bin/lyi.exe` `B5FFACFA...`，含 Jin 2.0 5D `D_GREEN_CURL` / `contract import "*.qicart"`、`eee9e00` Linux x64 SysV AVX-512F `DLUT1`、`QICART4` 64 位能力掩码、`jin_native_media.lyi` 与严格 RFC 3629 UTF-8，100% `--strict-unsafe` 零 `--allow-legacy-unsafe`）。运行时和 CLI 使用 Jin 标准库中的 VM 和机器码生成模块，Jin 工具链需独立取得。依赖摘要在 [toolchain.lock.json](toolchain.lock.json)。

1. 将已授权的 Jin 安装目录放到同级 `lianyi编程语言`，或指定环境变量 `JIN_ROOT`。目录内应含 `bin/lyi.exe`、`bin/stdlib.jlib` 和锁文件列出的 `38` 个 `stdlib/*.lyi` 模块。打包还需 `LICENSE` 和 `NOTICE`。CI 可设置仓库变量 `JIN_TOOLCHAIN_URL`，指向包含上述相对路径的已授权 HTTPS ZIP。脚本在执行编译器前核对上述工具与模块的 SHA-256。若未显式设置路径，优先使用本地 `target/jin-版本号-编译器哈希前12位-标准库哈希前12位` 中锁定的副本，再查找同级目录。
2. 在 Qi 根目录运行 `./native_bootstrap/build-native.ps1 -Verify`。构建、自举、门禁验证全程 **0% Rust、0% Python、0% CRT**，不需要 Cargo、Python、旧输出目录或外部 Rust 仓库。构建阶段在独立临时目录完成。
3. 生成 Windows 解压包用 `./scripts/package-native.ps1`（含 `qi_runtime_jin.dll`、`qi_runtime_jin.h`、`qic_v2.lybc`、`qi_std.qlib`、`qic_v2_aot.dll`、`qi_lybc_aot_to_jin.exe` 与中文/v4.0 示例及 `examples/qi_jin_minimal_starter`），产物在 `target/release-native`，含 SHA-256 清单与解压自检。

## 自举与源文件

- `qi_compiler/src/*.qi`（11 个文件：含 `02d_intent_5d_green.qi` 5D 意图/体锚/格林证明器与 `02e_flow_4d_cursor_collapse.qi` 4D 管道/游标/平行试探降级器，原 `03_compiler_core.qi` 已拆分为 `03a`/`03b`/`03c`/`03d`）按文件名以单个 LF 连接，生成 `qi_compiler/qic_v2.qi`。源码变更后执行 `./native_bootstrap/build-native.ps1 -RefreshCompiler -Verify` 同步合并源码与生成的 AOT 源码，提交时包含两者。
- 从仓库中跟踪的 `jin_runtime/qic_v2_native_aot.lyi` 构建种子编译器。CLI 生成 C1，runner 用相同的原始合并源码分别自编译出 C2 和 C3，强制核对 C2 与 C3 的 SHA-256，再生成并构建新的 AOT (`qic_v2_aot.dll/.so`) 与预编译标准库 (`qi_std.qlib`，`19` 模块含五族 `sense`/`units`/`green`/`flow`/`lower`)。
- 常规构建还会检查生成源码是否与仓库一致。单独编译可用 `-CompilerOnly`（注意重编 `qic_v2.lybc` 时会同步重建 `qi_std.qlib` 或失效旧包）或 `-RuntimeOnly`。完整验收使用 `verify_zero_rust_v20.ps1`（`38/38` 门禁）、`verify_correctness.ps1`（`177` 断言）和 `verify_linux_wsl.ps1`（WSL2 Ubuntu 6.6 x86_64）。
- 槽位 `8/9/10/11/12/30/31` 懒初始化已全部切换为原子 `raw_global_cas`（槽位 `31` 已在 Jin `1c9e748` `docs/RAW_GLOBAL_REGISTRY.md` 登记为双语义，后续奇侧新槽位请从 `32..63` 分配）。
- `qi_runtime_jin.dll` / `libqi_runtime_jin.so` 导出 `127` 个符号（`72` 旧导出 + `55` `qi_runtime_rt_*` 内部 C ABI，含 R3 硬件原子 Pin + Seqlock `OFF_REG_FAST` + `OFF_REG_JIT[32]` RX 回收 + 无锁多核 `NodeVault`）；`qi_runtime_jin.h` 由 `build-native.ps1` 通过 `lyi.exe header` 自动生成并强校验导出数；`qi-native` 静态零 `std/qi_*` 依赖，通过 `qi_rt_client.lyi` 动态调度。
- 旧 Rust 相关流程保存在 `_ci/legacy-rust/workflows`，不参与当前分支的原生验收。
- `.qicart v3` / `.qicart v4` 验签与加载默认严格 fail-closed：空信任公钥返回 `rc=8`，支持逗号分隔多钥轮换，匹配 `--revoked-key-ids` 返回 `rc=9`；v3（320B 头）请求 `--allow-permission` 返回 `rc=10`；v4（384B 头）校验 64 位 `cap_mask`（支持自动继承 v4.0 `意图`/`体锚` 的 `预算`/`权限`、高位十六进制 `0x...`、`--allow-cap-mask` / `--allow-permission` 合并，越权返回 `rc=11`）与 `--min-revocation-epoch`（`rc=12`）；诊断命令 `cartridge inspect` 会明确输出 `trusted_key_checked` 与 `self_signed`。
- `native_bootstrap/jin_runtime/qi_ac_simd_jit.lyi`、`qi_qicart_v3.lyi` 历史独立副本已移除，全部直连 Jin `std/qi_v17_jit_x64.lyi`、`std/qi_qicart_fast.lyi` 与 `std/qi_hanzi5_soa.lyi`。

<details>
<summary>Historical v2.7 implementation notes and measurements</summary>

# Pure-Qi + Pure-Jin Zero-Rust Native Qi v2.7 (`native_bootstrap/`)

100% Rust-free, Python-free, zero-CRT production toolchain & verification suite — **Single-Kernel Merged with Jin V46.0 (`lyi 0.50.0-self-dev`, `bin/stdlib.jlib`)**: all 7 shared hardware engines (`std/qi_sha_jit_x64.lyi`, `std/qi_ed25519_jit_x64.lyi`, `std/qi_hanzi5_soa.lyi`, `std/qi_vm_kernel_fast.lyi`, `std/qi_v17_jit_x64.lyi`, `std/qi_dlut_simd_jit.lyi`, `std/qi_qicart_fast.lyi`) live canonically in `F:\lianyi编程语言\stdlib\` with **0 duplicated copies** in Qi, powering **Modern x86-64 Hardware-Accelerated W^X Cryptography**, **Universal AVX-512F `DLUT1` SIMD (incl. `COL op COL`) + Live `.jinpcc`**, **Pure-Qi Self-Hosted Bilingual Compiler (`qic_v2.lybc` + Native x86-64 AOT `qic_v2_aot.dll`)**, **Pure-Jin Native Runtime (`qi-native.exe` + `qi_runtime_jin.dll`)**, **Pure-Jin Zero-Python Verification, Parity, Benchmark & Audit Suite (`qi_verify_native.exe` + `bench_capi_head2head.exe` + `qi_harness_workers.dll`)**, and the **Zero-Copy `HZ54-Turbo v5` 103,575-Char Chinese Five-State Engine & User Intent Runtime (`qi_build_hanzi5.exe` → `hanzi5_full.hz5`)** — verified end-to-end with `cargo`/`rustc` AND `python` stripped from `PATH`, with all 8 native binaries' PE Import Address Tables strictly limited to `['kernel32.dll', 'shell32.dll']`.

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

### 2. Pure-Jin Zero-Rust Native Runtime, Single-Kernel Jin V46.0 `std/qi_*` Hardware Engines & Chinese Five-State Intent Runtime (`jin_runtime/`)
- **7 Canonical Single-Source Hardware Engines (upstreamed to Jin V46.0 `F:\lianyi编程语言\stdlib\` / `bin/stdlib.jlib`, imported directly via `import ... from "std/qi_*.lyi"`, 0 duplicated files in Qi!)**:
  - `std/qi_sha_jit_x64.lyi` — Runtime `CPUID + XGETBV` hardware capability probe (`0x1FF` on Zen 5) + strict W^X (`RW -> RX`) native x86-64 JIT **Hardware `SHA-NI` `SHA-256`** + **W^X BMI2 `rorx` `SHA-512`** (77/77 NIST boundary digests bit-exact).
  - `std/qi_ed25519_jit_x64.lyi` + `std/qi_qicart_fast.lyi` — 3-tier hardware-dispatched strict W^X x86-64 JIT RFC 8032 Ed25519 verifier (Scalar / `BMI2+ADX` / Zen 5 256-bit `AVX-512 IFMA` + Randomized Batch Ed25519 `11.18–11.52 µs/sig` + zero-copy `.qicart v2` cold verify+load).
  - `std/qi_vm_kernel_fast.lyi` — `.lybc v11–v17` Fast VM (`884–924 MIPS` scalar Pure-VM, 0% JIT).
  - `std/qi_v17_jit_x64.lyi` — Strict W^X x86-64 JIT covering POD frames + `.lybc v17` hardware-checked `BytesView` + `ScanRodataAc` (`AcDfaFast16`).
  - `std/qi_dlut_simd_jit.lyi` — Universal branchless AVX-512F `DLUT1` SIMD JIT (including `COL op COL` reg-reg `EVEX VPCMPQ`) + live Ed25519-signed `.jinpcc` proof certificates + `QPLN1` 208B signed micro-plans.
  - `std/qi_hanzi5_soa.lyi` + [`../libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.lyi`](../libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.lyi) — Zero-copy `HZ54-Turbo (ver=5)` detached mmap (`0 B` copy, `0` resident OS handles, Jin == Qi SHA-256 `b9ac3d07...`) + O(1) 14-bit-tagged L2 hash + 103,575-char / 127,904-word 5-stage Chinese User Intent Runtime.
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

</details>
