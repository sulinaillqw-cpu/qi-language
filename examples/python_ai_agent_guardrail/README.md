# Sample C: AI Agent Deterministic Security Guardrail (Python Host + Qi C ABI)

This example runs an LLM Agent tool dispatcher in Python guarded by signed, deterministic, resource-bounded Qi rule cartridges (`policy_v1.qi`, `policy_v2.qi`, `policy_bad_loop.qi`):

- **Ed25519 Signed Rules**: rejects tampered rule payloads before compilation.
- **Anti-ReDoS Linear-Time Regex (`qi_std.pattern`)**: blocks `DROP TABLE` and `OR 1=1` injections without backtracking DoS.
- **Checked Decimal Budgets (`qi_std.decimal`)**: enforces exact autonomous spend limits without float drift.
- **Pure-Logic DateTime Windows (`qi_std.datetime`)**: validates UTC change windows and token expiration deterministically.
- **Hot-Swap, Circuit-Break & Rollback**: isolates runaway `while true` loops within 2ms and rolls back policies atomically with Prometheus telemetry and zero handle leaks.

## Run

```powershell
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH
cargo build -p qi_runtime_capi --offline
python F:\qi语言\examples\python_ai_agent_guardrail\demo_guardrail.py
```
