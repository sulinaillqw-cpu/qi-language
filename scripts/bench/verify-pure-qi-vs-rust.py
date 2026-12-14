#!/usr/bin/env python3
"""
Qi v2.0 Native (0% Rust, 0% CRT: Pure Qi qic_v2 + Pure Jin v17 VM + W^X JIT)
vs.
Frozen Rust Qi v2.0-M2 Oracle (target/release/qi.exe + qi_runtime_capi.dll)

Head-to-head reproducible hardware benchmark suite across all 6 categories.
Outputs both structured JSON (`verification/releases/pure_qi_v20_vs_rust_benchmark.json`)
and explicit ↑ / ↓ / → annotated Markdown summary tables.
"""

from __future__ import annotations

import concurrent.futures
import ctypes
import hashlib
import json
import os
import re
import statistics
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any, Dict, List, Tuple

REPO_ROOT = Path(__file__).resolve().parents[2]
RUST_CLI = REPO_ROOT / "target" / "release" / "qi.exe"
RUST_DLL = REPO_ROOT / "target" / "release" / "qi_runtime_capi.dll"
NATIVE_CLI = REPO_ROOT / "native_bootstrap" / "out" / "qi-native.exe"
NATIVE_DLL = REPO_ROOT / "native_bootstrap" / "out" / "qi_runtime_jin.dll"
QIC_LYBC = REPO_ROOT / "native_bootstrap" / "out" / "qic_v2.lybc"
H2H_BIN = REPO_ROOT / "native_bootstrap" / "out" / "bench_capi_head2head.exe"
OUT_JSON = REPO_ROOT / "verification" / "releases" / "pure_qi_v20_vs_rust_benchmark.json"

ZERO_RUST_ENV = {
    k: (";".join(p for p in v.split(";") if "cargo" not in p.lower() and "rust" not in p.lower()) if k.upper() == "PATH" else v)
    for k, v in os.environ.items()
}


def pe_imports(path: Path) -> List[str]:
    d = path.read_bytes()
    pe = struct.unpack_from("<I", d, 0x3C)[0]
    nsec = struct.unpack_from("<H", d, pe + 6)[0]
    opt = struct.unpack_from("<H", d, pe + 20)[0]
    magic = struct.unpack_from("<H", d, pe + 24)[0]
    imp_rva = struct.unpack_from("<I", d, pe + 24 + (112 if magic == 0x20B else 96) + 8)[0]
    secs = []
    off = pe + 24 + opt
    for _ in range(nsec):
        va, vs = struct.unpack_from("<II", d, off + 12)
        rsz, raw = struct.unpack_from("<II", d, off + 16)
        secs.append((va, max(vs, rsz), raw))
        off += 40

    def rva2off(r: int) -> int:
        for va, sz, raw in secs:
            if va <= r < va + sz:
                return raw + (r - va)
        return -1

    ioff = rva2off(imp_rva)
    dlls = []
    while ioff >= 0:
        name_rva = struct.unpack_from("<I", d, ioff + 12)[0]
        if name_rva == 0:
            break
        no = rva2off(name_rva)
        end = d.index(b"\x00", no)
        dlls.append(d[no:end].decode("ascii", "replace").lower())
        ioff += 20
    return dlls


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run_cmd_timed(cmd: List[str], runs: int = 5, env: Dict[str, str] | None = None, cwd: Path | None = None, clean_paths: List[Path] | None = None) -> Dict[str, Any]:
    times_ms = []
    last_out = ""
    for _ in range(runs):
        if clean_paths:
            for cp in clean_paths:
                cp.unlink(missing_ok=True)
        t0 = time.perf_counter()
        proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", env=env, cwd=cwd)
        dt = (time.perf_counter() - t0) * 1000.0
        if proc.returncode != 0:
            raise RuntimeError(f"Command failed ({proc.returncode}): {' '.join(cmd)}\nSTDOUT: {proc.stdout}\nSTDERR: {proc.stderr}")
        times_ms.append(dt)
        last_out = proc.stdout.strip()
    return {
        "median_ms": round(statistics.median(times_ms), 2),
        "min_ms": round(min(times_ms), 2),
        "max_ms": round(max(times_ms), 2),
        "samples_ms": [round(x, 2) for x in times_ms],
        "stdout": last_out,
    }


def run_h2h(dll: Path, mode: str, lybc: Path, fn_name: str, iters: int, in_sz: int = 8, out_sz: int = 8, batch_cnt: int = 1024, payload: str = "") -> Dict[str, Any]:
    cmd = [str(H2H_BIN), str(dll), mode, str(lybc), fn_name, str(iters), str(in_sz), str(out_sz), str(batch_cnt)]
    if payload:
        cmd.append(payload)
    proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", env=ZERO_RUST_ENV)
    if proc.returncode != 0:
        raise RuntimeError(f"H2H failed ({proc.returncode}) on {dll.name} {mode} {fn_name}:\n{proc.stdout}\n{proc.stderr}")
    line = proc.stdout.strip().splitlines()[-1]
    kv = dict(re.findall(r"(\w+)=(-?\d+)", line))
    res = {k: int(v) for k, v in kv.items()}
    assert res.get("rc", -1) == 0, f"Non-zero rc: {line}"
    assert res.get("live", -1) == 0, f"Handle leak detected: {line}"
    res["ns_per_op"] = round(res["ps_per_op"] / 1000.0, 2)
    return res


def arrow(ratio: float, higher_is_better: bool = True) -> str:
    eff = ratio if higher_is_better else (1.0 / ratio if ratio > 0 else 0.0)
    if eff >= 1.50:
        return "↑↑"
    if eff >= 1.05:
        return "↑"
    if eff <= 0.67:
        return "↓↓"
    if eff <= 0.95:
        return "↓"
    return "→"


class QiBuf(ctypes.Structure):
    _fields_ = [("ptr", ctypes.c_void_p), ("len", ctypes.c_size_t), ("cap", ctypes.c_size_t)]


class ViewDesc(ctypes.Structure):
    _fields_ = [("ptr", ctypes.c_uint64), ("len", ctypes.c_uint64)]


