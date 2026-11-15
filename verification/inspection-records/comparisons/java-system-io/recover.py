"""Archive completed 394 samples and audit them without running another fixture JVM."""
from __future__ import annotations

import argparse
from collections import Counter
from datetime import datetime
import importlib.util
import json
from pathlib import Path
import shutil
import statistics
import subprocess
import sys

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
SPEC = importlib.util.spec_from_file_location("system_io_runner", HERE / "run.py")
RUN = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUN)
BASE = RUN.BASE
EVENTS = ",".join(("qi.SqlIoStage", "jdk.FileRead", "jdk.FileWrite", "jdk.FileForce",
    "jdk.NativeMethodSample", "jdk.ExecutionSample", "jdk.CPULoad", "jdk.ThreadCPULoad",
    "jdk.GCPhasePause", "jdk.SafepointBegin", "jdk.Compilation", "jdk.ClassLoad",
    "jdk.ThreadPark", "jdk.JavaMonitorEnter", "jdk.JavaMonitorWait"))


def milliseconds(value):
    return float(value.removeprefix("PT").removesuffix("S")) * 1000


def distribution(values):
    return dict(count=len(values), minimum=min(values), median=statistics.median(values),
                maximum=max(values), total=sum(values)) if values else dict(count=0)


def summarize_io(observed):
    samples = observed["samples"]
    disk = {}
    seen = set()
    for sample in samples:
        pdh = sample["pdh"]
        if pdh["sample_unix_ns"] in seen:
            continue
        seen.add(pdh["sample_unix_ns"])
        for value in pdh["values"]:
            key = value["localized_path"]
            group = disk.setdefault(key, dict(english_pattern=value["english_pattern"], values=[], invalid=0))
            if value["value"] is None:
                group["invalid"] += 1
            else:
                group["values"].append(value["value"])
    return dict(sample_count=len(samples), disk_sample_count=len(seen), pid=observed["pid"],
        owned_process_identity=observed["process_identity"],
        observed_delta={key: samples[-1]["io"][key] - samples[0]["io"][key] for key in samples[0]["io"]},
        final_cumulative=samples[-1]["io"],
        maximum_poll_gap_ms=max(b["elapsed_ms"] - a["elapsed_ms"] for a, b in zip(samples, samples[1:])),
        counters=[dict(localized_path=path, english_pattern=group["english_pattern"],
                       invalid_count=group["invalid"], **distribution(group["values"])) for path, group in disk.items()])


def method_name(frame):
    method = frame["method"]
    return method["type"]["name"].replace("/", ".") + "." + method["name"]


