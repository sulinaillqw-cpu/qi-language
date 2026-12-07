"""10,000-record `qi replay` benchmark + multi-threaded C ABI soak & memory-stability harness."""

from __future__ import annotations

import concurrent.futures
import ctypes
import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import List

REPO_ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO_ROOT / "sdk" / "python"))

from qi_runtime import QiInvocationError, QiRuntime, live_handle_count  # noqa: E402


class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
    _fields_ = [
        ("cb", ctypes.c_uint32),
        ("PageFaultCount", ctypes.c_uint32),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
    ]


def get_rss_mib() -> float:
    if sys.platform == "win32":
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        psapi = ctypes.WinDLL("psapi", use_last_error=True)
        kernel32.GetCurrentProcess.restype = ctypes.c_void_p
        psapi.GetProcessMemoryInfo.argtypes = [
            ctypes.c_void_p,
            ctypes.POINTER(PROCESS_MEMORY_COUNTERS),
            ctypes.c_uint32,
        ]
        psapi.GetProcessMemoryInfo.restype = ctypes.c_int
        pmc = PROCESS_MEMORY_COUNTERS()
        pmc.cb = ctypes.sizeof(pmc)
        proc = kernel32.GetCurrentProcess()
        if psapi.GetProcessMemoryInfo(proc, ctypes.byref(pmc), pmc.cb):
            return pmc.WorkingSetSize / (1024.0 * 1024.0)
    return -1.0


def percentile(sorted_vals: List[float], pct: float) -> float:
    if not sorted_vals:
        return 0.0
    idx = min(len(sorted_vals) - 1, int(round((len(sorted_vals) - 1) * pct / 100.0)))
    return sorted_vals[idx]


def run_10k_replay_benchmark() -> dict:
    qi_bin = REPO_ROOT / "target" / "release" / ("qi.exe" if sys.platform == "win32" else "qi")
    rule_path = REPO_ROOT / "examples" / "python_crm_cmdb_gateway" / "tenant_acme_v1.qi"
    golden_path = REPO_ROOT / "examples" / "python_crm_cmdb_gateway" / "golden_crm_quotes.jsonl"
    base_rows = [json.loads(line) for line in golden_path.read_text(encoding="utf-8").splitlines() if line.strip()]

    with tempfile.TemporaryDirectory(prefix="qi-bench-10k-") as tmp:
        dataset_10k = Path(tmp) / "quotes_10k.jsonl"
        with dataset_10k.open("w", encoding="utf-8") as fh:
            for i in range(10_000):
                row = dict(base_rows[i % len(base_rows)])
                row["id"] = f"rec-{i:05d}"
                fh.write(json.dumps(row) + "\n")

        t0 = time.perf_counter()
        proc = subprocess.run(
            [str(qi_bin), "replay", "--source", str(rule_path), "--dataset", str(dataset_10k), "--json"],
            capture_output=True,
            text=True,
            check=False,
        )
        wall_s = time.perf_counter() - t0
        if proc.returncode != 0:
            raise RuntimeError(f"10k replay failed (exit {proc.returncode}): {proc.stderr[:400]}")
        report = json.loads(proc.stdout)
        summary = report["summary"]
        assert summary["total"] == 10_000
        assert summary["matched"] == 10_000
        assert summary["changed"] == 0
        assert summary["errors"] == 0
        summary["wall_seconds"] = round(wall_s, 3)
        summary["throughput_rps"] = round(10_000.0 / wall_s, 1)
        return summary


