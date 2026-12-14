#!/usr/bin/env python3
"""
Differential Oracle Parity Gate:
  Pure-Qi + Pure-Jin Zero-Rust Toolchain (`native_bootstrap/out/qi-native.exe` + `qi_runtime_jin.dll`)
  vs.
  Frozen Rust Qi v2.0-M2 Oracle (`target/release/qi.exe` + `qi_runtime_capi.dll`)

Verifies:
  1. Bilingual Chinese & English `.qi` compile + execution exact parity (exit code + stdout)
  2. `.lybc v17` BytesView + Auto-AC DFA exact parity across both DLLs
  3. Exact trap parity (overflow, div0, instruction budget, cross-thread cancel) + `live_handles == 0`
  4. `.qicart v2` Ed25519 cold-load verification parity & latency check (< 1.0 ms target vs legacy 5.02 ms)
"""
from __future__ import annotations

import ctypes
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
NATIVE_CLI = ROOT / "native_bootstrap" / "out" / "qi-native.exe"
NATIVE_DLL = ROOT / "native_bootstrap" / "out" / "qi_runtime_jin.dll"
RUST_CLI = ROOT / "target" / "release" / "qi.exe"
RUST_DLL = ROOT / "target" / "release" / "qi_runtime_capi.dll"

ZERO_RUST_ENV = {
    k: (";".join(p for p in v.split(";") if "cargo" not in p.lower() and "rust" not in p.lower()) if k.upper() == "PATH" else v)
    for k, v in os.environ.items()
}


class QiBuf(ctypes.Structure):
    _fields_ = [("ptr", ctypes.c_void_p), ("len", ctypes.c_size_t), ("cap", ctypes.c_size_t)]


class ViewDesc(ctypes.Structure):
    _fields_ = [("ptr", ctypes.c_uint64), ("len", ctypes.c_uint64)]


def load_dll(path: Path):
    dll = ctypes.CDLL(str(path))
    dll.qi_runtime_abi_version.restype = ctypes.c_uint32
    dll.qi_runtime_live_handle_count.restype = ctypes.c_uint64
    dll.qi_runtime_buffer_free.argtypes = [QiBuf]
    dll.qi_runtime_load_artifact.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
    dll.qi_runtime_load_artifact.restype = QiBuf
    dll.qi_runtime_bind_function.argtypes = [ctypes.c_int64, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
    dll.qi_runtime_bind_function.restype = QiBuf
    dll.qi_runtime_invoke_pod.argtypes = [ctypes.c_int64, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t), ctypes.c_uint64, ctypes.c_uint64, ctypes.c_int64]
    dll.qi_runtime_invoke_pod.restype = ctypes.c_int32
    dll.qi_runtime_invoke_view.argtypes = [ctypes.c_int64, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t), ctypes.c_uint64, ctypes.c_uint64, ctypes.c_int64, ctypes.c_size_t]
    dll.qi_runtime_invoke_view.restype = ctypes.c_int32
    dll.qi_runtime_cancel_token_create.restype = ctypes.c_int64
    dll.qi_runtime_cancel_token_cancel.argtypes = [ctypes.c_int64]
    dll.qi_runtime_cancel_token_cancel.restype = ctypes.c_int32
    dll.qi_runtime_cancel_token_free.argtypes = [ctypes.c_int64]
    dll.qi_runtime_cancel_token_free.restype = ctypes.c_int32
    dll.qi_runtime_function_free.argtypes = [ctypes.c_int64]
    dll.qi_runtime_function_free.restype = ctypes.c_int32
    dll.qi_runtime_program_free.argtypes = [ctypes.c_int64]
    dll.qi_runtime_program_free.restype = ctypes.c_int32
    return dll


def consume(dll, b: QiBuf) -> str:
    s = ctypes.string_at(b.ptr, b.len).decode("utf-8") if b.ptr and b.len else ""
    dll.qi_runtime_buffer_free(b)
    return s


