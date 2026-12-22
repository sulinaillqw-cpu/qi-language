# Qi Python SDK 3.2.3 · Windows x64 / Linux x64

Run `python -B sdk/python/test_native.py` after a native build. To select a library explicitly, pass an absolute path to `QiRuntime` or set `QI_RUNTIME_JIN_LIB` (legacy alias `QI_RUNTIME_CAPI_LIB` is also accepted). The default resolves the packaged or source-built `qi_runtime_jin.dll` (Linux: `libqi_runtime_jin.so`, macOS: `libqi_runtime_jin.dylib`) and never searches Rust debug output. Keep `qic_v2.lybc`, `qic_v2_aot.dll` (`.so`), and `qi_std.qlib` beside the runtime.

```python
from qi_runtime import QiRuntime

with QiRuntime().compile("公开 函数 加一(数: 整数) -> 整数 { 返回 数 + 1 }") as program:
    print(program.bind("加一").invoke_bin([41]))
```

Verified paths include single-file compile, compile to artifact, artifact load, binding, binary invocation, cancellation, failures and cleanup. Native `invoke` uses the binary path and returns `ok`, `outcome` and `value`. Only timeout and instruction limits are accepted on that path. For imports build with the CLI first and use `load_artifact`. Legacy-only signing, multi-file JSON compilation, math routing and loading Jin libraries require an explicit legacy library. Other SDKs and registry-based middleware have separate compatibility requirements.

<details>
<summary>Legacy 1.9 SDK</summary>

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

</details>
