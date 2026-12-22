# `libraries/qi_ext` — Qi Official External Libraries & Node Packs (v3.3 / 3.2.3-native)

Qi separates its library ecosystem into **three strict layers** so the language core stays tiny, zero-unsafe, deterministic, and WASM-friendly while domain capabilities scale without limit:

| Layer | Location | Embedded in `qi-native.exe` / `qi_wasm`? | Purpose |
| :--- | :--- | :--- | :--- |
| **Layer 1 · Core & `qi_std`** | `libraries/qi_std/` | Yes (auto-attached) | Universal, domain-agnostic primitives (`bytes` + `BytesView`, `pattern` + Byte-Class Aho-Corasick, `decimal` `@layout(c, size = 16)`, `json`, `jwt`, `net`, `hash`, `codec`, `datetime`, `collections`, `text`, `jin_abi`, `math`, `wave_tool`, `async_rt`, plus pure Chinese `qi_std/zh/*`) |
| **Layer 2 · Official External Libraries (`qi_ext`)** | `libraries/qi_ext/*` | **No (0 bytes embedded)** | Official reusable domain libraries & node packs compiled/loaded on demand or signed as Ed25519 `.qicart v3` cartridges |
| **Layer 3 · Community / Project Node Packs** | External repos / `qi hub` | **No** | Application-specific business rules, AI guardrails, and signed policy cartridges |

## Included Official Packages (v3.3 / 18/18 Zero-Rust Native)

1. **`code_lint/`** — Deterministic 14-language corpus quality gate.
2. **`curriculum/`** — Deterministic training data-ratio, anomaly halt/rollback, and disk-space policy brain.
3. **`guardrails/`** — Two-stage Qi hard-rule fast filter → Jin semantic escalation (`QI_JIN_SECURITY_PROTOCOL_V1`).
4. **`compute_policy/`** — Hardware-agnostic heterogeneous compute & memory-tier policy (`MachineProfileFrame` 128B).
5. **`hanzi5/`** — Unified `HZ54-Turbo (ver=5)` 103,575-char + 127,904-word Five-State Chinese Intent Runtime & `QPLN1`.
6. **`ui_workbench/`** — Pure-functional desktop UI state tree, incremental `UiPatchOp64`, `"QIO6"` binary wire frames.
7. **`agent_core/`** — AI Agent governance library (DAG cycles, L0–L4 thinking routing, dynamic compression, CUA guard).
8. **`net_policy/`** — RFC 6265 cookies, HTTP/2 & HTTP/3 pool/retry, WBI signing, GHLINK v3 routing, HTTP ALPN/Brotli/Referer negotiation, and Jin TLS 1.3 error mapping (`-12..-17` synced).
9. **`zh_tn/`** — Deterministic Chinese TTS text normalization (100/100 golden replay).
10. **`speech_guard/`** — Speech LLM autoregressive sampling guard (20/20 golden replay).
11. **`audio_guard/`** — Audio recognition `音频裁决48` 48B zero-copy `UNKNOWN` abstention + V1→V2 enum bridge + tone distinction.
12. **`corpus_contract/` (authoritative production contract)** — Frozen Lianyi v60 `JQC1 v1` admission contract (`modality`/`domain_id` 0..10, `CorpusAdmissionOut` 32B, `MechWeightOut` 32B, `@不变量(前四项和 = 100)`, hard `VAL_SPLIT`/`NEG_IMMUNE`/`quality<2500` invariants).
13. **`corpus_schema/` (customizable general template)** — General-purpose Chinese corpus template (`8100..8107`) with `机制配额权重32` (`@不变量(权重和 = 10)`). Use **`corpus_contract/`** when interoperating with frozen Lianyi v60 `JQC1 v1`.
14. **`boot_policy/` (lianyiOS V55.0 `BOOT_POLICY` contract)** — Standard `BootPolicyFrame64` → `BootPolicyDecision32` fail-closed Ed25519 signature/revocation/rollback + capability bitmask (`net_outbound`/`storage_write`/`device_mmio`/`ui_surface`/`ai_bridge`) + target OS ID (`DESKTOP=1`/`CONSOLE=2`/`AI_HEADLESS=3`/`RECOVERY=4`) + `spec_boot_policy.tsv` (`spec-to-replay` 14/14).
15. **`crypto_safety/` (Graded DLP + Crypto Audit + Decode Safety + KAT Vectors)** — Unified 8-category graded redaction (`CN_MOBILE`, `CN_ID_18` GB 11643-1999, `BANK_CARD` Luhn, `EMAIL`, `API_KEY`, `JWT`, `PEM_PRIVATE_KEY`, `INTERNAL_IP`), 9-rule crypto compliance audit (`MD5`/`SHA-1`/`ECB`/static nonce/`<128 bit`/JWT `alg:none`/hardcoded privkey/non-constant-time verify/unauthenticated CBC), decode safety gate (Base64/Hex/Zstd/Gzip ratio, nesting > 3, invalid UTF-8 smuggling, 64 MiB cap), 3/3 AVX-512F DLUT1 tables, `golden_crypto_safety.jsonl` (28/28), and `golden_crypto_kat.jsonl` (24/24 FIPS 180-4 / RFC 4231 / RFC 4648 / RFC 3629 / RFC 7519).
16. **`rel_query_guard/`** — Relational query intent whitelist (table/column/PII masking/JOIN/tenant scope/LIMIT clamping) replacing hallucinated raw SQL.
17. **`prosody_intent/`** — Chinese prosody/emotion/breathing-pause contract & reference-voice DNA compatibility gate (with honest `UNKNOWN` abstention).
18. **`phys_guard/`** — Hardware/physics safety envelope guard (`err_bound_ppm`, thermal/power throttling, precision mode).

*(Note: QIOS v7 desktop UI ABI lives in `ui_workbench/src/qios_v7.qi`.)*

## Testing Every External Library (0% Rust / 0% Python)

```powershell
foreach ($pkg in @("hanzi5","compute_policy","curriculum","code_lint","guardrails","ui_workbench","agent_core","net_policy","zh_tn","speech_guard","audio_guard","corpus_schema","corpus_contract","boot_policy","crypto_safety","rel_query_guard","prosody_intent","phys_guard")) {
    native_bootstrap\out\qi-native.exe test "libraries\qi_ext\$pkg" --no-cache
}
```