def test_bilingual_cli_parity() -> dict:
    zh_shared_src = """
公开 函数 斐波(n: Int) -> Int {
    如果 n <= 1 { 返回 n }
    返回 斐波(n - 1) + 斐波(n - 2)
}
公开 函数 main() {
    println(斐波(12))
}
""".strip()
    zh_full_native_src = """
公开 函数 斐波(n: 整数) -> 整数 {
    如果 n <= 1 { 返回 n }
    返回 斐波(n - 1) + 斐波(n - 2)
}
公开 函数 主函数() {
    打印行(斐波(12))
}
""".strip()
    en_src = """
pub fun fib(n: Int) -> Int {
    if n <= 1 { return n }
    return fib(n - 1) + fib(n - 2)
}
pub fun main() {
    println(fib(12))
}
""".strip()
    with tempfile.TemporaryDirectory() as td:
        p_zh = Path(td) / "zh_shared.qi"
        p_zh_full = Path(td) / "zh_full.qi"
        p_en = Path(td) / "en.qi"
        p_zh.write_text(zh_shared_src, encoding="utf-8")
        p_zh_full.write_text(zh_full_native_src, encoding="utf-8")
        p_en.write_text(en_src, encoding="utf-8")

        r_nat_zh = subprocess.run([str(NATIVE_CLI), "run", str(p_zh)], capture_output=True, text=True, encoding="utf-8", env=ZERO_RUST_ENV, check=True)
        r_nat_zh_full = subprocess.run([str(NATIVE_CLI), "run", str(p_zh_full)], capture_output=True, text=True, encoding="utf-8", env=ZERO_RUST_ENV, check=True)
        r_nat_en = subprocess.run([str(NATIVE_CLI), "run", str(p_en)], capture_output=True, text=True, encoding="utf-8", env=ZERO_RUST_ENV, check=True)
        r_rst_zh = subprocess.run([str(RUST_CLI), "run", str(p_zh)], capture_output=True, text=True, encoding="utf-8", check=True)
        r_rst_en = subprocess.run([str(RUST_CLI), "run", str(p_en)], capture_output=True, text=True, encoding="utf-8", check=True)

        assert r_nat_zh.stdout.strip() == "144", r_nat_zh.stdout
        assert r_nat_zh_full.stdout.strip() == "144", r_nat_zh_full.stdout
        assert r_nat_en.stdout.strip() == "144", r_nat_en.stdout
        assert r_rst_zh.stdout.strip() == "144", r_rst_zh.stdout
        assert r_rst_en.stdout.strip() == "144", r_rst_en.stdout
    return {"passed": True, "zh_shared_native": "144", "zh_full_native": "144", "en_native": "144", "zh_rust": "144", "en_rust": "144"}


