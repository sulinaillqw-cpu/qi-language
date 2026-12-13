# PSR-Ziyan Zero-Glue Typed Workflow Proof (`Qi v2.0-M1`)

This reference example demonstrates how Qi `v2.0-M1` eliminates **3,900+ lines of hand-written host glue** in six-domain creative suites like **PSR-Ziyan**:

1. **Zero JSON String Assembly (`QI_BIN_ABI_V1`)**: `plan_scene(snap: SceneSnapshot) -> ScenePlan` exchanges native Rust `struct` / `enum` / `Vec<WorkflowStep>` directly over the typed binary wire ABI instead of fragile `f"{{\"version\":1,...}}"` templates or bit-packed `r*16777216+...` integers.
2. **Coexisting Nanosecond POD Fast Path (`QI_JIN_POD_ABI_V1`)**: `eval_brush_pod(stroke: BrushStrokePod) -> BrushEvalPod` runs on the unboxed register-native x86-64 POD JIT in the exact same module.
3. **1-Command Zero-`unsafe` Rust Host Bridge (`qi bindgen --lang rust-bridge`)**:
   ```powershell
   qi bindgen examples/psr_typed_workflow_v2/psr_scene_planner.qi `
     --lang rust-bridge --prefix psr_planner --out-dir target/psr_bridge
   ```
4. **Unified Commercial `.qicart` v2 Ed25519 Signed Cartridge**:
   ```powershell
   qi cartridge keygen --private target/psr_keys/signing.key --public target/psr_keys/signing.pub --force
   qi cartridge pack --source examples/psr_typed_workflow_v2/psr_scene_planner.qi `
     --sign-key target/psr_keys/signing.key `
     --id psr.scene.planner --name "PSR 6-Domain Planner" --author "PSR Studio" `
     --version 2.0.0 --version-seq 1 --domain psr-creative `
     --entry plan_scene --permissions modeling,photo,vector,audio,video,animation `
     --max-instructions 300000 --timeout-ms 100 `
     --out target/psr_scene_planner.qicart --force
   qi cartridge inspect --file target/psr_scene_planner.qicart
   qi cartridge verify --file target/psr_scene_planner.qicart `
     --public-key target/psr_keys/signing.pub `
     --min-version-seq 1 --allowed-permissions modeling,photo,vector,audio,video,animation
   ```
5. **Embeddable AI-to-Qi Closed Loop (`qi_host_sdk::agent_loop` / `qi_runtime_agent_heal_and_pack_json`)**: Always-synced `QI_AI_SPEC_CARD` (`llms.txt`), deterministic LLM reflex auto-heal, bounded Shadow dry-run, and one-call `.qicart` v2 sealing.