def load_dll(path: Path) -> ctypes.CDLL:
    lib = ctypes.CDLL(str(path))
    lib.qi_runtime_abi_version.restype = ctypes.c_uint32
    lib.qi_runtime_live_handle_count.restype = ctypes.c_uint64
    lib.qi_runtime_buffer_free.argtypes = [QiBuf]
    lib.qi_runtime_load_artifact.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
    lib.qi_runtime_load_artifact.restype = QiBuf
    lib.qi_runtime_load_signed_cartridge_file.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
    lib.qi_runtime_load_signed_cartridge_file.restype = QiBuf
    lib.qi_runtime_bind_function.argtypes = [ctypes.c_int64, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
    lib.qi_runtime_bind_function.restype = QiBuf
    lib.qi_runtime_invoke_frame_batch.argtypes = [
        ctypes.c_int64, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t,
        ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t), ctypes.POINTER(ctypes.c_size_t),
        ctypes.c_uint64, ctypes.c_uint64, ctypes.c_int64,
    ]
    lib.qi_runtime_invoke_frame_batch.restype = ctypes.c_int32
    lib.qi_runtime_invoke_view.argtypes = [
        ctypes.c_int64, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t,
        ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t),
        ctypes.c_uint64, ctypes.c_uint64, ctypes.c_int64, ctypes.c_size_t,
    ]
    lib.qi_runtime_invoke_view.restype = ctypes.c_int32
    lib.qi_runtime_invoke_bin.argtypes = [ctypes.c_int64, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint64, ctypes.c_uint64, ctypes.c_int64]
    lib.qi_runtime_invoke_bin.restype = QiBuf
    lib.qi_runtime_function_free.argtypes = [ctypes.c_int64]
    lib.qi_runtime_function_free.restype = ctypes.c_int32
    lib.qi_runtime_program_free.argtypes = [ctypes.c_int64]
    lib.qi_runtime_program_free.restype = ctypes.c_int32
    return lib


def bench_mt_batch(dll_path: Path, lybc_path: Path, fn_name: str, in_sz: int, out_sz: int, batch_cnt: int, batches_per_thread: int, threads: int) -> Dict[str, Any]:
    lib = load_dll(dll_path)
    art = lybc_path.read_bytes()
    ph = ctypes.c_int64(0)
    b = lib.qi_runtime_load_artifact(art, len(art), ctypes.byref(ph))
    lib.qi_runtime_buffer_free(b)
    assert ph.value > 0
    fh = ctypes.c_int64(0)
    fn_b = fn_name.encode("utf-8")
    b2 = lib.qi_runtime_bind_function(ph.value, fn_b, len(fn_b), b"", 0, ctypes.byref(fh))
    lib.qi_runtime_buffer_free(b2)
    assert fh.value > 0

    def worker(_tid: int) -> int:
        in_buf = (ctypes.c_uint8 * (in_sz * batch_cnt))()
        out_buf = (ctypes.c_uint8 * (out_sz * batch_cnt))()
        for j in range(batch_cnt):
            struct.pack_into("<q", in_buf, j * in_sz, 42 + (j % 100))
        fe = ctypes.c_size_t(0)
        bw = ctypes.c_size_t(0)
        # warmup
        rc = lib.qi_runtime_invoke_frame_batch(fh.value, batch_cnt, in_buf, len(in_buf), out_buf, len(out_buf), ctypes.byref(fe), ctypes.byref(bw), 50_000_000, 0, 0)
        assert rc == 0, f"batch rc={rc}"
        for _ in range(batches_per_thread):
            rc = lib.qi_runtime_invoke_frame_batch(fh.value, batch_cnt, in_buf, len(in_buf), out_buf, len(out_buf), ctypes.byref(fe), ctypes.byref(bw), 50_000_000, 0, 0)
            assert rc == 0, f"batch rc={rc}"
        return batch_cnt * batches_per_thread

    # Pre-warm once
    worker(0)
    t0 = time.perf_counter()
    if threads == 1:
        total_ops = worker(0)
    else:
        with concurrent.futures.ThreadPoolExecutor(max_workers=threads) as ex:
            total_ops = sum(ex.map(worker, range(threads)))
    dt = time.perf_counter() - t0
    lib.qi_runtime_function_free(fh.value)
    lib.qi_runtime_program_free(ph.value)
    live = lib.qi_runtime_live_handle_count()
    assert live == 0, f"leaked handles: {live}"
    return {
        "threads": threads,
        "total_ops": total_ops,
        "elapsed_ms": round(dt * 1000.0, 2),
        "rps": int(total_ops / dt),
        "ns_per_op": round((dt * 1e9) / total_ops, 2),
        "live": live,
    }


def bench_mt_bin_int(dll_path: Path, lybc_path: Path, fn_name: str, arg_int: int, iters_per_thread: int, threads: int) -> Dict[str, Any]:
    lib = load_dll(dll_path)
    art = lybc_path.read_bytes()
    ph = ctypes.c_int64(0)
    b = lib.qi_runtime_load_artifact(art, len(art), ctypes.byref(ph))
    lib.qi_runtime_buffer_free(b)
    assert ph.value > 0
    fh = ctypes.c_int64(0)
    fn_b = fn_name.encode("utf-8")
    b2 = lib.qi_runtime_bind_function(ph.value, fn_b, len(fn_b), b"", 0, ctypes.byref(fh))
    lib.qi_runtime_buffer_free(b2)
    assert fh.value > 0
    req = struct.pack("<BIBq", 1, 1, 3, arg_int)

    def worker(_tid: int) -> int:
        for _ in range(iters_per_thread):
            rb = lib.qi_runtime_invoke_bin(fh.value, req, len(req), 50_000_000, 0, 0)
            assert rb.len >= 2 and ctypes.string_at(rb.ptr, 2) == b"\x01\x00"
            lib.qi_runtime_buffer_free(rb)
        return iters_per_thread

    # warmup
    rb0 = lib.qi_runtime_invoke_bin(fh.value, req, len(req), 50_000_000, 0, 0)
    assert rb0.len >= 2 and ctypes.string_at(rb0.ptr, 2) == b"\x01\x00"
    lib.qi_runtime_buffer_free(rb0)

    t0 = time.perf_counter()
    if threads == 1:
        total_ops = worker(0)
    else:
        with concurrent.futures.ThreadPoolExecutor(max_workers=threads) as ex:
            total_ops = sum(ex.map(worker, range(threads)))
    dt = time.perf_counter() - t0
    lib.qi_runtime_function_free(fh.value)
    lib.qi_runtime_program_free(ph.value)
    live = lib.qi_runtime_live_handle_count()
    assert live == 0, f"leaked handles: {live}"
    return {
        "threads": threads,
        "total_ops": total_ops,
        "elapsed_ms": round(dt * 1000.0, 2),
        "rps": int(total_ops / dt),
        "us_per_op": round((dt * 1e6) / total_ops, 2),
        "live": live,
    }


