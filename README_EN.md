# Qi (奇语言 / 鳍) v1.6.0

**Qi** is a **deterministic, zero-`unsafe`, bounded-resource application and rule programming language** designed for developers building software, interaction layers, business workflows, and AI Agent guardrails that bridge **human intent ↔ computing systems** — paired with **Jin** (low-level computing ↔ machine/hardware kernels) over a shared Typed IR, checked bytecode (`v10–v16`), and high-performance VM.

[中文文档](README.md) · [Browser WASM Playground](https://sulinaillqw-cpu.github.io/qi-language/) · [AI Reference Card (`llms.txt`)](llms.txt) · [Quickstart](docs/QUICKSTART.md) · [Latest Release](https://github.com/sulinaillqw-cpu/qi-language/releases/latest)

---

## Why Qi?

Embedding Python/JavaScript inside production services or AI agent gateways risks infinite loops, ReDoS regex stalls, accidental filesystem/network side effects, and unsafe rule rollouts. Qi solves all of these by design:

1. **Hard Cooperative Bounds**: Every execution enforces instruction, `value_work`, memory slot, call depth, cancellation token, and wall-clock deadline limits—aborting runaway rules in milliseconds with zero leaked handles and zero partial state corruption.
2. **5× Faster Pure Interpreter (`lyi_vm`) + Dual-Arch JIT & `.qiaot` Native AOT (`qi_jit`)**: `#![forbid(unsafe_code)]` across CLI, frontend, host SDK, and `lyi_vm` (8-byte `CompactOp` stream, 32-instruction register-batched accounting, 2nd-probe lazy O(1) HashDoS-resistant `Map<K, V>` index, zero-hot-path-cost multi-frame backtraces, Bytecode `v16` native text/regex/JSON/SSRF primitives, and `qi_std.set`). Paired with isolated zero-dependency **x86-64 & ARM64 native JIT + Host Call Trampoline + SHA-256-sealed `.qiaot` Native AOT export (`qi build --native` / `qi run-native`, C99 header emission, zero JIT compile latency)** under a bounded **16 MiB / 128-program LRU resident cache**.
3. **Expressive OOP & Compact Packed Bytes (`impl` / `interface` / `qi_std.bytes`)**: Zero-overhead inherent methods & associated functions (`impl Type { ... }`, `Type::new()`), zero-`unsafe` / zero-bytecode-bump runtime-polymorphic **`interface Name` + `impl Interface for Type`** (supporting heterogeneous `List<Rule>` dynamic dispatch with automatic coercion and `QI4701`–`QI4705` conformance checks), plus 8×-denser compact byte buffers **`qi_std.bytes`** (8 bytes packed per `i64` word via native checked bitwise ops).
4. **Register-Unboxed `@repr(c)` POD JIT, Algorithm-Native Engines & Uncapped Multi-Core Scaling (v1.6.0)**:
   - Compiles `@repr(c)` POD structs (including 16-byte `qi_std.decimal.Decimal` and fixed-size scalar arrays `[Float; 8]` / `[Int; 16]` / `[Bool; N]`) straight to register-unboxed x86-64 machine code with zero boxing and full cooperative limits. Combined with RCU pre-bound multi-tenant routing, zero-`Arc` TLS handle caching, and work-stealing `qi replay`, measured on a 16C/32T Ryzen 9 9955HX (`live_handles = 0`): **`invoke_pod` 5.05M RPS (0.20 µs) 1T / 62.77M RPS (12.42×) 32T**, **`registry_invoke_pod` 3.61M RPS 1T / 47.09M RPS (13.06×, 44× over v1.5.0) 32T**, **`invoke_bin` 4.62M RPS (9.05×) 32T**, and **`qi replay` 10,000 cases in 0.0827s (120,870 RPS)**!
   - **Algorithm-Native Primitives (`#![forbid(unsafe_code)]`)**: Byte-Class Compressed DFA **Aho-Corasick** (`qi_std.pattern.compile_multi`, scanning 3,200 patterns × 2 KB source in **1.79 µs** 1T / **6.00M docs/sec** 32T), O(1) zero-copy **`BytesView`**, `AdaptiveGuardChain` (A+B1 Smith's Rule + AC auto-fusion), static conflict/dead-rule auditing **`DecisionTableCompiler`** + 3-state 32B **`SecurityDecisionPod`** (`Allow`/`Deny`/`EscalateGrayZone`), Regime-Adaptive bounded **`NodeVault`** hot-rotation engine (Unified `S=1` for `cap <= 256`, TinyLFU + O(1) L1 TLS snapshot + non-blocking cold bypass), direct C ABI loaders for Ed25519-signed cartridges / `.qiaot` / offline SHA-256 transcripts, and **Official External Libraries (`libraries/qi_ext/`: `code_lint`, `curriculum`, `guardrails` — 0 bytes embedded into `qi` / `qi_wasm`)**.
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

## Measured Performance & Full-Spectrum Benchmarks (v1.6.0, Windows x64 Release, AMD Ryzen 9 9955HX 16C/32T)

All timings measured live on the same machine (`live_handles = 0`); Qi runs with **full sandbox metering, overflow guards, and cooperative cancellation**, while Python / Node / Rust baselines run unsandboxed. Verified via `scripts/verify-no-regression.py` and 21/21 enterprise gates with zero moat regression:

- **v1.6.0 Full-Spectrum Native & Algorithm-Native Highlights (1T → 32T)**:
  - **`CompiledDecisionTree`** (64 4-feature rules compiled to L1 array tree, 184 µs compile+conflict audit): 1T **`13 ns` (`77.77M RPS`)** → 32T **`808.70M RPS`** (**10.40×**).
  - **Unboxed POD JIT (Rust direct SDK)**: `24B Decimal` 1T **`66 ns` (`15.12M RPS`)** → 32T **`147.03M RPS`**; `80B+32B→80B` `step_particle` 1T **`84 ns` (`11.85M RPS`, `66.5×` vs JSON)** → 32T **`131.63M RPS`**; `200B→72B` `[Float;8]+[Int;16]+[Bool;4]` Top-K 1T **`248 ns` (`4.03M RPS`)** → 32T **`44.91M RPS`**.
  - **C ABI DLL (`qi_runtime_capi.dll`)**: `qi_runtime_invoke_pod` 1T **`198 ns` (`5.05M RPS`, `19.8×` vs v1.5)** → 32T **`62.77M RPS`** (**`28.1×` vs v1.5**); multi-tenant RCU `qi_runtime_registry_invoke_pod` 1T **`277 ns` (`3.61M RPS`)** → 32T **`47.09M RPS`** (**`44.0×` vs v1.5**); `qi_runtime_invoke_bin` 32T **`4.62M RPS`** (**9.05×**).
  - **`AdaptiveGuardChain` (A+B1, 300 rules)** & **`NodeVault` (cap=64, 95/5)**: `AdaptiveGuardChain` 1T **`151 ns` (`6.63M RPS`)** → 32T **`82.17M RPS`** (**`6.53×` vs naive**); `NodeVault` 1T **`46 ns` (`21.60M RPS`)** → 32T **`78.49M RPS`** (**94.9% hit rate**, strict `64/64` cap).
  - **Scalar JIT & `.qiaot` AOT vs Pure Interpreter VM (`lcg_10k`, 170k checked ins/call)**: Scalar JIT 1T **`12.59 µs` (`13.50 BIPS`)** → 32T **`171.90 BIPS`** (`1.01M RPS`); `.qiaot` AOT verify+map **`9.0 µs`**; Pure-VM `#![forbid(unsafe_code)]` 1T **`309.8 MIPS`** → 32T **`5,116.6 MIPS`** (**16.51×**).
  - **`qi_std` Sandboxed Primitives & CLI**: Byte-Class AC (3,200 patterns × 2 KB doc, resident) **`1.79 µs`** (`557.5k` 1T / **`6.00M RPS`** 32T); SHA-256 **`256.7 MB/s`** 1T / **`1,677 MB/s`** 32T; RFC 8259 anti-smuggling JSON **`2.67 µs`** (`2.03M RPS` 32T); `qi replay` 10k 6-domain cases **`82.7 ms` (`120.9k RPS`)**; `qi fuzz` 20k iters **`53.9 ms` (`370.8k/s`)**; Node N-API POD **`3.00 µs` (`324.2k RPS`, `6.45×` vs JSON)**; Python ctypes POD **`3.70 µs` (`259.8k RPS`, `5.96×` vs JSON)**; `qi_wasm.wasm` (`2.26 MiB`) compiles in **`1.98 ms`** and runs small policies end-to-end in **`40 µs`**.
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
