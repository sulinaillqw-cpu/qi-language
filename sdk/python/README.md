# Qi Runtime Python SDK (`qi-runtime` v1.9.0)

Zero-dependency Python `ctypes` SDK backed by `crates/qi_runtime_capi`, including:

- `QiRuntime`, `Program`, `BoundFunction`, `CancelToken`
- **Dual Zero-JSON Binary Fast Paths**: `invoke_bin` (`QI_BIN_ABI_V1` variable-length wire), `invoke_pod` (`QI_JIN_POD_ABI_V1` fixed `@layout(c)` frames), and `invoke_frame_batch` (`130 ns` amortized / `7.72M RPS`)
- **Unified Math Router & Native Jin v30.1 Interop (`v1.9.0`)**: `route_math_op` / `math_route_frame` (`64B → 32B` anti-misuse router) and `load_jin_library` → `JinLibrary` / `JinBoundSymbol` (`lyi-cabi/1.0` SHA-256 contract handshake + zero-alloc pre-bound `jin_pod_v1_*` calls)
- `RuleRegistry` (Ed25519 signed `.qi` / `.lybc` artifacts, atomic hot-swap, RCU `invoke_pod`/`invoke_bin`, health-based automatic rollback, audit events, Prometheus metrics)
- `QiToolGuard` (fail-closed decorator, OpenAI `tool_call` & MCP `tools/call` adapters, append-only JSONL audit export compatible directly with `qi replay`)

## Quickstart

```bash
cargo build --release -j 2 -p qi_runtime_capi --offline
python sdk/python/test_qi_runtime.py
python examples/python_ai_agent_guardrail/demo_middleware_replay.py
```