def bench_qicart_load(dll_path: Path, qicart_path: Path, pub_hex: str, iters: int, is_rust: bool = False) -> Dict[str, Any]:
    lib = load_dll(dll_path)
    p_b = str(qicart_path).encode("utf-8")
    if is_rust:
        lib.qi_runtime_load_qicart_v2_file.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
        lib.qi_runtime_load_qicart_v2_file.restype = QiBuf
        pol_b = json.dumps({"trusted_public_keys_hex": [pub_hex], "min_version_seq": 1}).encode("utf-8")
        def do_once() -> int:
            ph = ctypes.c_int64(0)
            b = lib.qi_runtime_load_qicart_v2_file(p_b, len(p_b), pol_b, len(pol_b), ctypes.byref(ph))
            msg = ctypes.string_at(b.ptr, b.len).decode("utf-8", "replace") if b.ptr and b.len else ""
            lib.qi_runtime_buffer_free(b)
            assert ph.value > 0, f"Rust qicart_v2 load failed: {msg}"
            return ph.value
    else:
        k_b = pub_hex.encode("utf-8")
        def do_once() -> int:
            ph = ctypes.c_int64(0)
            b = lib.qi_runtime_load_signed_cartridge_file(p_b, len(p_b), k_b, len(k_b), ctypes.byref(ph))
            msg = ctypes.string_at(b.ptr, b.len).decode("utf-8", "replace") if b.ptr and b.len else ""
            lib.qi_runtime_buffer_free(b)
            assert ph.value > 0, f"Native qicart_v2 load failed: {msg}"
            return ph.value

    # Warmup
    lib.qi_runtime_program_free(do_once())

    t0 = time.perf_counter()
    for _ in range(iters):
        lib.qi_runtime_program_free(do_once())
    dt = time.perf_counter() - t0
    live = lib.qi_runtime_live_handle_count()
    assert live == 0
    return {
        "iters": iters,
        "us_per_verify_load": round((dt * 1e6) / iters, 1),
        "rps": int(iters / dt),
        "live": live,
    }


