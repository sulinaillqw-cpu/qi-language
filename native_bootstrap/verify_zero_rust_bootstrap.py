#!/usr/bin/env python3
"""100% Zero-Rust Pure-Jin + Pure-Qi Self-Hosting Bootstrap & Fixpoint Verification.

Proves end-to-end:
  1. Pure-Jin native binaries (`qi-native.exe`, `qi_runtime_jin.dll`) import strictly OS
     `kernel32.dll` / `shell32.dll` (0 Rust, 0 CRT, 0 third-party DLLs).
  2. Cleanroom environment with `cargo` / `rustc` COMPLETELY STRIPPED from PATH:
       - Stage 2 (`C1 -> C2`): `qi-native.exe compile qic_c1.lybc qic.qi qic_c2.lybc`
       - Stage 3 (`C2 -> C3`): `qi-native.exe compile qic_c2.lybc qic.qi qic_c3.lybc`
       - Fixpoint Proof: `SHA-256(qic_c2.lybc) == SHA-256(qic_c3.lybc)` BYTE-FOR-BYTE!
  3. Real User `.qi` Compilation & Execution on `qic_c3.lybc` + `qi-native.exe` + `qi_runtime_jin.dll`
     (ZERO Rust involved in compiling OR executing the user program!).
  4. Cross-verifier compatibility: verifies that `.lybc` v16 emitted by Pure-Qi `qic_c3.lybc`
     also passes the strict `lyi_build` / `lyi_bytecode::verifier` (`qi run-artifact`).
"""
import ctypes
import hashlib
import os
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(r"F:\qi语言")
NB = ROOT / "native_bootstrap"
OUT = NB / "out"
QIC_SRC = NB / "qi_compiler" / "qic.qi"
QI_NATIVE = OUT / "qi-native.exe"
QI_JIN_DLL = OUT / "qi_runtime_jin.dll"
QI_RUST_EXE = ROOT / "target" / "release" / "qi.exe"


def cleanroom_no_rust_env() -> dict[str, str]:
    env = os.environ.copy()
    parts = [p for p in env.get("PATH", "").split(os.pathsep) if "cargo" not in p.lower() and "rust" not in p.lower()]
    env["PATH"] = os.pathsep.join(parts)
    assert shutil.which("cargo", path=env["PATH"]) is None, "cargo leaked into cleanroom PATH!"
    assert shutil.which("rustc", path=env["PATH"]) is None, "rustc leaked into cleanroom PATH!"
    return env


def parse_pe_imports(path: Path) -> list[str]:
    data = path.read_bytes()
    e_lfanew = struct.unpack_from("<I", data, 0x3C)[0]
    assert data[e_lfanew : e_lfanew + 4] == b"PE\0\0"
    n_sec = struct.unpack_from("<H", data, e_lfanew + 6)[0]
    opt_sz = struct.unpack_from("<H", data, e_lfanew + 20)[0]
    opt_off = e_lfanew + 24
    imp_rva, imp_sz = struct.unpack_from("<II", data, opt_off + 120)
    if imp_rva == 0 or imp_sz == 0:
        return []
    sec_off = opt_off + opt_sz
    sections = []
    for i in range(n_sec):
        s = sec_off + i * 40
        vsz, va, rsz, ra = struct.unpack_from("<IIII", data, s + 8)
        sections.append((va, max(vsz, rsz), ra))

    def rva_to_off(rva: int) -> int:
        for va, sz, ra in sections:
            if va <= rva < va + sz:
                return ra + (rva - va)
        raise ValueError(f"RVA not found: 0x{rva:x}")

    off = rva_to_off(imp_rva)
    dlls: list[str] = []
    while True:
        orig_ft, ts, fwd, name_rva, ft = struct.unpack_from("<IIIII", data, off)
        if orig_ft == 0 and name_rva == 0 and ft == 0:
            break
        noff = rva_to_off(name_rva)
        end = data.index(b"\0", noff)
        dlls.append(data[noff:end].decode("ascii").lower())
        off += 20
    return sorted(set(dlls))


