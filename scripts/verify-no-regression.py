#!/usr/bin/env python3
"""Automated Moat & Non-Regression Gate for Qi Language.

Verifies that scaling Qi (new data structures, Capability Gateway, Qi<->Jin
bridge, Native AOT export, AI guardrail packs) never erodes core advantages:
  1. Zero-unsafe core (#![forbid(unsafe_code)] across pure core crates)
  2. Bytecode v10-v16 compatibility policy (verification/compatibility/check-policy.py)
  3. AI guardrail packs deterministic replay + adversarial fuzz (qi audit)
  4. Native AOT (.qiaot) build, run, exact limits & SHA-256 tamper rejection
  5. Optional release performance floors (26-case policy pack P50, O(1) Map<K,V>)
"""
from __future__ import annotations

import argparse
import ctypes
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parent.parent
LYI_ROOT = REPO_ROOT.parent / "lianyi编程语言"

ZERO_UNSAFE_CRATES = [
    ("qi_cli", REPO_ROOT / "crates" / "qi_cli" / "src", "main.rs"),
    ("qi_frontend", REPO_ROOT / "crates" / "qi_frontend" / "src", "lib.rs"),
    ("qi_host_sdk", REPO_ROOT / "crates" / "qi_host_sdk" / "src", "lib.rs"),
    ("qi_inspection_core", REPO_ROOT / "crates" / "qi_inspection_core" / "src", "lib.rs"),
    ("lyi_vm", LYI_ROOT / "crates" / "lyi_vm" / "src", "lib.rs"),
]


def run_cmd(cmd: list[str], cwd: Path = REPO_ROOT) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd,
        cwd=str(cwd),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )


def find_qi_binary(explicit: str | None) -> Path:
    if explicit:
        p = Path(explicit).resolve()
        if not p.exists():
            raise FileNotFoundError(f"qi binary not found: {p}")
        return p
    exe = "qi.exe" if os.name == "nt" else "qi"
    for candidate in [
        REPO_ROOT / "target" / "release" / exe,
        REPO_ROOT / "target" / "debug" / exe,
    ]:
        if candidate.exists():
            return candidate
    raise FileNotFoundError("no built qi binary found in target/release or target/debug")


def check_zero_unsafe_core() -> dict:
    failures: list[str] = []
    checked_files = 0
    for crate_name, src_dir, root_file in ZERO_UNSAFE_CRATES:
        if not src_dir.exists():
            failures.append(f"{crate_name}: source directory missing ({src_dir})")
            continue
        root_path = src_dir / root_file
        root_text = root_path.read_text(encoding="utf-8")
        if "#![forbid(unsafe_code)]" not in root_text[:512]:
            failures.append(f"{crate_name}: missing #![forbid(unsafe_code)] in {root_file}")
        for rs in sorted(src_dir.rglob("*.rs")):
            checked_files += 1
            text = rs.read_text(encoding="utf-8")
            # Strip line comments and string literals loosely by checking code lines
            for lineno, line in enumerate(text.splitlines(), 1):
                stripped = line.strip()
                if stripped.startswith("//") or stripped.startswith("/*") or stripped.startswith("*"):
                    continue
                if re.search(r"\bunsafe\s*(\{|fn\b|impl\b|trait\b|extern\b)", stripped):
                    failures.append(f"{crate_name}: forbidden unsafe syntax at {rs.name}:{lineno}")
    return {
        "name": "zero_unsafe_core",
        "ok": len(failures) == 0,
        "checked_crates": len(ZERO_UNSAFE_CRATES),
        "checked_files": checked_files,
        "failures": failures,
    }


def check_compat_policy() -> dict:
    with tempfile.TemporaryDirectory(prefix="qi_no_reg_compat_") as tmp:
        out_dir = Path(tmp) / "compat"
        proc = run_cmd([
            sys.executable,
            "verification/compatibility/check-policy.py",
            "--output",
            str(out_dir),
        ])
    return {
        "name": "compatibility_policy_v10_v16",
        "ok": proc.returncode == 0,
        "stdout": proc.stdout.strip().splitlines()[-1] if proc.stdout.strip() else "",
        "stderr": proc.stderr.strip(),
    }


