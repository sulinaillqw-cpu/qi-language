# Qi Official Enterprise Policy Packs

Ready-to-sign, zero-hallucination Qi guardrail cartridges with deterministic golden replay suites.

## `ai_agent_security_pack.qi`
Covers 6 AI Agent tool-call risk domains in one bounded cartridge:
- **SQL (`run_sql`)**: blocks DDL/DML (`SQL-001`), SQLi (`SQL-002`), wildcard `SELECT *` (`SQL-004`), allows explicit read-only `SELECT`.
- **DLP (`send_email`)**: blocks API tokens / AWS keys / PEM private keys / SSN (`DLP-001`) and confidential external egress (`DLP-002`).
- **Shell (`run_shell`)**: uses compiled `qi_std.pattern.compile_set` to block `rm -rf`, pipe-to-shell (`curl | bash`), `sudo`/chaining (`SH-001..003`), allowing only read-only diagnostics.
- **HTTP / SSRF (`http_fetch`)**: enforces `https://` (`SSRF-001`) and blocks cloud metadata (`169.254.169.254`), loopback (`127.0.0.1`, `[::1]`), and RFC1918 private networks (`10/8`, `172.16/12`, `192.168/16`).
- **Finance (`approve_spend`)**: exact `qi_std.decimal` (`HalfEven`) arithmetic with autonomous cap and `qi_std.datetime` token expiry validation.
- **CMDB (`modify_cmdb`)**: `INC-xxxxx` emergency bypass and `CHG-xxxxx` strict UTC maintenance-window enforcement.

### Replay & Sign in 2 commands
```bash
qi replay --source policies/ai_agent_security_pack.qi --dataset policies/golden_ai_agent_security_pack.jsonl
qi cartridge sign --source policies/ai_agent_security_pack.qi --tenant prod-agent --version ai-pack-v1.0 --sign-key priv.hex --out ai_pack.envelope.json
```
