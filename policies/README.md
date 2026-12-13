# Qi Official Enterprise Policy Packs

Ready-to-sign, zero-hallucination Qi guardrail cartridges with deterministic golden replay suites.

## 1. All-in-One 6-Domain AI Agent Security Pack
- **`ai_agent_security_pack.qi`** + **`golden_ai_agent_security_pack.jsonl`** (26 golden & adversarial bypass cases):
  - **SQL (`run_sql`)**: blocks DDL/DML (`SQL-001`), comments/stacked statements/newlines/SQLi (`SQL-002`), wildcard `SELECT *` (`SQL-004`).
  - **DLP (`send_email`)**: blocks API tokens / AWS keys / PEM keys / SSN (`DLP-001`) and confidential external egress (`DLP-002`).
  - **Shell (`run_shell`)**: blocks `rm -rf`, pipe-to-shell, `sudo`/chaining, absolute paths `/etc/passwd`, and `..`/`.env` traversal (`SH-001..005`).
  - **HTTP / SSRF (`http_fetch`)**: enforces `https://` (case-insensitive) and blocks `userinfo@`, cloud metadata, loopback, IPv6 literals, RFC1918 networks, and decimal/hex/octal obfuscated IPs (`SSRF-001..006`).
  - **Finance (`approve_spend`)** & **CMDB (`modify_cmdb`)**: exact `qi_std.decimal` arithmetic + pure `qi_std.datetime` window/expiry checks.

## 2. Focused Single-Domain Modular Packs (`policies/packs/`)
Sign and deploy only what each microservice or agent needs:
- `packs/sql_readonly.qi` (`packs/golden_sql_readonly.jsonl`)
- `packs/ssrf_egress.qi` (`packs/golden_ssrf_egress.jsonl`)
- `packs/dlp_secret.qi` (`packs/golden_dlp_secret.jsonl`)
- `packs/finance_spend.qi` (`packs/golden_finance_spend.jsonl`)
- `packs/prompt_injection.qi` (`packs/golden_prompt_injection.jsonl`) — Prompt Injection, Jailbreak, System Prompt Exfiltration, Delimiter Spoofing & Indirect RAG/Tool Hijack guardrail
- `packs/pii_redaction.qi` (`packs/golden_pii_redaction.jsonl`) — Deterministic PII Detection & Redaction (SSN, Luhn-checked Credit Card, Email, Phone, API Secret/JWT)
- `packs/jin_snap_guard.qi` — Zero-JSON `SnapGuardPod64 -> SnapGuardDecision32` binary gate contract aligned with `jin snap --guard-qi-dll` (also compiled & executed 100% zero-Rust by `native_bootstrap/qi_compiler/qic.qi`)

### Replay, Audit & Sign
```bash
qi replay --source policies/ai_agent_security_pack.qi --dataset policies/golden_ai_agent_security_pack.jsonl
qi replay --source policies/packs/prompt_injection.qi --dataset policies/packs/golden_prompt_injection.jsonl
qi replay --source policies/packs/pii_redaction.qi --dataset policies/packs/golden_pii_redaction.jsonl
qi audit policies/packs/prompt_injection.qi --dataset policies/packs/golden_prompt_injection.jsonl --fuzz-iters 100
qi cartridge sign --source policies/packs/ssrf_egress.qi --tenant edge-proxy --version v1.9.0 --sign-key priv.hex --out ssrf.envelope.json
```
