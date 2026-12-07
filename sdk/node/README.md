# Qi Runtime Node.js & TypeScript SDK (`@qi-lang/runtime`)

Zero-dependency Node.js (v18+) / TypeScript SDK backed by `crates/qi_runtime_napi` (Node-API v6+ native addon). No `npm install` or `node-gyp` required.

## Build & Verify

```powershell
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH
cargo build --release -j 2 -p qi_runtime_napi --offline
node F:\qi语言\sdk\node\test_qi_runtime.mjs
```
