"""End-to-end verification of OpenAI, Anthropic, LangGraph/FastAPI, and Cursor/Claude MCP integrations."""
from __future__ import annotations

import json
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "sdk" / "python"))
sys.path.insert(0, str(Path(__file__).resolve().parent))

from openai_anthropic_adapter import (  # noqa: E402
    guard_anthropic_tool_use,
    guard_openai_tool_call,
    qi_guarded_tool,
)
from qi_runtime import QiRuntime  # noqa: E402
from qi_runtime.guardrail import QiToolGuard, ToolBlockedError  # noqa: E402


def main() -> None:
    # 1. Validate Cursor / Claude Desktop MCP config JSON structure
    mcp_cfg = json.loads((Path(__file__).resolve().parent / "cursor_claude_mcp_config.json").read_text(encoding="utf-8"))
    assert "mcpServers" in mcp_cfg and "qi-guarded-postgres" in mcp_cfg["mcpServers"]

    # 2. Load the official hardened 6-domain AI Agent security policy pack
    policy_src = (REPO_ROOT / "policies" / "ai_agent_security_pack.qi").read_text(encoding="utf-8")
    executed: list[tuple[str, dict]] = []

    def mock_executor(name: str, args: dict) -> str:
        executed.append((name, args))
        return f"EXECUTED:{name}"

    with QiRuntime() as rt:
        keys = rt.keygen()
        art = rt.compile_to_artifact(policy_src, name="ai_agent_security_pack.qi", include_std="auto")
        env = rt.sign_artifact(keys["private_pkcs8_hex"], "agent-prod", "ai-pack-v1.0", art)

        with QiToolGuard(
            rt,
            tenant_id="agent-prod",
            timeout_ms=250,
            max_instructions=500_000,
            clock_fn=lambda: "2026-12-07T02:30:00Z",
        ) as guard:
            guard.load_signed_artifact(env, keys["public_key_hex"])

            # 3. OpenAI tool_call: safe SELECT passes, SQL DROP blocked before executor
            ok_oa = guard_openai_tool_call(
                guard,
                {
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "run_sql", "arguments": json.dumps({"query": "SELECT id FROM invoices LIMIT 5"})},
                },
                mock_executor,
            )
            assert json.loads(ok_oa["content"])["blocked"] is False

            bad_oa = guard_openai_tool_call(
                guard,
                {
                    "id": "call_2",
                    "type": "function",
                    "function": {"name": "run_sql", "arguments": json.dumps({"query": "DR/**/OP TABLE invoices"})},
                },
                mock_executor,
            )
            bad_oa_body = json.loads(bad_oa["content"])
            assert bad_oa_body["blocked"] is True and bad_oa_body["rule_id"] == "SQL-002"

            # 4. Anthropic tool_use: cloud metadata SSRF & userinfo SSRF blocked, public HTTPS allowed
            bad_ant = guard_anthropic_tool_use(
                guard,
                {
                    "type": "tool_use",
                    "id": "toolu_1",
                    "name": "http_fetch",
                    "input": {"target": "https://safe.com@127.0.0.1/admin"},
                },
                mock_executor,
            )
            assert bad_ant["is_error"] is True and "SSRF-005" in bad_ant["content"]

            ok_ant = guard_anthropic_tool_use(
                guard,
                {
                    "type": "tool_use",
                    "id": "toolu_2",
                    "name": "http_fetch",
                    "input": {"target": "https://api.github.com/repos/sulinaillqw-cpu/qi-language"},
                },
                mock_executor,
            )
            assert ok_ant["is_error"] is False

            # 5. FastAPI / LangGraph `@qi_guarded_tool` decorator blocks `cat /etc/passwd` before fn runs
            @qi_guarded_tool(guard, tool_name="run_shell", arg_mapper=lambda cmd: {"payload": cmd})
            def run_shell_tool(cmd: str) -> str:
                executed.append(("run_shell", {"cmd": cmd}))
                return f"SHELL_OK:{cmd}"

            assert run_shell_tool("git status") == "SHELL_OK:git status"
            blocked_shell = False
            try:
                run_shell_tool("cat /etc/passwd")
            except ToolBlockedError as err:
                blocked_shell = err.decision.get("rule_id") == "SH-005"
            assert blocked_shell, "Expected SH-005 block on cat /etc/passwd"

        assert rt.live_handle_count() == 0

    assert [name for name, _ in executed] == ["run_sql", "http_fetch", "run_shell"]
    print("AI_INTEGRATIONS_OK executed=3 blocked=3 live_handles=0")


if __name__ == "__main__":
    main()
