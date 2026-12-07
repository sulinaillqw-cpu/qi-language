# Qi Runtime Python SDK (`qi-runtime`)

Zero-dependency Python `ctypes` SDK backed by `crates/qi_runtime_capi`, including:

- `QiRuntime`, `Program`, `BoundFunction`, `CancelToken`
- `RuleRegistry` (Ed25519 signed `.qi` / `.lybc` artifacts, atomic hot-swap, health-based automatic rollback, audit events, Prometheus metrics)
- `QiToolGuard` (fail-closed decorator, OpenAI `tool_call` & MCP `tools/call` adapters, append-only JSONL audit export compatible directly with `qi replay`)

## Quickstart

```powershell
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH
cargo build --release -j 2 -p qi_runtime_capi --offline
python F:\qi语言\sdk\python\test_qi_runtime.py
python F:\qi语言\examples\python_ai_agent_guardrail\demo_middleware_replay.py
```
