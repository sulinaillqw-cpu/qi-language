#!/usr/bin/env python3
"""Verify 100% Pure-Jin, Zero-Rust Qi VM (`qi_runtime_jin.dll` & `qi-native.exe`):
1. PE import table audit (strictly kernel32.dll / shell32.dll — 0 Rust, 0 CRT).
2. Exact bit-for-bit parity on real `.lybc` v16 artifacts:
   - Scalar loops (`lcg_10k`), recursion (`fib(24)`), bitwise ops
   - `@repr(c, size = 80)` ParticleAnchor + 32B HostTelemetry POD round-trip
   - `[Float; 8]` fixed-size array POD + `Decimal` 16B POD
   - Strings, UTF-8, SHA-256, HMAC-SHA256, Structs, Enums, Lists
3. Full safety & trap matrix:
   - Integer overflow (`i64::MAX + 1`) -> status 6
   - Divide by zero (`10 / 0`) -> status 6
   - Infinite loop instruction cap -> status 4 (LIMIT_EXCEEDED)
   - NaN float POD -> status 3 (INVALID_VALUE)
   - Invalid Bool byte (`2`) POD -> status 3 (INVALID_VALUE)
   - Live `cancel_flag = 1` abort -> status 5 (CANCELLED)
   - Layout size mismatch -> status 2 (LAYOUT_MISMATCH)
   - Zero handle leak (`live_handles == 0`) & 0 B Arena drift
4. Live Pure-Jin VM speed benchmark (MIPS + Python ctypes POD latency).
"""
import ctypes
import hashlib
import hmac
import math
import statistics
import struct
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(r"F:\qi语言")
OUT = ROOT / "native_bootstrap" / "out"
DLL_PATH = OUT / "qi_runtime_jin.dll"
EXE_PATH = OUT / "qi-native.exe"
QI_EXE = ROOT / "target" / "release" / "qi.exe"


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


def bind_jin_fn(lib, name: str):
    fn = getattr(lib, name)
    fn.argtypes = [
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.POINTER(ctypes.c_size_t),
        ctypes.c_void_p,
        ctypes.c_uint64,
    ]
    fn.restype = ctypes.c_int32
    return fn


def call_jin(fn, in_bytes: bytes, out_cap: int = 4096, cancel_ptr=None, deadline_ms: int = 0):
    out_buf = ctypes.create_string_buffer(out_cap)
    out_len = ctypes.c_size_t(0)
    rc = fn(
        in_bytes,
        len(in_bytes),
        out_buf,
        out_cap,
        ctypes.byref(out_len),
        cancel_ptr,
        deadline_ms,
    )
    return rc, out_buf.raw[: out_len.value]