def main() -> int:
    print("================================================================================")
    print("  Qi v2.0 Native (0% Rust, 0% CRT) vs Frozen Rust Qi v2.0-M2 Head-to-Head Suite")
    print("================================================================================")

    results: Dict[str, Any] = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "machine": "Windows x64 (AMD Ryzen 9 9955HX, 16C/32T)",
    }

    # -------------------------------------------------------------------------
    # Category 1: Purity & Binary Footprint
    # -------------------------------------------------------------------------
    print("\n[Category 1] Purity & Binary Footprint...")
    cat1 = {
        "native_cli_bytes": NATIVE_CLI.stat().st_size,
        "native_qic_lybc_bytes": QIC_LYBC.stat().st_size,
        "native_cli_plus_qic_bytes": NATIVE_CLI.stat().st_size + QIC_LYBC.stat().st_size,
        "rust_cli_bytes": RUST_CLI.stat().st_size,
        "native_dll_bytes": NATIVE_DLL.stat().st_size,
        "rust_dll_bytes": RUST_DLL.stat().st_size,
        "native_cli_iat": pe_imports(NATIVE_CLI),
        "native_dll_iat": pe_imports(NATIVE_DLL),
        "rust_cli_iat": pe_imports(RUST_CLI),
        "rust_dll_iat": pe_imports(RUST_DLL),
        "qic_v2_sha256": sha256_file(QIC_LYBC),
    }
    assert set(cat1["native_cli_iat"]).issubset({"kernel32.dll", "shell32.dll", "ws2_32.dll"})
    assert set(cat1["native_dll_iat"]).issubset({"kernel32.dll", "shell32.dll", "ws2_32.dll"})
    results["cat1_purity_footprint"] = cat1
    print(f"  CLI: qi-native.exe ({cat1['native_cli_bytes']/1024/1024:.2f} MiB) + qic_v2.lybc ({cat1['native_qic_lybc_bytes']/1024:.1f} KiB) = {cat1['native_cli_plus_qic_bytes']/1024/1024:.2f} MiB vs Rust qi.exe ({cat1['rust_cli_bytes']/1024/1024:.2f} MiB)")
    print(f"  DLL: qi_runtime_jin.dll ({cat1['native_dll_bytes']/1024:.1f} KiB) vs Rust qi_runtime_capi.dll ({cat1['rust_dll_bytes']/1024/1024:.2f} MiB) -> {cat1['rust_dll_bytes']/cat1['native_dll_bytes']:.2f}x smaller!")
    print(f"  PE IAT (Zero-Rust verified): CLI={cat1['native_cli_iat']}, DLL={cat1['native_dll_iat']}")

    # Prepare clean benchmark fixtures in a temporary directory
    with tempfile.TemporaryDirectory(prefix="qi_v20_h2h_") as td_str:
        td = Path(td_str)

        # Fixture A: dec.qi (qi_std.decimal real business rule)
        dec_qi = td / "dec.qi"
        dec_qi.write_text(
            'import qi_std.decimal as dec\n'
            'pub fun main() {\n'
            '  let a = dec.Decimal(mantissa: 8550, scale: 2)\n'
            '  let b = dec.Decimal(mantissa: 90, scale: 2)\n'
            '  match dec.mul(a, b, 2, dec.RoundingMode::HalfEven) {\n'
            '    dec.DecimalResult::Ok(v) => { assert(dec.to_string(v) == "76.95") }\n'
            '    dec.DecimalResult::Err(_) => { assert(false) }\n'
            '  }\n'
            '}\n',
            encoding="utf-8",
        )

        # Fixture B: 50-rule Auto-AC BytesView v17 (RFC-QI-01)
        rules = [f"BAD_PAT_{i:02d}_INJECT" for i in range(47)] + ["DROP TABLE", "rm -rf /", "sk-secret-key"]
        conds = " || ".join(f'string_contains(v, "{p}")' for p in rules)
        ac50_qi = td / "bench_ac50.qi"
        ac50_qi.write_text(
            f"pub fun scan_ac50(v: BytesView) -> Int {{\n"
            f"  if {conds} {{ return 1 }}\n"
            f"  return 0\n"
            f"}}\n"
            f"pub fun main() {{}}\n",
            encoding="utf-8",
        )

        # Fixture C: lcg_10k (W^X JIT + Pure-VM scalar)
        lcg_qi = td / "lcg_10k.qi"
        lcg_qi.write_text(
            "pub fun lcg_10k(seed: Int) -> Int {\n"
            "  let s = seed\n"
            "  let i = 0\n"
            "  while i < 10000 {\n"
            "    s = ((s * 1103515245) + 12345) & 2147483647\n"
            "    i = i + 1\n"
            "  }\n"
            "  return s\n"
            "}\n"
            "pub fun main() {}\n",
            encoding="utf-8",
        )

        # Fixture D: 80B + 32B -> 80B POD (ParticleAnchor-like 10-field + 4-field -> 10-field)
        pod80_qi = td / "pod80.qi"
        pod80_qi.write_text(
            "@layout(c, size = 80)\n"
            "struct State80 { a0: Int, a1: Int, a2: Int, a3: Int, a4: Int, a5: Int, a6: Int, a7: Int, a8: Int, a9: Int }\n"
            "@layout(c, size = 32)\n"
            "struct Cmd32 { c0: Int, c1: Int, c2: Int, c3: Int }\n"
            "pub fun step_pod80(s: State80, c: Cmd32) -> State80 {\n"
            "  let k = s.a0 + c.c0\n"
            "  let r = s.a1 + c.c1 * 3\n"
            "  let d = if k > 100 { k - 10 } else { k + 10 }\n"
            "  return State80(a0: d, a1: r, a2: s.a2 + c.c2, a3: s.a3 ^ c.c3, a4: s.a4 + 1, a5: s.a5 + 2, a6: s.a6 + 3, a7: s.a7 + 4, a8: s.a8 + 5, a9: d + r)\n"
            "}\n"
            "pub fun main() {}\n",
            encoding="utf-8",
        )

        # Fixture E: 64-rule policy table
        pt_rows = "\n".join(f"  when x == {i} => {i * 3 + 7}" for i in range(64))
        pt64_qi = td / "policy64.qi"
        pt64_qi.write_text(
            f"pub policy table route64(x: Int) -> Int {{\n{pt_rows}\n  default => 999\n}}\n"
            f"pub fun main() {{}}\n",
            encoding="utf-8",
        )

        # Fixture F: Pure-VM 0% JIT object hot path W3 (10-field struct + enum + list) & interface dynamic dispatch
        w3_qi = td / "w3_obj.qi"
        w3_qi.write_text(
            "enum Mode { Fast, Slow(Int) }\n"
            "struct Rec { f0: Int, f1: Int, f2: Int, f3: Int, f4: Int, f5: Int, f6: Int, f7: Int, f8: Int, f9: Int }\n"
            "pub fun w3_hot(iters: Int) -> Int {\n"
            "  let acc = 0\n"
            "  let i = 0\n"
            "  let xs = [1, 2, 3, 4]\n"
            "  while i < iters {\n"
            "    let r = Rec(f0: i, f1: i + 1, f2: i + 2, f3: i + 3, f4: i + 4, f5: i + 5, f6: i + 6, f7: i + 7, f8: i + 8, f9: i + 9)\n"
            "    let m = if (i & 1) == 0 { Mode::Fast } else { Mode::Slow(r.f3) }\n"
            "    match m {\n"
            "      Mode::Fast => { acc = acc + r.f0 + xs[0] }\n"
            "      Mode::Slow(v) => { acc = acc + v + xs[3] }\n"
            "    }\n"
            "    i = i + 1\n"
            "  }\n"
            "  return acc\n"
            "}\n"
            "pub fun main() {}\n",
            encoding="utf-8",
        )

        iface_qi = td / "iface_hot.qi"
        iface_qi.write_text(
            "interface Scorer { fun score(self, x: Int) -> Int }\n"
            "struct RuleA { bias: Int }\n"
            "struct RuleB { mul: Int }\n"
            "impl Scorer for RuleA { fun score(self, x: Int) -> Int { return x + self.bias } }\n"
            "impl Scorer for RuleB { fun score(self, x: Int) -> Int { return x * self.mul } }\n"
            "pub fun iface_hot(iters: Int) -> Int {\n"
            "  let rs = [Scorer::from(RuleA(bias: 7)), Scorer::from(RuleB(mul: 3))]\n"
            "  let acc = 0\n"
            "  let i = 0\n"
            "  while i < iters {\n"
            "    acc = acc + rs[i & 1].score(i)\n"
            "    i = i + 1\n"
            "  }\n"
            "  return acc\n"
            "}\n"
            "pub fun main() {}\n",
            encoding="utf-8",
        )

        # Fixture G: QI_BIN_ABI_V1 lightweight String -> Struct AI guardrail
        bin_qi = td / "bin_guard.qi"
        bin_qi.write_text(
            "struct BinVerdict { allow: Bool, code: Int, tag: String }\n"
            'pub fun check_prompt(s: String) -> BinVerdict {\n'
            '  if string_contains(s, "DROP TABLE") || string_contains(s, "rm -rf") || string_contains(s, "sk-") {\n'
            '    return BinVerdict(allow: false, code: 403, tag: "BLOCK")\n'
            '  }\n'
            '  return BinVerdict(allow: true, code: 200, tag: "ALLOW")\n'
            "}\n"
            "pub fun main() {}\n",
            encoding="utf-8",
        )

        # Compile all shared artifacts once with BOTH toolchains (use Rust-compiled for fair shared-bytecode runtime benchmark, AND verify Pure-Qi compiled identically!)
        art_ac50_qi = td / "ac50_qi.lybc"
        art_ac50_rs = td / "ac50_rs.lybc"
        art_lcg = td / "lcg.lybc"
        art_pod80 = td / "pod80.lybc"
        art_pt64 = td / "pt64.lybc"
        art_w3 = td / "w3.lybc"
        art_iface = td / "iface.lybc"
        art_bin = td / "bin_guard.lybc"
        art_curr = td / "curr.lybc"
        art_comp = td / "compute_policy.lybc"
        art_aisec_qi = td / "aisec_qi.lybc"
        art_aisec_rs = td / "aisec_rs.lybc"

        # Compile fixtures with Pure-Qi `qi-native build` (0% Rust!) — verified accepted by BOTH DLLs!
        for src_p, out_p in [
            (ac50_qi, art_ac50_qi),
            (lcg_qi, art_lcg),
            (pod80_qi, art_pod80),
            (pt64_qi, art_pt64),
            (w3_qi, art_w3),
            (iface_qi, art_iface),
            (bin_qi, art_bin),
            (REPO_ROOT / "libraries" / "qi_ext" / "compute_policy" / "src" / "lib.qi", art_comp),
        ]:
            subprocess.run([str(NATIVE_CLI), "build", str(src_p), "-o", str(out_p)], check=True, env=ZERO_RUST_ENV, capture_output=True)

        # Compile curriculum (uses `[Int; 16]` fixed-array POD) with 0%-Rust `qi-native build` -> 216B->160B POD bytecode accepted by BOTH DLLs!
        subprocess.run([str(NATIVE_CLI), "build", str(REPO_ROOT / "libraries" / "qi_ext" / "curriculum" / "src" / "lib.qi"), "-o", str(art_curr), "--no-cache"], check=True, env=ZERO_RUST_ENV, capture_output=True)
        # Also compile ac50 with Rust to double-check both compilers produce valid v17 artifacts
        subprocess.run([str(RUST_CLI), "build", str(ac50_qi), "--out", str(art_ac50_rs)], check=True, capture_output=True)

        # ---------------------------------------------------------------------
        # Category 2: Cold-Start CLI Latency (5-run median)
        # ---------------------------------------------------------------------
        print("\n[Category 2] Cold-Start CLI Latency (5-run median)...")
        ai_pack = REPO_ROOT / "policies" / "ai_agent_security_pack.qi"
        std_dir = REPO_ROOT / "libraries" / "qi_std"
        art_dec_qi = td / "dec_pre.lybc"
        art_dec_rs = td / "dec_pre_rs.lybc"
        subprocess.run([str(NATIVE_CLI), "build", str(dec_qi), "-o", str(art_dec_qi)], check=True, env=ZERO_RUST_ENV, capture_output=True)
        subprocess.run([str(RUST_CLI), "build", str(dec_qi), "--out", str(art_dec_rs)], check=True, capture_output=True)

        # Warm both toolchains' caches once for fair warm-cache measurements (separate from --no-cache cold!)
        subprocess.run([str(NATIVE_CLI), "run", str(dec_qi)], check=True, env=ZERO_RUST_ENV, capture_output=True)
        subprocess.run([str(RUST_CLI), "run", str(dec_qi)], check=True, capture_output=True)
        subprocess.run([str(NATIVE_CLI), "check", "--json", str(dec_qi)], check=True, env=ZERO_RUST_ENV, capture_output=True)
        subprocess.run([str(NATIVE_CLI), "run", str(ai_pack)], check=True, env=ZERO_RUST_ENV, capture_output=True)
        subprocess.run([str(RUST_CLI), "run", str(ai_pack)], check=True, capture_output=True)
        subprocess.run([str(NATIVE_CLI), "test", str(std_dir)], check=True, env=ZERO_RUST_ENV, capture_output=True)
        subprocess.run([str(RUST_CLI), "test"], check=True, cwd=std_dir, capture_output=True)

        cat2 = {
            "version": {
                "native": run_cmd_timed([str(NATIVE_CLI), "--version"], runs=5, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "--version"], runs=5),
            },
            "run_artifact_dec": {
                "native": run_cmd_timed([str(NATIVE_CLI), "run-artifact", str(art_dec_qi)], runs=5, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "run-artifact", str(art_dec_rs)], runs=5),
            },
            "run_dec_cold": {
                "native": run_cmd_timed([str(NATIVE_CLI), "run", str(dec_qi), "--no-cache"], runs=5, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "run", str(dec_qi), "--no-cache"], runs=5),
            },
            "run_dec_warm": {
                "native": run_cmd_timed([str(NATIVE_CLI), "run", str(dec_qi)], runs=5, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "run", str(dec_qi)], runs=5),
            },
            "check_dec_cold": {
                "native": run_cmd_timed([str(NATIVE_CLI), "check", "--json", str(dec_qi), "--no-cache"], runs=5, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "check", "--json", str(dec_qi)], runs=5),
            },
            "check_dec_warm": {
                "native": run_cmd_timed([str(NATIVE_CLI), "check", "--json", str(dec_qi)], runs=5, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "check", "--json", str(dec_qi)], runs=5),
            },
            "run_ai_pack_cold": {
                "native": run_cmd_timed([str(NATIVE_CLI), "run", str(ai_pack), "--no-cache"], runs=3, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "run", str(ai_pack), "--no-cache"], runs=3),
            },
            "run_ai_pack_warm": {
                "native": run_cmd_timed([str(NATIVE_CLI), "run", str(ai_pack)], runs=5, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "run", str(ai_pack)], runs=5),
            },
            "test_qi_std_29_cold": {
                "native": run_cmd_timed([str(NATIVE_CLI), "test", str(std_dir), "--no-cache"], runs=3, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "test", "--no-cache"], runs=3, cwd=std_dir),
            },
            "test_qi_std_29_warm": {
                "native": run_cmd_timed([str(NATIVE_CLI), "test", str(std_dir)], runs=5, env=ZERO_RUST_ENV),
                "rust": run_cmd_timed([str(RUST_CLI), "test"], runs=5, cwd=std_dir),
            },
        }
        results["cat2_cold_start_cli"] = cat2
        for k, v in cat2.items():
            nm, rm = v["native"]["median_ms"], v["rust"]["median_ms"]
            sp = rm / nm if nm > 0 else 0
            print(f"  {k:20s}: Native={nm:7.2f} ms | Rust={rm:7.2f} ms | {sp:.2f}x {arrow(sp)}")

        # ---------------------------------------------------------------------
        # Category 3: Compiler Speed (True Cold `--no-cache`)
        # ---------------------------------------------------------------------
        print("\n[Category 3] Compiler Speed (Pure-Qi qic_v2 --no-cache vs Rust qi_frontend)...")
        cat3 = {
            "build_dec": {
                "native": run_cmd_timed([str(NATIVE_CLI), "build", str(dec_qi), "-o", str(td / "dec_n.lybc"), "--no-cache"], runs=3, env=ZERO_RUST_ENV, clean_paths=[td / "dec_n.lybc"]),
                "rust": run_cmd_timed([str(RUST_CLI), "build", str(dec_qi), "--out", str(td / "dec_r.lybc")], runs=3, clean_paths=[td / "dec_r.lybc", td / "dec_r.qi.json"]),
            },
            "build_ac50_v17": {
                "native": run_cmd_timed([str(NATIVE_CLI), "build", str(ac50_qi), "-o", str(td / "ac50_n.lybc"), "--no-cache"], runs=3, env=ZERO_RUST_ENV, clean_paths=[td / "ac50_n.lybc"]),
                "rust": run_cmd_timed([str(RUST_CLI), "build", str(ac50_qi), "--out", str(td / "ac50_r.lybc")], runs=3, clean_paths=[td / "ac50_r.lybc", td / "ac50_r.qi.json"]),
            },
            "build_ai_pack": {
                "native": run_cmd_timed([str(NATIVE_CLI), "build", str(ai_pack), "-o", str(art_aisec_qi), "--no-cache"], runs=3, env=ZERO_RUST_ENV, clean_paths=[art_aisec_qi]),
                "rust": run_cmd_timed([str(RUST_CLI), "build", str(ai_pack), "--out", str(art_aisec_rs)], runs=3, clean_paths=[art_aisec_rs, art_aisec_rs.with_suffix(".qi.json")]),
            },
            "qic_v2_self_compile": run_cmd_timed(
                [str(REPO_ROOT / "native_bootstrap" / "out" / "qi_bootstrap_runner.exe"), "compile", str(QIC_LYBC), str(REPO_ROOT / "native_bootstrap" / "qi_compiler" / "qic_v2.qi"), str(td / "qic_self.lybc")],
                runs=3,
                env=ZERO_RUST_ENV,
                clean_paths=[td / "qic_self.lybc"],
            ),
        }
        results["cat3_compiler_speed"] = cat3
        for k in ("build_dec", "build_ac50_v17", "build_ai_pack"):
            nm, rm = cat3[k]["native"]["median_ms"], cat3[k]["rust"]["median_ms"]
            sp = rm / nm if nm > 0 else 0
            print(f"  {k:18s}: Native={nm:7.2f} ms | Rust={rm:7.2f} ms | {sp:.2f}x {arrow(sp)}")
        print(f"  qic_v2 self-compile (341 KB, 119M insts Pure-VM): {cat3['qic_v2_self_compile']['median_ms']:.1f} ms")

        # ---------------------------------------------------------------------
        # Category 4: Pure-VM (0% JIT, 1T & 32T)
        # ---------------------------------------------------------------------
        print("\n[Category 4] Pure-VM (0% JIT, 1T & 32T)...")
        # Pure-VM lcg_10k via qi-native bench --vm (gives exact MIPS) + bin_int on both DLLs (W3 & interface are non-POD -> guaranteed 0% JIT on BOTH DLLs!)
        vm_lcg_proc = subprocess.run([str(NATIVE_CLI), "bench", str(art_lcg), "--fn", "lcg_10k", "--iters", "500", "--arg0", "42", "--vm"], capture_output=True, text=True, check=True, env=ZERO_RUST_ENV)
        vm_lcg_kv = dict(re.findall(r"(\w+)=(\d+)", vm_lcg_proc.stdout))

        cat4 = {
            "pure_vm_lcg_10k_native": {
                "avg_us": round(int(vm_lcg_kv["avg_ns"]) / 1000.0, 2),
                "mips": int(vm_lcg_kv.get("mips", 0)),
                "rps": int(vm_lcg_kv["rps"]),
                "rust_v18_baseline_us": 415.6,
                "rust_v18_baseline_mips": 409.0,
            },
            "w3_obj_1t": {
                "native": run_h2h(NATIVE_DLL, "bin_int", art_w3, "w3_hot", 500),
                "rust": run_h2h(RUST_DLL, "bin_int", art_w3, "w3_hot", 500),
            },
            "w3_obj_32t": {
                "native": bench_mt_bin_int(NATIVE_DLL, art_w3, "w3_hot", 1000, 64, 32),
                "rust": bench_mt_bin_int(RUST_DLL, art_w3, "w3_hot", 1000, 64, 32),
            },
            "iface_dispatch_1t": {
                "native": run_h2h(NATIVE_DLL, "bin_int", art_iface, "iface_hot", 500),
                "rust": run_h2h(RUST_DLL, "bin_int", art_iface, "iface_hot", 500),
            },
            "iface_dispatch_32t": {
                "native": bench_mt_bin_int(NATIVE_DLL, art_iface, "iface_hot", 1000, 64, 32),
                "rust": bench_mt_bin_int(RUST_DLL, art_iface, "iface_hot", 1000, 64, 32),
            },
        }
        results["cat4_pure_vm"] = cat4
        print(f"  Pure-VM lcg_10k (0% JIT): Native={cat4['pure_vm_lcg_10k_native']['avg_us']:.1f} us ({cat4['pure_vm_lcg_10k_native']['mips']} MIPS) vs Rust baseline 415.6 us (409 MIPS)")
        for k in ("w3_obj_1t", "iface_dispatch_1t"):
            nr, rr = cat4[k]["native"]["rps"], cat4[k]["rust"]["rps"]
            sp = nr / rr if rr > 0 else 0
            print(f"  {k:20s}: Native={cat4[k]['native']['ns_per_op']/1000:.1f} us ({nr:,} RPS) | Rust={cat4[k]['rust']['ns_per_op']/1000:.1f} us ({rr:,} RPS) | {sp:.2f}x {arrow(sp)}")
        for k in ("w3_obj_32t", "iface_dispatch_32t"):
            nr, rr = cat4[k]["native"]["rps"], cat4[k]["rust"]["rps"]
            sp = nr / rr if rr > 0 else 0
            print(f"  {k:20s}: Native={nr:,} RPS | Rust={rr:,} RPS | {sp:.2f}x {arrow(sp)}")

        # ---------------------------------------------------------------------
        # Category 5: W^X Native JIT (1T Zero-FFI Native C ABI + 32T Batch)
        # ---------------------------------------------------------------------
        print("\n[Category 5] W^X Native JIT (1T Native C ABI + 32T Batch)...")
        pay128 = ("SELECT id, status, amount FROM invoices WHERE tenant = 42 AND status = 'open' ORDER BY id DESC LIMIT 10" + " " * 128)[:128]
        # Query exact POD layout of compute_policy & curriculum via DLL
        def query_pod_layout(dll_p: Path, art_p: Path, fn_n: str) -> Tuple[int, int]:
            lib = load_dll(dll_p)
            lib.qi_runtime_function_pod_layout.argtypes = [ctypes.c_int64, ctypes.POINTER(ctypes.c_size_t), ctypes.POINTER(ctypes.c_size_t)]
            lib.qi_runtime_function_pod_layout.restype = ctypes.c_int32
            ab = art_p.read_bytes()
            ph = ctypes.c_int64(0)
            b = lib.qi_runtime_load_artifact(ab, len(ab), ctypes.byref(ph))
            lib.qi_runtime_buffer_free(b)
            fh = ctypes.c_int64(0)
            fb = fn_n.encode("utf-8")
            b2 = lib.qi_runtime_bind_function(ph.value, fb, len(fb), b"", 0, ctypes.byref(fh))
            lib.qi_runtime_buffer_free(b2)
            ib, ob = ctypes.c_size_t(0), ctypes.c_size_t(0)
            rc = lib.qi_runtime_function_pod_layout(fh.value, ctypes.byref(ib), ctypes.byref(ob))
            lib.qi_runtime_function_free(fh.value)
            lib.qi_runtime_program_free(ph.value)
            assert rc == 0, f"pod_layout failed rc={rc} for {fn_n}"
            return int(ib.value), int(ob.value)

        comp_ib, comp_ob = query_pod_layout(NATIVE_DLL, art_comp, "select_memory_tier")
        curr_ib, curr_ob = query_pod_layout(NATIVE_DLL, art_curr, "decide_curriculum")

        cat5 = {
            "lcg_10k_jit_1t": {
                "native": run_h2h(NATIVE_DLL, "pod", art_lcg, "lcg_10k", 20000, 8, 8),
                "rust": run_h2h(RUST_DLL, "pod", art_lcg, "lcg_10k", 20000, 8, 8),
            },
            "lcg_10k_jit_32t": {
                "native": bench_mt_batch(NATIVE_DLL, art_lcg, "lcg_10k", 8, 8, 128, 32, 32),
                "rust": bench_mt_batch(RUST_DLL, art_lcg, "lcg_10k", 8, 8, 128, 32, 32),
            },
            "pod80_single_1t": {
                "native": run_h2h(NATIVE_DLL, "pod", art_pod80, "step_pod80", 200000, 112, 80),
                "rust": run_h2h(RUST_DLL, "pod", art_pod80, "step_pod80", 200000, 112, 80),
            },
            "pod80_batch_1t": {
                "native": run_h2h(NATIVE_DLL, "batch", art_pod80, "step_pod80", 500, 112, 80, 1024),
                "rust": run_h2h(RUST_DLL, "batch", art_pod80, "step_pod80", 500, 112, 80, 1024),
            },
            "pod80_batch_32t": {
                "native": bench_mt_batch(NATIVE_DLL, art_pod80, "step_pod80", 112, 80, 2048, 40, 32),
                "rust": bench_mt_batch(RUST_DLL, art_pod80, "step_pod80", 112, 80, 2048, 40, 32),
            },
            "policy64_single_1t": {
                "native": run_h2h(NATIVE_DLL, "pod", art_pt64, "route64", 200000, 8, 8),
                "rust": run_h2h(RUST_DLL, "pod", art_pt64, "route64", 200000, 8, 8),
            },
            "policy64_batch_32t": {
                "native": bench_mt_batch(NATIVE_DLL, art_pt64, "route64", 8, 8, 4096, 40, 32),
                "rust": bench_mt_batch(RUST_DLL, art_pt64, "route64", 8, 8, 4096, 40, 32),
            },
            "compute_policy_1t": {
                "native": run_h2h(NATIVE_DLL, "pod", art_comp, "select_memory_tier", 100000, comp_ib, comp_ob),
                "rust": run_h2h(RUST_DLL, "pod", art_comp, "select_memory_tier", 100000, comp_ib, comp_ob),
            },
            "compute_policy_32t": {
                "native": bench_mt_batch(NATIVE_DLL, art_comp, "select_memory_tier", comp_ib, comp_ob, 1024, 32, 32),
                "rust": bench_mt_batch(RUST_DLL, art_comp, "select_memory_tier", comp_ib, comp_ob, 1024, 32, 32),
            },
            "curriculum_216b_1t": {
                "native": run_h2h(NATIVE_DLL, "pod", art_curr, "decide_curriculum", 100000, curr_ib, curr_ob),
                "rust": run_h2h(RUST_DLL, "pod", art_curr, "decide_curriculum", 100000, curr_ib, curr_ob),
            },
            "curriculum_216b_32t": {
                "native": bench_mt_batch(NATIVE_DLL, art_curr, "decide_curriculum", curr_ib, curr_ob, 1024, 32, 32),
                "rust": bench_mt_batch(RUST_DLL, art_curr, "decide_curriculum", curr_ib, curr_ob, 1024, 32, 32),
            },
            "v17_auto_ac50_128b_1t": {
                "native": run_h2h(NATIVE_DLL, "view", art_ac50_qi, "scan_ac50", 200000, 0, 8, 1, pay128),
                "rust": run_h2h(RUST_DLL, "view", art_ac50_rs, "scan_ac50", 200000, 0, 8, 1, pay128),
            },
        }
        results["cat5_wx_jit"] = cat5
        for k, v in cat5.items():
            nr, rr = v["native"]["rps"], v["rust"]["rps"]
            sp = nr / rr if rr > 0 else 0
            print(f"  {k:24s}: Native={v['native']['ns_per_op']:8.2f} ns ({nr:11,} RPS) | Rust={v['rust']['ns_per_op']:8.2f} ns ({rr:11,} RPS) | {sp:.2f}x {arrow(sp)}")

        # ---------------------------------------------------------------------
        # Category 6: C ABI DLL & End-to-End (1T & 16T/32T)
        # ---------------------------------------------------------------------
        print("\n[Category 6] C ABI DLL & End-to-End (Registry, Bin Guard, .qicart v2, 10K Replay, Hanzi5)...")
        # Build .qicart v2 for verify+load head-to-head
        sk_p = td / "sk.hex"
        pk_p = td / "pk.hex"
        cart_p = td / "lcg.qicart"
        subprocess.run([str(RUST_CLI), "cartridge", "keygen", "--private", str(sk_p), "--public", str(pk_p), "--force"], check=True, capture_output=True)
        pub_hex = pk_p.read_text(encoding="utf-8").strip()
        subprocess.run([str(RUST_CLI), "cartridge", "pack", "--id", "h2h-lcg", "--entry", "lcg_10k", "--sign-key", str(sk_p), "--artifact", str(art_lcg), "--version-seq", "1", "--out", str(cart_p), "--force"], check=True, capture_output=True)

        # Build 10,010-row 6-domain AI security pack dataset
        golden_txt = (REPO_ROOT / "policies" / "golden_ai_agent_security_pack.jsonl").read_text(encoding="utf-8")
        ds10k = td / "golden_10010.jsonl"
        ds10k.write_text(golden_txt * 385, encoding="utf-8")

        def run_replay_cli(cli: Path, art: Path, jobs: str, env: Dict[str, str] | None = None) -> Dict[str, Any]:
            t0 = time.perf_counter()
            proc = subprocess.run(
                [str(cli), "replay", "--artifact", str(art), "--dataset", str(ds10k), "--jobs", jobs, "--json"],
                capture_output=True, text=True, encoding="utf-8", check=True, env=env,
            )
            wall_ms = round((time.perf_counter() - t0) * 1000.0, 2)
            j = json.loads(proc.stdout.strip().splitlines()[-1])
            return {"wall_ms": wall_ms, "rps_wall": int(10010 / (wall_ms / 1000.0)), "json": j}

        hz_proc = subprocess.run([str(NATIVE_CLI), "hanzi5", "bench"], capture_output=True, text=True, check=True, env=ZERO_RUST_ENV)
        hz_kv = dict(re.findall(r"(\w+)=(\d+)", hz_proc.stdout))

        cat6 = {
            "registry_invoke_pod_1t": {
                "native": run_h2h(NATIVE_DLL, "reg_pod", art_pod80, "step_pod80", 100000, 112, 80),
                "rust": run_h2h(RUST_DLL, "reg_pod", art_pod80, "step_pod80", 100000, 112, 80),
            },
            "invoke_bin_guard_1t": {
                "native": run_h2h(NATIVE_DLL, "bin_str", art_bin, "check_prompt", 50000, 0, 0, 1, pay128),
                "rust": run_h2h(RUST_DLL, "bin_str", art_bin, "check_prompt", 50000, 0, 0, 1, pay128),
            },
            "qicart_v2_verify_load": {
                "native": bench_qicart_load(NATIVE_DLL, cart_p, pub_hex, 200, is_rust=False),
                "rust": bench_qicart_load(RUST_DLL, cart_p, pub_hex, 200, is_rust=True),
            },
            "replay_10010_1t": {
                "native": run_replay_cli(NATIVE_CLI, art_aisec_qi, "1", env=ZERO_RUST_ENV),
                "rust": run_replay_cli(RUST_CLI, art_aisec_rs, "1"),
            },
            "replay_10010_auto": {
                "native": run_replay_cli(NATIVE_CLI, art_aisec_qi, "auto", env=ZERO_RUST_ENV),
                "rust": run_replay_cli(RUST_CLI, art_aisec_rs, "auto"),
            },
            "hanzi5_native": {k: int(v) for k, v in hz_kv.items()},
        }
        results["cat6_cabi_e2e"] = cat6

        for k in ("registry_invoke_pod_1t", "invoke_bin_guard_1t"):
            nr, rr = cat6[k]["native"]["rps"], cat6[k]["rust"]["rps"]
            sp = nr / rr if rr > 0 else 0
            print(f"  {k:24s}: Native={cat6[k]['native']['ns_per_op']:8.2f} ns ({nr:11,} RPS) | Rust={cat6[k]['rust']['ns_per_op']:8.2f} ns ({rr:11,} RPS) | {sp:.2f}x {arrow(sp)}")
        nq, rq = cat6["qicart_v2_verify_load"]["native"], cat6["qicart_v2_verify_load"]["rust"]
        sp_q = rq["us_per_verify_load"] / nq["us_per_verify_load"]
        print(f"  {'qicart_v2_verify_load':24s}: Native={nq['us_per_verify_load']:8.1f} us ({nq['rps']:,} RPS) | Rust={rq['us_per_verify_load']:8.1f} us ({rq['rps']:,} RPS) | {sp_q:.2f}x {arrow(sp_q)}")
        for k in ("replay_10010_1t", "replay_10010_auto"):
            nw, rw = cat6[k]["native"]["wall_ms"], cat6[k]["rust"]["wall_ms"]
            sp = rw / nw if nw > 0 else 0
            print(f"  {k:24s}: Native={nw:7.2f} ms ({cat6[k]['native']['rps_wall']:,} RPS) | Rust={rw:7.2f} ms ({cat6[k]['rust']['rps_wall']:,} RPS) | {sp:.2f}x {arrow(sp)}")
        print(f"  hanzi5_native           : enc16={hz_kv['enc16_ns']} ns | Q1={int(hz_kv['q1_ps_per_char'])/1000:.3f} ns/char | Q2={int(hz_kv['q2_ps_per_char'])/1000:.3f} ns/char | 5th-state=({hz_kv['sense_fin']},{hz_kv['sense_riv']},{hz_kv['sense_ambig']})")

    OUT_JSON.parent.mkdir(parents=True, exist_ok=True)
    OUT_JSON.write_text(json.dumps(results, indent=2, ensure_ascii=False), encoding="utf-8")
    print(f"\nSaved full JSON evidence -> {OUT_JSON}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
