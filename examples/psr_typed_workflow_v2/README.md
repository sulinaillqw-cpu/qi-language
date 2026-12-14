# PSR-Ziyan Zero-Glue Typed Workflow Drop-In Kit (`Qi v2.0-M2`)

This reference + drop-in kit eliminates **3,900+ lines of hand-written host glue, manual bit-packing (`r*16777216+...`), and `-1` error sentinels** in `F:\PSR-Ziyan\crates\liucheng`:

## Included Files
1. [psr_scene_planner.qi](psr_scene_planner.qi) + auto-generated [psr_planner_qi_host_bridge.rs](psr_planner_qi_host_bridge.rs):
   - Full 6-domain `SceneSnapshot -> ScenePlan` (`QI_BIN_ABI_V1`), generic `plan_scene_checked(snap, Option<String>, Map<String, Float>) -> Result<ScenePlan, String>`, AND nanosecond `@layout(c)` `eval_brush_pod` (`QI_JIN_POD_ABI_V1`).
2. [psr_liucheng_dropin.qi](psr_liucheng_dropin.qi) + auto-generated [psr_liucheng_v2_qi_host_bridge.rs](psr_liucheng_v2_qi_host_bridge.rs):
   - Direct `#![forbid(unsafe_code)]` drop-in replacement for `F:\PSR-Ziyan\crates\liucheng\workflows\typed.qi`: replaces `fill_rgba`, `glow_pack`, `sharpen_pack`, `remove_bg_pack`, `gradient_preset_pack`, and `lighting_preset` with native Rust `Result<T, String>`, `Option<String>`, `Map<String, Int>`, `struct`, and `enum` bindings.

## 3-Step Painless Drop-In Into `F:\PSR-Ziyan\crates\liucheng`
1. Copy `psr_liucheng_dropin.qi` into `crates/liucheng/workflows/` and regenerate the bridge with one command:
   ```powershell
   qi bindgen crates/liucheng/workflows/psr_liucheng_dropin.qi `
     --lang rust-bridge --prefix psr_liucheng_v2 --out-dir crates/liucheng/src
   ```
2. Add `qi_host_sdk` (local path dep, `#![forbid(unsafe_code)]`) to `crates/liucheng/Cargo.toml` and `mod psr_liucheng_v2_qi_host_bridge;`.
3. Call `bridge.validate_fill_rgba(r, g, b, a, &limits)` / `bridge.validate_glow(t, i, &overrides, &limits)` / `bridge.select_lighting_rig(idx, &limits)` directly — zero `CheckedValue` glue, zero JSON, zero `-1` magic numbers.

## Signed `.qicart` v2 Commercial Packaging
```powershell
qi cartridge keygen --private target/psr_keys/signing.key --public target/psr_keys/signing.pub --force
qi cartridge pack --source examples/psr_typed_workflow_v2/psr_scene_planner.qi `
  --sign-key target/psr_keys/signing.key `
  --id psr.scene.planner --name "PSR 6-Domain Planner" --author "PSR Studio" `
  --version 2.0.0 --version-seq 1 --domain psr-creative `
  --entry plan_scene --permissions modeling,photo,vector,audio,video,animation `
  --max-instructions 300000 --timeout-ms 100 `
  --out target/psr_scene_planner.qicart --force
```
