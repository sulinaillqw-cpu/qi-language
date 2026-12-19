# `libraries/qi_ext` — Qi Official External Libraries & Node Packs (v3.2.3-native)

Qi separates its library ecosystem into **three strict layers** so the language core stays tiny, zero-unsafe, deterministic, and WASM-friendly while domain capabilities scale without limit:

| Layer | Location | Embedded in `qi-native.exe` / `qi_wasm`? | Purpose |
| :--- | :--- | :--- | :--- |
| **Layer 1 · Core & `qi_std`** | `libraries/qi_std/` | Yes (auto-attached) | Universal, domain-agnostic primitives (`bytes` + `BytesView`, `pattern` + Byte-Class Aho-Corasick, `decimal` `@layout(c, size = 16)`, `json`, `jwt`, `net`, `hash`, `codec`, `datetime`, `collections`, `text`, `jin_abi`, `math`, `wave_tool`, `async_rt`, plus pure Chinese `qi_std/zh/*`) |
| **Layer 2 · Official External Libraries (`qi_ext`)** | `libraries/qi_ext/*` | **No (0 bytes embedded)** | Official reusable domain libraries & node packs compiled/loaded on demand or signed as Ed25519 `.qicart v3` cartridges |
| **Layer 3 · Community / Project Node Packs** | External repos / `qi hub` | **No** | Application-specific business rules, AI guardrails, and signed policy cartridges |

## Included Official Packages (v3.2.3-native + lianyiOS V55.0, 14/14 Zero-Rust Native)

1. **`code_lint/`** — Deterministic 14-language corpus quality gate.
2. **`curriculum/`** — Deterministic training data-ratio, anomaly halt/rollback, and disk-space policy brain.
3. **`guardrails/`** — Two-stage Qi hard-rule fast filter → Jin semantic escalation (`QI_JIN_SECURITY_PROTOCOL_V1`).
4. **`compute_policy/`** — Hardware-agnostic heterogeneous compute & memory-tier policy (`MachineProfileFrame` 128B).
5. **`hanzi5/`** — Unified `HZ54-Turbo (ver=5)` 103,575-char + 127,904-word Five-State Chinese Intent Runtime & `QPLN1`.
6. **`ui_workbench/`** — Pure-functional desktop UI state tree, incremental `UiPatchOp64`, `"QIO6"` binary wire frames.
7. **`agent_core/`** — AI Agent governance library (DAG cycles, L0–L4 thinking routing, dynamic compression, CUA guard).
8. **`net_policy/`** — RFC 6265 cookies, HTTP/2 & HTTP/3 pool/retry, WBI signing, GHLINK v3 routing, QIOS v7.
9. **`zh_tn/`** — Deterministic Chinese TTS text normalization (100/100 golden replay).
10. **`speech_guard/`** — Speech LLM autoregressive sampling guard (20/20 golden replay).
11. **`audio_guard/`** — Audio recognition `音频裁决48` 48B zero-copy `UNKNOWN` abstention + V1→V2 enum bridge + tone distinction.
12. **`corpus_contract/` (authoritative production contract)** — Frozen Lianyi v60 `JQC1 v1` admission contract (`modality`/`domain_id` 0..10, `CorpusAdmissionOut` 32B, `MechWeightOut` 32B, `@不变量(前四项和 = 100)`, hard `VAL_SPLIT`/`NEG_IMMUNE`/`quality<2500` invariants).
13. **`corpus_schema/` (customizable general template)** — General-purpose Chinese corpus template (`8100..8107`) with `机制配额权重32` (`@不变量(权重和 = 10)`). Use **`corpus_contract/`** when interoperating with frozen Lianyi v60 `JQC1 v1`.
14. **`boot_policy/` (lianyiOS V55.0 `BOOT_POLICY` contract)** — Standard `BootPolicyFrame64` → `BootPolicyDecision32` fail-closed Ed25519 signature/revocation/rollback + capability bitmask (`net_outbound`/`storage_write`/`device_mmio`/`ui_surface`/`ai_bridge`) + target OS ID (`DESKTOP=1`/`CONSOLE=2`/`AI_HEADLESS=3`/`RECOVERY=4`) + `spec_boot_policy.tsv` (`spec-to-replay` 14/14).

## Testing Every External Library (0% Rust / 0% Python)

```powershell
foreach ($pkg in @("hanzi5","compute_policy","curriculum","code_lint","guardrails","ui_workbench","agent_core","net_policy","zh_tn","speech_guard","audio_guard","corpus_schema","corpus_contract","boot_policy")) {
    native_bootstrap\out\qi-native.exe test "libraries\qi_ext\$pkg" --no-cache
}
```
