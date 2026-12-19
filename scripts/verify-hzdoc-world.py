"""Check the v49 HZDOC_WORLD_QI handoff against a native Qi CLI, offline."""
import argparse
import csv
import ctypes
import hashlib
import importlib.util
import json
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import unittest

if not __debug__:
    raise SystemExit("Run without Python -O so acceptance assertions are enabled")

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("handoff", type=Path, help="Unpacked HZDOC_WORLD_QI.zip")
parser.add_argument("--qi", type=Path, default=ROOT / "native_bootstrap/out/qi-native.exe")
parser.add_argument("--db", type=Path, default=ROOT / "libraries/qi_ext/hanzi5/data/hanzi5_full.hz5")
parser.add_argument("--rounds", type=int, default=2048)
parser.add_argument("--report", type=Path)
opts = parser.parse_args()
bundle, qi, db = (p.resolve() for p in (opts.handoff, opts.qi, opts.db))
gpu = bundle / "examples/hzdoc/gpu"
doc, idx = gpu / "gpu.hzdoc", gpu / "gpu.context.json"
tool = bundle / "bin/hzdoc.exe"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


# This suite executes Jin's original test code and reference binary. Pin the
# manifest before importing either one. Never alter the supplied fixtures.
assert sha(bundle / "SHA256SUMS") == "e7df183c815e7aebd4a6afb091cc9fa0eaf3925e39c61d2b01ff70ebf7f9036e"
manifest = (bundle / "SHA256SUMS").read_text(encoding="utf8").splitlines()
for row in manifest:
    expected, name = row.split(maxsplit=1)
    child = (bundle / name).resolve()
    assert child.is_relative_to(bundle) and sha(child) == expected, name
assert sha(db) == "b9ac3d07477da2613644e495d9d1efa98cdd16cc894a026a294be859a94e3ec3"
report = {"version": subprocess.check_output([qi, "--version"]).decode().split(" (")[0],
          "cli_sha256": sha(qi), "reference_sha256": sha(tool), "dictionary_sha256": sha(db),
          "bundle_files": len(manifest), "commands": 0, "expected": [], "observations": {},
          "negative": {}, "sessions": {}}


def call(*args, code=0):
    result = subprocess.run([qi, "hzdoc", *args], capture_output=True, timeout=30)
    report["commands"] += 1
    assert result.returncode == code, (args, code, result.returncode, result.stderr[:250], result.stdout[:120])
    if code == 65:
        assert not result.stdout, (args, result.stdout[:120])
    return result.stdout


def reference_suite():
    # Change only how public CLI calls are dispatched. Jin's bind/append
    # fixture writer retains its original verifier. Qi reads its output.
    spec = importlib.util.spec_from_file_location(
        "jin_acceptance", bundle / "scripts/acceptance/verify_hzdoc_world.py")
    suite = importlib.util.module_from_spec(spec)
    sys.dont_write_bytecode = True
    spec.loader.exec_module(suite)
    suite.DB = db

    class QiWorld(suite.World):
        def call(self, *args, code=0):
            if args[0] in ("ime", "find"):
                pos = 1 if args[0] == "ime" else 2
                assert args[pos] == db
                args = args[:pos] + args[pos+1:]
            return call(*args, code=code)

    result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(QiWorld))
    assert result.wasSuccessful() and not result.skipped
    report["jin_cases_on_qi"] = result.testsRun


def check_fixture():
    pairs = [
        ("verify", ["verify", doc, idx]),
        ("hardware-pl", ["query", doc, idx, "suggest", "pl", "hardware"]),
        ("temperature-K", ["series", doc, idx, "gpu-0", "temperature", "K"]),
        ("frequency-GHz", ["series", doc, idx, "gpu-0", "frequency", "GHz"]),
        ("ime-yinhang", ["ime", "yinhang", "16"]),
    ]
    for name, args in pairs:
        expected = json.loads((bundle / "expected" / (name + ".json")).read_bytes())
        jin_args = ["ime", db, *args[1:]] if args[0] == "ime" else args
        actual = json.loads(call(*args))
        assert actual == expected == json.loads(subprocess.check_output([tool, *jin_args])), name
        report["expected"].append(name)
    bad = bundle / "fixtures/bad-crc.hzdoc"
    assert call("batch", doc, bad, doc, code=1) == (bundle / "expected/batch.jsonl").read_bytes()
    report["expected"].append("batch")
    assert call("decode", doc) == (gpu / "gpu.txt").read_bytes()
    with (gpu / "samples.csv").open(encoding="utf8", newline="") as f:
        rows = list(csv.DictReader(f))
    assert len(rows) == 64
    for key, unit in (("temperature", "K"), ("frequency", "GHz"), ("power", "kW"), ("utilization", "1")):
        resp = json.loads(call("series", doc, idx, "gpu-0", key, unit))
        source = [row.copy() for row in rows if row["property_id"] == key]
        assert len(source) == len(resp["samples"]) == 16
        for row, item in zip(source, resp["samples"]):
            assert row.pop("object_id") == "gpu-0" and row.pop("property_id") == key
            row["value"] = float(row["value"])
            assert row == item["reading"] and row["method"] == "sensor"
            scale, offset = {"temperature": (1, 273.15), "frequency": (.001, 0),
                             "power": (.001, 0), "utilization": (.01, 0)}[key]
            assert abs(item["value"] - (row["value"] * scale + offset)) < 1e-9
        report["observations"][key] = {"count": len(source), "unit": unit, "min": resp["min"], "max": resp["max"]}
    for key in ("pl", "pinl", "plv", "pinlv", "pínlǜ", "pin2lv4"):
        hit = json.loads(call("query", gpu / "gpu.txt", idx, key, "hardware"))["candidates"]
        assert [(x["object_id"], x["property_id"]) for x in hit] == [("gpu-0", "frequency")], key
    assert json.loads(call("query", doc, idx, "pl", "weather"))["count"] == 0
    assert json.loads(call("query", doc, idx, "pinyin", "pl", "hardware"))["count"] == 0
    assert json.loads(call("query", doc, idx, "pl", "hardware", "--sense", "显卡频率"))["count"] == 1
    assert json.loads(call("query", doc, idx, "pl", "hardware", "--sense", "其他"))["count"] == 0


