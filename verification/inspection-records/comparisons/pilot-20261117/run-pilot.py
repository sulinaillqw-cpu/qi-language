"""Run the bounded three-language pilot against already built adapters on Windows."""

from __future__ import annotations

import argparse
import base64
import copy
import ctypes
from ctypes import wintypes
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import queue
import subprocess
import sys
import threading
import time
import traceback
from typing import Any


TIMEOUT_SECONDS = 240
BOUNDARY = "prepared input through business result materialization and lightweight consumption"
MANIFEST_SHA256 = "e33031e14a0fba8d9a51339511bf5a7f72c180717ce07667d12a1eaf163abd77"
ORDERS = [("qi", "go", "csharp"), ("go", "csharp", "qi"), ("csharp", "qi", "go")]
PRAGMAS = ("journal_mode", "synchronous", "foreign_keys", "trusted_schema", "busy_timeout", "page_size", "cache_size")


def utc_now() -> str:
    return datetime.now(timezone.utc).isoformat()


def parse_json(raw: str) -> Any:
    def reject_constant(value: str) -> Any:
        raise ValueError("invalid JSON numeric constant " + value)

    value = json.loads(raw, parse_constant=reject_constant)
    # This also checks exponent overflow and escaped lone Unicode surrogates
    # before a parsed value can enter a UTF-8 JSON evidence file.
    json.dumps(value, ensure_ascii=False, allow_nan=False).encode("utf-8")
    return value


def write_json(path: Path, value: Any) -> None:
    encoded = (json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode("utf-8")
    with path.open("xb") as stream:
        stream.write(encoded)


def read_json(path: Path) -> Any:
    return parse_json(path.read_text(encoding="utf-8-sig"))


def file_identity(path: Path) -> dict[str, Any]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
            size += len(block)
    return {"path": str(path.resolve()), "bytes": size, "sha256": digest.hexdigest()}


def tree_identity(directory: Path) -> dict[str, Any]:
    files = []
    for path in sorted(directory.rglob("*")):
        if path.is_file():
            item = file_identity(path)
            item["relative_path"] = path.relative_to(directory).as_posix()
            files.append(item)
    canonical = [[item["relative_path"], item["bytes"], item["sha256"]] for item in files]
    digest = hashlib.sha256(json.dumps(canonical, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))
    return {"root": str(directory.resolve()), "files": files, "file_count": len(files), "sha256": digest.hexdigest()}


def same_json(actual: Any, expected: Any) -> bool:
    if type(actual) is not type(expected):
        return False
    if isinstance(expected, dict):
        return actual.keys() == expected.keys() and all(same_json(actual[key], value) for key, value in expected.items())
    if isinstance(expected, list):
        return len(actual) == len(expected) and all(same_json(left, right) for left, right in zip(actual, expected))
    return actual == expected


class Checks:
    def __init__(self) -> None:
        self.checks: list[dict[str, Any]] = []

    def equal(self, field: str, actual: Any, expected: Any) -> None:
        item = {"field": field, "passed": same_json(actual, expected)}
        if not item["passed"]:
            item.update(actual=actual, expected=expected)
        self.checks.append(item)

    def condition(self, field: str, condition: bool, actual: Any, expected: str) -> None:
        item = {"field": field, "passed": bool(condition)}
        if not condition:
            item.update(actual=actual, expected=expected)
        self.checks.append(item)

    def result(self) -> dict[str, Any]:
        failures = [item for item in self.checks if not item["passed"]]
        return {"status": "failed" if failures else "passed", "check_count": len(self.checks), "failures": failures, "checks": self.checks}


def positive_integer(value: Any) -> bool:
    return type(value) is int and value > 0


class WindowsCounters:
    class Memory(ctypes.Structure):
        _fields_ = [
            ("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD),
            ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t), ("QuotaPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t), ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
            ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t),
            ("PrivateUsage", ctypes.c_size_t),
        ]

    def __init__(self) -> None:
        self.kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        self.psapi = ctypes.WinDLL("psapi", use_last_error=True)
        self.kernel32.GetProcessTimes.argtypes = [wintypes.HANDLE] + [ctypes.POINTER(wintypes.FILETIME)] * 4
        self.kernel32.GetProcessTimes.restype = wintypes.BOOL
        self.psapi.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(self.Memory), wintypes.DWORD]
        self.psapi.GetProcessMemoryInfo.restype = wintypes.BOOL

    @staticmethod
    def filetime(value: wintypes.FILETIME) -> int:
        return (value.dwHighDateTime << 32) | value.dwLowDateTime

    def sample(self, process: subprocess.Popen[bytes]) -> dict[str, Any]:
        if process.poll() is not None:
            raise RuntimeError("resident exited before the live process counter observation")
        began = time.perf_counter_ns()
        creation, exit_time, kernel, user = (wintypes.FILETIME() for _ in range(4))
        handle = wintypes.HANDLE(int(process._handle))
        if not self.kernel32.GetProcessTimes(handle, ctypes.byref(creation), ctypes.byref(exit_time), ctypes.byref(kernel), ctypes.byref(user)):
            raise ctypes.WinError(ctypes.get_last_error())
        memory = self.Memory()
        memory.cb = ctypes.sizeof(memory)
        if not self.psapi.GetProcessMemoryInfo(handle, ctypes.byref(memory), memory.cb):
            raise ctypes.WinError(ctypes.get_last_error())
        ended = time.perf_counter_ns()
        if process.poll() is not None:
            raise RuntimeError("resident exited during the live process counter observation")
        return {
            "controller_sample_begin_perf_counter_ns": began,
            "controller_sample_end_perf_counter_ns": ended,
            "creation_filetime_100ns_since_1601_utc": self.filetime(creation),
            "exit_filetime_100ns_since_1601_utc": self.filetime(exit_time),
            "kernel_time_100ns": self.filetime(kernel), "user_time_100ns": self.filetime(user),
            "working_set_bytes": memory.WorkingSetSize, "peak_working_set_bytes": memory.PeakWorkingSetSize,
            "private_usage_bytes": memory.PrivateUsage, "pagefile_usage_bytes": memory.PagefileUsage,
            "peak_pagefile_usage_bytes": memory.PeakPagefileUsage, "page_fault_count": memory.PageFaultCount,
            "scope": "this live child process, read through its own Popen handle",
        }


