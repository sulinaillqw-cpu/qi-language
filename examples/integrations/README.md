# Qi AI Agent Framework Integrations

Drop-in guardrail integrations backed by signed `.lybc` Qi policy cartridges:

- **`cursor_claude_mcp_config.json`**: Ready-to-paste `mcpServers` config for Claude Desktop and Cursor using `qi-mcp-guardrail`.
- **`openai_anthropic_adapter.py`**: Zero-dependency Python adapters for:
  - OpenAI Chat Completions / Agents SDK (`guard_openai_tool_call`)
  - Anthropic Messages API `tool_use` blocks (`guard_anthropic_tool_use`)
  - FastAPI / LangGraph / Python tool functions (`@qi_guarded_tool`)
- **`test_integrations.py`**: End-to-end verification against `policies/ai_agent_security_pack.qi`.

```bash
python examples/integrations/test_integrations.py
```