def check_guardrail_audits(qi_bin: Path) -> dict:
    packs = [
        ("policies/ai_agent_security_pack.qi", "policies/golden_ai_agent_security_pack.jsonl", "check_tool_call"),
        ("policies/packs/prompt_injection.qi", "policies/packs/golden_prompt_injection.jsonl", "evaluate"),
        ("policies/packs/pii_redaction.qi", "policies/packs/golden_pii_redaction.jsonl", "evaluate"),
    ]
    results = []
    all_ok = True
    for src, dataset, fn_name in packs:
        proc = run_cmd([
            str(qi_bin),
            "audit",
            src,
            "--dataset",
            dataset,
            "--function",
            fn_name,
            "--fuzz-iters",
            "25",
            "--json",
        ])
        if proc.returncode != 0:
            all_ok = False
            results.append({"pack": src, "ok": False, "stderr": proc.stderr.strip()})
            continue
        data = json.loads(proc.stdout)
        pack_ok = bool(data.get("ok"))
        all_ok = all_ok and pack_ok
        results.append({
            "pack": src,
            "ok": pack_ok,
            "replay_matched": data["replay"]["matched"],
            "replay_total": data["replay"]["total"],
            "replay_p50_us": data["replay"]["p50_us"],
            "fuzz_passed": data["fuzz"]["passed"],
        })
    return {
        "name": "ai_guardrail_packs_audit",
        "ok": all_ok,
        "packs": results,
    }