def run_process(argv: list[str], cwd: Path, evidence: Path, counters: WindowsCounters, *, event_mode: bool = False, handshake: bool = False) -> dict[str, Any]:
    evidence.mkdir()
    stdout_path, stderr_path = evidence / "stdout.bin", evidence / "stderr.bin"
    receipt: dict[str, Any] = {
        "argv": argv, "cwd": str(cwd), "started_utc": utc_now(), "timeout_seconds": TIMEOUT_SECONDS,
        "event_mode": event_mode, "handshake": handshake, "errors": [], "timed_out": False,
        "controller_clock": "time.perf_counter_ns in this controller process",
        "child_clock_origin": "independent process-internal monotonic clock; retained internal durations are not subtracted from controller timestamps",
        "stdout": str(stdout_path), "stderr": str(stderr_path),
        "exit_code": None, "pid": None,
    }
    raw_lines: list[tuple[int, bytes]] = []
    received: queue.Queue[Any] = queue.Queue()
    process = None
    pump = None
    deadline = time.monotonic() + TIMEOUT_SECONDS

    def remaining() -> float:
        value = deadline - time.monotonic()
        if value <= 0:
            raise TimeoutError("child exceeded the 240 second process deadline")
        return value

    def next_event(expected: str) -> tuple[int, dict[str, Any]]:
        try:
            entry = received.get(timeout=remaining())
        except queue.Empty as error:
            raise TimeoutError(f"deadline while awaiting {expected}") from error
        if entry is None:
            raise RuntimeError(f"stdout ended before the {expected} event")
        if isinstance(entry, Exception):
            raise entry
        timestamp, raw = entry
        value = parse_json(raw.decode("utf-8"))
        if not isinstance(value, dict) or value.get("event") != expected:
            raise RuntimeError(f"expected {expected} event, received {value!r}")
        receipt[expected + "_event"] = value
        receipt[expected + "_received_perf_counter_ns"] = timestamp
        return timestamp, value

    with stdout_path.open("xb") as stdout_file, stderr_path.open("xb") as stderr_file:
        try:
            receipt["create_begin_perf_counter_ns"] = time.perf_counter_ns()
            process = subprocess.Popen(
                argv, cwd=str(cwd), stdin=subprocess.PIPE if handshake else subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=stderr_file, creationflags=subprocess.CREATE_NO_WINDOW,
            )
            receipt["popen_return_perf_counter_ns"] = time.perf_counter_ns()
            receipt["pid"] = process.pid

            def read_stdout() -> None:
                try:
                    assert process is not None and process.stdout is not None
                    while True:
                        raw = process.stdout.readline(1024 * 1024 + 1)
                        if not raw:
                            break
                        timestamp = time.perf_counter_ns()
                        stdout_file.write(raw)
                        stdout_file.flush()
                        entry = (timestamp, raw)
                        raw_lines.append(entry)
                        received.put(entry)
                except Exception as error:
                    received.put(error)
                finally:
                    received.put(None)

            pump = threading.Thread(target=read_stdout, name="pilot-child-stdout", daemon=True)
            pump.start()
            if event_mode:
                next_event("ready")
                if handshake:
                    receipt["ready_counters"] = counters.sample(process)
                    assert process.stdin is not None
                    receipt["start_send_begin_perf_counter_ns"] = time.perf_counter_ns()
                    process.stdin.write(b"start\n")
                    process.stdin.flush()
                    receipt["start_sent_perf_counter_ns"] = time.perf_counter_ns()
                next_event("done")
                if handshake:
                    receipt["done_counters"] = counters.sample(process)
                    assert process.stdin is not None
                    receipt["exit_send_begin_perf_counter_ns"] = time.perf_counter_ns()
                    process.stdin.write(b"exit\n")
                    process.stdin.flush()
                    receipt["exit_sent_perf_counter_ns"] = time.perf_counter_ns()
            receipt["exit_code"] = process.wait(timeout=remaining())
            receipt["exit_observed_perf_counter_ns"] = time.perf_counter_ns()
        except Exception as error:
            receipt["timed_out"] = isinstance(error, (TimeoutError, subprocess.TimeoutExpired))
            receipt["errors"].append({"type": type(error).__name__, "message": str(error), "traceback": traceback.format_exc()})
        finally:
            if process is not None:
                try:
                    if process.poll() is None:
                        # Limit termination to the exact child started by this invocation.
                        process.kill()
                        receipt["controller_killed_own_child"] = True
                    receipt["exit_code"] = process.wait(timeout=10)
                    receipt.setdefault("exit_observed_perf_counter_ns", time.perf_counter_ns())
                except (OSError, subprocess.TimeoutExpired) as error:
                    receipt["errors"].append({"type": type(error).__name__, "message": str(error)})
                if process.stdin is not None:
                    try:
                        process.stdin.close()
                    except OSError as error:
                        receipt["errors"].append({"type": type(error).__name__, "message": str(error), "operation": "close child stdin"})
            if pump is not None:
                pump.join(timeout=10)
                if pump.is_alive():
                    receipt["errors"].append({"type": "StdoutDrainTimeout", "message": "stdout reader did not finish after child exit"})
            if process is not None and process.stdout is not None:
                try:
                    process.stdout.close()
                except OSError as error:
                    receipt["errors"].append({"type": type(error).__name__, "message": str(error), "operation": "close child stdout"})

    receipt["finished_utc"] = utc_now()
    receipt["stdout_identity"] = file_identity(stdout_path)
    receipt["stderr_identity"] = file_identity(stderr_path)
    if event_mode:
        events = []
        for timestamp, raw in raw_lines:
            entry = {"received_perf_counter_ns": timestamp, "raw_base64": base64.b64encode(raw).decode("ascii")}
            try:
                entry["value"] = parse_json(raw.decode("utf-8"))
            except (ValueError, UnicodeError) as error:
                entry["parse_error"] = str(error)
            events.append(entry)
        write_json(evidence / "events.json", events)
        receipt["events_file"] = str(evidence / "events.json")
        if len(events) != 2 or [entry.get("value", {}).get("event") for entry in events if isinstance(entry.get("value"), dict)] != ["ready", "done"]:
            receipt["errors"].append({"type": "EventSequence", "message": "stdout must contain exactly one ready line followed by one done line"})
        if all(key in receipt for key in ("create_begin_perf_counter_ns", "ready_received_perf_counter_ns", "done_received_perf_counter_ns", "exit_observed_perf_counter_ns")):
            created = receipt["create_begin_perf_counter_ns"]
            ready = receipt["ready_received_perf_counter_ns"]
            done = receipt["done_received_perf_counter_ns"]
            exited = receipt["exit_observed_perf_counter_ns"]
            phases = {"create_to_ready_ns": ready-created, "ready_to_done_ns": done-ready, "done_to_exit_ns": exited-done, "create_to_exit_ns": exited-created}
            receipt["controller_phase_ns"] = phases
            if not all(positive_integer(value) for value in phases.values()):
                receipt["errors"].append({"type": "NonpositivePhase", "message": "controller event phase duration was nonpositive", "actual": phases})
    if handshake and "ready_counters" in receipt and "done_counters" in receipt:
        ready_counters, done_counters = receipt["ready_counters"], receipt["done_counters"]
        kernel = done_counters["kernel_time_100ns"] - ready_counters["kernel_time_100ns"]
        user = done_counters["user_time_100ns"] - ready_counters["user_time_100ns"]
        receipt["resources"] = {
            "kernel_cpu_ns": kernel * 100, "user_cpu_ns": user * 100, "total_cpu_ns": (kernel+user) * 100,
            "cpu_scope": "counter delta after ready receipt through after done receipt; includes warmup, measured batches, consumption, checks and result file output",
            "counter_sample_brackets": "each ready/done GetProcessTimes and GetProcessMemoryInfo read has its own controller begin/end timestamps",
            "peak_working_set_bytes": done_counters["peak_working_set_bytes"],
            "peak_working_set_scope": "process lifetime through done, including startup and preparation",
        }
        if kernel < 0 or user < 0:
            receipt["errors"].append({"type": "CpuCounterRegression", "message": "process CPU counters decreased"})
    receipt["status"] = "passed" if receipt["exit_code"] == 0 and not receipt["errors"] else "failed"
    receipt["receipt_path"] = str(evidence / "receipt.json")
    write_json(evidence / "receipt.json", receipt)
    return receipt


