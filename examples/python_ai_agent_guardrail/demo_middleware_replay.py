"""End-to-end QiToolGuard middleware demo: OpenAI/MCP adapters -> JSONL audit -> `qi replay` regression loop."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "sdk" / "python"))

from qi_runtime import QiRuntime, QiToolGuard, ToolBlockedError, live_handle_count  # noqa: E402


def main() -> None:
    here = Path(__file__).resolve().parent
    v1_path = here / "policy_v1.qi"
    v2_path = here / "policy_v2.qi"
    bad_path = here / "policy_bad_loop.qi"
    qi_bin = REPO_ROOT / "target" / "release" / ("qi.exe" if sys.platform == "win32" else "qi")

    with tempfile.TemporaryDirectory(prefix="qi-guardrail-audit-") as tmp:
        audit_jsonl = Path(tmp) / "prod_agent_audit.jsonl"

        with QiRuntime() as rt:
            keys = rt.keygen()
            priv, pub = keys["private_pkcs8_hex"], keys["public_key_hex"]
            v1_lybc = rt.compile_to_artifact(v1_path.read_text(encoding="utf-8"), name="policy_v1.qi")
            env_v1 = rt.sign_artifact(priv, "agent-prod", "guardrail-v1", v1_lybc)

            with QiToolGuard(
                rt,
                tenant_id="agent-prod",
                audit_jsonl_path=audit_jsonl,
                clock_fn=lambda: "2026-12-07T02:30:00Z",
            ) as guard:
                guard.load_signed_artifact(env_v1, pub)
                guard.enable_auto_rollback(max_consecutive_failures=2)

                executed_sql = []

                @guard.protect("run_sql")
                def run_sql_tool(query: str) -> str:
                    executed_sql.append(query)
                    return f"rows_for({query})"

                # 1. Decorator-protected Python tool: safe SELECT allowed, DROP TABLE blocked before handler executes!
                out = run_sql_tool(query="SELECT * FROM invoices LIMIT 5")
                assert out.startswith("rows_for(")
                blocked_drop = False
                try:
                    run_sql_tool(query="DROP TABLE invoices")
                except ToolBlockedError as err:
                    blocked_drop = err.decision["rule_id"] == "SQL-001"
                assert blocked_drop and len(executed_sql) == 1

                # 2. OpenAI tool_call adapter: $2500 spend allowed under v1
                openai_call = {
                    "id": "call_openai_spend_2500",
                    "type": "function",
                    "function": {
                        "name": "approve_spend",
                        "arguments": json.dumps({
                            "amount_usd": "1250.00",
                            "quantity": 2,
                            "now_utc": "2026-12-07T02:30:00Z",
                            "expires_utc": "2026-12-08T00:00:00Z",
                        }),
                    },
                }
                dec_spend = guard.check_openai_tool_call(openai_call)
                assert dec_spend["allow"] is True and dec_spend["computed_total_usd"] == "2500.00"

                # 3. MCP tools/call adapter: confidential email with API key blocked
                blocked_dlp = False
                try:
                    guard.check_mcp_call(
                        "send_email",
                        {
                            "target": "leak@external.io",
                            "body": "secret=sk-AbCdEf1234567890",
                            "classification": "confidential",
                        },
                        case_id="mcp_dlp_001",
                    )
                except ToolBlockedError as err:
                    blocked_dlp = err.decision["rule_id"] == "DLP-001"
                assert blocked_dlp

                print(f"[1] Middleware gated 4 tool calls; wrote audit trail to {audit_jsonl.name}")

                # 4. Fail-closed verification if a buggy runaway rule is deployed
                bad_lybc = rt.compile_to_artifact(bad_path.read_text(encoding="utf-8"), name="bad.qi", include_std="none")
                guard.registry.deploy_artifact("agent-prod", "bad-loop", bad_lybc)
                guard.timeout_ms = 2
                guard.max_instructions = 50_000
                fail_closed_hit = False
                try:
                    guard.check_mcp_call("run_sql", {"query": "SELECT 1"}, case_id="fail_closed_probe")
                except ToolBlockedError as err:
                    fail_closed_hit = err.decision["rule_id"] == "GUARDRAIL-LIMIT_EXCEEDED"
                assert fail_closed_hit
                print("[2] Fail-closed verified on runaway rule (blocked tool execution instead of failing open)")

        # Filter the 4 clean v1 audit records for replay against v1 vs v2
        lines = [json.loads(l) for l in audit_jsonl.read_text(encoding="utf-8").splitlines() if l.strip()]
        v1_audit = Path(tmp) / "v1_golden_from_prod.jsonl"
        v1_audit.write_text(
            "\n".join(json.dumps(r) for r in lines if r["expected_outcome"] == "ok") + "\n",
            encoding="utf-8",
        )

        # 5. Replay production audit trail against policy_v1.qi -> 0 regressions (exit 0)
        p1 = subprocess.run(
            [str(qi_bin), "replay", "--source", str(v1_path), "--dataset", str(v1_audit), "--json"],
            capture_output=True,
            text=True,
            check=False,
        )
        assert p1.returncode == 0, f"v1 replay failed: {p1.stderr}"
        r1 = json.loads(p1.stdout)
        assert r1["summary"]["matched"] == 4 and r1["summary"]["changed"] == 0
        print(f"[3] Production audit replayed against policy_v1.qi: {r1['summary']['matched']}/4 matched (exit=0)")

        # 6. Replay exact same production audit trail against proposed policy_v2.qi -> catches both tightened rules!
        p2 = subprocess.run(
            [str(qi_bin), "replay", "--source", str(v2_path), "--dataset", str(v1_audit), "--json"],
            capture_output=True,
            text=True,
            check=False,
        )
        assert p2.returncode == 1, "expected policy_v2.qi to report decision changes against v1 audit"
        r2 = json.loads(p2.stderr)
        flipped = [
            (c["id"], c["expected"]["allow"], c["actual"]["allow"], c["actual"]["rule_id"])
            for c in r2["cases"]
            if c["expected"]["allow"] != c["actual"]["allow"]
        ]
        assert len(flipped) == 2, f"expected 2 flipped allow->deny decisions (SELECT * and $2500 spend), got {flipped}"
        print(f"[4] Policy v2 pre-rollout impact analysis via `qi replay`: {len(flipped)} decision flips detected -> {flipped}")

    assert live_handle_count() == 0
    print(f"GUARDRAIL_MIDDLEWARE_REPLAY_OK live_handles={live_handle_count()}")


if __name__ == "__main__":
    main()
