# Qi Runtime Node.js & TypeScript SDK (`@qi-lang/runtime` v1.9.0)

Zero-dependency Node.js (v18+) / TypeScript SDK backed by `crates/qi_runtime_napi` (Node-API v6+ native addon). No `npm install` or `node-gyp` required.

## Highlights (`v1.9.0`)
- `QiRuntime`, `Program`, `BoundFunction`, `RuleRegistry`, `CancelToken`, `QiToolGuard`
- **Dual Zero-JSON Binary Fast Paths**: `invokeBin` (`QI_BIN_ABI_V1`), in-place `Buffer` `invokePod`, and `invokeFrameBatch` (`129 ns` amortized / `7.74M RPS`)
- **Unified Math Router & Native Jin v30.1 Interop**: `routeMathOp` / `mathRouteFrame` (`64B → 32B`) and `loadJinLibrary` → `JinLibrary` / `JinBoundSymbol` (`lyi-cabi/1.0` contract handshake + pre-bound `jin_pod_v1_*` calls, `live_handles = 0`)

## Build & Verify

```bash
cargo build --release -j 2 -p qi_runtime_napi --offline
node sdk/node/test_qi_runtime.mjs
```
