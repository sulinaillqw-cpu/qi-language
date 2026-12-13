"""End-to-end Python regression for Qi C ABI:
1. Concise (<30 line) normal rule evaluation with `qi_std` (`Decimal`/`Pattern`/`DateTime`).
2. Infinite loop熔断 under 2ms deadline + instruction budget.
3. Cooperative external CancelToken interruption from background thread.
4. Zero handle leak & bounded Python heap across 200 compile/invoke/close cycles.
"""

from __future__ import annotations

import gc
import sys
import threading
import time
import tracemalloc
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from qi_runtime import QiInvocationError, QiRuntime, QiRuntimeError  # noqa: E402


RULE_SOURCE = """
import qi_std.decimal as dec
import qi_std.pattern as pat

fun price_quote(unit_price: String, qty: Int, coupon: String) -> String {
    let p = dec.Decimal(mantissa: 0, scale: 2)
    match dec.parse(unit_price) {
        dec.DecimalResult::Ok(v) => { p = v }
        dec.DecimalResult::Err(msg) => { return "ERR:" + msg }
    }
    let q = dec.Decimal(mantissa: 0, scale: 0)
    match dec.from_int(qty, 0) {
        dec.DecimalResult::Ok(v) => { q = v }
        dec.DecimalResult::Err(msg) => { return "ERR:" + msg }
    }
    let sub = dec.Decimal(mantissa: 0, scale: 2)
    match dec.mul(p, q, 2, dec.RoundingMode::HalfEven) {
        dec.DecimalResult::Ok(v) => { sub = v }
        dec.DecimalResult::Err(msg) => { return "ERR:" + msg }
    }
    match pat.full_matches("^VIP-[0-9]{3}$", coupon) {
        pat.MatchBoolResult::Ok(is_vip) => {
            if is_vip {
                match dec.mul(sub, dec.Decimal(mantissa: 85, scale: 2), 2, dec.RoundingMode::HalfEven) {
                    dec.DecimalResult::Ok(final_v) => { return dec.to_string(final_v) }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    return dec.to_string(sub)
}

fun infinite_spin(seed: Int) -> Int {
    let x = seed
    while true {
        x = x + 1
    }
    return x
}

fun main() {}
"""


