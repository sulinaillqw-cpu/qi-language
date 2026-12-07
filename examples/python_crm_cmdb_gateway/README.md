# Sample B-py: Multi-Tenant CRM Quote Pricing & CMDB Change Gate Service

Multi-tenant Python rule gateway using Qi C ABI (`RuleRegistry`) + offline CI regression replay (`qi replay`):

- `tenant_acme_v1.qi` / `tenant_acme_v2.qi`: Ed25519 signed CRM quote calculation (`qi_std.decimal` HalfEven rounding), promo validation (`qi_std.pattern` + `qi_std.datetime`), and UTC change-window gate.
- `tenant_beta_bad.qi`: noisy-neighbor tenant whose `eval_cmdb` spins infinitely and is circuit-broken within 2ms without starving `acme` or breaking `beta`'s valid `eval_quote`.
- `golden_crm_quotes.jsonl`: golden regression test cases compatible with BOTH Python tests and `qi replay`.

## Run

```bash
cargo build --release -p qi_cli -p qi_runtime_capi --offline
python examples/python_crm_cmdb_gateway/demo_gateway.py

# Verify historical golden dataset against v1 (exits 0)
./target/release/qi replay --source examples/python_crm_cmdb_gateway/tenant_acme_v1.qi --dataset examples/python_crm_cmdb_gateway/golden_crm_quotes.jsonl

# Detect breaking rule changes in v2 before rollout (exits 1 with field diffs)
./target/release/qi replay --source examples/python_crm_cmdb_gateway/tenant_acme_v2.qi --dataset examples/python_crm_cmdb_gateway/golden_crm_quotes.jsonl
```