def make_inputs(directory: Path) -> tuple[dict[str, Any], dict[str, Any], Path, Path]:
    directory.mkdir()
    scenarios = []
    oracles = {}
    for size in (10, 100):
        records = [
            {"id": number, "title": f"检查设备-{number:04d}", "category": "A" if number % 2 else "B", "status": "open", "notes": "记录"}
            for number in range(1, size+1)
        ]
        state = {"format_version": 1, "next_id": size+1, "records": records}
        state_path = directory / f"state-{size}.json"
        write_json(state_path, state)
        imported = copy.deepcopy(state)
        imported["records"].reverse()
        import_path = directory / f"import-reversed-{size}.json"
        write_json(import_path, imported)
        steps = {
            "add": {"operation": "add", "draft": {"title": f"检查设备-{size+1:04d}", "category": "A", "status": "open", "notes": "记录"}},
            "edit": {"operation": "edit", "id": 1, "draft": {"title": "已编辑设备-0001", "category": "B", "status": "resolved", "notes": "已编辑记录"}},
            "filter": {"operation": "filter", "query": {"title_contains": "检查设备", "category": "A", "status": "open"}},
            "export": {"operation": "export"},
            "import_replace": {"operation": "import_replace", "snapshot": str(import_path)},
        }
        for operation, step in steps.items():
            expected_state = copy.deepcopy(state)
            output = None
            if operation == "add":
                expected_state["records"].append({"id": size+1, **copy.deepcopy(step["draft"])})
                expected_state["next_id"] = size+2
            elif operation == "edit":
                expected_state["records"][0] = {"id": 1, **copy.deepcopy(step["draft"])}
            elif operation == "filter":
                output = [copy.deepcopy(record) for record in records if record["id"] % 2 == 1]
            elif operation == "export":
                output = copy.deepcopy(state)
            output_count = len(output) if isinstance(output, list) else len(output["records"]) if isinstance(output, dict) else 0
            consumption = expected_state["next_id"] + len(expected_state["records"]) + output_count
            case_id = f"{operation}-{size}"
            scenarios.append({"id": case_id, "state_path": str(state_path), "step": step, "warmup_iterations": 10, "batches": 5, "iterations_per_batch": 10})
            oracles[case_id] = {
                "id": case_id, "outcome": "accepted", "code": None, "layer": None,
                "state": expected_state, "output": output, "old_state_unchanged": True,
                "original_state": copy.deepcopy(state), "one_call_consumption": consumption,
                "resident_call_count": 60, "resident_checksum": (consumption*60) % (1 << 64),
                "once_checksum": consumption % (1 << 64),
            }
    resident = {"schema_version": 1, "handshake": True, "scenarios": scenarios}
    once_case = copy.deepcopy(scenarios[0])
    once_case.update(warmup_iterations=0, batches=1, iterations_per_batch=1)
    once = {"schema_version": 1, "handshake": False, "scenarios": [once_case]}
    resident_path, once_path = directory / "resident-plan.json", directory / "once-plan.json"
    write_json(resident_path, resident)
    write_json(once_path, once)
    write_json(directory / "oracle.json", {
        "origin": "independent Python construction from record fields and integer arithmetic, with no adapter execution",
        "status_spelling": "open and resolved as defined by the shared JSON contract",
        "cases": oracles,
    })
    return resident, oracles, resident_path, once_path