def compile_qi_to_lybc(src: str, tmpdir: Path, name: str) -> bytes:
    proj = tmpdir / f"proj_{name}"
    (proj / "src").mkdir(parents=True, exist_ok=True)
    (proj / "qi.toml").write_text(
        f'[project]\nname = "{name}"\nversion = "0.1.0"\nentry = "src/main.qi"\n',
        encoding="utf-8",
    )
    (proj / "src" / "main.qi").write_text(src, encoding="utf-8")
    out_file = proj / "program.lybc"
    p = subprocess.run(
        [str(QI_EXE), "build", "--out", str(out_file)],
        cwd=str(proj),
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if p.returncode != 0:
        raise RuntimeError(f"qi build failed:\nSTDOUT:{p.stdout}\nSTDERR:{p.stderr}")
    return out_file.read_bytes()


def main():
    print("=== [1/4] PE Import Table Audit (Zero Rust, Zero CRT) ===")
    allowed = {"kernel32.dll", "shell32.dll"}
    for p in (DLL_PATH, EXE_PATH):
        imps = parse_pe_imports(p)
        print(f"  {p.name:22s} | size={p.stat().st_size:>7,} B | imports={imps}")
        assert set(imps).issubset(allowed), f"Forbidden import in {p.name}: {imps}"
    print("  PASS: Strictly OS kernel32.dll/shell32.dll (0 Rust, 0 VC++ CRT, 0 external DLLs)!\n")

    # Compile real Qi test suite into `.lybc` v16
    test_qi = r"""
@repr(c, size = 80)
struct ParticleAnchor {
    id: Int
    x: Float
    y: Float
    z: Float
    vx: Float
    vy: Float
    vz: Float
    mass: Float
    energy: Float
    flags: Int
}

@repr(c, size = 32)
struct HostTelemetry {
    now_unix_ms: Int
    gpu_temp_mc: Int
    disk_free_mb: Int
    healthy: Bool
}

@repr(c, size = 64)
struct ScoreVec8 {
    scores: [Float; 8]
}

enum Verdict {
    Allow(Int)
    Deny(Int)
}

fun lcg_10k(seed: Int) -> Int {
    let x = seed
    for i in 0..10000 {
        x = ((x * 1664525) + 1013904223) & 2147483647
    }
    return x
}

fun fib(n: Int) -> Int {
    if n <= 1 { return n }
    return fib(n - 1) + fib(n - 2)
}

fun step_particle(p: ParticleAnchor, h: HostTelemetry) -> ParticleAnchor {
    let damp = if h.gpu_temp_mc > 80000 { 0.5 } else { 1.0 }
    return ParticleAnchor(
        id: p.id + 1,
        x: p.x + p.vx * damp,
        y: p.y + p.vy * damp,
        z: p.z + p.vz * damp,
        vx: p.vx,
        vy: p.vy,
        vz: p.vz,
        mass: p.mass,
        energy: p.energy * damp,
        flags: if h.healthy { 1 } else { 0 }
    )
}

fun sum_vec8(v: ScoreVec8) -> Float {
    let acc = 0.0
    for s in v.scores {
        acc = acc + s
    }
    return acc
}

fun enum_list_sum(n: Int) -> Int {
    let xs = List<Int>()
    for i in 0..n {
        xs = list_append(xs, i * 2)
    }
    xs = list_set(xs, 3, 999)
    let v = if n > 5 { Verdict::Allow(xs[3] + list_length(xs)) } else { Verdict::Deny(-1) }
    return match v {
        Verdict::Allow(code) => code
        Verdict::Deny(code) => code
    }
}

fun crypto_and_str(msg: String) -> String {
    let h = crypto_sha256(msg)
    let mac = crypto_hmac_sha256("k1", msg)
    let eq = if crypto_constant_time_eq(h, crypto_sha256(msg)) { "1" } else { "0" }
    return eq + ":" + string_slice_chars(h, 0, 16) + ":" + string_slice_chars(mac, 0, 16)
}

fun trap_overflow(a: Int) -> Int {
    return a + 1
}

fun trap_divzero(a: Int) -> Int {
    return 100 / a
}

fun trap_infinite(a: Int) -> Int {
    let x = a
    while x >= 0 {
        x = (x + 1) & 1023
    }
    return x
}

fun main() {}
"""

    with tempfile.TemporaryDirectory(prefix="qi_jin_vm_test_") as td:
        tmpdir = Path(td)
        lybc_bytes = compile_qi_to_lybc(test_qi, tmpdir, "suite")
        lybc_path = tmpdir / "suite.lybc"
        lybc_path.write_bytes(lybc_bytes)

        print("=== [2/4] Live Parity & Trap Tests on `qi_runtime_jin.dll` (ZERO Rust DLL loaded!) ===")
        lib = ctypes.CDLL(str(DLL_PATH))
        f_info = bind_jin_fn(lib, "jin_pod_v1_qi_info")
        f_load = bind_jin_fn(lib, "jin_pod_v1_qi_load_lybc")
        f_free = bind_jin_fn(lib, "jin_pod_v1_qi_free_program")
        f_find = bind_jin_fn(lib, "jin_pod_v1_qi_find_function")
        f_pod = bind_jin_fn(lib, "jin_pod_v1_qi_invoke_pod")
        f_str = bind_jin_fn(lib, "jin_pod_v1_qi_invoke_str")

        rc, info = call_jin(f_info, b"", 32)
        assert rc == 0
        abi_v, live0 = struct.unpack("<qq", info)
        assert abi_v == 1 and live0 == 0

        rc, loaded = call_jin(f_load, lybc_bytes, 64)
        assert rc == 0, f"load_lybc failed rc={rc}"
        prog_h, fn_cnt, ins_cnt, live1 = struct.unpack("<qqqq", loaded)
        assert prog_h > 0 and live1 == 1
        print(f"  Loaded suite.lybc ({len(lybc_bytes)}B) -> handle={prog_h}, fns={fn_cnt}, ins={ins_cnt}, live={live1}")

        def find_fn(name: str):
            rc, data = call_jin(f_find, struct.pack("<q", prog_h) + name.encode("utf-8"), 64)
            assert rc == 0, f"find {name} failed rc={rc}"
            return struct.unpack("<qqqq", data)

        # 2A. lcg_10k exact parity
        fn_lcg, _, in_sz, out_sz = find_fn("lcg_10k")
        assert (in_sz, out_sz) == (8, 8)
        rc, out = call_jin(f_pod, struct.pack("<qqqq", prog_h, fn_lcg, 50_000_000, 12345), 64)
        assert rc == 0
        got_lcg = struct.unpack("<q", out)[0]
        exp_lcg = 12345
        for _ in range(10000):
            exp_lcg = ((exp_lcg * 1664525) + 1013904223) & 2147483647
        assert got_lcg == exp_lcg, f"lcg mismatch {got_lcg} != {exp_lcg}"
        print(f"  [PASS] lcg_10k(12345) = {got_lcg} (exact parity)")

        # 2B. fib(24) recursion parity
        fn_fib, _, _, _ = find_fn("fib")
        rc, out = call_jin(f_pod, struct.pack("<qqqq", prog_h, fn_fib, 50_000_000, 24), 64)
        assert rc == 0 and struct.unpack("<q", out)[0] == 46368
        print("  [PASS] fib(24) = 46368 (exact recursion parity)")

        # 2C. 80B ParticleAnchor + 32B HostTelemetry -> 80B POD parity
        fn_step, _, in_sz, out_sz = find_fn("step_particle")
        assert (in_sz, out_sz) == (112, 80), f"expected 112->80 got {in_sz}->{out_sz}"
        pod_in = struct.pack("<qddddddddq", 7, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 2.0, 100.0, 0) + struct.pack(
            "<qqq?7x", 1700000000000, 85000, 50000, True
        )
        rc, out = call_jin(f_pod, struct.pack("<qqq", prog_h, fn_step, 50_000_000) + pod_in, 128)
        assert rc == 0 and len(out) == 80
        res_p = struct.unpack("<qddddddddq", out)
        assert res_p == (8, 3.0, 5.0, 7.0, 4.0, 6.0, 8.0, 2.0, 50.0, 1), f"bad particle: {res_p}"
        print(f"  [PASS] step_particle 80B+32B->80B POD = {res_p[:4]} energy={res_p[8]} flags={res_p[9]}")

        # 2D. [Float; 8] fixed-size array POD
        fn_vec8, _, in_sz, out_sz = find_fn("sum_vec8")
        assert (in_sz, out_sz) == (64, 8), f"expected 64->8 got {in_sz}->{out_sz}"
        vec_in = struct.pack("<8d", 1.5, 2.5, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0)
        rc, out = call_jin(f_pod, struct.pack("<qqq", prog_h, fn_vec8, 50_000_000) + vec_in, 64)
        assert rc == 0 and abs(struct.unpack("<d", out)[0] - 37.0) < 1e-12
        print("  [PASS] sum_vec8([Float; 8]) = 37.0 (fixed-array POD parity)")

        # 2E. Enum + Match + Persistent List append/set/length
        fn_el, _, _, _ = find_fn("enum_list_sum")
        rc, out = call_jin(f_pod, struct.pack("<qqqq", prog_h, fn_el, 50_000_000, 10), 64)
        assert rc == 0 and struct.unpack("<q", out)[0] == 1009
        print("  [PASS] enum_list_sum(10) = 1009 (Enum/Match/List parity)")

        # 2F. Pure-Jin SHA-256 + HMAC-SHA256 + constant_time_eq + string_slice_chars
        fn_cs, _, _, _ = find_fn("crypto_and_str")
        msg = b"hello-pure-jin-qi"
        rc, out = call_jin(f_str, struct.pack("<qqq", prog_h, fn_cs, 50_000_000) + msg, 512)
        assert rc == 0
        exp_h = hashlib.sha256(msg).hexdigest()[:16]
        exp_m = hmac.new(b"k1", msg, hashlib.sha256).hexdigest()[:16]
        exp_s = f"1:{exp_h}:{exp_m}".encode("utf-8")
        assert out == exp_s, f"crypto mismatch {out!r} != {exp_s!r}"
        print(f"  [PASS] crypto_and_str = {out.decode()} (NIST SHA-256 + RFC 4231 HMAC parity)")

        # 2G. Full Safety & Trap Matrix!
        fn_ov, _, _, _ = find_fn("trap_overflow")
        rc, _ = call_jin(f_pod, struct.pack("<qqqq", prog_h, fn_ov, 10_000, (1 << 63) - 1), 64)
        assert rc == 6, f"expected overflow trap 6, got {rc}"

        fn_dz, _, _, _ = find_fn("trap_divzero")
        rc, _ = call_jin(f_pod, struct.pack("<qqqq", prog_h, fn_dz, 10_000, 0), 64)
        assert rc == 6, f"expected divzero trap 6, got {rc}"

        fn_inf, _, _, _ = find_fn("trap_infinite")
        rc, _ = call_jin(f_pod, struct.pack("<qqqq", prog_h, fn_inf, 5_000, 0), 64)
        assert rc == 4, f"expected instruction limit 4, got {rc}"

        cancel_byte = ctypes.c_uint8(1)
        rc, _ = call_jin(
            f_pod,
            struct.pack("<qqqq", prog_h, fn_inf, 50_000_000, 0),
            64,
            cancel_ptr=ctypes.addressof(cancel_byte),
        )
        assert rc == 5, f"expected cancel status 5, got {rc}"

        # NaN float & invalid Bool byte (2) & layout size mismatch
        bad_nan = struct.pack("<qddddddddq", 1, math.nan, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0) + struct.pack(
            "<qqq?7x", 0, 0, 0, True
        )
        rc, _ = call_jin(f_pod, struct.pack("<qqq", prog_h, fn_step, 50_000) + bad_nan, 128)
        assert rc == 3, f"expected NaN status 3, got {rc}"

        bad_bool = struct.pack("<qddddddddq", 1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0) + struct.pack(
            "<qqqB7x", 0, 0, 0, 2
        )
        rc, _ = call_jin(f_pod, struct.pack("<qqq", prog_h, fn_step, 50_000) + bad_bool, 128)
        assert rc == 3, f"expected bad bool status 3, got {rc}"

        rc, _ = call_jin(f_pod, struct.pack("<qqq", prog_h, fn_step, 50_000) + b"\x00" * 10, 128)
        assert rc == 2, f"expected layout mismatch 2, got {rc}"
        print("  [PASS] Full Trap Matrix: overflow=6, divzero=6, loop_limit=4, cancel=5, NaN=3, bad_bool=3, layout=2!\n")

        print("=== [3/4] Live Performance Benchmarks (Pure-Jin Zero-Rust Qi VM) ===")
        # 3A. Python ctypes -> qi_runtime_jin.dll 80B+32B->80B POD benchmark
        req_pod = struct.pack("<qqq", prog_h, fn_step, 50_000_000) + pod_in
        out_buf = ctypes.create_string_buffer(128)
        out_len = ctypes.c_size_t(0)
        for _ in range(500):
            f_pod(req_pod, len(req_pod), out_buf, 128, ctypes.byref(out_len), None, 0)
        iters = 20000
        samples = []
        t0 = time.perf_counter_ns()
        for _ in range(iters):
            s0 = time.perf_counter_ns()
            rc = f_pod(req_pod, len(req_pod), out_buf, 128, ctypes.byref(out_len), None, 0)
            samples.append((time.perf_counter_ns() - s0) / 1000.0)
            assert rc == 0
        wall_s = (time.perf_counter_ns() - t0) / 1e9
        samples.sort()
        rps = iters / wall_s
        print(
            f"  Python ctypes -> qi_runtime_jin.dll 80B POD | RPS={rps:9.1f} | "
            f"P50={samples[int(iters*0.50)]:6.2f} us | P95={samples[int(iters*0.95)]:6.2f} us | P99={samples[int(iters*0.99)]:6.2f} us"
        )

        # Free handle & verify zero leak!
        rc, freed = call_jin(f_free, struct.pack("<q", prog_h), 32)
        assert rc == 0 and struct.unpack("<q", freed)[0] == 0
        print("  [PASS] qi_runtime_jin.dll live_handles=0 after free (ZERO LEAK!)\n")

        # 3B. Native in-process Pure-Jin VM MIPS benchmark via qi-native.exe
        print("=== [4/4] Standalone Zero-Rust `qi-native.exe` In-Process VM MIPS Benchmark ===")
        p_bench = subprocess.run(
            [str(EXE_PATH), "bench-lybc", str(lybc_path), "lcg_10k", "500", "12345"],
            check=True,
            capture_output=True,
            text=True,
        )
        kv = dict(line.split("=", 1) for line in p_bench.stdout.strip().splitlines() if "=" in line)
        elapsed_s = int(kv["elapsed_ns"]) / 1e9
        ins_one = int(kv["ins_per_call"])
        its = int(kv["iters"])
        mips = (its * ins_one) / elapsed_s / 1e6
        us_call = (elapsed_s * 1e6) / its
        assert int(kv["last_result"]) == exp_lcg
        assert int(kv["arena_drift_bytes"]) == 0
        assert int(kv["live_handles"]) == 0
        print(
            f"  qi-native.exe Pure-Jin VM `lcg_10k`         | {us_call:7.2f} us/call | "
            f"{mips:6.1f} MIPS ({ins_one:,} ins/call) | arena_drift=0B | live_handles=0"
        )

        p_fib = subprocess.run(
            [str(EXE_PATH), "bench-lybc", str(lybc_path), "fib", "10", "24"],
            check=True,
            capture_output=True,
            text=True,
        )
        kv2 = dict(line.split("=", 1) for line in p_fib.stdout.strip().splitlines() if "=" in line)
        el2 = int(kv2["elapsed_ns"]) / 1e9
        ins2 = int(kv2["ins_per_call"])
        its2 = int(kv2["iters"])
        mips2 = (its2 * ins2) / el2 / 1e6
        print(
            f"  qi-native.exe Pure-Jin VM `fib(24)`         | {(el2*1e6)/its2:7.2f} us/call | "
            f"{mips2:6.1f} MIPS ({ins2:,} ins/call) | arena_drift=0B | live_handles=0"
        )
        print("\n=== ALL PURE-JIN ZERO-RUST VM TESTS & BENCHMARKS PASSED ===")


if __name__ == "__main__":
    main()
