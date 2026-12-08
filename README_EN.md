# Qi (鳍) v1.0

**Qi** is a **deterministic, zero-`unsafe`, bounded-resource sandboxed policy & business rule engine language** (`.qi` -> Ed25519-signed `.lybc` cartridges) built for software hosts and AI Agent guardrails (MCP / Function Calling / Finance / Risk / CMDB).

[中文文档](README.md) · [Browser WASM Playground](https://sulinaillqw-cpu.github.io/qi-language/) · [AI Reference Card (`llms.txt`)](llms.txt) · [Quickstart](docs/QUICKSTART.md) · [Latest Release](https://github.com/sulinaillqw-cpu/qi-language/releases/latest)

---

## Why Qi?

Embedding Python/JavaScript inside production services or AI agent gateways risks infinite loops, ReDoS regex stalls, accidental filesystem/network side effects, and unsafe rule rollouts. Qi solves all of these by design:

1. **Hard Cooperative Bounds**: Every execution enforces instruction, `value_work`, memory slot, call depth, cancellation token, and wall-clock deadline limits—aborting runaway rules in milliseconds with zero leaked handles and zero partial state corruption.
2. **Zero-`unsafe` Deterministic Core**: No implicit I/O, clock, or DNS side effects. Ships with Thompson NFA linear-time ReDoS-safe regex (`qi_std.pattern`), exact checked decimals (`qi_std.decimal`), duplicate-key-rejecting JSON (`qi_std.json`), microsecond native FIPS 180-4 SHA-256 / RFC 2104 HMAC-SHA256 / constant-time equality (`qi_std.hash`), RFC 7519 HS256 JWT (`qi_std.jwt`), and SSRF/CIDR checks (`qi_std.net`).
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

## Measured Performance Highlights (v1.0.0 / Bytecode v15, Windows x64 Release)

| Workload | Result | Speedup & Notes |
| --- | --- | --- |
| `hash.sha256` (1 block) | **1 µs** (`6` instr) | ~4,600× faster than pure-interpreted v0.7, 64B-block metered |
| `hash.hmac_sha256` (RFC 4231) | **2 µs** (`8` instr) | ~8,600× faster; microsecond webhook / JWT HMAC |
| `codec.base64url_encode` / `decode` | **1 µs** (`6` instr) / **2 µs** (`27` instr) | ~120×–145× faster, strict RFC 4648 + UTF-8 validation |
| `jwt.sign_hs256` (full JWT signing) | **6 µs** (`61` instr) | ~160k tokens/sec single-threaded |
| `jwt.verify_hs256` (full JWT verify + JSON parse) | **331 µs** (`8,315` instr) | 3.2× faster than v0.8 (1.05 ms), 55.6× faster than v0.7 |
| 40k 8-thread C ABI Soak + 80 Hot-Swaps + 120 Faults | **9,920 RPS** · P50 **758 µs** | Steady RSS ~36 MiB, **`live_handles = 0`** |
| Zero-install WASM Playground (`qi_wasm.wasm`) | **1.73 MiB** `wasm32` binary | Compiles & executes `.qi` + Shadow Diff 100% client-side |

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