def summarize_jfr(events, observed):
    groups = {}
    native_main = Counter()
    native_main_states = Counter()
    slow_sql = []
    sql_by_detail = {}
    file_writes = []
    commits = []
    for event in events:
        kind, values = event["type"], event["values"]
        group = groups.setdefault(kind, dict(count=0, durations=[]))
        group["count"] += 1
        if "duration" in values:
            group["durations"].append(milliseconds(values["duration"]))
        if kind == "jdk.NativeMethodSample" and values["sampledThread"]["javaName"] == "main":
            frames = (values.get("stackTrace") or {}).get("frames", [])
            native_main[method_name(frames[0]) if frames else "<no stack>"] += 1
            native_main_states[values["state"]] += 1
        if kind == "qi.SqlIoStage" and values["phase"] == "sqlite.exec":
            detail = values["detail"]
            sql_by_detail.setdefault(detail, []).append(values["measuredWallMs"])
            if values["measuredWallMs"] >= 250:
                slow_sql.append(values)
            if detail == "COMMIT":
                begin = datetime.fromisoformat(values["startTime"]).timestamp() * 1_000_000_000
                end = begin + milliseconds(values["duration"]) * 1_000_000
                nearest = min(observed["samples"], key=lambda item: abs(item["unix_ns"] - begin))
                commits.append(dict(start_time=values["startTime"], duration_ms=milliseconds(values["duration"]),
                    measured_wall_ms=values["measuredWallMs"], measured_thread_cpu_ms=values["measuredThreadCpuMs"],
                    case_id=values["caseId"],
                    nearest_io_sample_offset_ms=(nearest["unix_ns"] - begin) / 1_000_000,
                    nearest_pdh_sample_offset_ms=(nearest["pdh"]["sample_unix_ns"] - begin) / 1_000_000,
                    io_samples_within_span=sum(begin <= sample["unix_ns"] <= end for sample in observed["samples"])))
        if kind == "jdk.FileWrite":
            file_writes.append(dict(path=values.get("path"), duration_ms=milliseconds(values["duration"]),
                                    bytes_written=values.get("bytesWritten")))
    return dict(event_types={kind: dict(count=group["count"], duration_ms=distribution(group["durations"]))
                             for kind, group in groups.items()},
        main_native_top_frames=dict(native_main.most_common()), main_native_states=dict(native_main_states),
        sql_exec={detail: distribution(values) for detail, values in sql_by_detail.items()},
        sql_exec_at_least_250ms=slow_sql,
        longest_java_file_writes=sorted(file_writes, key=lambda item: item["duration_ms"], reverse=True)[:10],
        commit_observation_alignment=commits,
        correlation_scope="PDH aggregates each physical disk and is sampled every 100 ms. Nearest-sample alignment is descriptive. JNI SQLite writes do not emit JDK Java file events.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--temporary", type=Path, required=True)
    parser.add_argument("--prepared", type=Path, required=True)
    parser.add_argument("--sampled-output", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    temporary, prepared, sampled, output = (path.resolve() for path in
        (args.temporary, args.prepared, args.sampled_output, args.output))
    output.mkdir(parents=True, exist_ok=False)
    preparation = BASE.load(prepared / "prepare-result.json")
    pinned = preparation["diagnostic_sources"] + preparation["protected_inputs"] + preparation["dependencies"] + preparation["class_files"]
    assert all(BASE.identity(Path(item["path"])) == item for item in pinned)
    assert preparation["java"] == BASE.identity(RUN.JDK / "bin/java.exe")
    raw_before = BASE.inventory(path for path in temporary.rglob("*") if path.is_file())
    databases_before = BASE.inventory(path for path in sampled.rglob("*") if path.is_file())
    historical = RUN.LATENCY.historical_analysis()
    BASE.save(output / "historical-analysis.json", historical)
    shutil.copytree(temporary, output / "raw")
    shutil.copytree(sampled, output / "sampled-artifacts")
    assert raw_before == BASE.inventory(path for path in temporary.rglob("*") if path.is_file())
    assert databases_before == BASE.inventory(path for path in sampled.rglob("*") if path.is_file())
    pairs = []
    for inventory, original, archived in ((raw_before, temporary, output / "raw"),
                                          (databases_before, sampled, output / "sampled-artifacts")):
        for item in inventory:
            copied = BASE.identity(archived / Path(item["path"]).relative_to(original))
            assert (item["bytes"], item["sha256"]) == (copied["bytes"], copied["sha256"])
            pairs.append(dict(original=item, archived=copied))
    BASE.save(output / "archive-receipt.json", dict(status="passed", recovered_utc=RUN.utc(),
        reran_fixture_jvm=False, source_directory=str(temporary), sampled_directory=str(sampled), files=pairs))
    order = ["cycle-1-A", "cycle-1-B", "cycle-1-C", "cycle-2-C", "cycle-2-B", "cycle-2-A",
             "cycle-3-B", "cycle-3-C", "cycle-3-A", "same-jvm-C", "full-baseline-A"]
    samples = []
    audit, storage = [], []
    manifest = BASE.load(BASE.MANIFEST)
    for label in order:
        raw = output / "raw"
        work = raw / label
        process = BASE.load(raw / (label + "-process.process.json"))
        observed = BASE.load(raw / (label + "-process.io.json"))
        probe = BASE.load(work / "probe-result.json")
        assert process["exit_code"] == 0 and probe["status"] == "passed"
        assert Path(process["argv"][-1]) == sampled / (label + "-data")
        assert process["argv"][0] == preparation["java"]["path"]
        full = label == "full-baseline-A"
        arm = label[-1]
        repeats = 3 if label == "same-jvm-C" else 1
        iterations = []
        for number in range(1, repeats + 1):
            report_path = work / f"measured-{number}.json"
            report = BASE.load(report_path)
            expected = 103 if full else 22
            assert report["status"] == "passed" and report["failures"] == 0
            assert report["case_count"] == len(report["cases"]) == expected
            data = Path(report["data"])
            assert data == sampled / (label + "-data") / f"iteration-{number}-data"
            archived_data = output / "sampled-artifacts" / data.relative_to(sampled)
            selected = manifest if full else dict(snapshot_cases=manifest["snapshot_cases"][:22], operation_suites=[])
            audit.extend(BASE.audit_round(archived_data, selected))
            if full:
                storage.extend(BASE.audit_storage(archived_data))
            slow_cases = sum(case["elapsed_ms"] >= 1000 for case in report["cases"])
            iterations.append(dict(number=number, case_count=expected, measured_wall_ms=report["measured_wall_ms"],
                cases_at_least_1000ms=slow_cases,
                historical_scale_reproduced=not full and report["measured_wall_ms"] >= 30000 and slow_cases >= 5,
                report=BASE.identity(report_path), archived_data=str(archived_data)))
        summary = dict(label=label, arm=arm, mode="full" if full else "prefix", process=process,
            iterations=iterations, io=summarize_io(observed), probe=probe,
            trace=RUN.LATENCY.trace_summary(BASE.load(work / "sql-trace.json")))
        if arm == "C":
            jfr = raw / (label + ".jfr")
            printed = output / (label + "-jfr.json")
            command = [str(RUN.JDK / "bin/jfr.exe"), "print", "--json", "--events", EVENTS, str(jfr)]
            with printed.open("xb") as stream:
                printed_process = subprocess.run(command, stdout=stream, stderr=subprocess.PIPE, timeout=60)
            (output / (label + "-jfr.stderr.log")).write_bytes(printed_process.stderr)
            assert printed_process.returncode == 0
            events = BASE.load(printed)["recording"]["events"]
            summary["jfr"] = dict(recording=BASE.identity(jfr), event_export=BASE.identity(printed),
                export_command=command, export_exit_code=printed_process.returncode,
                summary=summarize_jfr(events, observed))
        samples.append(summary)
    assert len(audit) == 342 and len(storage) == 4
    assert sum(item["case_count"] for sample in samples for item in sample["iterations"]) == 367
    assert all(BASE.identity(Path(item["path"])) == item for item in pinned)
    assert databases_before == BASE.inventory(path for path in sampled.rglob("*") if path.is_file())
    BASE.save(output / "database-audit.json", dict(status="passed", read_only=True,
        static_expected_database_count=len(audit), storage_probe_database_count=len(storage),
        databases=audit, storage_probes=storage))
    BASE.save(output / "preservation.json", dict(status="passed", prepared_inputs=pinned,
        source_java=preparation["java"], recovery_script=BASE.identity(Path(__file__)),
        original_sampled_artifacts=databases_before))
    reproduced = any(item["historical_scale_reproduced"] for sample in samples for item in sample["iterations"])
    result = dict(requirements_version=394, change_event=392, status="passed", recovered_utc=RUN.utc(),
        functional_passed=True, total_cases=367, prefix_cases=264, full_cases=103, failures=0,
        fresh_jvm_count=11, measured_rounds=13, historical_scale_reproduced=reproduced,
        feedback_exit_code=10 if reproduced else 0, historical_physical_cause="unresolved", active_human_hours=None,
        timing_window_started_utc=samples[0]["process"]["started_utc"],
        prefix_window_completed_utc=samples[-2]["process"]["completed_utc"],
        full_baseline_completed_utc=samples[-1]["process"]["completed_utc"],
        preparation=BASE.identity(prepared / "prepare-result.json"),
        archive_receipt=BASE.identity(output / "archive-receipt.json"), samples=samples,
        recovery_scope="Recovered already completed JVM receipts, reports, OS counters, JFR and fresh databases. Original post-sampling archival was absent. No fixture JVM was rerun during recovery. Original stop reason is unrecorded.",
        observation_scope="Owned JVM counters include file, device and other process I/O. PDH physical-disk counters aggregate all processes. JFR Java file events exclude SQLite JNI I/O. Windows thread CPU accounting has coarse resolution. No per-thread scheduler or physical-sector trace was collected.")
    BASE.save(output / "result.json", result)
    print(json.dumps({key: result[key] for key in ("status", "total_cases", "failures", "fresh_jvm_count",
                     "measured_rounds", "historical_scale_reproduced", "feedback_exit_code")}))


if __name__ == "__main__":
    main()