def load_report(path: Path, checks: Checks) -> dict[str, Any]:
    try:
        value = read_json(path)
        checks.condition("report.object", isinstance(value, dict), value, "JSON object")
        return value if isinstance(value, dict) else {}
    except Exception as error:
        checks.condition("report.read", False, {"type": type(error).__name__, "message": str(error)}, "readable UTF-8 JSON result")
        return {}


def validate_business(language: str, path: Path, plan: dict[str, Any], oracles: dict[str, Any], receipt: dict[str, Any], *, once: bool) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    checks = Checks()
    checks.equal("process.status", receipt["status"], "passed")
    report = load_report(path, checks)
    checks.equal("schema_version", report.get("schema_version"), 1)
    checks.equal("implementation", report.get("implementation"), language)
    checks.equal("status", report.get("status"), "passed")
    checks.condition("runtime", isinstance(report.get("runtime"), str) and bool(report.get("runtime")), report.get("runtime"), "nonempty runtime identity")
    ready = receipt.get("ready_event", {})
    checks.equal("ready_event.implementation", ready.get("implementation"), language)
    checks.equal("done_event.implementation", receipt.get("done_event", {}).get("implementation"), language)
    checks.equal("done_event.status", receipt.get("done_event", {}).get("status"), "passed")
    for key in ("ready_preparation_ns", "engine_prepare_ns"):
        checks.condition(key + ".present", key in report and key in ready, {"report_present": key in report, "event_present": key in ready}, "present in result and ready event")
        checks.equal(key + ".event_match", report.get(key), ready.get(key))
    checks.condition("ready_preparation_ns.positive", positive_integer(report.get("ready_preparation_ns")), report.get("ready_preparation_ns"), "positive integer nanoseconds")
    if language == "qi":
        checks.condition("engine_prepare_ns.positive", positive_integer(report.get("engine_prepare_ns")), report.get("engine_prepare_ns"), "actual positive Engine::new nanoseconds")
        engine_ns, preparation_ns = report.get("engine_prepare_ns"), report.get("ready_preparation_ns")
        checks.condition("engine_prepare_ns.within_preparation", positive_integer(engine_ns) and positive_integer(preparation_ns) and engine_ns <= preparation_ns, engine_ns, "Engine::new duration within the full preparation duration")
    else:
        checks.equal("engine_prepare_ns.null", report.get("engine_prepare_ns"), None)
    if language == "csharp":
        checks.condition("stopwatch_frequency", positive_integer(report.get("stopwatch_frequency")), report.get("stopwatch_frequency"), "actual positive Stopwatch.Frequency")
    cases = report.get("cases", [])
    checks.condition("cases.array", isinstance(cases, list), cases, "array")
    cases = cases if isinstance(cases, list) else []
    checks.equal("cases.count", len(cases), len(plan["scenarios"]))
    checks.equal("cases.ids", [case.get("id") if isinstance(case, dict) else None for case in cases], [scenario["id"] for scenario in plan["scenarios"]])
    samples = []
    case_validations = []
    for index, scenario in enumerate(plan["scenarios"]):
        case_checks = Checks()
        actual = cases[index] if index < len(cases) and isinstance(cases[index], dict) else {}
        expected = oracles[scenario["id"]]
        for key in ("id", "outcome", "code", "layer", "state", "output", "old_state_unchanged"):
            case_checks.condition(key + ".present", key in actual, key in actual, "field present, including explicit null")
            case_checks.equal(key, actual.get(key), expected[key])
        calls = scenario["warmup_iterations"] + scenario["batches"]*scenario["iterations_per_batch"]
        checksum = (expected["one_call_consumption"]*calls) % (1 << 64)
        case_checks.equal("consumed_checksum", actual.get("consumed_checksum"), checksum)
        if "original_state" in actual:
            case_checks.equal("original_state", actual["original_state"], expected["original_state"])
        timing = actual.get("timing", {})
        case_checks.condition("timing.object", isinstance(timing, dict), timing, "object")
        timing = timing if isinstance(timing, dict) else {}
        for key in ("warmup_iterations", "batches", "iterations_per_batch"):
            case_checks.equal("timing." + key, timing.get(key), scenario[key])
        case_checks.equal("timing.boundary", timing.get("boundary"), BOUNDARY)
        batches = timing.get("batch_ns", [])
        case_checks.condition("timing.batch_ns.array", isinstance(batches, list), batches, "array")
        batches = batches if isinstance(batches, list) else []
        case_checks.equal("timing.batch_ns.count", len(batches), scenario["batches"])
        for batch_index, duration in enumerate(batches):
            case_checks.condition(f"timing.batch_ns[{batch_index}]", positive_integer(duration), duration, "positive integer nanoseconds")
        validation = case_checks.result()
        validation["id"] = scenario["id"]
        case_validations.append(validation)
        checks.equal(scenario["id"] + ".validation", validation["status"], "passed")
        if not once:
            for batch_index, duration in enumerate(batches):
                if positive_integer(duration):
                    samples.append({
                        "implementation": language, "scenario": scenario["id"], "batch_index": batch_index+1,
                        "batch_ns": duration, "iterations_per_batch": scenario["iterations_per_batch"],
                        "ns_per_call": duration/scenario["iterations_per_batch"],
                        "rational_ns_per_call": {"numerator": duration, "denominator": scenario["iterations_per_batch"]},
                        "case_validated": validation["status"] == "passed",
                    })
    result = checks.result()
    result.update(case_validations=case_validations, result_file=str(path), scope="external complete state/output/error/checksum and timing checks against the independently constructed oracle")
    for sample in samples:
        sample["process_validated"] = result["status"] == "passed"
    return result, samples


