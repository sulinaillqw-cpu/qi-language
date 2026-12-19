"""Optional host benchmark. Time the Python call including result validation."""
import ctypes
import json
from pathlib import Path
from statistics import median
import struct
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter_ns

from qi_runtime import QiRuntime


def measure(run, expected, calls):
    times = []
    for sample in range(10):
        start = perf_counter_ns()
        for _ in range(calls):
            if run() != expected:
                raise RuntimeError("Incorrect native result")
        if sample:
            times.append((perf_counter_ns() - start) / calls)
    return {"ns_per_call": median(times), "samples_ns": times}


def check_policy(runtime, root):
    # Unlike pcc-bench, this times the exported operation including policy
    # extraction, code generation, input/output copies and releasing the JIT.
    execute = runtime._lib.qi_runtime_dlut_exec_prog_soa
    execute.argtypes = [ctypes.c_int64, ctypes.c_char_p, ctypes.c_int64,
                        ctypes.c_void_p, ctypes.c_void_p, ctypes.c_int64]
    execute.restype = ctypes.c_int64
    name = b"transition_task_state"
    with TemporaryDirectory() as work:
        output = Path(work) / "policy.lybc"
        subprocess.run([root / "native_bootstrap/out/qi-native.exe", "build", "--no-cache",
                        root / "libraries/qi_ext/agent_core/src/lib.qi", "-o", output],
                       stdout=subprocess.PIPE, check=True)
        policy = output.read_bytes()
    with runtime.load_artifact(policy) as program:
        timings = {}
        for n in (1, 7, 8, 9, 73, 8192):
            columns = ctypes.c_int64 * (4 * n)
            args, out = columns(), columns()
            for i in range(n):
                args[i] = 4 if i % 2 == 0 else 7
                args[3 * n + i] = 1
            times = []
            for sample in range(10):
                start = perf_counter_ns()
                rc = execute(program._handle, name, len(name), args, out, n)
                elapsed = perf_counter_ns() - start
                if rc:
                    raise RuntimeError(f"DLUT batch status {rc}")
                if sample:
                    times.append(elapsed)
                for i in range(n):
                    expected = (10, 1, 901, 1) if i % 2 == 0 else (7, 0, 902, 0)
                    if tuple(out[j*n+i] for j in range(4)) != expected:
                        raise RuntimeError(f"Wrong DLUT output at row {i} in batch of {n}")
            timings[n] = {"ns_per_batch": median(times), "samples_ns": times}
        return timings


def main():
    root = Path(__file__).resolve().parents[2]
    source = root / "native_bootstrap/bench/latency.qi"
    runtime = QiRuntime()
    with runtime.compile(source.read_text(encoding="utf-8")) as program:
        shipping = program.bind("shipping")
        if shipping.pod_layout() != (8, 8):
            raise RuntimeError("Unexpected shipping layout")
        data = struct.pack("<1024q", *range(1024))
        expected = struct.pack("<1024q", *(i + (8 if i < 100 else 0) for i in range(1024)))
        first = data[:8]
        result = {
            "single": measure(lambda: shipping.invoke_pod(first, 8), expected[:8], 10000),
            "batch1024": measure(
                lambda: shipping.invoke_pod_batch(1024, data, len(expected)), expected, 5000
            ),
        }
    result["policy_with_jit"] = check_policy(runtime, root)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
