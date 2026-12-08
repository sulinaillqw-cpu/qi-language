# Qi (鳍) v1.0.2

**Qi** is a **deterministic, zero-`unsafe`, bounded-resource sandboxed policy & business rule engine language** (`.qi` -> Ed25519-signed `.lybc` cartridges) built for software hosts and AI Agent guardrails (MCP / Function Calling / Finance / Risk / CMDB).

[中文文档](README.md) · [Browser WASM Playground](https://sulinaillqw-cpu.github.io/qi-language/) · [AI Reference Card (`llms.txt`)](llms.txt) · [Quickstart](docs/QUICKSTART.md) · [Latest Release](https://github.com/sulinaillqw-cpu/qi-language/releases/latest)

---

## Why Qi?

Embedding Python/JavaScript inside production services or AI agent gateways risks infinite loops, ReDoS regex stalls, accidental filesystem/network side effects, and unsafe rule rollouts. Qi solves all of these by design:

1. **Hard Cooperative Bounds**: Every execution enforces instruction, `value_work`, memory slot, call depth, cancellation token, and wall-clock deadline limits—aborting runaway rules in milliseconds with zero leaked handles and zero partial state corruption.
2. **Deterministic Core + Native x86-64 CPU JIT (`qi_jit`)**: Zero-`unsafe` CLI, frontend, host SDK, and shared checked VM (`lyi_vm`), paired with an isolated zero-external-dependency x86-64 native JIT (`crates/qi_jit`) featuring 64-byte cache-line alignment, strict W^X (`RW → RX`) pages, and a bounded **16 MiB / 128-program LRU resident code cache** (0% idle CPU, physical OS release on eviction). Accelerates compute loops & recursion by **106×–110×** (beating Python 3.12 by **12×–16×** and Node.js v24 V8 on tight loops by **2.8×**) while preserving exact instruction metering, hardware overflow checks, and cooperative cancellation. Ships with Thompson NFA linear-time ReDoS-safe regex (`qi_std.pattern`), exact checked decimals (`qi_std.decimal`), duplicate-key-rejecting JSON (`qi_std.json`), microsecond native FIPS 180-4 SHA-256 / RFC 2104 HMAC-SHA256 / constant-time equality (`qi_std.hash`), RFC 7519 HS256 JWT (`qi_std.jwt`), and SSRF/CIDR checks (`qi_std.net`).
3. **Zero-Environment Install**: Static CRT on Windows (zero VC++ DLLs), static `musl` on Linux, Apple system libs on macOS, with the entire `qi_std` library embedded inside the single `qi` binary.
4. **AI-Native Coding & Governance**: Built-in `llms.txt`, `qi spec --ai`, self-healing `qi check --json` + `qi fix`, native `qi mcp` coding server, Ed25519 root-trust hot-swap, Shadow dual-run diff + promote, golden dataset replay (`qi replay`), deterministic benchmarking (`qi bench`), coverage (`qi test --coverage`), and seeded rule fuzzing (`qi fuzz`).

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

## Measured Performance & Cross-Language Benchmarks (v1.0.2, Windows x64 Release, AMD Ryzen 9 9955HX)

All P50 timings measured on the same machine; Qi runs with **full sandbox metering, overflow guards, and cooperative cancellation**, while Python / Node / Rust baselines run unsandboxed.

| Workload | Qi v1.0.1 | **Qi v1.0.2** | Speedup | Python 3.12 | Node.js v24 (V8) | Rust 1.95 `-O` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `lcg_100k` (100k loop, 2.5M instr, C ABI) | 55,015.2 µs | **515.0 µs** (P95 528.9) | **106.8×** | 8,063.8 µs (**15.7×** slower) | 1,446.8 µs (**2.8×** slower) | 286.6 µs |
| `fib_24` (150k recursive calls, 1.5M instr, C ABI) | 35,429.9 µs | **321.1 µs** (P95 327.1) | **110.3×** | 3,898.1 µs (**12.1×** slower) | 276.0 µs (P95 364.3) | 80.4 µs |
| Cold sandbox compile + invoke | 43.8 µs | **41.6 µs** (warm **14.0 µs**) | 1.05× | 24,463.9 µs (subproc) | 550.7 µs (`vm.Context`) | — |
| `jwt.sign_hs256` (full JWT sign, pure VM) | 5 µs (`61` instr) | **6 µs** (P95 6 µs, ~160k/s) | ~3,000× vs v0.7 | — | — | — |
| `jwt.verify_hs256` (verify + JSON parse, pure VM) | 1,058 µs (`36,355` instr) | **303 µs** (`10,414` instr) | **3.49×** | 5.7 µs (C ext) | 2.9 µs (C++) | — |
| `guardrail_policy` (AI guardrail, pure VM) | 135 µs (`5,240` instr) | **101 µs** (`4,593` instr) | **1.34×** | 3.1 µs | 0.8 µs | — |
| `ssrf_ipv6_imds` (SSRF check, pure VM) | 297 µs (`11,273` instr) | **218 µs** (`9,710` instr) | **1.36×** | 6.5 µs | — | — |
| `hash.sha256` / `hmac_sha256` / `base64url` | 1–2 µs | **1–2 µs** (`6–27` instr) | 120×–8,600× vs v0.7 | 0.4–1.5 µs | 0.8–1.7 µs | — |
| **500k 16-thread C ABI Soak** + 50 Hot-Swaps + 120 Faults | 21,715 RPS · 32.80 MiB | **20,462 RPS** · P50 **618.8 µs** | RSS **33.96 MiB** (+2.07 MiB steady) | — | — | **`live_handles = 0`** |
| **10k Golden Replay** (`qi replay`) | 2,085 RPS (v1.0.0) | **2,900.0 RPS** · P50 **369 µs** | **+39.1% RPS**, 10k/10k zero drift | — | — | — |
| Zero-install WASM Playground (`qi_wasm.wasm`) | 1.73 MiB | **1.73 MiB** `wasm32` | Compiles & runs `.qi` + Shadow Diff 100% client-side | — | — | — |

> Scope note: Native CPU JIT (`qi_jit`) accelerates scalar/loop/recursion functions on **x86-64 Windows/Linux/macOS**; string/JSON/heap rules run on the optimized `lyi_vm` + native crypto primitives, and ARM64 / WASM fall back seamlessly to `lyi_vm`.

---

## Multi-Language Host SDKs & MCP Guardrails

- **Python**: `qi_runtime` ctypes SDK + prebuilt zero-Rust `.whl`
- **Node.js / TypeScript**: `@qi-lang/runtime` N-API addon + `qi-mcp-guardrail` CLI (wraps Claude Desktop / Cursor MCP tools in 60 seconds)
- **Go / C# (.NET 9) / Java (JNI) / Rust (`qi_host_sdk`)**: Native bindings with per-call timeouts, instruction caps, Ed25519 hot-swap, and Shadow dual-run diff
- **Coding Agents (`qi mcp`)**: Native Stdio MCP server exposing `qi_spec`, `qi_check`, `qi_fix_and_format`, `qi_run`, `qi_bench`, and `qi_shadow_diff`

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