def fixture_expectations(manifest: dict[str, Any], language: str) -> list[tuple[str, str, dict[str, Any]]]:
    expected = [(case["id"], "snapshot", case["expected"]) for case in manifest["snapshot_cases"]]
    for suite in manifest["operation_suites"]:
        for index, step in enumerate(suite["steps"], start=1):
            if language == "qi":
                case_id = f"{suite['id']}/{index}"
            elif language == "go":
                case_id = f"{suite['id']}/{index:02d}/{step['operation']}"
            else:
                case_id = f"{suite['id']}:{index}"
            expected.append((case_id, "operation", step["expected"]))
    return expected


def validate_fixtures(language: str, path: Path, manifest_path: Path, manifest: dict[str, Any], receipt: dict[str, Any]) -> dict[str, Any]:
    checks = Checks()
    checks.equal("process.status", receipt["status"], "passed")
    report = load_report(path, checks)
    checks.equal("status", report.get("status"), "passed")
    checks.equal("implementation", report.get("implementation"), {"qi": "qi", "go": "Go", "csharp": "C#"}[language])
    for key, count in (("snapshot_cases", 74), ("operation_suites", 4), ("operation_steps", 25)):
        checks.equal(key, report.get(key), count)
    cases = report.get("cases", [])
    checks.condition("cases.array", isinstance(cases, list), cases, "array")
    cases = cases if isinstance(cases, list) else []
    expected = fixture_expectations(manifest, language)
    checks.equal("cases.count", len(cases), 99)
    checks.equal("cases.ids", [item.get("id") if isinstance(item, dict) else None for item in cases], [item[0] for item in expected])
    native_codes: dict[str, int] = {}
    projected_codes: dict[str, int] = {}
    for index, (case_id, kind, expected_result) in enumerate(expected):
        actual = cases[index] if index < len(cases) and isinstance(cases[index], dict) else {}
        prefix = f"cases[{case_id}]"
        checks.equal(prefix + ".kind", actual.get("kind"), kind)
        if language == "qi":
            checks.equal(prefix + ".outcome", actual.get("outcome"), expected_result["result"])
            checks.equal(prefix + ".code", actual.get("code"), expected_result.get("code"))
            checks.equal(prefix + ".layer", actual.get("layer"), expected_result.get("layer"))
            if kind == "operation":
                checks.equal(prefix + ".old_state_unchanged", actual.get("old_state_unchanged"), True)
            state_file = expected_result.get("normalized_snapshot", expected_result.get("snapshot"))
            if state_file:
                checks.equal(prefix + ".state", actual.get("state"), read_json(manifest_path.parent / state_file))
            if "output" in expected_result:
                checks.equal(prefix + ".output", actual.get("output"), read_json(manifest_path.parent / expected_result["output"]))
            checks.equal(prefix + ".adapter_matched", actual.get("matched"), True)
            error = actual.get("native_codec_error")
            if isinstance(error, dict):
                native = str(error.get("code"))
                native_codes[native] = native_codes.get(native, 0)+1
                projected = str(actual.get("code"))
                projected_codes[projected] = projected_codes.get(projected, 0)+1
        else:
            checks.equal(prefix + ".status", actual.get("status"), "passed")
            checks.equal(prefix + ".actual_code", actual.get("actual_code"), expected_result.get("code"))
            checks.equal(prefix + ".actual_layer", actual.get("actual_layer"), expected_result.get("layer"))
    if language == "qi":
        checks.equal("failed", report.get("failed"), 0)
        checks.equal("passed", report.get("passed"), 99)
    else:
        checks.equal("failures", report.get("failures"), 0)
    result = checks.result()
    result.update(
        result_file=str(path), cases_observed=len(cases),
        state_output_validation=("external complete-field checks" if language == "qi" else "original preserved runner internally compares static complete state/output expectations; its report exposes case status and actual code/layer"),
        native_input_code_coverage=native_codes if language == "qi" else None,
        projected_input_code_coverage=projected_codes if language == "qi" else None,
        raw_errors_preserved_in=str(path),
    )
    return result


