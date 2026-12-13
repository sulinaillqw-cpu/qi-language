# Wuma v44 Single-Source Unified Policy & Jin Bridge Proof (`Qi v2.0-M1`)

This reference example demonstrates how Qi `v2.0-M1` eliminates **duplicate math routers, manual `call_i64_2/3/4` FFI boilerplate, and unsigned `.lybc` loading** in pure-Jin hosts like **涟漪大模型 `wuma v44.0`**:

1. **Single-Source `@layout(c)` Math Router**: `route_math(spec: math.MathWorkloadFrame) -> math.MathRouteFrame` uses `qi_std.math.route_math_op` directly (64B -> 32B POD JIT) — zero duplicate `route_math_jit_fast` bit-packed copy.
2. **Single-Source Organism Safety Controller**: `eval_organism_step(inp: OrganismStepInput) -> OrganismStepDecision` (40B -> 32B POD) + `check_crawl_url(raw_url: String) -> String` (`qi_std.net` SSRF gate).
3. **1-Command Pure-Jin In-Process W^X JIT Bridge (`qi bindgen --lang jin-bridge`)**:
   ```powershell
   qi bindgen examples/wuma_v44_unified_v2/wuma_unified_policy.qi `
     --lang jin-bridge --prefix wuma_v44 --out-dir target/wuma_bridge
   ```
4. **Ed25519 Signed `.qicart` v2 Cartridge** (verifiable in Rust `qi_host_sdk` and pure-Jin `ed25519_verify.lyi`):
   ```powershell
   qi cartridge pack --source examples/wuma_v44_unified_v2/wuma_unified_policy.qi `
     --sign-key signing.key --id wuma.v44.policy --name "Wuma v44 Unified Policy" `
     --author "Lianyi" --version 2.0.0 --version-seq 44 --domain wuma-organism `
     --entry route_math --permissions math_router,organism_safety,crawl_guard `
     --max-instructions 100000 --timeout-ms 50 --out wuma_v44.qicart --force
   ```
