# Qi Language 3-Minute Quickstart (Zero Rust Toolchain Required)

Qi Language is a **deterministic sandboxed business rule & AI Agent policy cartridge engine** (`.qi` -> Ed25519-signed `.lybc`) with microsecond execution, cooperative timeout/instruction caps, Shadow Dual-Run diffing, and zero memory/handle leaks.

---

## Option 1: Python SDK via Prebuilt Binary Wheel (Fastest)

Download `qi_runtime-*-py3-none-<platform>.whl` from [GitHub Releases](https://github.com/sulinaillqw-cpu/qi-language/releases):

```bash
pip install qi_runtime-0.4.0rc0-py3-none-win_amd64.whl   # or manylinux2014_x86_64 / macosx_13_0_arm64
```

Run your first bounded, timeout-protected rule + Shadow Dual-Run in 15 lines of Python:

```python
from qi_runtime import QiRuntime

with QiRuntime() as rt, rt.registry() as reg:
    reg.deploy("acme", "v1", "fun discount(price: Int) -> Int { return price * 90 / 100 }\nfun main() {}")
    reg.deploy_shadow("acme", "v2-candidate", "fun discount(price: Int) -> Int { return price * 85 / 100 }\nfun main() {}")

    res = reg.invoke("acme", "discount", [1000], timeout_ms=50, max_instructions=50_000)
    print("Active v1 result:", res["value"])          # 900 (authoritative)
    print("Shadow v2 diff:", res["shadow"])           # matched=False, shadow_value=850

    reg.promote_shadow("acme")                        # atomic promotion (v1 kept for instant rollback)
    print("Promoted v2 result:", reg.invoke("acme", "discount", [1000])["value"])  # 850
```

---

## Option 2: Protect Claude Desktop / Cursor MCP Tools in 60 Seconds

Download `qi-lang-runtime-0.4.0-preview-<target>.tgz` (contains prebuilt N-API native addon + `qi-mcp-guardrail` CLI) and a signed cartridge (or compile one from `policies/ai_agent_security_pack.qi`):

```bash
npm install -g ./qi-lang-runtime-0.4.0-preview-macos-arm64.tgz
```

Wrap any existing Stdio MCP server in Claude Desktop (`claude_desktop_config.json`) or Cursor (`.cursor/mcp.json`):

```json
{
  "mcpServers": {
    "erp-guarded": {
      "command": "qi-mcp-guardrail",
      "args": [
        "--envelope", "/path/to/ai_pack.envelope.json",
        "--public-key", "/path/to/pub.hex",
        "--watch",
        "--auto-rollback-failures", "2",
        "--audit-jsonl", "/path/to/mcp_audit.jsonl",
        "--",
        "npx", "-y", "@modelcontextprotocol/server-postgres", "postgresql://..."
      ]
    }
  }
}
```

Every `tools/call` (including JSON-RPC 2.0 batch arrays) is evaluated fail-closed inside Qi before reaching the downstream MCP server. Blocked calls return a structured MCP error and never touch downstream tools.

---

## Option 3: CLI, Instant Playground, Single-File Run, Replay & Control Plane (`qi hub`)

Extract `qi-enterprise-0.4.0-preview-<target>.zip` (or `.tar.gz`), then run:

```bash
# 0. Try Qi in 5 seconds — no project folder or qi.toml needed!
./bin/qi eval "[10, 20, 30][1] + 22"               # -> 42
./bin/qi run policies/packs/sql_readonly.qi        # standalone .qi file with auto-attached qi_std
./bin/qi playground                                # open http://127.0.0.1:8788 in your browser

# 1. Verify the official 6-domain AI security pack against 26 golden & adversarial cases
./bin/qi replay --source policies/ai_agent_security_pack.qi --dataset policies/golden_ai_agent_security_pack.jsonl

# 2. Generate Ed25519 keys (or use `qi deps publisher init` for root-signed rotating keys.json)
./bin/qi cartridge keygen --private priv.hex --public pub.hex

# 3. Compile & sign a portable .lybc rule cartridge
./bin/qi cartridge sign \
  --source policies/ai_agent_security_pack.qi \
  --tenant prod-agent \
  --version ai-pack-v1.0 \
  --sign-key priv.hex \
  --out ai_pack.envelope.json

# 4. Start the zero-unsafe multi-tenant Rule Hub + Web Console
./bin/qi hub serve --public-key pub.hex --dir ./hub-data --bind 127.0.0.1:8787
# Open http://127.0.0.1:8787/  (Prometheus metrics at /metrics)
```

For production key rotation with root-signed `keys.json`:

```bash
./bin/qi deps publisher init --dir ./publisher --source https://rules.example.com
./bin/qi deps publisher export --dir ./publisher --out ./keys.json
./bin/qi cartridge sign --publisher ./publisher --source policies/ai_agent_security_pack.qi --tenant prod-agent --version v1 --out ai_pack.envelope.json
./bin/qi hub serve --trust-root ./publisher/root.pub --keys ./keys.json --source https://rules.example.com --admin-token "$QI_HUB_ADMIN_TOKEN" --bind 0.0.0.0:8787
```

---

## Next Links
- Official modular policy packs: [`policies/README.md`](../policies/README.md)
- AI framework integrations (Cursor / Claude Desktop / OpenAI / Anthropic / LangGraph): [`examples/integrations/`](../examples/integrations/README.md)
- Streamable HTTP / SSE MCP Gateway: [`examples/mcp_guardrail_proxy/mcp_http_gateway.mjs`](../examples/mcp_guardrail_proxy/mcp_http_gateway.mjs)
- Multi-tenant Go HTTP CRM/CMDB Gateway: [`examples/go_crm_cmdb_gateway/`](../examples/go_crm_cmdb_gateway/main.go)