def validate_storage(language: str, path: Path, receipt: dict[str, Any]) -> dict[str, Any]:
    checks = Checks()
    checks.equal("process.status", receipt["status"], "passed")
    report = load_report(path, checks)
    checks.equal("status", report.get("status"), "passed")
    checks.equal("implementation", report.get("implementation"), language)
    if language == "csharp":
        observations = [report.get("commit_connection", {}), report.get("reopened_connection", {})]
        for key in ("reopen_field_by_field_equal", "full_payload_bytes_equal", "old_state_unchanged"):
            checks.equal(key, report.get(key), True)
    else:
        observations = [report]
        checks.equal("roundtrip", report.get("roundtrip_match") if language == "qi" else report.get("reopen_payload_unchanged"), True)
    for index, observation in enumerate(observations):
        if not isinstance(observation, dict):
            checks.condition(f"connection[{index}]", False, observation, "connection observation object")
            continue
        for key in ("sqlite_version", "sqlite_source_id", "compile_options", "quick_check", "storage_version"):
            checks.condition(f"connection[{index}].{key}.present", key in observation, key in observation, "observed field present")
        checks.equal(f"connection[{index}].quick_check", observation.get("quick_check"), "ok")
        checks.equal(f"connection[{index}].storage_version", observation.get("storage_version"), 1)
        settings = observation.get("pragmas", observation)
        for pragma in PRAGMAS:
            checks.condition(f"connection[{index}].{pragma}.present", isinstance(settings, dict) and pragma in settings, settings.get(pragma) if isinstance(settings, dict) else settings, "observed value present")
    result = checks.result()
    result.update(result_file=str(path), scope="original Store commit/load/close/reopen diagnostics and actual SQLite fields; no storage speed ratio")
    return result


def storage_table(reports: dict[str, Any]) -> dict[str, Any]:
    rows = []
    scope_separation = {}
    fields = ["provider", "provider_version", "provider_dependency_version", "provider_assembly_version", "provider_informational_version", "sqlite_version", "sqlite_source_id", *PRAGMAS, "compile_options", "command_timeout_ms", "provider_command_timeout_seconds", "connection_default_timeout_seconds", "source_configured_busy_timeout_ms", "busy_timeout_observation_note"]
    for language, report in reports.items():
        if language == "qi":
            source = report.get("production_store_source_configuration")
            direct = None
            diagnostic = report
            observations = [("independent_diagnostic_connection", report)]
        elif language == "go":
            source = {"source": report.get("production_connection_source"), "command_timeout_source": report.get("command_timeout_source")}
            direct = {"reopened_connection": report}
            diagnostic = None
            observations = [("current_production_store_reopened_connection", report)]
        else:
            reopened = report.get("reopened_connection")
            source = {"source": report.get("original_store_configuration_source"), "source_configured_busy_timeout_ms": reopened.get("source_configured_busy_timeout_ms") if isinstance(reopened, dict) else None}
            direct = {"commit_connection": report.get("commit_connection"), "reopened_connection": report.get("reopened_connection")}
            diagnostic = None
            observations = [("current_production_store_"+name, report.get(name, {})) for name in ("commit_connection", "reopened_connection")]
        scope_separation[language] = {"production_source_configuration": source, "direct_production_connection_observations": direct, "independent_diagnostic_connection_observations": diagnostic}
        for scope, observed in observations:
            observed = observed if isinstance(observed, dict) else {}
            values = {key: observed.get(key, report.get(key)) for key in fields if key in observed or key in report}
            settings = observed.get("pragmas")
            if isinstance(settings, dict):
                values.update(settings)
            rows.append({"implementation": language, "observation_scope": scope, "values": values})
    differing = []
    for field in fields:
        present = [(row["implementation"], row["observation_scope"], row["values"][field]) for row in rows if field in row["values"]]
        canonical = {json.dumps(value, ensure_ascii=False, sort_keys=True) for _, _, value in present}
        if len(canonical) > 1:
            differing.append({"field": field, "observations": [{"implementation": language, "scope": scope, "value": value} for language, scope, value in present]})
    return {"schema_version": 1, "scope": "raw configuration values retain observation scope and provider timeout differences", "columns": fields, "rows": rows, "differing_observed_fields": differing, "scope_separation": scope_separation}


def percentile(values: list[float], quantile: float) -> float:
    ordered = sorted(values)
    position = (len(ordered)-1)*quantile
    lower = math.floor(position)
    upper = math.ceil(position)
    return ordered[lower] + (ordered[upper]-ordered[lower])*(position-lower)