def run_multithread_soak() -> dict:
    gw_dir = REPO_ROOT / "examples" / "python_crm_cmdb_gateway"
    acme_v1_src = (gw_dir / "tenant_acme_v1.qi").read_text(encoding="utf-8")
    acme_v2_src = (gw_dir / "tenant_acme_v2.qi").read_text(encoding="utf-8")
    beta_src = (gw_dir / "tenant_beta_bad.qi").read_text(encoding="utf-8")

    quote_args = [{
        "customer_tier": "VIP",
        "unit_price": "19.99",
        "quantity": 3,
        "coupon_code": "ACME-2026",
        "now_utc": "2026-12-07T02:00:00Z",
        "promo_expires_utc": "2026-12-31T23:59:59Z",
    }]
    bad_cmdb_args = [{
        "ticket_id": "CHG-10001",
        "service": "beta-web",
        "risk_score": 1,
        "now_utc": "2026-12-07T02:00:00Z",
    }]

    with QiRuntime() as rt:
        keys = rt.keygen()
        priv, pub = keys["private_pkcs8_hex"], keys["public_key_hex"]
        art_v1 = rt.compile_to_artifact(acme_v1_src, name="acme_v1.qi", include_std="auto")
        art_v2 = rt.compile_to_artifact(acme_v2_src, name="acme_v2.qi", include_std="auto")
        art_beta = rt.compile_to_artifact(beta_src, name="beta.qi", include_std="auto")

        env_v1 = rt.sign_artifact(priv, "acme", "acme-v1", art_v1)
        env_v2 = rt.sign_artifact(priv, "acme", "acme-v2", art_v2)

        with rt.registry() as reg:
            reg.deploy_signed_artifact(env_v1, pub)
            reg.deploy_artifact("beta", "beta-v1", art_beta)

            # Warmup (2,000 invocations) so allocator slabs stabilize
            for _ in range(2_000):
                r = reg.invoke("acme", "eval_quote", quote_args, timeout_ms=500)
                assert r["value"]["final_total"] == "47.98"

            rss_after_warmup_mib = get_rss_mib()

            workers = 8
            calls_per_worker = 2_500  # 20,000 total healthy calls
            hot_swap_count = 40
            bad_loop_count = 60

            def healthy_worker() -> List[float]:
                lat_us: List[float] = []
                for _ in range(calls_per_worker):
                    t0 = time.perf_counter()
                    r = reg.invoke("acme", "eval_quote", quote_args, timeout_ms=500)
                    dt_us = (time.perf_counter() - t0) * 1_000_000.0
                    tot = r["value"]["final_total"]
                    assert tot in ("47.98", "44.98"), f"unexpected total {tot}"
                    lat_us.append(dt_us)
                return lat_us

            def hotswap_and_fault_worker() -> int:
                tripped = 0
                for i in range(hot_swap_count):
                    env = env_v2 if (i % 2 == 0) else env_v1
                    reg.deploy_signed_artifact(env, pub)
                    if i < bad_loop_count:
                        try:
                            reg.invoke("beta", "eval_cmdb", bad_cmdb_args, timeout_ms=50, max_instructions=50_000)
                        except QiInvocationError as err:
                            assert err.outcome == "limit_exceeded"
                            tripped += 1
                for _ in range(bad_loop_count - hot_swap_count):
                    try:
                        reg.invoke("beta", "eval_cmdb", bad_cmdb_args, timeout_ms=50, max_instructions=50_000)
                    except QiInvocationError as err:
                        assert err.outcome == "limit_exceeded"
                        tripped += 1
                return tripped

            def run_wave() -> tuple[List[float], int, float]:
                t_start = time.perf_counter()
                with concurrent.futures.ThreadPoolExecutor(max_workers=workers + 1) as pool:
                    futs = [pool.submit(healthy_worker) for _ in range(workers)]
                    fault_fut = pool.submit(hotswap_and_fault_worker)
                    wave_lat: List[float] = []
                    for f in futs:
                        wave_lat.extend(f.result())
                    tripped_cnt = fault_fut.result()
                return wave_lat, tripped_cnt, time.perf_counter() - t_start

            # Wave 1 initializes thread pool & fills the bounded 4,096-entry audit ring buffer.
            w1_lat, w1_tripped, w1_wall = run_wave()
            rss_after_wave1_mib = get_rss_mib()

            # Wave 2 measures true steady-state RSS delta across another 20,000 calls + 40 hot-swaps + 60 circuit-breaks.
            w2_lat, w2_tripped, w2_wall = run_wave()
            rss_after_wave2_mib = get_rss_mib()

            all_latencies = sorted(w1_lat + w2_lat)
            wall_s = w1_wall + w2_wall
            tripped = w1_tripped + w2_tripped

    live = live_handle_count()
    assert live == 0, f"handle leak: {live}"
    return {
        "healthy_calls": len(all_latencies),
        "concurrent_workers": workers,
        "signed_lybc_hot_swaps": hot_swap_count * 2,
        "noisy_neighbor_circuit_breaks": tripped,
        "wall_seconds": round(wall_s, 3),
        "throughput_rps": round(len(all_latencies) / wall_s, 1),
        "latency_us_p50": round(percentile(all_latencies, 50.0), 1),
        "latency_us_p95": round(percentile(all_latencies, 95.0), 1),
        "latency_us_p99": round(percentile(all_latencies, 99.0), 1),
        "latency_us_max": round(all_latencies[-1], 1),
        "rss_after_warmup_mib": round(rss_after_warmup_mib, 2),
        "rss_after_wave1_mib": round(rss_after_wave1_mib, 2),
        "rss_after_wave2_mib": round(rss_after_wave2_mib, 2),
        "rss_steady_state_delta_mib": round(rss_after_wave2_mib - rss_after_wave1_mib, 2),
        "live_handles": live,
    }


def main() -> None:
    print("Running 10,000-record `qi replay` benchmark...")
    replay_stats = run_10k_replay_benchmark()
    print("REPLAY_10K:", json.dumps(replay_stats))

    print("Running 20,000-call multi-threaded C ABI soak + signed .lybc hot-swap + fault isolation benchmark...")
    soak_stats = run_multithread_soak()
    print("SOAK_20K:", json.dumps(soak_stats))
    print("BENCHMARK_10K_SOAK_OK")


if __name__ == "__main__":
    main()
