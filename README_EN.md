# Qi (奇语言 / 鳍) v1.8.0

**Qi** is a **deterministic, zero-`unsafe`, bounded-resource policy, rule, and controlled-application programming language** designed for bridging **human intent / business rules / AI guardrails ↔ computing systems** — paired with **Jin** (low-level computing ↔ hardware / native OS I/O & kernels) over a shared Typed IR, checked bytecode (`v10–v16`), and high-performance VM.

> **Honest Scope**: Qi excels as an embedded policy/rule/AI-guardrail engine, deterministic business validator, and microsecond control plane coupled to Jin native kernels. Qi deliberately omits implicit filesystem, socket, and wall-clock side effects; for unconstrained OS/network backends, use metered host `CapabilityGateway` bridges or Jin.

[中文文档](README.md) · [Language Reference](docs/language-reference/REFERENCE.md) · [Repo & Doc Index](docs/REPO_INDEX.md) · [Dist Bundles](dist/README.md) · [Reproducible Benchmarks](scripts/bench/README.md) · [AI Reference (`llms.txt`)](llms.txt) · [Quickstart](docs/QUICKSTART.md) · [Browser WASM Playground](https://sulinaillqw-cpu.github.io/qi-language/)

---

## Why Qi?

Embedding Python/JavaScript inside production services or AI agent gateways risks infinite loops, ReDoS regex stalls, accidental filesystem/network side effects, and unsafe rule rollouts. Qi solves all of these by design:

1. **Hard Cooperative Bounds (Unified in v1.6.1)**: Every execution enforces instruction, `value_work`, memory slot, call depth, cancellation token, and wall-clock deadline limits. Default `qi run` applies a uniform **50,000,000 instructions / 10,000 ms** limit across both scalar and v13–v16 bytecode (eliminating the hidden 100k cliff and automatically halting `while true {}`), while `qi run --bounded` defaults to **100,000 instructions / 1,000 ms** — both tunable via `--max-instructions N` and `--timeout-ms M`.
2. **409 MIPS Pure Interpreter (`lyi_vm`, Zero-`unsafe` TLS Value Pool) + Dual-Arch Unboxed Frame JIT & `.qiaot` Native AOT (`qi_jit`)**: `#![forbid(unsafe_code)]` across CLI, frontend, host SDK, `lyi_stdlib`, and `lyi_vm` (8-byte `CompactOp` stream, 32-instruction register-batched accounting, 2nd-probe lazy O(1) HashDoS-resistant `Map<K, V>` index, lock-free `u64` program/schema identities, bounded TLS node/chunk slab reuse with `#[cold]` drop separation lifting 32-thread `W3` / `interface` scaling from `3×` to **`11×–12×`**, and Bytecode `v16` native text/SWAR-accelerated AC/JSON/SSRF primitives). Paired with isolated zero-dependency **x86-64 & AArch64 Unboxed Frame/POD JIT (with POD-to-POD calls and `[T; N]` direct-to-local fusion) + Host Call Trampoline + SHA-256-sealed `.qiaot` Native AOT (`qi build --native` / `qi run-native`, C99 headers, zero JIT compile latency)** under a bounded **16 MiB / 128-program LRU resident cache**.
3. **Unified `qi_std.math` Dispatch Layer, Markov-2 Hot/Cold Vault Linkage, First-Class `policy table` & 3-Tier Binary Model (v1.6.1–v1.8.0)**:
   - **v1.8.0 Unified `qi_std.math`, Markov-2 + Semantic Vault Linkage & Live 5-Library Jin Tier-2 Interop**:
     - **Embedded `qi_std.math` Dispatch Layer** (CLI, `qi_host_sdk`, and `qi_wasm`): `@layout(c)` `64B → 32B` hardware-calibrated heterogeneous router `route_math_op` compiled via Unboxed Frame JIT (**`83 ns` / `12.05M RPS` 1T, `147.76M RPS` 32T**), routing across all 11 modern math families while hard-rejecting high-D FMM (`dim != 3` → `-101`), un-reranked 1-bit HDC (`-102`), probabilistic Bloom on exact security (`-103`), naive BF16 on exact/ill-conditioned solvers (`-104`), and forced CPU PCIe offload of dense GPU batches > 16 KiB (`-105`); plus high-level `Motor3D`, `Ball64`, `Point3D`, `SpectralOp`/`fwht_small`, `SparseGraph`, `TtMpo4`, `SymplecticOrbit`, and validated `TensorView128` constructors;
     - **`NodeVault` Bounded 2nd-Order Markov Prefetch + `SemanticVaultRouter` Hot/Cold Tiering**: 2-way associative bounded Markov-2 transition table disambiguating branching chains (`A→B→C` vs `D→B→E`) with **zero regression on Regime A (`86.06M RPS` 32T)**, unified with `HadamardBitPlaneVault` (2-bit coarse + exact FP32 Top-K rerank) into `SemanticVaultRouter` / `QiSemanticVaultRouter` (**`6.72 µs` 1T / `2.15M RPS` 32T**, `peak = 32/64` hard-cap enforced);
     - **Live Qi v1.8.0 ↔ Jin v30.1 All 5 Tier-2 Math Libraries Zero-JSON Interop + 100% Offline SHA-256 Replay**: New `lyi-cabi/1.0` dynamic loader & bidirectional 32B SHA-256 contract verification in `qi_runtime_capi` (`qi_runtime_jin_load_library`, `qi_runtime_jin_invoke_pod_v1`, `qi_runtime_jin_free_library`, preserving `#![forbid(unsafe_code)]` in `qi_host_sdk` and `live_handles = 0`); verified live via `scripts/verify-jin-tier2-interop.ps1` against a real `lyi.exe library`-compiled `jin_tier2_math.dll` covering `pga3d` (**`0.78 µs` warm / `4.44e-16` Qi↔Jin parity**), `spectral_ops` (`1.46e-13`), `tensor_net` (`2.22e-16`), `symplectic_lie` (`2.72e-6` drift / `1.11e-16` SO(3)), and `ball_linalg` (**`4.04 µs` warm** on Hilbert 6×6, `-2` singular rejection), followed by **6/6 bit-exact offline SHA-256 replay after unloading the Jin DLL**.
   - **v1.7.0 Language-Native Algorithms, Zero-`unsafe` TLS Value Pool & Frame JIT Leap**:
     - **First-Class `policy table`**: Contextual `policy table` / `when` / `default` syntax (supporting `,` and `&&` compound predicates + `const` bounds) with compile-time static auditing (`QI4801` empty/invalid intervals, `QI4802` single- and multi-rule-union dead/shadowed rules, `QI4803` missing `default`), automatically lowered to an $O(\log R)$ balanced BSP tree compiled straight through Unboxed Frame JIT (**`79 ns` / `12.60M RPS` 1T, `160.94M RPS` 32T** on 64 rules × 2 dims);
     - **Compiler Auto-AC Fusion + SWAR/L1 Root-Skip AC**: Contiguous `>= 4` `.contains("...")` / `string_contains` `||` chains on the same pure `String` expression automatically fuse into a single linear Byte-Class DFA scan (`1.93 µs` / `6.26M RPS` 32T on 8 literals × 2 KB); `lyi_stdlib` adds zero-`unsafe` 8B SWAR prefiltering and 4× unrolled 512B L1d `root_next` skip, cutting resident `3,200 × 2 KB` AC DFA latency **6.31×** (`3.72 µs → 0.59 µs`, **`24.75M RPS` 32T**);
     - **Zero-`unsafe` TLS Slab Reuse & Lock-Free IDs in `lyi_vm`**: Eliminates cross-core `Arc` atomic cache-line bouncing on `ProgramIdentity`/`SchemaIdentity` and recycles `Node`/`List` chunks via bounded TLS pools under exact `workspace_bytes`/`work` accounting — boosting 32T **`Pure-VM W3` +314% (`4,360 → 18,053 RPS`, `12.11×`)**, **`Pure-VM interface` +245% (`27,193 → 93,804 RPS`, `11.12×`)**, and scalar **`Pure-VM lcg_10k` to `409.0 MIPS` 1T / `5,942.8 MIPS` 32T**;
     - **Complete Unboxed Frame JIT (x86-64 Live + AArch64 Emitter Parity)**: Adds POD-to-POD calls (including `&&`/`||` synthetic helpers and struct returns) plus direct-to-local `[T; N]` array materialization — accelerating **`qi_ext/curriculum` (`216B→160B` `[Int; 16]` + `Decimal`) 56.6×** (`15.84 µs → 0.28 µs` 1T / `37.93M RPS` 32T). AArch64 Frame/POD emission has full unit-test & `aarch64-linux-android` cross-compile parity (live ARM64 execution pending macOS ARM64 CI/hardware run).
   - **v1.6.2 Contracts, Batch Frames & Non-Matrix Math Bus**: Module-level compile-time **`[pub | priv] const NAME [: Type] = EXPR`** (checked arithmetic/bitwise/cross-module folding, cycle detection `QI4702`, zero runtime cost), **`@layout(c)` / `@layout(c, size = N)`** (100% compatible alias of `@repr(c)` establishing Qi's **Frame + View (`JTP-1`) + Wire (`QI_BIN_ABI_V1`)** model), **`qi_runtime_invoke_frame_batch`** across C ABI / Python (`0.130 µs` / `7.72M RPS`, **17.55×** over single-call ctypes) / Node N-API (`0.129 µs` / `7.74M RPS`, **3.46×**), full **`qi_runtime_math_*`** C ABI exports for all 5 verified zero-`unsafe` non-matrix math engines (`ButterflyOrthogonal`, `HadamardBitPlaneVault`, `SpatialMultipole3D`, `SparseSemiringGraph`, 0-ULP `SplitBf16Codec`, `route_hetero_op`), and **Jin v30.1** standard contracts (`qi_std.jin_abi`: `TensorView128`, `SnapGuardPod64`/`SnapGuardDecision32`, `Motor64` PGA3D, `BallF64` certified ball + `lyi-cabi/1.0` contract digest & `JIN_STATUS_BUSY=7` cooperative retry).
   - **Ergonomics & Out-of-Box Templates (v1.6.1)**: Optional `let x: Type = expr` variable type annotations (including interface auto-boxing), zero-import chainable methods on `String`, `List<T>`, and `Map<K, V>`, deterministic `for k in map` iteration, standalone `qi build FILE.qi [--out FILE]`, and automatic embedded `qi_std` attachment for all `qi.toml` projects (`crm` / `cmdb` / `guardrail`) and `qi test`.
   - **OOP & Compact Bytes**: Zero-overhead inherent methods & associated functions (`impl Type { ... }`, `Type::new()`), zero-`unsafe` runtime-polymorphic **`interface Name` + `impl Interface for Type`** (`List<Rule>` dynamic dispatch + `QI4701`–`QI4705` conformance checks), plus 8×-denser compact byte buffers **`qi_std.bytes`**.
4. **Register-Unboxed `@repr(c)` POD JIT, Algorithm-Native Engines & Uncapped Multi-Core Scaling (v1.6.0–v1.6.1)**:
   - Compiles `@repr(c)` POD structs (including 16-byte `qi_std.decimal.Decimal` and fixed-size scalar arrays `[Float; 8]` / `[Int; 16]` / `[Bool; N]`) straight to register-unboxed x86-64 machine code with zero boxing and full cooperative limits. Combined with RCU pre-bound multi-tenant routing, zero-`Arc` TLS handle caching, and work-stealing `qi replay`.
   - **Algorithm-Native Primitives (`#![forbid(unsafe_code)]`)**: Byte-Class Compressed DFA **Aho-Corasick** (resident `lyi_stdlib` engine zero-copy vs sandboxed `qi_std.pattern.ac_first` — both benchmarked separately below), O(1) zero-copy **`BytesView`**, `AdaptiveGuardChain` (A+B1 Smith's Rule + AC auto-fusion), static conflict/dead-rule auditing **`DecisionTableCompiler`** + 3-state 32B **`SecurityDecisionPod`** (`Allow`/`Deny`/`EscalateGrayZone`), Regime-Adaptive bounded **`NodeVault`** hot-rotation engine, direct C ABI loaders for Ed25519-signed cartridges / `.qiaot` / offline SHA-256 transcripts, and **Official External Libraries (`libraries/qi_ext/`: `code_lint`, `curriculum`, `guardrails` — 0 bytes embedded into `qi` / `qi_wasm`)**.
5. **Dual Zero-JSON Binary ABIs (`QI_JIN_POD_ABI_V1` + `QI_BIN_ABI_V1`), `qi bindgen` & Metered Capability Gateway**:
   - **Fixed-Layout POD (`QI_JIN_POD_ABI_V1`)**: Declarative `@repr(c)` / `@repr(c, size = N)` structs (`QI4601`/`QI4602`, zero `unsafe` in `.qi`), single-source **`qi bindgen`** (C99 `_Static_assert` + Rust `#[repr(C)]` + Jin `.lyi`), **`qi_runtime_invoke_pod`** (**`194,203 RPS`** single-thread / **`1.91M RPS`** 32-thread multi-tenant registry in C ABI; **`151,168 RPS`**, P50 `6.50 µs` in-place V8 Buffer in Node.js).
   - **Full Variable-Length Binary Wire (`QI_BIN_ABI_V1`)**: Zero-dependency `#![forbid(unsafe_code)]` direct `&[u8] ⇄ CheckedValue` wire codec for `String`, `List<T>`, `Map<K, V>`, `Struct`, `Enum`, `Option`, and `Result` — shipped across **Python, Node.js N-API, C#/.NET 9, Java JNI, Go cgo, and Rust** (`1.71×–1.97×` faster end-to-end on real AI guardrails with zero JSON escaping, while preserving full JSON/HTTP/MCP compatibility).
   - **Metered Gateways**: `CapabilityGateway`, `JinBridge`, and zero-JSON `JinBinaryBridge` sharing Qi's exact `CancellationToken`, `deadline`, budgets, and SHA-256 offline replay.
6. **Zero-Environment Install**: Static CRT on Windows (zero VC++ DLLs), static `musl` on Linux, Apple system libs on macOS, with the entire `qi_std` library (including `qi_std.set` and `qi_std.bytes`) embedded inside the single `qi` binary.
7. **AI-Native Coding, Guardrails & Governance**: Built-in `llms.txt`, `qi spec --ai`, self-healing `qi check --json` + `qi fix`, one-command **`qi audit`** (static check + golden replay + adversarial fuzz), 7-tool native **`qi mcp`** coding server (with `qi_audit`), **6 modular AI guardrail packs** (including `prompt_injection.qi` and Luhn-validated `pii_redaction.qi`), Ed25519 root-trust hot-swap, Shadow dual-run diff, and automated moat non-regression checks (`scripts/verify-no-regression.py`).

---

## 30-Second Zero-Dependency Install

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.ps1 | iex
```

**Linux x64 / macOS arm64:**
```bash
curl -fsSL https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.sh | sh
```

**Try immediately (no `qi.toml` required):**
```bash
qi eval 'crypto_sha256("abc")'
qi eval '((0xAB & 0x0F) << 4) | (~0 & 0x05)'
qi repl
qi playground
```

---

## Reproducible Benchmarks (v1.8.0, Windows x64 Release, AMD Ryzen 9 9955HX 16C/32T)

Reproduce every number below locally with one command:
```powershell
pwsh -NoProfile -File scripts/bench/run-all.ps1
pwsh -NoProfile -File scripts/verify-jin-tier2-interop.ps1   # requires sibling Jin compiler bin/lyi.exe
```
See [`scripts/bench/README.md`](scripts/bench/README.md) for methodology details. All runs use static-CRT Release binaries and verify `live_handles = 0`.

### Part A — In-Process Resident (`bench_repro`, `bench_capi_pod` & SDK Frame Batch)

| Workload | 1 Thread | **32 Threads** | Scaling & Delta vs v1.7.0 |
| --- | ---: | ---: | --- |
| **`CompiledDecisionTree`** (64 rules × 4 dims) | **15.6 ns** · 63.96M RPS | **984.71M RPS** | **15.39×** (zero-`unsafe` L1 array tree →) |
| **First-Class `policy table`** (64 rules × 2 dims, BSP → JIT) | **95 ns** · 10.51M RPS | **179.47M RPS** | **17.08×** (32T `+11.5%` ↑; `QI4801`–`QI4803`) |
| **Unboxed Frame/POD JIT `80B+32B→80B`** (Rust direct) | **93 ns** · 10.77M RPS | **174.64M RPS** | **16.21×** (32T flat →) |
| **`qi_std.math.route_math_op`** (`64B→32B` 11-family math router JIT) | **83 ns** · 12.05M RPS | **147.76M RPS** | **12.27×** (new in v1.8.0; hard anti-misuse gate) |
| **`qi_runtime_invoke_pod`** (C ABI DLL) | **189 ns** · 5.30M RPS | **73.61M RPS** | **13.89×** (`live_handles = 0`, noise →) |
| **`qi_runtime_registry_invoke_pod`** (C ABI RCU) | **278 ns** · 3.60M RPS | **58.63M RPS** | **16.29×** (1T `+5.3%` ↑ / 32T `+1.7%` ↑, `live_handles = 0`) |
| **`qi_ext/curriculum` `216B→160B`** (`[Int; 16]` + `Decimal`) | **0.28 µs** · 3.63M RPS | **34.72M RPS** | **9.57×** (keeps **56× speedup** vs v1.6.2 →) |
| **Python `invoke_frame_batch`** (`ctypes`, N=10,000) | **0.130 µs** · **7.72M RPS** | — | **17.55×** over single `2.275 µs` (`live_handles = 0`) |
| **Node.js `invokeFrameBatch`** (`N-API`, N=10,000) | **0.129 µs** · **7.74M RPS** | — | **3.46×** over single `0.447 µs` (`live_handles = 0`) |
| **`NodeVault` Regime A** (cap 64, 95/5) | **45 ns** · 22.24M RPS | **86.06M RPS** | **3.87×** (32T `+4.8%` ↑; 0-ns overhead from Markov-2) |
| **`SemanticVaultRouter`** (`1,024×64D` 2-bit FWHT + `NodeVault`) | **6.72 µs** · 148.7k RPS | **2.15M RPS** | **14.47×** (new in v1.8.0; exact FP32 rerank + Markov-2, `peak=32/64`) |
| **`AdaptiveGuardChain`** (300 rules + SWAR/L1 AC) | **302 ns** · 3.31M RPS | **38.76M RPS** | **11.72×** (flat →) |
| **Resident Byte-Class AC DFA** (`lyi_stdlib`, 3,200 × 2 KB, 0-copy) | **0.58 µs** · 1,711.2k RPS | **23.11M RPS** | **13.51×** (O(N) anti-ReDoS →) |
| **Compiler Auto-AC Fusion** (8 `.contains \|\|` × 2 KB, pure `.qi`) | **2.15 µs** · 464.3k RPS | **6.53M RPS** | **14.07×** (32T `+4.3%` ↑) |
| **`qi_std.pattern.ac_first`** (sandboxed, 3,200 × 2 KB) | **73.24 µs** · 13.7k RPS | **0.31M RPS** | **22.96×** (incl. 80 KB pattern copy per call →) |
| **Scalar JIT `lcg_10k`** (170,010 exact checked ins) | **12.57 µs** · 13.52 BIPS | **210.00 BIPS** | **15.53×** (flat →) |
| **Pure-VM `lyi_vm` `lcg_10k`** (0% JIT, zero-`unsafe`) | **415.6 µs** · **409.0 MIPS** | **5,274.1 MIPS** | **12.89×** (1T holds 409.0 MIPS →) |
| **Pure-VM `lyi_vm` `W3`** (0% JIT, 1,000× 10-field Struct+Enum) | **707.1 µs** · 1,414 RPS | **19,367 RPS** | **13.70×** (32T `+7.3%` ↑ vs v1.7.0) |
| **Pure-VM `lyi_vm` `interface`** (0% JIT, 300 vtable calls) | **133.7 µs** · 7,481 RPS | **88,962 RPS** | **11.89×** (holds 3.3× jump over v1.6.2 →) |

### Part B — Live Qi v1.8.0 ↔ Jin v30.1 All 5 Tier-2 Math Libraries Zero-JSON Interop (`lyi-cabi/1.0` + `JTP-1`)

| Live Jin Tier-2 Kernel (`jin_tier2_math.dll` 202 KB via `lyi.exe library`) | Accuracy / Verification | Latency (First / Warm 500×) | Offline Replay |
| --- | --- | ---: | --- |
| **`pga3d.lyi`** (`jin_pod_v1_pga3d_step`, `280B→96B`) | Qi `Motor3D` ↔ Jin diff **`4.44e-16`**, Study `0.00` | `47.4 µs` / **`0.78 µs`** (`1.29M RPS`) | Bit-exact SHA-256 |
| **`spectral_ops.lyi`** (`jin_pod_v1_spectral_conv`, `N=256` FFT) | vs exact $O(N^2)$ conv **`1.46e-13`** | `126.8 µs` | Bit-exact SHA-256 |
| **`tensor_net.lyi`** (`jin_pod_v1_tensor_tt_mpo4`, 4-mode `d=2, r=2`) | vs dense contraction **`2.22e-16`** | `23.5 µs` | Bit-exact SHA-256 |
| **`symplectic_lie.lyi`** (10,000-step Kepler + `SO(3)` exp) | Energy drift **`2.72e-6`**, `\|\|R^T R - I\|\| = 1.11e-16` | `855.9 µs` | Bit-exact SHA-256 |
| **`ball_linalg.lyi`** (Hilbert 6×6 LU + singular 4×4 reject) | True `x` enclosed (`max_rad=1.67e-5`); singular **`-2`** | `16.7 µs` / **`4.04 µs`** (`247.8k RPS`) | **6/6 replayed offline** (DLL unloaded, `live_handles = 0`) |

### Part C — CLI End-to-End Wall Clock (incl. OS Process Cold-Start & JSONL I/O)

| CLI Command | Measured Result | Notes & Delta vs v1.7.0 |
| --- | ---: | --- |
| **`qi bench`** (`lcg_10k`, 500 iters + 20 warmup) | **P50 `13 µs` / P95 `14 µs`** (`70,629 RPS`) | `170,010` exact ins/iter (flat →) |
| **`qi replay`** 10,010 rows — 6-Domain AI Security Pack (`--artifact --jobs auto`) | **`78.6 ms` (`127,416 RPS`)** | `10,010/10,010` matched, 0 errors (flat →) |
| **`qi replay`** 10,000 rows — Lightweight Guardrail (`--artifact --jobs auto`) | **`18.3 ms` (`546,203 RPS`)** | `10,000/10,000` matched, 0 errors (`+20.9%` ↑ RPS) |
| **Pure-Jin Zero-Rust VM** (`qi-native.exe bench-lybc lcg_10k 500 42`) | **`206.4 MIPS`** (`824 µs/iter`) | `kernel32`+`shell32` only, `arena_drift=0`, `live_handles=0` |

> Scope note: `qi_wasm.wasm` (`wasm32-unknown-unknown --release`) builds cleanly at `2.50 MiB` (`2,617,142 B`) with embedded `qi_std.jin_abi` and `qi_std.math`. On x86-64 Windows, all `v1.8.0` Frame/POD JIT and Jin Tier-2 DLL interop numbers above are live hardware measurements; AArch64 Unboxed Frame/POD codegen is verified via unit tests and `aarch64-linux-android` cross-compilation (live ARM64 execution runs on macOS ARM64 CI).

### Historical Milestones (v1.1–v1.5 Baselines)
- **Historical v1.5.0 Baseline (1 → 32 threads, 3.84M total calls, `live_handles = 0`)**:
  - `qi_runtime_invoke_bin` (`QI_BIN_ABI_V1` variable-length guardrail): 1T **`352,379 RPS`** → 8T **`1,951,141 RPS`** → 16T **`2,719,502 RPS`** → 32T **`3,476,948 RPS`** (**9.87×**).
  - `qi_runtime_registry_invoke_pod` (64-stripe padded counters + 64-shard `HandleTable`, 80B+32B→80B): 1T **`186,763 RPS`** (+18% vs v1.3.0) → 16T **`1,571,727 RPS`** → 32T **`1,905,874 RPS`** (**10.20×**).
  - `qi_runtime_invoke_pod` (direct 80B+32B→80B POD): 1T **`194,203 RPS`** (+15% vs v1.3.0) → 32T **`1,039,199 RPS`** (**5.35×**).
  - `qi_jit::ResidentCodeCache` (`lcg_10k`, 4-slot lock-free TLS hot cache): 1T **`53,553 RPS`** → 16T **`621,567 RPS`** → 32T **`929,622 RPS`** (**17.36×**).
  - Adaptive `qi replay --jobs auto` (10,000 real 6-domain AI Agent Security Pack cases end-to-end incl. startup/JSONL/compile): 1T `0.850s` (`11,762 RPS`) → 32T **`0.265s` (`37,717 RPS`, 3.21×, 10k/10k exact order)**.
  - Pure-VM `W3_struct_enum_list` (0% JIT, 1,000 10-field Struct constructs + field reads + List ops): **`745.60 µs`** (**1.34M checked object iterations/s**).
- **Zero-JSON Variable-Length Binary Wire (`QI_BIN_ABI_V1`, 10k iters on real AI guardrails)**:
  - **Python SDK**: 6-domain `ai_agent_security_pack.qi` **`30,105 RPS`** / P50 **`34.2 µs`** / P99 **`74.7 µs`** (**1.86×** faster than JSON `16,225 RPS` / P50 `55.6 µs` / P99 `261.9 µs`); multi-tenant registry `prompt_injection.qi` **`21,504 RPS`** / P50 **`38.2 µs`** (**1.97×** faster than JSON `10,930 RPS` / P50 `68.6 µs`).
  - **Node.js N-API**: `ai_agent_security_pack.qi` **`30,714 RPS`** / P50 **`30.6–32.2 µs`** (**1.71×** vs JSON `17,911 RPS`); `prompt_injection.qi` **`30,879 RPS`** / P50 **`31.9 µs`** (**1.59×** vs JSON `19,390 RPS`); in-place V8 Buffer POD **`151,168 RPS`** / P50 **`6.50 µs`** (**4.61×** vs JSON `32,808 RPS`, **`live_handles = 0`**).
- **Zero-JSON Binary POD C ABI (`80B ParticleAnchor + 32B HostTelemetry -> 80B`, 20k iters)**:
  - `qi_runtime_invoke_pod`: **`169,059.0 RPS`** · P50 **`5.70 µs`** · P95 **`5.80 µs`** · P99 **`7.30 µs`** (**5.46× faster** than end-to-end JSON `30,962.9 RPS` / P50 `27.90 µs` / P99 `137.80 µs`; **3.19× faster** than pre-serialized JSON `52,976.7 RPS` / P50 `17.90 µs`).
  - `qi_runtime_registry_invoke_pod` (multi-tenant Arc hot-swap): **`158,162.8 RPS`** · P50 **`6.10 µs`** · P95 **`6.30 µs`** (**3.73× faster** than pre-serialized JSON registry `42,367.8 RPS` / P50 `23.20 µs`, **`live_handles = 0`**).
- **10k Golden Replay (`REPLAY_10K`)**: **`25,396.7 RPS`** (`0.394 s`, P50 **`17 µs`**, 10k/10k zero drift).
- **40k 8-Thread C ABI Soak (`SOAK_20K`)**: **`21,836.6 RPS`** (P50 **`288.6 µs`**, 80 signed hot-swaps, 120 circuit breaks, **`live_handles = 0`**).
- **Native AOT `.qiaot` (`fib(20)`)**: `1,254 B` machine code, **`28 µs`** SHA-256 verify + W^X map, **`53 µs`** execution, exact instruction-limit traps & tamper rejection.
- **New Guardrail Packs**: `prompt_injection.qi` (7 cases) P50 **`13–14 µs`** (`119` avg instr); `pii_redaction.qi` (6 cases incl. Luhn card + SSN + email + secret) P50 **`181–191 µs`**.
- **2-Probe O(1) `Map<Int, Int>`**: 512 inserts + 2,000 lookups in **`2,035 µs`** (64 inserts + 2,000 lookups in **`905 µs`**).

| Workload | Qi v1.0.2 | **Qi v1.1.0 / v1.2.0** | Speedup vs v1.0.2 | Python 3.12 | Node.js v24 (V8) | Rust 1.95 `-O` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `lcg_100k` — **Pure VM (NO JIT)** | 43,237.8 µs | **8,203.2 µs** (280.4 MIPS) | **5.27×** | 9,509.3 µs (**Pure VM 1.16× faster**) | — | — |
| `lcg_100k` — **C ABI + Native JIT** | 515.0 µs | **521.6 µs** (in-proc **168–183 µs**) | **105×+** vs v1.0.1 | 8,584.3 µs (**16.5×** slower) | 1,517.2 µs (**2.9×** slower) | 314.1 µs |
| `fib_24` — **Pure VM (NO JIT)** | 30,823.9 µs | **6,946.3 µs** (216.0 MIPS) | **4.44×** | 3,740.6 µs | — | — |
| `fib_24` — **C ABI + Native JIT** | 321.1 µs | **344.0 µs** (in-proc **267–337 µs**) | **103×+** vs v1.0.1 | 4,043.8 µs (**11.8×** slower) | 312.8 µs | 86.6 µs |
| Cold sandbox compile + invoke | 41.6 µs | **45.4 µs** (warm **15.1 µs**) | sub-50 µs | 23,217.8 µs (subproc) | 544.0 µs (`vm.Context`) | — |
| `jwt.verify_hs256` (verify + JSON, pure VM) | 303 µs (`10,414` instr) | **28 µs** (`1,428` instr, P95 30) | **10.8×** (**38.0×** vs v1.0.1) | 5.8 µs (C ext) | 3.0 µs (C++) | — |
| `ssrf_ipv6_imds` (SSRF check, pure VM) | 218 µs (`9,710` instr) | **10 µs** (`358` instr, P95 11) | **21.8×** (**29.6×** vs v1.0.1) | 6.9 µs | — | — |
| `guardrail_policy` (AI guardrail, pure VM) | 101 µs (`4,593` instr) | **10 µs** (`411` instr, P95 11) | **10.1×** (**13.5×** vs v1.0.1) | 3.3 µs | 0.5 µs | — |
| **26-Case AI Security Policy Pack** | P50 2,653 µs (`2.06M` instr) | **P50 28 µs** (`16,304` instr) | **94.8×** (-126× instr) | — | — | — |
| **10k Golden Replay** (`qi replay`) | 2,900 RPS · P50 369 µs | **23,771.6 RPS** · P50 **17 µs** | **8.17× RPS / 21.7× P50** | — | — | 10k/10k zero drift |
| **40k 8-Thread C ABI Soak** | 10,418 RPS · P50 759.8 µs | **19,785.0 RPS** · P50 **322.8 µs** | **1.90× RPS** | — | — | **`live_handles = 0`** |
| **500k 16-Thread C ABI Soak** + 50 Hot-Swaps | 20,462 RPS · P50 618.8 µs | **26,740.4 RPS** · P50 **414.6 µs** | **+30.7% RPS** · RSS **36.68 MiB** | — | — | **`live_handles = 0`** |

> Scope note: Native CPU JIT (`qi_jit`) accelerates scalar/loop/recursion and Host-Trampoline mixed functions on **x86-64 (Windows/Linux/macOS)** and **ARM64 (Apple Silicon macOS / Linux / Android)**; WASM falls back seamlessly to the upgraded `lyi_vm` (VM-1/VM-2 + Bytecode v16).

---

## Multi-Language Host SDKs & MCP Guardrails

- **Python**: `qi_runtime` ctypes SDK + prebuilt zero-Rust `.whl`
- **Node.js / TypeScript**: `@qi-lang/runtime` N-API addon + `qi-mcp-guardrail` CLI (wraps Claude Desktop / Cursor MCP tools in 60 seconds)
- **Go / C# (.NET 9) / Java (JNI) / Rust (`qi_host_sdk`)**: Native bindings with per-call timeouts, instruction caps, Ed25519 hot-swap, and Shadow dual-run diff
- **Coding Agents (`qi mcp`)**: Native Stdio MCP server exposing `qi_spec`, `qi_check`, `qi_fix_and_format`, `qi_run`, `qi_bench`, `qi_shadow_diff`, and `qi_audit`

---

## Build From Source (Standalone Open-Source Clone)

```bash
git clone https://github.com/sulinaillqw-cpu/qi-language.git
cd qi-language
python3 scripts/bootstrap-source-build.py
cargo build --release -p qi_cli
cargo test --workspace
```

License: [MIT](LICENSE)