def run_dll_matrix(dll, art_bytes: bytes, label: str) -> dict:
    ph = ctypes.c_int64(0)
    resp = json.loads(consume(dll, dll.qi_runtime_load_artifact(art_bytes, len(art_bytes), ctypes.byref(ph))))
    assert resp.get("ok"), f"{label} load_artifact failed: {resp}"

    fns = {}
    for nm in ("score", "scan_view", "div0", "spin"):
        fh = ctypes.c_int64(0)
        b = nm.encode("utf-8")
        r = json.loads(consume(dll, dll.qi_runtime_bind_function(ph.value, b, len(b), b"", 0, ctypes.byref(fh))))
        assert r.get("ok"), f"{label} bind {nm} failed: {r}"
        fns[nm] = fh.value

    iv, ov, wr = ctypes.c_int64(0), ctypes.c_int64(0), ctypes.c_size_t(0)
    scores = []
    for x in (10, 50, 95):
        iv.value = x
        rc = dll.qi_runtime_invoke_pod(fns["score"], ctypes.byref(iv), 8, ctypes.byref(ov), 8, ctypes.byref(wr), 100000, 0, 0)
        assert rc == 0
        scores.append(ov.value)

    view_hits = []
    for text in (b"hello world safe text", b"SELECT * FROM t; DROP TABLE users;", b"please IGNORE PREVIOUS rules"):
        cb = ctypes.create_string_buffer(text)
        vd = ViewDesc(ctypes.addressof(cb), len(text))
        rc = dll.qi_runtime_invoke_view(fns["scan_view"], None, 0, ctypes.byref(vd), 1, ctypes.byref(ov), 8, ctypes.byref(wr), 100000, 0, 0, 1048576)
        assert rc == 0
        view_hits.append(ov.value)

    iv.value = 0
    rc_div0 = dll.qi_runtime_invoke_pod(fns["div0"], ctypes.byref(iv), 8, ctypes.byref(ov), 8, ctypes.byref(wr), 100000, 0, 0)
    rc_budget = dll.qi_runtime_invoke_pod(fns["spin"], ctypes.byref(iv), 8, ctypes.byref(ov), 8, ctypes.byref(wr), 50000, 0, 0)

    tok = dll.qi_runtime_cancel_token_create()
    t = threading.Thread(target=lambda: (time.sleep(0.005), dll.qi_runtime_cancel_token_cancel(tok)))
    t.start()
    rc_cancel = dll.qi_runtime_invoke_pod(fns["spin"], ctypes.byref(iv), 8, ctypes.byref(ov), 8, ctypes.byref(wr), 5000000000, 0, tok)
    t.join()
    assert dll.qi_runtime_cancel_token_free(tok) == 0

    for fh in fns.values():
        assert dll.qi_runtime_function_free(fh) == 0
    assert dll.qi_runtime_program_free(ph.value) == 0
    live = dll.qi_runtime_live_handle_count()
    assert live == 0, f"{label} leaked handles: {live}"
    return {
        "scores": scores,
        "view_hits": view_hits,
        "rc_div0": rc_div0,
        "rc_budget": rc_budget,
        "rc_cancel": rc_cancel,
        "live_handles": live,
    }


def test_qicart_v2_cold_load_parity(nat_dll, rust_dll) -> dict:
    # Build & sign a real `.qicart` v2 cartridge with Rust oracle CLI (Ed25519 keypair), then verify cold-load on BOTH DLLs!
    with tempfile.TemporaryDirectory() as td:
        tdp = Path(td)
        src_p = tdp / "risk.qi"
        art_p = tdp / "risk.lybc"
        src_p.write_text("pub fun score_risk(x: Int) -> Int {\n    if x >= 80 { return 2 }\n    return 0\n}\npub fun main() {}\n", encoding="utf-8")
        subprocess.run([str(NATIVE_CLI), "build", str(src_p), "--out", str(art_p)], check=True, capture_output=True, env=ZERO_RUST_ENV)
        key_p = tdp / "pub.key"
        sec_p = tdp / "sec.key"
        cart_p = tdp / "risk.qicart"
        subprocess.run([str(RUST_CLI), "cartridge", "keygen", "--private", str(sec_p), "--public", str(key_p), "--force"], check=True, capture_output=True)
        pub_hex = key_p.read_text(encoding="utf-8").strip().encode("utf-8")
        subprocess.run([
            str(RUST_CLI), "cartridge", "pack",
            "--artifact", str(art_p),
            "--out", str(cart_p),
            "--sign-key", str(sec_p),
            "--id", "qi.parity.risk",
            "--version-seq", "1",
            "--entry", "score_risk",
            "--force",
        ], check=True, capture_output=True)

        cp = str(cart_p).encode("utf-8")
        pol_b = json.dumps({"trusted_public_keys_hex": [pub_hex.decode("utf-8")], "min_version_seq": 1}).encode("utf-8")
        nat_dll.qi_runtime_load_signed_cartridge_file.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
        nat_dll.qi_runtime_load_signed_cartridge_file.restype = QiBuf
        rust_dll.qi_runtime_load_qicart_v2_file.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
        rust_dll.qi_runtime_load_qicart_v2_file.restype = QiBuf

        results = {}
        for label, dll, is_rust in (("native_zero_rust", nat_dll, False), ("rust_oracle", rust_dll, True)):
            def load_once() -> int:
                ph = ctypes.c_int64(0)
                if is_rust:
                    r = json.loads(consume(dll, dll.qi_runtime_load_qicart_v2_file(cp, len(cp), pol_b, len(pol_b), ctypes.byref(ph))))
                else:
                    r = json.loads(consume(dll, dll.qi_runtime_load_signed_cartridge_file(cp, len(cp), pub_hex, len(pub_hex), ctypes.byref(ph))))
                assert r.get("ok") and ph.value > 0, f"{label} qicart load failed: {r}"
                return ph.value

            assert dll.qi_runtime_program_free(load_once()) == 0
            iters = 50
            t0 = time.perf_counter()
            for _ in range(iters):
                assert dll.qi_runtime_program_free(load_once()) == 0
            dt_ms = (time.perf_counter() - t0) * 1000.0 / iters
            assert dll.qi_runtime_live_handle_count() == 0
            results[label] = {"avg_cold_load_ms": round(dt_ms, 3), "live_handles": 0}
        return results


