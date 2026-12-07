"""Production-grade HTTP signed `.lybc` rule puller, zero-compile hot-swap, and auto-rollback demo."""

from __future__ import annotations

import http.server
import json
import socketserver
import sys
import threading
import time
import urllib.request
from pathlib import Path
from typing import Dict

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "sdk" / "python"))

from qi_runtime import QiInvocationError, QiRuntime, live_handle_count  # noqa: E402


class SignedRegistryStore:
    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._envelopes: Dict[str, dict] = {}

    def publish(self, tenant: str, envelope: dict) -> None:
        with self._lock:
            self._envelopes[tenant] = envelope

    def get(self, tenant: str) -> dict | None:
        with self._lock:
            return self._envelopes.get(tenant)


def start_http_registry(store: SignedRegistryStore):
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:  # noqa: N802
            parts = self.path.strip("/").split("/")
            if len(parts) == 2 and parts[0] == "rules":
                env = store.get(parts[1])
                if env is not None:
                    body = json.dumps(env).encode("utf-8")
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                    return
            self.send_response(404)
            self.end_headers()

        def log_message(self, format: str, *args) -> None:  # silence test output
            return

    server = socketserver.TCPServer(("127.0.0.1", 0), Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port


def fetch_envelope(port: int, tenant: str) -> dict:
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/rules/{tenant}", timeout=5) as resp:
        return json.loads(resp.read().decode("utf-8"))


def main() -> None:
    here = Path(__file__).resolve().parent
    acme_v1_src = (here / "tenant_acme_v1.qi").read_text(encoding="utf-8")
    acme_bad_src = (here / "tenant_beta_bad.qi").read_text(encoding="utf-8")

    store = SignedRegistryStore()
    server, port = start_http_registry(store)
    try:
        with QiRuntime() as rt:
            # Offline CI / Build pipeline: precompile to portable `.lybc` artifacts and Ed25519 sign them
            keys = rt.keygen()
            priv, pub = keys["private_pkcs8_hex"], keys["public_key_hex"]

            t0 = time.perf_counter()
            v1_lybc = rt.compile_to_artifact(acme_v1_src, name="tenant_acme_v1.qi", include_std="auto")
            bad_lybc = rt.compile_to_artifact(acme_bad_src, name="tenant_acme_bad.qi", include_std="auto")
            compile_ms = (time.perf_counter() - t0) * 1000.0

            env_v1 = rt.sign_artifact(priv, "acme", "lybc-v1", v1_lybc)
            env_bad = rt.sign_artifact(priv, "acme", "lybc-v2-bad", bad_lybc)
            print(f"[1] Precompiled & Ed25519-signed .lybc artifacts (v1={len(v1_lybc)}B, bad={len(bad_lybc)}B, build={compile_ms:.1f}ms)")

            # Publish healthy v1 artifact to localhost HTTP registry
            store.publish("acme", env_v1)

            with rt.registry() as reg:
                reg.set_auto_rollback(
                    "acme",
                    max_consecutive_failures=2,
                    rollback_on_limit_exceeded=True,
                    rollback_on_source_failure=True,
                )

                # Production gateway pulls signed `.lybc` over HTTP and swaps with ZERO compilation!
                fetched_v1 = fetch_envelope(port, "acme")
                t_swap = time.perf_counter()
                dep1 = reg.deploy_signed_artifact(fetched_v1, pub)
                swap_ms = (time.perf_counter() - t_swap) * 1000.0
                print(f"[2] HTTP pulled & zero-compile deployed {dep1['rule_version']} in {swap_ms:.2f}ms")

                req_cmdb = [{"ticket_id": "CHG-10420", "service": "billing-api", "risk_score": 2, "now_utc": "2026-12-07T03:15:00Z"}]
                ok1 = reg.invoke("acme", "eval_cmdb", req_cmdb, timeout_ms=50, max_instructions=500_000)
                assert ok1["value"]["allow"] is True and ok1["value"]["version"] == "acme-v1"

                # Push defective runaway `.lybc` v2 over HTTP
                store.publish("acme", env_bad)
                fetched_bad = fetch_envelope(port, "acme")
                dep2 = reg.deploy_signed_artifact(fetched_bad, pub)
                print(f"[3] HTTP pulled & deployed defective {dep2['rule_version']} (has_previous={dep2['has_previous']})")

                # Trigger 2 consecutive 2ms timeouts -> automatic rollback kicks in on failure #2!
                auto_rb = None
                for attempt in (1, 2):
                    try:
                        reg.invoke("acme", "eval_cmdb", req_cmdb, timeout_ms=2, max_instructions=50_000)
                        raise AssertionError("expected runaway timeout")
                    except QiInvocationError as err:
                        assert err.outcome == "limit_exceeded"
                        audit = err.payload.get("audit") or {}
                        auto_rb = audit.get("auto_rollback_triggered")
                        print(f"    - attempt #{attempt}: outcome={err.outcome}, auto_rollback_triggered={auto_rb}")
                assert auto_rb == "lybc-v1", f"expected automatic rollback to lybc-v1, got {auto_rb}"

                # Next call AUTOMATICALLY succeeds on restored lybc-v1 with zero operator action!
                recovered = reg.invoke("acme", "eval_cmdb", req_cmdb, timeout_ms=50, max_instructions=500_000)
                assert recovered["rule_version"] == "lybc-v1"
                assert recovered["value"]["allow"] is True
                prom = reg.prometheus_metrics()
                assert 'qi_rule_auto_rollbacks_total{tenant="acme"} 1' in prom
                print(f"[4] Self-healed automatically -> active={recovered['rule_version']} allow={recovered['value']['allow']}")
    finally:
        server.shutdown()
        server.server_close()

    assert live_handle_count() == 0
    print(f"HTTP_SIGNED_LYBC_AUTOROLLBACK_OK live_handles={live_handle_count()}")


if __name__ == "__main__":
    main()