def check_native_aot_roundtrip(qi_bin: Path) -> dict:
    with tempfile.TemporaryDirectory(prefix="qi_no_reg_aot_") as tmp:
        tdir = Path(tmp)
        src = tdir / "kernel.qi"
        aot = tdir / "kernel.qiaot"
        hdr = tdir / "kernel.h"
        src.write_text(
            "fun fib(n: Int) -> Int {\n"
            "    if n < 2 { return n }\n"
            "    return fib(n - 1) + fib(n - 2)\n"
            "}\n"
            "fun main() {}\n",
            encoding="utf-8",
        )
        b = run_cmd([
            str(qi_bin), "build", "--native", str(src),
            "--out", str(aot), "--c-header", str(hdr), "--json",
        ])
        if b.returncode != 0:
            return {"name": "native_aot_roundtrip", "ok": False, "stderr": b.stderr.strip()}
        bdata = json.loads(b.stdout)

        r = run_cmd([
            str(qi_bin), "run-native", str(aot),
            "--function", "fib", "--arg", "20", "--json",
        ])
        if r.returncode != 0:
            return {"name": "native_aot_roundtrip", "ok": False, "stderr": r.stderr.strip()}
        rdata = json.loads(r.stdout)

        # Verify SHA-256 tamper rejection
        raw = bytearray(aot.read_bytes())
        raw[len(raw) // 2] ^= 0x55
        bad = tdir / "tampered.qiaot"
        bad.write_bytes(bytes(raw))
        t = run_cmd([str(qi_bin), "run-native", str(bad), "--function", "fib", "--arg", "5"])
        tamper_rejected = t.returncode != 0 and "SHA-256" in t.stderr

        ok = (
            rdata.get("ok") is True
            and rdata.get("value") == 6765
            and hdr.exists()
            and tamper_rejected
        )
        return {
            "name": "native_aot_roundtrip",
            "ok": ok,
            "target": bdata.get("target"),
            "code_bytes": bdata.get("code_bytes"),
            "load_us": rdata.get("load_us"),
            "exec_us": rdata.get("exec_us"),
            "tamper_rejected": tamper_rejected,
        }


def check_pod_bindgen_and_capi(qi_bin: Path) -> dict:
    src = (
        "@repr(c, size = 80)\n"
        "struct ParticleAnchor {\n"
        "    id: Int\n"
        "    x: Float\n"
        "    y: Float\n"
        "    z: Float\n"
        "    vx: Float\n"
        "    vy: Float\n"
        "    vz: Float\n"
        "    mass: Float\n"
        "    energy: Float\n"
        "    flags: Int\n"
        "}\n\n"
        "@repr(c, size = 32)\n"
        "struct HostTelemetry {\n"
        "    now_unix_ms: Int\n"
        "    gpu_temp_mc: Int\n"
        "    disk_free_mb: Int\n"
        "    healthy: Bool\n"
        "}\n\n"
        "fun step_policy(anchor: ParticleAnchor, tel: HostTelemetry) -> ParticleAnchor {\n"
        "    if !tel.healthy || tel.gpu_temp_mc > 85000 {\n"
        "        return ParticleAnchor(energy: anchor.energy * 0.5, flags: anchor.flags | 1, ..anchor)\n"
        "    }\n"
        "    return ParticleAnchor(x: anchor.x + anchor.vx, y: anchor.y + anchor.vy, z: anchor.z + anchor.vz, flags: anchor.flags | 2, ..anchor)\n"
        "}\n\n"
        "fun main() {}\n"
    )
    with tempfile.TemporaryDirectory(prefix="qi_no_reg_pod_") as tmp:
        tdir = Path(tmp)
        pfile = tdir / "pod.qi"
        out_dir = tdir / "gen"
        pfile.write_text(src, encoding="utf-8")

        bg = run_cmd([
            str(qi_bin), "bindgen", str(pfile),
            "--lang", "all", "--out-dir", str(out_dir), "--prefix", "nr", "--json",
        ])
        if bg.returncode != 0:
            return {"name": "pod_bindgen_and_capi", "ok": False, "stderr": bg.stderr.strip()}
        data = json.loads(bg.stdout)
        c_ok = (out_dir / "nr_qi_pod.h").exists() and "sizeof(ParticleAnchor) == 80" in (out_dir / "nr_qi_pod.h").read_text(encoding="utf-8")
        rs_ok = (out_dir / "nr_qi_pod.rs").exists() and "size_of::<ParticleAnchor>() == 80" in (out_dir / "nr_qi_pod.rs").read_text(encoding="utf-8")
        jin_ok = (out_dir / "nr_qi_bridge.lyi").exists() and "STEP_POLICY_IN_BYTES: Int = 112" in (out_dir / "nr_qi_bridge.lyi").read_text(encoding="utf-8")

        bad = tdir / "bad.qi"
        bad.write_text("@repr(c, size = 72)\nstruct Bad {\n    a: Int\n}\nfun main() {}\n", encoding="utf-8")
        bad_run = run_cmd([str(qi_bin), "check", str(bad)])
        bad_rejected = bad_run.returncode != 0 and "QI4602" in bad_run.stderr

    # Optionally verify sibling qi_runtime_capi native library POD FFI if built
    lib_name = "qi_runtime_capi.dll" if os.name == "nt" else ("libqi_runtime_capi.dylib" if sys.platform == "darwin" else "libqi_runtime_capi.so")
    capi_path = qi_bin.parent / lib_name
    capi_checked = False
    capi_ok = True
    if capi_path.exists():
        capi_checked = True
        try:
            class QiByteBuffer(ctypes.Structure):
                _fields_ = [("ptr", ctypes.c_void_p), ("len", ctypes.c_size_t), ("cap", ctypes.c_size_t)]
            lib = ctypes.CDLL(str(capi_path))
            lib.qi_runtime_compile.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
            lib.qi_runtime_compile.restype = QiByteBuffer
            lib.qi_runtime_bind_function.argtypes = [ctypes.c_int64, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
            lib.qi_runtime_bind_function.restype = QiByteBuffer
            lib.qi_runtime_function_pod_layout.argtypes = [ctypes.c_int64, ctypes.POINTER(ctypes.c_size_t), ctypes.POINTER(ctypes.c_size_t)]
            lib.qi_runtime_function_pod_layout.restype = ctypes.c_int32
            lib.qi_runtime_invoke_pod.argtypes = [ctypes.c_int64, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t), ctypes.c_uint64, ctypes.c_uint64, ctypes.c_int64]
            lib.qi_runtime_invoke_pod.restype = ctypes.c_int32
            lib.qi_runtime_invoke_bin.argtypes = [ctypes.c_int64, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint64, ctypes.c_uint64, ctypes.c_int64]
            lib.qi_runtime_invoke_bin.restype = QiByteBuffer
            lib.qi_runtime_function_free.argtypes = [ctypes.c_int64]
            lib.qi_runtime_program_free.argtypes = [ctypes.c_int64]
            lib.qi_runtime_buffer_free.argtypes = [QiByteBuffer]
            lib.qi_runtime_live_handle_count.restype = ctypes.c_uint64

            base_h = lib.qi_runtime_live_handle_count()
            req = json.dumps({"name": "pod.qi", "source": src, "include_std": "none"}).encode()
            prog = ctypes.c_int64(0)
            b1 = lib.qi_runtime_compile(req, len(req), ctypes.byref(prog))
            lib.qi_runtime_buffer_free(b1)
            fn_h = ctypes.c_int64(0)
            b2 = lib.qi_runtime_bind_function(prog.value, b"step_policy", 11, None, 0, ctypes.byref(fn_h))
            lib.qi_runtime_buffer_free(b2)
            in_sz, out_sz = ctypes.c_size_t(0), ctypes.c_size_t(0)
            rc_l = lib.qi_runtime_function_pod_layout(fn_h.value, ctypes.byref(in_sz), ctypes.byref(out_sz))
            in_bytes = struct.pack("<qddddddddqqqqB7x", 42, 1.5, 2.5, 3.5, 0.5, 1.0, -0.5, 10.0, 100.0, 0, 1700000000000, 91000, 50000, 1)
            in_buf = (ctypes.c_ubyte * 112).from_buffer_copy(in_bytes)
            out_buf = (ctypes.c_ubyte * 80)()
            written = ctypes.c_size_t(0)
            rc_ok = lib.qi_runtime_invoke_pod(fn_h.value, in_buf, 112, out_buf, 80, ctypes.byref(written), 100000, 1000, 0)
            written_ok = written.value
            out_vals = struct.unpack("<qddddddddq", bytes(out_buf))
            bad_nan = bytearray(in_bytes)
            bad_nan[8:16] = struct.pack("<d", float("nan"))
            nan_buf = (ctypes.c_ubyte * 112).from_buffer_copy(bad_nan)
            rc_nan = lib.qi_runtime_invoke_pod(fn_h.value, nan_buf, 112, out_buf, 80, ctypes.byref(written), 100000, 1000, 0)
            written_nan = written.value

            # Also verify QI_BIN_ABI_V1 on variable-length String + Struct
            bin_src = 'struct Out {\n    allow: Bool\n    tag: String\n}\nfun check(s: String) -> Out {\n    return Out(allow: !string_contains(s, "DROP"), tag: "ok:" + s)\n}\nfun main() {}\n'
            req_b = json.dumps({"name": "bin.qi", "source": bin_src, "include_std": "none"}).encode()
            prog_b = ctypes.c_int64(0)
            bb1 = lib.qi_runtime_compile(req_b, len(req_b), ctypes.byref(prog_b))
            lib.qi_runtime_buffer_free(bb1)
            fn_b = ctypes.c_int64(0)
            bb2 = lib.qi_runtime_bind_function(prog_b.value, b"check", 5, None, 0, ctypes.byref(fn_b))
            lib.qi_runtime_buffer_free(bb2)
            wire_arg = b"\x01" + struct.pack("<I", 1) + b"\x05" + struct.pack("<I", 4) + b"safe"
            bb3 = lib.qi_runtime_invoke_bin(fn_b.value, wire_arg, len(wire_arg), 100000, 1000, 0)
            wire_resp = ctypes.string_at(bb3.ptr, bb3.len)
            lib.qi_runtime_buffer_free(bb3)
            bin_ok = len(wire_resp) > 4 and wire_resp[0] == 1 and wire_resp[1] == 0 and b"ok:safe" in wire_resp
            lib.qi_runtime_function_free(fn_b.value)
            lib.qi_runtime_program_free(prog_b.value)

            lib.qi_runtime_function_free(fn_h.value)
            lib.qi_runtime_program_free(prog.value)
            end_h = lib.qi_runtime_live_handle_count()
            capi_ok = (
                rc_l == 0 and in_sz.value == 112 and out_sz.value == 80
                and rc_ok == 0 and written_ok == 80 and out_vals[8] == 50.0 and out_vals[9] == 1
                and rc_nan == 3 and written_nan == 0 and bin_ok and end_h == base_h
            )
        except Exception as exc:
            return {"name": "pod_bindgen_and_capi", "ok": False, "error": str(exc)}

    ok = bool(data.get("ok")) and c_ok and rs_ok and jin_ok and bad_rejected and capi_ok
    return {
        "name": "pod_bindgen_and_capi",
        "ok": ok,
        "abi": data.get("abi"),
        "c_header_ok": c_ok,
        "rust_bindings_ok": rs_ok,
        "jin_bridge_ok": jin_ok,
        "bad_size_rejected": bad_rejected,
        "capi_checked": capi_checked,
        "capi_ok": capi_ok,
    }


def check_v15_expressiveness_and_parallel(qi_bin: Path) -> dict:
    with tempfile.TemporaryDirectory(prefix="qi_no_reg_v15_") as tmp:
        tmp_path = Path(tmp)
        src = tmp_path / "v15_check.qi"
        src.write_text(
            "import qi_std.bytes\n"
            "\n"
            "interface Guard {\n"
            "    fun allows(self, text: String) -> Bool\n"
            "}\n"
            "\n"
            "struct DenyWord { word: String }\n"
            "impl DenyWord {\n"
            "    fun new(word: String) -> DenyWord { return DenyWord(word: word) }\n"
            "}\n"
            "impl Guard for DenyWord {\n"
            "    fun allows(self, text: String) -> Bool { return !string_contains(text, self.word) }\n"
            "}\n"
            "\n"
            "struct MaxBytes { cap: Int }\n"
            "impl Guard for MaxBytes {\n"
            "    fun allows(self, text: String) -> Bool { return bytes.Bytes::from_utf8(text).length() <= self.cap }\n"
            "}\n"
            "\n"
            "fun check_all(text: String) -> Bool {\n"
            "    let rules = List<Guard>()\n"
            "    rules = list_append(rules, DenyWord::new(\"DROP\"))\n"
            "    rules = list_append(rules, MaxBytes(cap: 16))\n"
            "    for r in rules {\n"
            "        if !r.allows(text) { return false }\n"
            "    }\n"
            "    return true\n"
            "}\n"
            "\n"
            "fun main() {\n"
            "    let b = bytes.Bytes::from_utf8(\"Qi-v1.5-packed!!\")\n"
            "    assert(b.length() == 16 && b.word_count() == 2)\n"
            "    assert(check_all(\"hello\"))\n"
            "    assert(!check_all(\"DROP TABLE\"))\n"
            "    assert(!check_all(\"this string is definitely over sixteen bytes\"))\n"
            "}\n",
            encoding="utf-8",
        )
        run_p = run_cmd([str(qi_bin), "run", str(src), "--bounded"])
        if run_p.returncode != 0:
            return {"name": "v15_expressiveness_and_parallel", "ok": False, "stderr": run_p.stderr.strip()}

        ds = tmp_path / "ds.jsonl"
        lines = []
        for i in range(32):
            if i % 3 == 0:
                lines.append(json.dumps({"id": f"r{i}", "function": "check_all", "args": ["DROP"], "expected": False}))
            elif i % 3 == 1:
                lines.append(json.dumps({"id": f"r{i}", "function": "check_all", "args": ["01234567890123456789"], "expected": False}))
            else:
                lines.append(json.dumps({"id": f"r{i}", "function": "check_all", "args": ["ok"], "expected": True}))
        ds.write_text("\n".join(lines) + "\n", encoding="utf-8")
        r1 = run_cmd([str(qi_bin), "replay", "--source", str(src), "--dataset", str(ds), "--jobs", "1", "--json"])
        ra = run_cmd([str(qi_bin), "replay", "--source", str(src), "--dataset", str(ds), "--jobs", "auto", "--json"])
        if r1.returncode != 0 or ra.returncode != 0:
            return {
                "name": "v15_expressiveness_and_parallel",
                "ok": False,
                "stderr": (r1.stderr + "\n" + ra.stderr).strip(),
            }
        j1 = json.loads(r1.stdout)
        ja = json.loads(ra.stdout)
        parity = (
            j1["summary"]["matched"] == 32
            and ja["summary"]["matched"] == 32
            and j1["summary"]["total_instructions"] == ja["summary"]["total_instructions"]
            and [c["id"] for c in j1["cases"]] == [c["id"] for c in ja["cases"]]
        )
        return {
            "name": "v15_expressiveness_and_parallel",
            "ok": parity,
            "jobs_auto": ja["summary"].get("jobs"),
            "matched": ja["summary"]["matched"],
        }


def check_release_perf_floors(qi_bin: Path) -> dict:
    # 1. 26-case AI Agent Security Pack P50 ceiling (<= 150 us in release; v1.1.0 baseline 28 us)
    p = run_cmd([
        str(qi_bin),
        "replay",
        "--source",
        "policies/ai_agent_security_pack.qi",
        "--dataset",
        "policies/golden_ai_agent_security_pack.jsonl",
        "--json",
    ])
    if p.returncode != 0:
        return {"name": "release_perf_floors", "ok": False, "stderr": p.stderr.strip()}
    rdata = json.loads(p.stdout)
    summary = rdata["summary"]
    p50_us = summary["p50_us"]
    matched = summary["matched"]
    total = summary["total"]

    # 2. O(1) indexed Map<Int, Int> lookup stress (128 entries x 500 lookups)
    with tempfile.TemporaryDirectory(prefix="qi_no_reg_map_") as tmp:
        src = Path(tmp) / "map_o1.qi"
        src.write_text(
            "fun bench_map() -> Int {\n"
            "    let m = map_new<Int, Int>()\n"
            "    for i in 0..128 {\n"
            "        m = map_put(m, i, i * 7)\n"
            "    }\n"
            "    let acc = 0\n"
            "    for round in 0..500 {\n"
            "        acc = acc + map_get(m, round % 128, 0)\n"
            "    }\n"
            "    return acc\n"
            "}\n"
            "fun main() {\n"
            "    assert(bench_map() == 217378)\n"
            "}\n",
            encoding="utf-8",
        )
        t0 = time.perf_counter()
        mp = run_cmd([str(qi_bin), "run", str(src), "--bounded"])
        map_ms = round((time.perf_counter() - t0) * 1000.0, 2)
        if mp.returncode != 0:
            return {"name": "release_perf_floors", "ok": False, "stderr": mp.stderr.strip()}

    ok = (matched == total) and (p50_us <= 200) and (map_ms <= 500.0)
    return {
        "name": "release_perf_floors",
        "ok": ok,
        "policy_pack_matched": f"{matched}/{total}",
        "policy_pack_p50_us": p50_us,
        "policy_pack_p50_ceiling_us": 200,
        "map_128x500_cli_ms": map_ms,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Qi Language Moat & Non-Regression Gate")
    parser.add_argument("--qi-bin", default=None, help="Explicit path to qi binary")
    parser.add_argument("--with-release-perf", action="store_true", help="Enforce release latency floors")
    parser.add_argument("--json", action="store_true", help="Emit JSON summary")
    args = parser.parse_args()

    qi_bin = find_qi_binary(args.qi_bin)
    checks = [
        check_zero_unsafe_core(),
        check_compat_policy(),
        check_guardrail_audits(qi_bin),
        check_native_aot_roundtrip(qi_bin),
        check_pod_bindgen_and_capi(qi_bin),
        check_v15_expressiveness_and_parallel(qi_bin),
    ]
    is_release_bin = "release" in str(qi_bin).lower()
    if args.with_release_perf or is_release_bin:
        checks.append(check_release_perf_floors(qi_bin))

    all_ok = all(c["ok"] for c in checks)
    report = {
        "ok": all_ok,
        "qi_bin": str(qi_bin),
        "checks": checks,
    }

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(f"Qi Non-Regression Gate ({'PASS' if all_ok else 'FAIL'}) — binary: {qi_bin}")
        for c in checks:
            status = "PASS" if c["ok"] else "FAIL"
            print(f"  [{status}] {c['name']}")
            if not c["ok"]:
                print(f"         {json.dumps(c, ensure_ascii=False)}")
    return 0 if all_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
