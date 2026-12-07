"""Sample B-py: Multi-Tenant CRM Quote Pricing & CMDB Change Gate Service."""

from __future__ import annotations

import concurrent.futures
import json
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "sdk" / "python"))

from qi_runtime import QiInvocationError, QiRuntime, live_handle_count  # noqa: E402


def main() -> None:
    here = Path(__file__).resolve().parent
    acme_v1 = (here / "tenant_acme_v1.qi").read_text(encoding="utf-8")
    acme_v2 = (here / "tenant_acme_v2.qi").read_text(encoding="utf-8")
    beta_src = (here / "tenant_beta_bad.qi").read_text(encoding="utf-8")

    golden_rows = [
        json.loads(line)
        for line in (here / "golden_crm_quotes.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]

    with QiRuntime() as rt:
        keys = rt.keygen()
        priv, pub = keys["private_pkcs8_hex"], keys["public_key_hex"]
        env_acme_v1 = rt.sign_rule(priv, "acme", "acme-v1", acme_v1)
        env_acme_v2 = rt.sign_rule(priv, "acme", "acme-v2", acme_v2)

        with rt.registry() as reg:
            d1 = reg.deploy_signed(env_acme_v1, pub, include_std="auto")
            d_beta = reg.deploy("beta", "beta-v1", beta_src, include_std="auto")
            print(f"[1] Deployed tenants: acme={d1['rule_version']} beta={d_beta['rule_version']}")

            # Verify golden dataset against ACME v1
            for row in golden_rows:
                res = reg.invoke("acme", row["function"], row["args"], timeout_ms=50, max_instructions=500_000)
                assert res["value"] == row["expected"], f"mismatch on {row['id']}: {res['value']} != {row['expected']}"
            print(f"[2] All {len(golden_rows)} golden CRM/CMDB cases matched ACME v1 cleanly")

            # Concurrent workload across tenant ACME and noisy-neighbor tenant Beta + mid-flight hot-swap to ACME v2
            def worker_acme(idx: int) -> str:
                req = {
                    "customer_tier": "VIP",
                    "unit_price": "19.99",
                    "quantity": 3,
                    "coupon_code": "",
                    "now_utc": "2026-12-07T02:00:00Z",
                    "promo_expires_utc": "2026-12-31T23:59:59Z",
                }
                out = reg.invoke("acme", "eval_quote", [req], timeout_ms=50, max_instructions=500_000)
                return f"{out['value']['version']}:{out['value']['final_total']}"

            def worker_beta_bad() -> str:
                try:
                    reg.invoke(
                        "beta",
                        "eval_cmdb",
                        [{"ticket_id": "CHG-10001", "service": "beta-web", "risk_score": 1, "now_utc": "2026-12-07T02:00:00Z"}],
                        timeout_ms=2,
                        max_instructions=200_000,
                    )
                    return "unexpected_ok"
                except QiInvocationError as err:
                    return f"isolated:{err.outcome}"

            with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
                futures_v1 = [pool.submit(worker_acme, i) for i in range(12)]
                bad_future = pool.submit(worker_beta_bad)
                # Hot-swap ACME to v2 concurrently while Beta's buggy CMDB rule hits 2ms budget cap
                dep_v2 = reg.deploy_signed(env_acme_v2, pub, include_std="auto")
                futures_v2 = [pool.submit(worker_acme, i) for i in range(12)]

                res_v1_or_v2 = [f.result() for f in futures_v1]
                beta_status = bad_future.result()
                res_v2 = [f.result() for f in futures_v2]

            assert all(x in ("acme-v1:50.97", "acme-v2:47.98") for x in res_v1_or_v2), f"unexpected mixed drain: {res_v1_or_v2}"
            assert all(x == "acme-v2:47.98" for x in res_v2), f"expected acme-v2 after swap: {res_v2}"
            assert beta_status == "isolated:limit_exceeded", f"expected beta isolated, got {beta_status}"
            print(f"[3] Concurrent swap to {dep_v2['rule_version']} succeeded; noisy tenant beta={beta_status}")

            # Verify Tenant Beta normal quote rule STILL succeeds despite eval_cmdb runaway
            beta_quote = reg.invoke(
                "beta",
                "eval_quote",
                [{"customer_tier": "STD", "unit_price": "10.00", "quantity": 4, "coupon_code": "", "now_utc": "2026-12-07T02:00:00Z", "promo_expires_utc": "2026-12-31T23:59:59Z"}],
                timeout_ms=50,
            )["value"]
            assert beta_quote["final_total"] == "38.00"
            print(f"[4] Tenant Beta valid eval_quote unaffected: {beta_quote}")

            # Roll back ACME to v1 and confirm v1 pricing restored
            rb = reg.rollback("acme")
            assert rb["rule_version"] == "acme-v1"
            after_rb = worker_acme(0)
            assert after_rb == "acme-v1:50.97", after_rb
            print(f"[5] Rolled back ACME -> {rb['rule_version']}: quote={after_rb}")

            prom = reg.prometheus_metrics()
            audits = reg.recent_audits(limit=5)
            print(f"[6] Prometheus lines={len(prom.splitlines())}, sample audits={len(audits)}")

    assert live_handle_count() == 0, f"handle leak detected: {live_handle_count()}"
    print(f"SAMPLE_B_GATEWAY_OK live_handles={live_handle_count()}")


if __name__ == "__main__":
    main()
