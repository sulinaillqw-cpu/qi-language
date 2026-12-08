# Qi (鳍) v1.1.0

**Qi** is a **deterministic, zero-`unsafe`, bounded-resource application and rule programming language** designed for developers building software, interaction layers, business workflows, and AI Agent guardrails that bridge **human intent ↔ computing systems** — paired with **Jin** (low-level computing ↔ machine/hardware kernels) over a shared Typed IR, checked bytecode (`v10–v16`), and high-performance VM.

[中文文档](README.md) · [Browser WASM Playground](https://sulinaillqw-cpu.github.io/qi-language/) · [AI Reference Card (`llms.txt`)](llms.txt) · [Quickstart](docs/QUICKSTART.md) · [Latest Release](https://github.com/sulinaillqw-cpu/qi-language/releases/latest)

---

## Why Qi?

Embedding Python/JavaScript inside production services or AI agent gateways risks infinite loops, ReDoS regex stalls, accidental filesystem/network side effects, and unsafe rule rollouts. Qi solves all of these by design:

1. **Hard Cooperative Bounds**: Every execution enforces instruction, `value_work`, memory slot, call depth, cancellation token, and wall-clock deadline limits—aborting runaway rules in milliseconds with zero leaked handles and zero partial state corruption.
2. **5× Faster Pure Interpreter (`lyi_vm` VM-1/VM-2) + Native x86-64 & AArch64 CPU JIT (`qi_jit`)**: Zero-`unsafe` CLI, frontend, host SDK, and shared checked VM (`lyi_vm`) featuring an 8-byte `CompactOp` instruction stream, split hot/cold loop, and 32-instruction register-batched cooperative accounting (**280 MIPS pure interpreter WITHOUT JIT — beating CPython 3.12 on tight arithmetic loops**), plus Bytecode `v16` native text/regex/JSON/SSRF primitives. Paired with an isolated zero-external-dependency **x86-64 & ARM64 (Apple Silicon `MAP_JIT` / Linux & Android AArch64) native JIT with Host Call Trampoline** (`crates/qi_jit`) under a bounded **16 MiB / 128-program LRU resident code cache** (0% idle CPU, physical OS release on eviction). Ships with Thompson NFA linear-time ReDoS-safe regex (`qi_std.pattern`), exact checked decimals (`qi_std.decimal`), duplicate-key-rejecting JSON (`qi_std.json`), microsecond native FIPS 180-4 SHA-256 / RFC 2104 HMAC-SHA256 / constant-time equality (`qi_std.hash`), RFC 7519 HS256 JWT (`qi_std.jwt`), and SSRF/CIDR checks (`qi_std.net`).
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

## Measured Performance & Cross-Language Benchmarks (v1.1.0, Windows x64 Release, AMD Ryzen 9 9955HX)

All P50 timings measured on the same machine; Qi runs with **full sandbox metering, overflow guards, and cooperative cancellation**, while Python / Node / Rust baselines run unsandboxed.

| Workload | Qi v1.0.2 | **Qi v1.1.0** | Speedup vs v1.0.2 | Python 3.12 | Node.js v24 (V8) | Rust 1.95 `-O` |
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
