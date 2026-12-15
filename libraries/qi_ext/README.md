# `libraries/qi_ext` — Qi Official External Libraries & Node Packs (v2.7.0-native)

Qi separates its library ecosystem into **three strict layers** so the language core stays tiny, zero-unsafe, deterministic, and WASM-friendly while domain capabilities scale without limit:

| Layer | Location | Embedded in `qi-native.exe` / `qi_wasm`? | Purpose |
| :--- | :--- | :--- | :--- |
| **Layer 1 · Core & `qi_std`** | `libraries/qi_std/` | Yes (auto-attached) | Universal, domain-agnostic primitives (`bytes` + `BytesView`, `pattern` + Byte-Class Aho-Corasick, `decimal` `@layout(c, size = 16)`, `json`, `jwt`, `net`, `hash`, `codec`, `datetime`, `collections`, `text`, `jin_abi`, `math`, `wave_tool`, plus pure Chinese `qi_std/zh/*` incl. `zh_wave_tool` & `zh_sandbox`) |
| **Layer 2 · Official External Libraries (`qi_ext`)** | `libraries/qi_ext/*` | **No (0 bytes embedded)** | Official reusable domain libraries & node packs compiled/loaded on demand or signed as Ed25519 cartridges (`NodeVault` hot-rotation ready) |
| **Layer 3 · Community / Project Node Packs** | External repos / `qi hub` | **No** | Application-specific business rules, AI guardrails, and signed policy cartridges |

## Included Official Packages (v2.7.0-native, 7/7 Zero-Rust Native)

1. **`libraries/qi_ext/code_lint/` (`Q-DATA-2` / `P1-3`)**
   - `#![forbid(unsafe_code)]` deterministic corpus quality gate across 14 programming languages (Python, Rust, Go, C, C++, Java, C#, JS, TS, SQL, Shell, Jin, Qi, Generic).
   - Checks string/comment-aware delimiter balance, `>>>` doctest spam density, duplicate-line repetition ratio, comment ratio, `self.` boilerplate ratio, and minimum function/control skeleton score.

2. **`libraries/qi_ext/curriculum/` (`Q-DATA-3` / `P1-4`)**
   - Deterministic 24/7 training data-ratio, anomaly halt/rollback, and disk-space policy brain.
   - Uses `@repr(c)` fixed-layout POD structs (`TrainingHealthPod`, `CurriculumActionPod`), fixed-size scalar arrays (`[Int; 16]`), and `qi_std.decimal` zero-drift fixed-point weight updates so Jin/C++ training loops invoke it in microseconds via `qi_runtime_invoke_pod` with full audit replay.

3. **`libraries/qi_ext/guardrails/` (`P2-2`)**
   - Standard **Qi Hard-Rule Fast Filter → Jin Lightweight Semantic Escalation** two-stage security protocol (`QI_JIN_SECURITY_PROTOCOL_V1`).
   - Uses Byte-Class Aho-Corasick (`qi_std.pattern.compile_multi`) to classify payloads into `0 = Allow`, `1 = Deny` (DLP/SQLi/SSRF/prompt-injection hard blocks), or `2 = EscalateGrayZone` (dispatched via 32-byte `@repr(c)` `SecurityDecisionPod` to Jin's lightweight semantic classifier).

4. **`libraries/qi_ext/compute_policy/` (`RFC-QI-03`)**
   - Hardware-agnostic heterogeneous compute & memory-tier policy brain consuming Jin's canonical 128-byte `qi_std.jin_abi.MachineProfileFrame` (`MP10`) + optional 64-byte `HeteroAccelProfile64` extension frame.
   - Uses compile-time-audited first-class `policy table` (`select_memory_tier`, `assign_hetero_pipeline`) with zero hardcoded GPU names or drive letters, verified across 20 virtual hardware profiles (`dataset_20_profiles.jsonl`).

5. **`libraries/qi_ext/hanzi5/` (v2.0–v2.6)**
   - Unified `HZ54-Turbo (ver=5)` 103,575-character + 127,904-word Five-State Chinese Intent Runtime, pure-Qi context micro-reasoner, and signed `QPLN1` micro-plans.

6. **`libraries/qi_ext/ui_workbench/` (`v2.7.0-native` · QIOS v6)**
   - Deterministic pure-functional declarative desktop UI state tree, virtual-scroll windowing, minimal incremental `UiPatchOp64` differ, zero-JSON `"QIO6"` binary wire frames, and static exhaustive `policy table guard_ui_mutation` (`generation` monotonicity + cross-session & `DraftOwner` unsaved-draft isolation), with full pure-Chinese mirror (`src/zh.qi`) and 14-case offline golden replay.

7. **`libraries/qi_ext/agent_core/` (`v2.7.0-native`)**
   - Official bilingual AI Agent governance library bundling 4 static exhaustive `policy table`s + deterministic state machines: task DAG cycle detection + concurrent write-ownership conflict arbiter + 11-state lifecycle (`transition_task_state`), 5-tier physical thinking intensity (`L0`–`L4`) × local/cloud routing (`route_thinking_tier`, zero silent model downgrade), task-boundary-aware dynamic context compression (`decide_context_compression`), and CUA vision/voice desktop control guardrails (`guard_cua_action`, strict restart no-replay), with full pure-Chinese mirror (`src/zh.qi`) and 20-case offline golden replay.

## Testing Every External Library (0% Rust / 0% Python)

```powershell
foreach ($pkg in @("hanzi5", "compute_policy", "curriculum", "code_lint", "guardrails", "ui_workbench", "agent_core")) {
    native_bootstrap\out\qi-native.exe test "libraries\qi_ext\$pkg" --no-cache
}
```