def check_failures(folder):
    meta = folder / "副本.json"
    image = folder / "readings.png"
    good = (gpu / image.name).read_bytes()
    image.write_bytes(good)
    data = json.loads(idx.read_bytes())

    def save():
        meta.write_text(json.dumps(data, ensure_ascii=False), encoding="utf8")

    def reject(reason):
        save()
        for cmd in (["verify", doc, meta], ["series", doc, meta, "gpu-0", "temperature", "K"],
                    ["query", doc, meta, "pl", "hardware"], ["query", doc, meta, "--stdio", "hardware"]):
            call(*cmd, code=65)
        report["negative"][reason] = 65

    obj = data["objects"][0]
    picture = obj["images"][0]
    readings = obj["properties"][0]["observations"]
    for node, field, value in (
        (data, "text_sha256", "0"*64), (data["bindings"][0], "object_id", "unknown"),
        (data["bindings"][1], "property_id", "unknown"), (readings[1], "time", readings[0]["time"]),
        (readings[1], "unit", "GHz"), (readings[1], "method", "simulation"),
        (picture, "file", "../readings.png"), (picture, "source", ""),
    ):
        old = node[field]
        node[field] = value
        reject(field)
        node[field] = old
    image.write_bytes(good[:-1] + bytes([good[-1] ^ 1]))
    reject("image_hash")
    image.write_bytes(b"x"*12)
    picture["sha256"] = sha(image)
    reject("image_signature")
    image.write_bytes(good)
    picture["sha256"] = sha(image)
    for kind in ("photo", "diagram", "render", "chart"):
        # Metadata fixture only. The supplied image is a chart.
        picture["kind"] = kind
        save()
        got = json.loads(call("query", doc, meta, "pl", "hardware"))
        assert got["candidates"][0]["object"]["images"] == obj["images"]
    # Keep simulated measurements separate and preserve the original
    # observation, including when its unit is inherited from the property.
    for reading in readings:
        reading["method"] = "simulation"
    readings[0].pop("unit")
    readings[0]["uncertainty"] = 0.25
    save()
    item = json.loads(call("series", doc, meta, "gpu-0", "temperature", "°F"))["samples"][0]
    assert item["reading"] == readings[0] and item["reading_unit"] == "°C"
    assert abs(item["uncertainty"] - .45) < 1e-12


def private_bytes(proc):
    if sys.platform != "win32":
        return None
    # PROCESS_MEMORY_COUNTERS_EX on the supported x64 host.
    counters = (ctypes.c_uint64 * 10)()
    assert ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(int(proc._handle)), ctypes.byref(counters), 80)
    return counters[9]


def session(label, args, key, text):
    if opts.rounds < 1:
        raise ValueError("Use a positive round count")
    start = time.perf_counter_ns()
    with subprocess.Popen([qi, "hzdoc", *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
        timer = threading.Timer(120, p.kill)
        timer.start()
        try:
            def request(data):
                p.stdin.write(data)
                p.stdin.flush()
                return p.stdout.readline()
            first = request(key + b"\n")
            cold_ns = time.perf_counter_ns() - start
            assert text in [c["text"] for c in json.loads(first)["candidates"]], first[:160]
            for invalid in (b"!\n", b"\xff\n", b"a"*8192 + b"\n"):
                assert json.loads(request(invalid)) == {"count": 0, "candidates": [], "error": 64}
                assert request(key + b"\r\n") == first
            assert json.loads(request(b"\n")) == {"count": 0, "candidates": []}
            times = []
            before = private_bytes(p)
            for _ in range(opts.rounds):
                t0 = time.perf_counter_ns()
                got = request(key + b"\n")
                times.append(time.perf_counter_ns() - t0)
                assert got == first
            after = private_bytes(p)
            p.stdin.write(key)
            p.stdin.close()
            assert p.stdout.readline() == first and not p.stdout.read() and p.wait() == 0
            report["sessions"][label] = dict(requests=opts.rounds, first_ms=cold_ns/1e6,
                median_us=statistics.median(times)/1e3, p95_us=sorted(times)[int(.95*(len(times)-1))]/1e3,
                private_before=before, private_after=after)
        finally:
            timer.cancel()
            if p.poll() is None:
                p.kill()


reference_suite()
check_fixture()
with tempfile.TemporaryDirectory(prefix="qi-world-") as tmp:
    check_failures(Path(tmp))
session("pinyin", ["ime", "--stdio"], b"yin2hang2", "银行")
session("wubi", ["ime", "wubi", "--stdio"], b"tf", "行")
session("hardware", ["query", doc, idx, "--stdio", "hardware"], b"pl", "频率")
print(json.dumps(report, indent=2, ensure_ascii=False))
if opts.report:
    opts.report.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf8")
