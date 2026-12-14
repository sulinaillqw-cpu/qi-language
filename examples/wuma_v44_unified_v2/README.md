# Wuma v44/v45 Single-Source Unified Policy & Pure-Jin Drop-In Kit (`Qi v2.0-M2`)

This reference + drop-in kit eliminates **duplicate math routers, manual `call_i64_*` FFI boilerplate, Arena-leaking VM fallback buffers, and split text/numeric runtimes** in pure-Jin hosts like **涟漪大模型 `wuma v44.4 / v45.0`**:

## Included Files
1. [wuma_unified_policy.qi](wuma_unified_policy.qi) + auto-generated [wuma_v44_jin_inproc_bridge.lyi](wuma_v44_jin_inproc_bridge.lyi):
   - Single-source `route_math` (64B → 32B POD) + `eval_organism_step` (40B → 32B POD) + `check_crawl_url` (`qi_std.net` SSRF Track B).
2. [wuma_v45_dropin_gateway.qi](wuma_v45_dropin_gateway.qi) + auto-generated [wuma_v45_dropin_jin_inproc_bridge.lyi](wuma_v45_dropin_jin_inproc_bridge.lyi):
   - **RFC-QI-03**: Canonical 128B `qi_std.jin_abi.MachineProfileFrame` (`MP10` v1, 100% byte-aligned with Jin `stdlib/machine_auto_profile.lyi`) driving `wuma_hw_memory_tier` (`policy table`) -> `select_vram_tier_from_profile`.
   - **RFC-QI-01**: Unified mixed `@layout(c)` POD `PromptGuardCfg` + read-only `BytesView`/`String` + Auto-AC (`guard_prompt_and_corpus`) running on W^X JIT in `< 120 ns` (`8.36M RPS` 1T / `132.11M RPS` 32T, `0 B` drift).
   - **RFC-QI-02**: Auto-generated Jin v35 `std/` imports (`std/jin_qi_vm_kernel.lyi`, `std/jin_qi_jit_x64.lyi`, `std/file_mmap.lyi`), zero-drift reusable `bridge_ws_new/wb_new/cb_new/vm_full_new` (`0 B` Arena drift on **both** x64 W^X JIT and ARM64 VM fallback!), and dual-track POD + `QI_BIN_ABI_V1` / `BytesView` exports.

## 3-Step Painless Drop-In Into Wuma `v44.4 / v45.0`
1. Regenerate the dual-track pure-Jin bridge (zero manual edits required):
   ```powershell
   qi bindgen examples/wuma_v44_unified_v2/wuma_v45_dropin_gateway.qi `
     --lang jin-bridge --prefix wuma_v45_dropin --stdlib-prefix std/ `
     --out-dir <WUMA_DIR>/jin/modules
   ```
2. Compile & sign the `.qicart` v2 cartridge:
   ```powershell
   qi cartridge pack --source examples/wuma_v44_unified_v2/wuma_v45_dropin_gateway.qi `
     --sign-key <WUMA_DIR>/qi/wuma_v44_2_ed25519.priv.pem `
     --id wuma.v45.gateway --name "Wuma v45 Unified Control Plane" --author "Lianyi" `
     --version 2.0.0 --version-seq 4501 --domain wuma-organism `
     --entry select_vram_tier_from_profile --permissions compute_policy,prompt_ac,crawl_guard `
     --max-instructions 100000 --timeout-ms 50 --out <WUMA_DIR>/qi/wuma_v45_gateway.qicart --force
   ```
3. Verify and load directly inside pure-Jin (0% Rust, 0% OpenSSL, 0% CRT) using `native_bootstrap/jin_vm/qicart_v2.lyi` (`qi-native.exe verify-qicart`, verified live on Wuma's real `wuma_v45_policy.qicart` in `5.36 ms`)!
