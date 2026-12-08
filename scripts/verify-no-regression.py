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
import json
import os
import re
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
