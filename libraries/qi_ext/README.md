# `libraries/qi_ext` — Qi Official External Libraries & Node Packs (v1.9.0)

Qi separates its library ecosystem into **three strict layers** so the language core stays tiny, zero-unsafe, deterministic, and WASM-friendly while domain capabilities scale without limit:

| Layer | Location | Embedded in `qi.exe` / `qi_wasm`? | Purpose |
| :--- | :--- | :--- | :--- |
| **Layer 1 · Core & `qi_std`** | `libraries/qi_std/` | Yes (auto-attached) | Universal, domain-agnostic primitives (`bytes` + `BytesView`, `pattern` + Byte-Class Aho-Corasick, `decimal` `@repr(c, size = 16)`, `json`, `jwt`, `net`, `hash`, `codec`, `datetime`, `collections`, `text`) |
| **Layer 2 · Official External Libraries (`qi_ext`)** | `libraries/qi_ext/*` | **No (0 bytes embedded)** | Official reusable domain libraries & node packs compiled/loaded on demand or signed as Ed25519 cartridges (`NodeVault` hot-rotation ready) |
| **Layer 3 · Community / Project Node Packs** | External repos / `qi hub` | **No** | Application-specific business rules, AI guardrails, and signed policy cartridges |

## Included Official Packages (v1.9.0)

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

## Testing Every External Library

```powershell
Push-Location libraries\qi_ext\code_lint;      ..\..\..\target\release\qi.exe test; Pop-Location
Push-Location libraries\qi_ext\curriculum;     ..\..\..\target\release\qi.exe test; Pop-Location
Push-Location libraries\qi_ext\guardrails;     ..\..\..\target\release\qi.exe test; Pop-Location
Push-Location libraries\qi_ext\compute_policy; ..\..\..\target\release\qi.exe test; Pop-Location
```