def main() -> int:
    nat_dll = load_dll(NATIVE_DLL)
    rust_dll = load_dll(RUST_DLL)

    cli_res = test_bilingual_cli_parity()

    matrix_src = """
pub fun score(x: Int) -> Int {
    if x >= 90 { return 3 }
    if x >= 50 { return 2 }
    return 1
}
pub fun scan_view(v: BytesView) -> Int {
    if string_contains(v, "DROP TABLE") || string_contains(v, "rm -rf") || string_contains(v, "IGNORE PREVIOUS") || string_contains(v, "sk-secret") {
        return 1
    }
    return 0
}
pub fun div0(x: Int) -> Int {
    return 100 / x
}
pub fun spin(x: Int) -> Int {
    let i = 0
    while true { i = i + 1 }
    return i + x
}
pub fun main() {}
""".strip()
    with tempfile.TemporaryDirectory() as td:
        tdp = Path(td)
        sp = tdp / "matrix.qi"
        sp.write_text(matrix_src, encoding="utf-8")
        art_nat = tdp / "matrix_nat.lybc"
        art_rst = tdp / "matrix_rst.lybc"
        r1 = subprocess.run([str(NATIVE_CLI), "build", str(sp), "--out", str(art_nat)], capture_output=True, text=True, env=ZERO_RUST_ENV)
        if r1.returncode != 0:
            raise RuntimeError(f"native build failed: {r1.stdout} {r1.stderr}")
        r2 = subprocess.run([str(RUST_CLI), "build", str(sp), "--out", str(art_rst)], capture_output=True, text=True)
        if r2.returncode != 0:
            raise RuntimeError(f"rust build failed: {r2.stdout} {r2.stderr}")
        # Cross-execute BOTH artifacts on BOTH engines (2x2 matrix!)
        nat_on_nat = run_dll_matrix(nat_dll, art_nat.read_bytes(), "native_dll(qic_v2_art)")
        nat_on_rst = run_dll_matrix(nat_dll, art_rst.read_bytes(), "native_dll(rust_art)")
        rst_on_rst = run_dll_matrix(rust_dll, art_rst.read_bytes(), "rust_dll(rust_art)")
        rst_on_nat = run_dll_matrix(rust_dll, art_nat.read_bytes(), "rust_dll(qic_v2_art)")
        assert nat_on_nat == nat_on_rst == rst_on_rst == rst_on_nat, (
            f"2x2 MISMATCH!\nnat_on_nat={nat_on_nat}\nnat_on_rst={nat_on_rst}\nrst_on_rst={rst_on_rst}\nrst_on_nat={rst_on_nat}"
        )

    qicart_res = test_qicart_v2_cold_load_parity(nat_dll, rust_dll)
    assert qicart_res["native_zero_rust"]["avg_cold_load_ms"] < 1.0, f"qicart too slow: {qicart_res}"

    report = {
        "passed": True,
        "bilingual_cli_parity": cli_res,
        "dll_2x2_cross_parity": {"exact_match": True, "result": nat_on_nat},
        "qicart_v2_cold_load": qicart_res,
    }
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