def build_stage1_seed(out_c1: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="qi_c1_seed_") as td:
        proj = Path(td)
        (proj / "src").mkdir()
        (proj / "qi.toml").write_text('[project]\nname = "qic"\nversion = "1.9.0"\nentry = "src/main.qi"\n', encoding="utf-8")
        (proj / "src" / "main.qi").write_text(QIC_SRC.read_text(encoding="utf-8"), encoding="utf-8")
        if out_c1.exists():
            out_c1.unlink()
        p = subprocess.run([str(QI_RUST_EXE), "build", "--out", str(out_c1)], cwd=str(proj), capture_output=True, text=True)
        if p.returncode != 0:
            raise RuntimeError(f"Stage-1 seed build failed:\n{p.stdout}\n{p.stderr}")


def run_no_rust(cmd: list[str], env: dict[str, str]) -> str:
    p = subprocess.run(cmd, env=env, capture_output=True, text=True, encoding="utf-8")
    if p.returncode != 0:
        raise RuntimeError(f"Command failed (rc={p.returncode}): {' '.join(cmd)}\nSTDOUT:\n{p.stdout}\nSTDERR:\n{p.stderr}")
    return p.stdout


def main():
    print("================================================================================")
    print("  QI + JIN ZERO-RUST SELF-HOSTING BOOTSTRAP & FIXPOINT PROOF (C1 -> C2 == C3)")
    print("================================================================================\n")

    # 1. PE Import Table Audit
    print(">>> [1/6] Auditing PE Import Tables of Pure-Jin Binaries...")
    allowed = {"kernel32.dll", "shell32.dll"}
    for bin_p in (QI_NATIVE, QI_JIN_DLL):
        imps = parse_pe_imports(bin_p)
        print(f"  {bin_p.name:20s} | {bin_p.stat().st_size:>7,} B | imports={imps}")
        assert set(imps).issubset(allowed)
    print("  PASS: Strictly OS kernel32.dll/shell32.dll (0% Rust, 0% CRT)!\n")

    # 2. Build one-time Stage-1 seed `qic_c1.lybc`
    c1_path = OUT / "qic_c1.lybc"
    c2_path = OUT / "qic_c2.lybc"
    c3_path = OUT / "qic_c3.lybc"
    for p in (c1_path, c2_path, c3_path, OUT / "qic_c1.qi.json"):
        if p.exists():
            p.unlink()
    print(">>> [2/6] Preparing Stage-1 Bootstrap Seed `qic_c1.lybc`...")
    build_stage1_seed(c1_path)
    print(f"  qic_c1.lybc size = {c1_path.stat().st_size:,} B (sha256={hashlib.sha256(c1_path.read_bytes()).hexdigest()[:16]}...)\n")

    # 3. Cleanroom NO-RUST Self-Hosting Fixpoint: C1 -> C2 -> C3
    env = cleanroom_no_rust_env()
    print(">>> [3/6] Entering NO-RUST Cleanroom (cargo=None, rustc=None) -> Running C1 -> C2 -> C3...")
    out_c2 = run_no_rust([str(QI_NATIVE), "compile", str(c1_path), str(QIC_SRC), str(c2_path)], env)
    kv2 = dict(line.split("=", 1) for line in out_c2.strip().splitlines() if "=" in line)
    print(f"  Stage 2 (C1 -> C2): {int(kv2['out_bytes']):,} B | {int(kv2['instructions']):,} ins | {kv2['elapsed_ms']} ms | sha256={kv2['sha256']}")

    out_c3 = run_no_rust([str(QI_NATIVE), "compile", str(c2_path), str(QIC_SRC), str(c3_path)], env)
    kv3 = dict(line.split("=", 1) for line in out_c3.strip().splitlines() if "=" in line)
    print(f"  Stage 3 (C2 -> C3): {int(kv3['out_bytes']):,} B | {int(kv3['instructions']):,} ins | {kv3['elapsed_ms']} ms | sha256={kv3['sha256']}")

    sha_c2 = run_no_rust([str(QI_NATIVE), "sha256", str(c2_path)], env).strip()
    sha_c3 = run_no_rust([str(QI_NATIVE), "sha256", str(c3_path)], env).strip()
    assert sha_c2 == sha_c3, f"FIXPOINT MISMATCH!\n  C2={sha_c2}\n  C3={sha_c3}"
    assert c2_path.read_bytes() == c3_path.read_bytes(), "C2 and C3 bytes differ!"
    print(f"  [PASS] FIXPOINT PROVEN: SHA-256(C2) == SHA-256(C3) == {sha_c3} (BYTE-FOR-BYTE IDENTICAL!)\n")

    # 4. Compile & execute a real user `.qi` program using ONLY `qi-native.exe` + `qic_c3.lybc` (0% Rust!)
    print(">>> [4/6] Compiling & Running Real User `.qi` Program on 100% Zero-Rust Stack (qic_c3 + qi-native)...")
    user_qi = r"""
@repr(c, size = 24)
struct Point3 {
    x: Int
    y: Int
    z: Int
}

fun step_point(p: Point3) -> Point3 {
    return Point3(x: p.x + p.y, y: p.y * 2, z: p.z ^ 255)
}

fun fib(n: Int) -> Int {
    if n <= 1 { return n }
    return fib(n - 1) + fib(n - 2)
}

fun lcg_10k(seed: Int) -> Int {
    let x = seed
    let i = 0
    while i < 10000 {
        x = ((x * 1664525) + 1013904223) & 2147483647
        i = i + 1
    }
    return x
}

fun list_and_sha(seed: Int) -> Int {
    let xs = List<Int>()
    let i = 0
    while i < 16 {
        xs = list_append(xs, i * i)
        i = i + 1
    }
    xs = list_set(xs, 5, 1000)
    let h = crypto_sha256("pure-jin-qi-" + int_to_string(seed))
    let ok = if string_length(h) == 64 { 1 } else { 0 }
    return xs[5] + xs[10] + list_length(xs) + ok
}

fun main() {
    assert(fib(10) == 55)
    assert(list_and_sha(7) == 1117)
}
"""
    with tempfile.TemporaryDirectory(prefix="qi_user_norust_") as td:
        user_src = Path(td) / "user_app.qi"
        user_lybc = Path(td) / "user_app.lybc"
        user_src.write_text(user_qi, encoding="utf-8")

        c_out = run_no_rust([str(QI_NATIVE), "compile", str(c3_path), str(user_src), str(user_lybc)], env)
        kvu = dict(line.split("=", 1) for line in c_out.strip().splitlines() if "=" in line)
        print(f"  Compiled user_app.qi -> user_app.lybc ({kvu['out_bytes']}B in {kvu['elapsed_ms']}ms, 0% Rust)")

        # Run fib(20), lcg_10k(12345), list_and_sha(7) on Pure-Jin qi-native.exe
        r_fib = dict(l.split("=", 1) for l in run_no_rust([str(QI_NATIVE), "run-lybc", str(user_lybc), "fib", "20"], env).strip().splitlines() if "=" in l)
        assert int(r_fib["result_i64"]) == 6765
        r_lcg = dict(l.split("=", 1) for l in run_no_rust([str(QI_NATIVE), "run-lybc", str(user_lybc), "lcg_10k", "12345"], env).strip().splitlines() if "=" in l)
        assert int(r_lcg["result_i64"]) == 646165961
        r_sha = dict(l.split("=", 1) for l in run_no_rust([str(QI_NATIVE), "run-lybc", str(user_lybc), "list_and_sha", "7"], env).strip().splitlines() if "=" in l)
        assert int(r_sha["result_i64"]) == 1117

        # Also test 24B Point3 POD call via Pure-Jin qi_runtime_jin.dll!
        lib = ctypes.CDLL(str(QI_JIN_DLL))
        def bind(name):
            fn = getattr(lib, name)
            fn.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t), ctypes.c_void_p, ctypes.c_uint64]
            fn.restype = ctypes.c_int32
            return fn
        def call(fn, inp, cap=128):
            ob = ctypes.create_string_buffer(cap)
            ol = ctypes.c_size_t(0)
            rc = fn(inp, len(inp), ob, cap, ctypes.byref(ol), None, 0)
            return rc, ob.raw[: ol.value]
        rc, ld = call(bind("jin_pod_v1_qi_load_lybc"), user_lybc.read_bytes())
        assert rc == 0
        ph = struct.unpack("<qqqq", ld)[0]
        rc, fd = call(bind("jin_pod_v1_qi_find_function"), struct.pack("<q", ph) + b"step_point")
        assert rc == 0
        fn_id, pcnt, insz, outsz = struct.unpack("<qqqq", fd)
        assert (insz, outsz) == (24, 24)
        rc, pod_out = call(bind("jin_pod_v1_qi_invoke_pod"), struct.pack("<qqqqqq", ph, fn_id, 100000, 10, 20, 15))
        assert rc == 0 and struct.unpack("<qqq", pod_out) == (30, 40, 240)
        rc, fr = call(bind("jin_pod_v1_qi_free_program"), struct.pack("<q", ph))
        assert rc == 0 and struct.unpack("<q", fr)[0] == 0
        print("  [PASS] fib(20)=6765, lcg_10k(12345)=646165961, list_and_sha(7)=1117, Point3 POD=(30,40,240), live_handles=0!\n")

        # 5. v1.9.0 Pre-v2.0 Milestone: Compile & Run `enum`/`match`/`Float`/`const`/`@layout(c)` + REAL `jin_snap_guard.qi` (0% Rust!)
        print(">>> [5/6] Testing v1.9.0 Zero-Rust Features (`enum`/`match`/`Float`/`const`/`@layout(c)`) & REAL `jin_snap_guard.qi`...")
        v19_qi = r"""
pub const SCALE_F: Float = 2.5
pub const BASE_MASK: Int = 0xFF | (1 << 8)
pub const ENABLED: Bool = true
pub const TAG_PREFIX: String = "qi-" + "v19"

@layout(c, size = 24)
struct ScaledVec {
    tag: Int
    x: Float
    y: Float
}

enum Verdict {
    Allow(Int)
    Score(Float, String)
    Deny
}

pub fun eval_verdict(v: Verdict) -> Int {
    match v {
        Verdict::Allow(code) => {
            return code + BASE_MASK
        }
        Verdict::Score(val, label) => {
            let scaled = (val * SCALE_F) - 0.5
            let bonus = if label == TAG_PREFIX && ENABLED { 10 } else { 0 }
            return float_to_int(scaled) + bonus
        }
        Verdict::Deny => {
            return -1
        }
    }
}

pub fun test_v19(seed: Int) -> Int {
    let a = eval_verdict(Verdict::Allow(seed))
    let b = eval_verdict(Verdict::Score(int_to_float(4), "qi-v19"))
    let c = eval_verdict(Verdict::Deny)
    let sv = ScaledVec(tag: a, x: -1.5, y: 3.5)
    let ok = if sv.x + sv.y == 2.0 && sv.x < sv.y { 1 } else { 0 }
    return a + b + c + ok
}

fun main() {
    assert(test_v19(10) == 540)
    println("V19_ZERO_RUST_FEATURES_OK")
}
"""
        v19_src = Path(td) / "v19_features.qi"
        v19_lybc = Path(td) / "v19_features.lybc"
        v19_src.write_text(v19_qi, encoding="utf-8")
        c_v19 = run_no_rust([str(QI_NATIVE), "compile", str(c3_path), str(v19_src), str(v19_lybc)], env)
        kv19 = dict(line.split("=", 1) for line in c_v19.strip().splitlines() if "=" in line)
        r_v19 = dict(l.split("=", 1) for l in run_no_rust([str(QI_NATIVE), "run-lybc", str(v19_lybc), "test_v19", "10"], env).strip().splitlines() if "=" in l)
        assert int(r_v19["result_i64"]) == 540, f"unexpected v19 result: {r_v19}"

        # Negative test: wrong `@layout(c, size = 16)` on 24B struct must fail with QI4602!
        bad_layout_src = Path(td) / "bad_layout.qi"
        bad_layout_lybc = Path(td) / "bad_layout.lybc"
        bad_layout_src.write_text("@layout(c, size = 16)\nstruct Bad { a: Int\nb: Float\nc: Int }\nfun main() {}\n", encoding="utf-8")
        p_bad = subprocess.run([str(QI_NATIVE), "compile", str(c3_path), str(bad_layout_src), str(bad_layout_lybc)], env=env, capture_output=True, text=True)
        assert p_bad.returncode != 0 and "QI4602" in (p_bad.stdout + p_bad.stderr), f"expected QI4602 size error, got: {p_bad.stdout} {p_bad.stderr}"

        # Compile & execute REAL `policies/packs/jin_snap_guard.qi` with 0% Rust!
        snap_src = ROOT / "policies" / "packs" / "jin_snap_guard.qi"
        snap_lybc = Path(td) / "jin_snap_guard.lybc"
        c_snap = run_no_rust([str(QI_NATIVE), "compile", str(c3_path), str(snap_src), str(snap_lybc)], env)
        kv_snap = dict(line.split("=", 1) for line in c_snap.strip().splitlines() if "=" in line)
        print(f"  Compiled REAL jin_snap_guard.qi -> {kv_snap['out_bytes']} B in {kv_snap['elapsed_ms']} ms (0% Rust)")

        # Invoke ALL 6 SnapGuardPod64 -> SnapGuardDecision32 cases via Pure-Jin qi_runtime_jin.dll!
        rc, ld_s = call(bind("jin_pod_v1_qi_load_lybc"), snap_lybc.read_bytes())
        assert rc == 0
        ph_s = struct.unpack("<qqqq", ld_s)[0]
        rc, fd_s = call(bind("jin_pod_v1_qi_find_function"), struct.pack("<q", ph_s) + b"guard_snap")
        assert rc == 0
        fn_s, pcnt_s, insz_s, outsz_s = struct.unpack("<qqqq", fd_s)
        assert (insz_s, outsz_s) == (64, 32), f"expected 64->32 POD, got {(insz_s, outsz_s)}"
        good_magic = 0x31504753 | (1 << 32)
        snap_cases = [
            # (magic_ver, has_lic, src_files, changed, large_art, src_bytes, max_lines, large_mb) -> (allowed, reason)
            ((good_magic, 1, 42, 5, 1, 120000, 650, 12), (1, 0, 650, 1)),
            ((good_magic, 0, 42, 5, 1, 120000, 650, 12), (0, 1, 650, 1)),
            ((good_magic, 1, 42, 5, 1, 120000, 2500, 12), (0, 2, 2500, 1)),
            ((good_magic, 1, 42, 5, 9, 120000, 650, 12), (0, 3, 650, 1)),
            ((good_magic, 1, 42, 5, 1, 120000, 650, 300), (0, 4, 650, 1)),
            ((0xDEADBEEF, 1, 42, 5, 1, 120000, 650, 12), (0, 5, 650, 1)),
        ]
        for fields_in, expected_out in snap_cases:
            payload = struct.pack("<qqq", ph_s, fn_s, 100000) + struct.pack("<8q", *fields_in)
            rc, out_s = call(bind("jin_pod_v1_qi_invoke_pod"), payload)
            assert rc == 0 and struct.unpack("<4q", out_s) == expected_out, f"mismatch for {fields_in}: got {struct.unpack('<4q', out_s)}"
        rc, fr_s = call(bind("jin_pod_v1_qi_free_program"), struct.pack("<q", ph_s))
        assert rc == 0 and struct.unpack("<q", fr_s)[0] == 0
        print(f"  [PASS] v1.9.0 enum/match/Float/const/@layout(c) ({kv19['out_bytes']} B) + REAL jin_snap_guard.qi (6/6 POD cases, live_handles=0)!\n")

        # 6. Cross-verify Pure-Qi emitted `.lybc` v16 against strict Rust `qi run-artifact` verifier!
        print(">>> [6/6] Cross-Verifying ALL Pure-Qi Emitted `.lybc` v16 Artifacts Against Strict Reference Verifier (`qi run-artifact`)...")
        for name_tag, lybc_p, expected_stdout in [
            ("user_app.lybc", user_lybc, ""),
            ("v19_features.lybc", v19_lybc, "V19_ZERO_RUST_FEATURES_OK"),
            ("jin_snap_guard.lybc", snap_lybc, "JIN_SNAP_GUARD_OK"),
            ("qic_c3.lybc", c3_path, ""),
        ]:
            p_ref = subprocess.run([str(QI_RUST_EXE), "run-artifact", str(lybc_p)], capture_output=True, text=True)
            assert p_ref.returncode == 0, f"Reference verifier rejected {name_tag}!\n{p_ref.stdout}\n{p_ref.stderr}"
            if expected_stdout:
                assert expected_stdout in p_ref.stdout, f"Missing expected stdout `{expected_stdout}` in {name_tag}: {p_ref.stdout}"
        print("  [PASS] ALL 4 Pure-Qi emitted `.lybc` v16 artifacts (`user_app`, `v19_features`, `jin_snap_guard`, `qic_c3`) passed strict `lyi_build`/`lyi_bytecode` verification!\n")

    print("================================================================================")
    print("  100% ZERO-RUST PURE-JIN + PURE-QI SELF-HOSTING FOUNDATION VERIFIED ALL GREEN!")
    print("================================================================================")


if __name__ == "__main__":
    main()