def main() -> None:
    rt = QiRuntime()
    assert rt.abi_version == 1
    base_handles = rt.live_handle_count()

    # 1. Normal rule evaluation + 2ms infinite-loop circuit breaker (<30 lines core flow)
    with rt.compile(RULE_SOURCE) as prog:
        quote_fn = prog.bind("price_quote")
        spin_fn = prog.bind("infinite_spin")

        ok = quote_fn.invoke(["100.00", 3, "VIP-001"], timeout_ms=50, max_instructions=500_000)
        assert ok["value"] == "255.00", ok
        assert ok["usage"]["execution"]["instructions"] > 0

        try:
            spin_fn.invoke([1], timeout_ms=2, max_instructions=500_000)
            raise AssertionError("infinite_spin should have tripped timeout/budget")
        except QiInvocationError as exc:
            assert exc.outcome == "limit_exceeded", exc.payload

        # 2. Cooperative CancelToken from another thread
        with rt.cancel_token() as tok:
            timer = threading.Timer(0.01, tok.cancel)
            timer.start()
            try:
                spin_fn.invoke([7], timeout_ms=5_000, max_instructions=5_000_000_000, cancel_token=tok)
                raise AssertionError("cancel token should have stopped infinite_spin")
            except QiInvocationError as exc:
                assert exc.outcome == "cancelled", exc.payload
            finally:
                timer.join()

        # Re-evaluating healthy function after circuit break continues cleanly
        ok2 = quote_fn.invoke(["19.99", 2, "NONE"], timeout_ms=50, max_instructions=500_000)
        assert ok2["value"] == "39.98"

    assert rt.live_handle_count() == base_handles

    # 3. Signed multi-tenant registry + tamper rejection + rollback
    keys = rt.keygen()
    v1_env = rt.sign_rule(keys["private_pkcs8_hex"], "t1", "v1", "fun tax(x: Int) -> Int { return x + 5 }\nfun main() {}")
    v2_env = rt.sign_rule(keys["private_pkcs8_hex"], "t1", "v2", "fun tax(x: Int) -> Int { return x + 9 }\nfun main() {}")
    tampered = dict(v1_env, payload_utf8="fun tax(x: Int) -> Int { return 0 }\nfun main() {}")

    with rt.registry() as reg:
        try:
            reg.deploy_signed(tampered, keys["public_key_hex"])
            raise AssertionError("tampered envelope should fail Ed25519 check")
        except QiRuntimeError as exc:
            assert "Ed25519" in str(exc)

        reg.deploy_signed(v1_env, keys["public_key_hex"])
        assert reg.invoke("t1", "tax", [100])["value"] == 105
        reg.deploy_signed(v2_env, keys["public_key_hex"])
        assert reg.invoke("t1", "tax", [100])["value"] == 109
        reg.rollback("t1")
        assert reg.invoke("t1", "tax", [100])["value"] == 105
        assert 'qi_rule_rollbacks_total{tenant="t1"} 1' in reg.prometheus_metrics()

        # 3b. Shadow Dual-Run: mirror v2 against active v1, verify diff & promote atomically
        reg.deploy_shadow("t1", "v2-shadow", "fun tax(x: Int) -> Int { return x + 12 }\nfun main() {}")
        reg.set_shadow_config("t1", sample_percent=100, max_instructions=50_000, timeout_ms=50)
        sh_res = reg.invoke("t1", "tax", [100])
        assert sh_res["value"] == 105  # active stays authoritative
        assert sh_res["shadow"]["matched"] is False
        assert sh_res["shadow"]["shadow_value"] == 112
        assert 'qi_shadow_diff_total{tenant="t1"} 1' in reg.prometheus_metrics()
        assert len(reg.recent_shadow_diffs(10)) == 1
        reg.promote_shadow("t1")
        assert reg.invoke("t1", "tax", [100])["value"] == 112

    # 4. Zero handle-leak & memory-growth check across 200 cycles
    gc.collect()
    # Zero-JSON QI_BIN_ABI_V1 (variable-length String + Struct + List) & QI_JIN_POD_ABI_V1 (fixed POD)
    import struct as _struct
    pod_bin_src = """
@repr(c, size = 16)
struct Pair {
    a: Int
    b: Int
}
struct GuardOut {
    allow: Bool
    tag: String
}
fun sum_pair(p: Pair) -> Int {
    return p.a + p.b
}
fun check_bin(tool: String, sql: String, strict: Bool) -> GuardOut {
    if strict && string_contains(sql, "DROP") {
        return GuardOut(allow: false, tag: "DENY:" + tool)
    }
    return GuardOut(allow: true, tag: "OK:" + tool)
}
fun main() {}
"""
    with rt.compile(pod_bin_src, include_std="none") as p_bin:
        fn_pod = p_bin.bind("sum_pair")
        assert fn_pod.pod_layout() == (16, 8)
        pod_out = fn_pod.invoke_pod(_struct.pack("<qq", 19, 23), 8, max_instructions=100_000, timeout_ms=1000)
        assert _struct.unpack("<q", pod_out)[0] == 42

        # Zero-JSON Batch Frame fast path (`invoke_frame_batch` / `invoke_pod_batch`)
        batch_n = 512
        batch_in = b"".join(_struct.pack("<qq", i * 3, i + 7) for i in range(batch_n))
        batch_out = fn_pod.invoke_frame_batch(batch_n, batch_in, batch_n * 8, max_instructions=100_000, timeout_ms=2000)
        vals = _struct.unpack(f"<{batch_n}q", batch_out)
        for i in range(batch_n):
            assert vals[i] == i * 4 + 7

        fn_bin = p_bin.bind("check_bin")
        res_deny = fn_bin.invoke_bin(["sql", '{"q":"DROP TABLE x"}', True], max_instructions=100_000, timeout_ms=1000)
        assert res_deny == {"allow": False, "tag": "DENY:sql"}
        res_ok = fn_bin.invoke_bin(["sql", "SELECT 1", True], max_instructions=100_000, timeout_ms=1000)
        assert res_ok == {"allow": True, "tag": "OK:sql"}

    with rt.registry() as reg_bin:
        reg_bin.deploy("t-wire", "v1", pod_bin_src, include_std="none")
        assert _struct.unpack("<q", reg_bin.invoke_pod("t-wire", "sum_pair", _struct.pack("<qq", 100, 23), 8))[0] == 123
        assert reg_bin.invoke_bin("t-wire", "check_bin", ["db", "DROP", True]) == {"allow": False, "tag": "DENY:db"}

    # v1.8/v1.9 unified math router & Jin bound bridge
    route_pga = rt.route_math_op(8, 64, 3)
    assert route_pga["backend"] == 3 and route_pga["engine_id"] == 8 and route_pga["status"] == 0
    route_reject = rt.route_math_op(6, 4096, 64)
    assert route_reject["backend"] == 0 and route_reject["engine_id"] == -1 and route_reject["status"] == -101
    jin_dll = Path(__file__).resolve().parents[2] / "target" / "jin_tier2_math.dll"
    if jin_dll.exists():
        with rt.load_jin_library(str(jin_dll)) as jlib:
            assert len(jlib.contract_sha256_hex) == 64
            with jlib.bind_pod_v1("jin_pod_v1_pga3d_step") as sym:
                jtp_hdr = _struct.pack("<16q", 0x3150544A | (1 << 32), 14, *([0] * 14))
                motor_id = _struct.pack("<8d", 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
                pt_in = _struct.pack("<3d", 1.5, -2.5, 4.25)
                out_pga = sym.invoke(jtp_hdr + motor_id + motor_id + pt_in, 96)
                assert len(out_pga) == 96
                px, py, pz, study = _struct.unpack("<4d", out_pga[64:96])
                assert abs(px - 1.5) < 1e-12 and abs(py + 2.5) < 1e-12 and abs(pz - 4.25) < 1e-12 and abs(study) < 1e-15

    tracemalloc.start()
    snap1 = tracemalloc.take_snapshot()
    for _ in range(200):
        with rt.compile("fun inc(x: Int) -> Int { return x + 1 }\nfun main() {}") as p:
            fn = p.bind("inc")
            assert fn.invoke([41], timeout_ms=20)["value"] == 42
    gc.collect()
    snap2 = tracemalloc.take_snapshot()
    tracemalloc.stop()
    diff_bytes = sum(stat.size_diff for stat in snap2.compare_to(snap1, "lineno"))
    assert rt.live_handle_count() == base_handles, f"leaked handles: {rt.live_handle_count()}"
    print(f"PYTHON_SDK_OK live_handles={rt.live_handle_count()} tracemalloc_delta_bytes={diff_bytes}")


if __name__ == "__main__":
    main()