def summarize(samples: list[dict[str, Any]], fixture_results: dict[str, Any]) -> dict[str, Any]:
    groups: dict[tuple[str, str], list[dict[str, Any]]] = {}
    for sample in samples:
        if sample["process_validated"]:
            groups.setdefault((sample["implementation"], sample["scenario"]), []).append(sample)
    summaries = []
    scenario_ids = [f"{operation}-{size}" for size in (10, 100) for operation in ("add", "edit", "filter", "export", "import_replace")]
    for language, scenario in ((language, scenario) for language in ORDERS[0] for scenario in scenario_ids):
        items = groups.get((language, scenario), [])
        values = [item["ns_per_call"] for item in items]
        summaries.append({
            "implementation": language, "scenario": scenario, "pilot": True,
            "statistic_unit": "process-local batch average nanoseconds per invocation",
            "batch_sample_count": len(values), "expected_batch_sample_count": 15,
            "process_count": len({item["trial"] for item in items}), "expected_process_count": 3,
            "complete_pilot_group": len(values) == 15 and len({item["trial"] for item in items}) == 3,
            "calls_per_batch": 10, "p50_ns_per_call": percentile(values, 0.5) if values else None, "p95_ns_per_call": percentile(values, 0.95) if values else None,
            "fixtures_verified": fixture_results[language]["status"] == "passed",
        })
    return {
        "schema_version": 1, "pilot": True,
        "interpretation": "p50/p95 describe 15 batch averages from 3 fresh resident processes when all trials succeed; these aggregates do not estimate individual-call latency quantiles or a formal language ranking",
        "percentile_method": "linear interpolation at (sample_count-1)*quantile",
        "internal_boundary": BOUNDARY, "groups": summaries,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("qi", "go", "csharp", "dotnet", "output"):
        parser.add_argument("--"+option, required=True, type=Path)
    parser.add_argument("--requirements-version", required=True, type=int)
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("this controller requires Windows GetProcessTimes and GetProcessMemoryInfo")
    if not args.output.is_absolute():
        parser.error("--output must be an absolute path to a new directory")
    if args.requirements_version < 1:
        parser.error("--requirements-version must be positive")
    for name in ("qi", "go", "csharp", "dotnet"):
        path = getattr(args, name).resolve()
        if not path.is_file():
            parser.error(f"--{name} does not name an existing file: {path}")
        setattr(args, name, path)
    root = Path(__file__).resolve().parents[4]
    manifest_path = root / "verification" / "inspection-records" / "fixtures" / "manifest.json"
    manifest = read_json(manifest_path)
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    started = utc_now()
    counters = WindowsCounters()
    binaries = {name: file_identity(getattr(args, name)) for name in ("qi", "go", "csharp", "dotnet")}
    fixture_before = tree_identity(manifest_path.parent)
    identity_checks = Checks()
    identity_checks.equal("manifest.sha256", file_identity(manifest_path)["sha256"], MANIFEST_SHA256)
    identity_checks.equal("manifest.snapshot_cases", len(manifest["snapshot_cases"]), 74)
    identity_checks.equal("manifest.operation_suites", len(manifest["operation_suites"]), 4)
    identity_checks.equal("manifest.operation_steps", sum(len(suite["steps"]) for suite in manifest["operation_suites"]), 25)
    resident_plan, oracles, resident_path, once_path = make_inputs(output / "inputs")
    once_plan = read_json(once_path)
    input_before = tree_identity(output / "inputs")
    write_json(output / "identities-before.json", {
        "fixtures": fixture_before, "generated_inputs": input_before, "binaries": binaries,
        "controller": file_identity(Path(__file__)), "contract": file_identity(Path(__file__).parent / "CONTRACT.md"),
    })
    commands = {"qi": [str(args.qi)], "go": [str(args.go)], "csharp": [str(args.dotnet), str(args.csharp)]}
    processes = []
    fixture_results = {}
    resident_results = []
    once_results = []
    storage_results = {}
    storage_reports = {}
    samples = []

    def run(language: str, name: str, arguments: list[str], *, event_mode: bool = False, handshake: bool = False) -> tuple[dict[str, Any], Path]:
        directory = output / name
        receipt = run_process(commands[language]+arguments, root, directory, counters, event_mode=event_mode, handshake=handshake)
        processes.append({"implementation": language, "name": name, "status": receipt["status"], "receipt": receipt["receipt_path"]})
        print(json.dumps({"stage": name, "process_status": receipt["status"], "exit_code": receipt["exit_code"]}), flush=True)
        return receipt, directory

    # Continue the bounded diagnostics after an individual implementation fails.
    for language in ORDERS[0]:
        result_path = output / f"fixtures-{language}.json"
        receipt, directory = run(language, f"fixtures-{language}", ["fixtures", str(manifest_path), str(result_path)])
        validation = validate_fixtures(language, result_path, manifest_path, manifest, receipt)
        write_json(directory / "validation.json", validation)
        fixture_results[language] = validation

    for trial, order in enumerate(ORDERS, start=1):
        for position, language in enumerate(order, start=1):
            result_directory = output / f"resident-{trial}-{language}-result"
            receipt, directory = run(language, f"resident-{trial}-{language}", ["resident", "--plan", str(resident_path), "--output", str(result_directory)], event_mode=True, handshake=True)
            validation, actual_samples = validate_business(language, result_directory / "result.json", resident_plan, oracles, receipt, once=False)
            write_json(directory / "validation.json", validation)
            resident_results.append({"implementation": language, "trial": trial, "order_position": position, "status": validation["status"], "validation": str(directory / "validation.json"), "receipt": receipt["receipt_path"]})
            for sample in actual_samples:
                sample.update(trial=trial, order_position=position, receipt=receipt["receipt_path"], fixtures_verified=fixture_results[language]["status"] == "passed")
            samples.extend(actual_samples)

    for trial, order in enumerate(ORDERS, start=1):
        for position, language in enumerate(order, start=1):
            result_path = output / f"once-{trial}-{language}.json"
            receipt, directory = run(language, f"once-{trial}-{language}", ["once", "--scenario", str(once_path), "--output", str(result_path)], event_mode=True)
            validation, _ = validate_business(language, result_path, once_plan, oracles, receipt, once=True)
            validation["cold_start_scope"] = "new process; operating-system file and page cache state unknown"
            write_json(directory / "validation.json", validation)
            once_results.append({"implementation": language, "trial": trial, "order_position": position, "status": validation["status"], "validation": str(directory / "validation.json"), "receipt": receipt["receipt_path"], "controller_phase_ns": receipt.get("controller_phase_ns"), "actual_engine_prepare_ns": receipt.get("ready_event", {}).get("engine_prepare_ns")})

    for language in ORDERS[0]:
        result_path = output / f"storage-{language}.json"
        receipt, directory = run(language, f"storage-{language}", ["storage-info", "--data", str(output / f"storage-{language}-data"), "--output", str(result_path)])
        validation = validate_storage(language, result_path, receipt)
        write_json(directory / "validation.json", validation)
        storage_results[language] = validation
        try:
            report = read_json(result_path)
            if isinstance(report, dict):
                storage_reports[language] = report
        except (OSError, ValueError):
            pass

    fixture_after = tree_identity(manifest_path.parent)
    input_after = tree_identity(output / "inputs")
    binaries_after = {name: file_identity(getattr(args, name)) for name in binaries}
    write_json(output / "identities-after.json", {"fixtures": fixture_after, "generated_inputs": input_after, "binaries": binaries_after})
    identity_checks.equal("fixtures.before_after", fixture_after, fixture_before)
    identity_checks.equal("generated_inputs.before_after", input_after, input_before)
    identity_checks.equal("binaries.before_after", binaries_after, binaries)
    identities = identity_checks.result()
    write_json(output / "identity-validation.json", identities)
    write_json(output / "storage-configurations.json", storage_table(storage_reports))
    with (output / "samples.jsonl").open("xb") as stream:
        for sample in samples:
            stream.write((json.dumps(sample, ensure_ascii=False, allow_nan=False) + "\n").encode("utf-8"))
    write_json(output / "summary.json", summarize(samples, fixture_results))
    validations = [*fixture_results.values(), *resident_results, *once_results, *storage_results.values(), identities]
    status = "passed" if all(item["status"] == "passed" for item in validations) and all(item["status"] == "passed" for item in processes) else "failed"
    result = {
        "schema_version": 1, "requirements_version": args.requirements_version, "status": status, "pilot": True,
        "started_utc": started, "finished_utc": utc_now(), "argv": sys.argv,
        "host": {"platform": platform.platform(), "machine": platform.machine(), "python": platform.python_version()},
        "controller_perf_counter": vars(time.get_clock_info("perf_counter")),
        "manifest": str(manifest_path), "manifest_sha256": file_identity(manifest_path)["sha256"],
        "expected_fixture_cases_per_implementation": 99,
        "fixture_cases_observed": {language: validation["cases_observed"] for language, validation in fixture_results.items()},
        "manifest_corpus": {"snapshot_cases": len(manifest["snapshot_cases"]), "operation_suites": len(manifest["operation_suites"]), "operation_steps": sum(len(suite["steps"]) for suite in manifest["operation_suites"])},
        "resident_scenarios": len(resident_plan["scenarios"]), "resident_processes": len(resident_results), "once_processes": len(once_results), "storage_processes": len(storage_results),
        "resident_design": {"processes_per_language": 3, "warmup_iterations": 10, "batches_per_process": 5, "iterations_per_batch": 10, "orders": ORDERS},
        "once_design": {"scenario": "add-10", "processes_per_language": 3, "warmup_iterations": 0, "batches": 1, "iterations_per_batch": 1, "os_cache_state": "unknown"},
        "fixtures": fixture_results, "resident": resident_results, "once": once_results, "storage": storage_results,
        "processes": processes, "identity_validation": identities,
        "samples": str(output / "samples.jsonl"), "summary": str(output / "summary.json"), "storage_configurations": str(output / "storage-configurations.json"),
        "active_human_hours": None, "active_human_hours_status": "unknown",
        "scope": "bounded pilot; actual failures and raw evidence retained; internal batches cover prepared business execution and consumption; CPU ready-to-done includes warmup and result output; peak working set spans process lifetime; storage configuration and roundtrip diagnostics only",
    }
    write_json(output / "result.json", result)
    print(json.dumps({"status": status, "result": str(output / "result.json"), "processes": len(processes), "batch_samples": len(samples)}), flush=True)
    return 0 if status == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
