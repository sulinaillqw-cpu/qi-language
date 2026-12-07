"""Prepare and run the Qi 394 process-I/O, disk-counter and JFR feedback loop."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
COMPARISONS = HERE.parent
ROOT = COMPARISONS.parents[2]
JDK = Path(r"C:\Program Files (x86)\Android\openjdk\jdk-17.0.14")
CACHE = ROOT / "target/verification/continuation-388-java-sqlite-cache"
spec = importlib.util.spec_from_file_location("latency391", COMPARISONS / "run-java-latency.py")
LATENCY = importlib.util.module_from_spec(spec)
spec.loader.exec_module(LATENCY)
BASE = LATENCY.BASE
from windows_io import DiskCounters, monitor_owned_process  # noqa: E402


def utc():
    return datetime.now(timezone.utc).isoformat()


def save(path, value):
    BASE.save(path, value)


def source_inventory():
    return BASE.inventory(path for path in HERE.iterdir() if path.is_file() and path.suffix in (".py", ".java", ".jfc"))


def execute(argv, prefix, timeout=180):
    begin = time.perf_counter_ns()
    process = subprocess.run([str(arg) for arg in argv], cwd=ROOT, capture_output=True, timeout=timeout)
    prefix.with_suffix(".stdout.log").write_bytes(process.stdout)
    prefix.with_suffix(".stderr.log").write_bytes(process.stderr)
    result = dict(argv=[str(arg) for arg in argv], exit_code=process.returncode,
                  elapsed_ms=(time.perf_counter_ns() - begin) / 1_000_000)
    save(prefix.with_suffix(".process.json"), result)
    if process.returncode:
        raise RuntimeError(f"Tool failed with exit {process.returncode}; inspect {prefix}")
    return result


def preserved_inputs():
    pinned = BASE.load(ROOT / "target/verification/continuation-391-source-inventory-final.json")
    wanted = [*BASE.source_paths(), COMPARISONS / "run-java-latency.py",
              COMPARISONS / "java-latency/src/LatencyTrace.java", COMPARISONS / "java-latency/src/LatencyProbe.java"]
    by_relative = {entry["path"]: entry for entry in pinned if entry["repository"] == "qi"}
    for path in wanted:
        entry = by_relative[path.relative_to(ROOT).as_posix()]
        actual = BASE.identity(path)
        assert all(actual[key] == entry[key] for key in ("bytes", "sha256")), str(path)
    wanted += [path for path in BASE.FIXTURES.rglob("*") if path.is_file()]
    return BASE.inventory(wanted)


def jars():
    result = []
    for entry in BASE.load(BASE.LOCK)["artifacts"]:
        path = CACHE / entry["filename"]
        actual = BASE.identity(path)
        assert actual["bytes"] == entry["bytes"] and actual["sha256"] == entry["sha256"]
        result.append(path)
    return result


def patched_trace(source):
    text = source.read_text(encoding="utf-8")
    replacements = [
        ('final String associatedCase = caseId;', 'final String associatedCase = caseId;\n        SqlIoEvent ioEvent;'),
        ('this.detail = detail;', 'this.detail = detail;\n            ioEvent = SqlIoEvent.start(phase, detail, associatedCase);'),
        ('EVENTS.add(map("id", id,', 'SqlIoEvent.finish(ioEvent, milliseconds(elapsed), elapsedCpu < 0 ? -1 : milliseconds(elapsedCpu));\n            EVENTS.add(map("id", id,'),
        ('"requirements_version", 391, "change_event", 389', '"requirements_version", 394, "change_event", 392'),
    ]
    for before, after in replacements:
        assert text.count(before) == 1, before
        text = text.replace(before, after)
    return text


def prepare(output):
    protected = preserved_inputs()
    paths = jars()
    cp = os.pathsep.join(str(path) for path in paths)
    control_src = output / "control-src"
    control_src.mkdir()
    diagnostic = LATENCY.generated_sources(output)
    generated_dir = output / "instrumented-src"
    for source in diagnostic:
        if source.parent != generated_dir:
            target = generated_dir / source.name
            target.write_bytes(source.read_bytes())
    trace_source = COMPARISONS / "java-latency/src/LatencyTrace.java"
    (generated_dir / "LatencyTrace.java").write_text(patched_trace(trace_source), encoding="utf-8", newline="\n")
    for source in (COMPARISONS / "java/src").glob("*.java"):
        (control_src / source.name).write_bytes(source.read_bytes())
    (control_src / "LatencyTrace.java").write_bytes(trace_source.read_bytes())
    builds = []
    for label, source_dir in (("control", control_src), ("instrumented", generated_dir)):
        classes = output / (label + "-classes")
        classes.mkdir()
        sources = [*sorted(source_dir.glob("*.java")), HERE / "SqlIoEvent.java", HERE / "SystemIoProbe.java"]
        builds.append(execute([JDK / "bin/javac.exe", "--release", "17", "-encoding", "UTF-8", "-Xlint:all", "-Werror",
                               "-cp", cp, "-d", classes, *sources], output / (label + "-build")))
    # Add/enumerate/close the PDH query here. Collection starts in sample mode.
    query = DiskCounters()
    try:
        metadata = query.describe()
    finally:
        query.close()
    classes = output / "instrumented-classes"
    configuration = execute([JDK / "bin/java.exe", "-cp", str(classes) + os.pathsep + cp,
                             "SystemIoProbe", "check-config", HERE / "recording.jfc"], output / "configuration")
    assert protected == preserved_inputs()
    capsule = output / "diagnostic-sources"
    capsule.mkdir()
    for path in HERE.iterdir():
        if path.is_file() and path.suffix in (".py", ".java", ".jfc"):
            shutil.copyfile(path, capsule / path.name)
    result = dict(requirements_version=394, change_event=392, status="prepared", completed_utc=utc(),
                  configuration=configuration, builds=builds, counter_metadata=metadata, performance_sampled=False,
                  protected_inputs=protected, dependencies=[BASE.identity(path) for path in paths],
                  diagnostic_sources=source_inventory(), java=BASE.identity(JDK / "bin/java.exe"),
                  class_files=BASE.inventory(output.rglob("*.class")),
                  feedback_rule=dict(historical_scale_prefix_ms=30000, minimum_cases_at_least_1000ms=5, slow_sql_ms=250),
                  sample_command=f"py -3 {HERE / 'run.py'} sample --prepared {output} --output <new-directory>")
    save(output / "prepare-result.json", result)
    print(json.dumps({"status": "prepared", "counter_count": len(metadata), "class_files": len(result["class_files"])}, ensure_ascii=True))


def observed_process(argv, prefix, timeout):
    query = DiskCounters()
    begin = time.perf_counter_ns()
    started = utc()
    try:
        with prefix.with_suffix(".stdout.log").open("xb") as stdout, prefix.with_suffix(".stderr.log").open("xb") as stderr:
            process = subprocess.Popen([str(arg) for arg in argv], cwd=ROOT, stdout=stdout, stderr=stderr)
            observed = monitor_owned_process(process, str(argv[0]), timeout, query)
            exit_code = process.wait(timeout=10)
    finally:
        query.close()
    result = dict(argv=[str(arg) for arg in argv], started_utc=started, completed_utc=utc(),
                  elapsed_ms=(time.perf_counter_ns() - begin) / 1_000_000, exit_code=exit_code)
    save(prefix.with_suffix(".io.json"), observed)
    save(prefix.with_suffix(".process.json"), result)
    if exit_code:
        raise RuntimeError(f"Owned JVM exited {exit_code}; inspect {prefix}")
    return result, observed


def sample(output, prepared, cycles):
    preparation = BASE.load(prepared / "prepare-result.json")
    assert preparation["status"] == "prepared"
    for item in preparation["diagnostic_sources"] + preparation["protected_inputs"] + preparation["dependencies"] + preparation["class_files"]:
        assert BASE.identity(Path(item["path"])) == item, item["path"]
    sources_before = source_inventory()
    cp_jars = os.pathsep.join(item["path"] for item in preparation["dependencies"])
    # The recorder writes to the system temp volume. The target databases remain in this new output directory.
    jfr_temp = Path(tempfile.mkdtemp(prefix="qi-system-io-394-"))
    samples = []
    window_started = utc()
    orders = (("A", "B", "C"), ("C", "B", "A"), ("B", "C", "A"))

    def trial(label, arm, repeats=1, mode="prefix"):
        native = output / (label + "-native")
        native.mkdir()
        recording = jfr_temp / (label + ".jfr") if arm == "C" else None
        classes = prepared / ("control-classes" if arm == "A" else "instrumented-classes")
        command = [JDK / "bin/java.exe", "-Dfile.encoding=UTF-8", f"-Djava.io.tmpdir={native}",
                   f"-Dorg.sqlite.tmpdir={native}", f"-Dqi.system.io.recording={'true' if arm == 'C' else 'false'}"]
        if recording:
            repository = jfr_temp / (label + "-repository")
            repository.mkdir()
            command.append(f"-XX:FlightRecorderOptions=repository={repository}")
        work = jfr_temp / label
        command += ["-cp", str(classes) + os.pathsep + cp_jars, "SystemIoProbe", BASE.MANIFEST,
                    work, HERE / "recording.jfc", recording or "off", 22, repeats, mode, output / (label + "-data")]
        process, observed = observed_process(command, jfr_temp / (label + "-process"), 180)
        iterations = []
        for number in range(1, repeats + 1):
            measured = BASE.load(work / f"measured-{number}.json")
            assert measured["status"] == "passed" and measured["failures"] == 0
            expected = 103 if mode == "full" else 22
            assert measured["case_count"] == len(measured["cases"]) == expected
            slow_cases = [entry for entry in measured["cases"] if entry["elapsed_ms"] >= 1000]
            reproduced = mode == "prefix" and measured["measured_wall_ms"] >= 30000 and len(slow_cases) >= 5
            iterations.append(dict(number=number, case_count=expected, measured_wall_ms=measured["measured_wall_ms"],
                                   historical_scale_reproduced=reproduced, cases_at_least_1000ms=len(slow_cases),
                                   data=measured["data"],
                                   report=BASE.identity(work / f"measured-{number}.json")))
        samples.append(dict(label=label, arm=arm, mode=mode, process=process, pid=observed["pid"], iterations=iterations,
                            recording=None,
                            temporary_work=str(work),
                            recorder_original_path=str(recording) if recording else None))

    for cycle in range(cycles):
        for arm in orders[cycle % len(orders)]:
            trial(f"cycle-{cycle + 1}-{arm}", arm)
    trial("same-jvm-C", "C", repeats=3)
    window_completed = utc()
    # The complete baseline and database audits follow the timing window.
    trial("full-baseline-A", "A", mode="full")
    print("QI_SYSTEM_IO_TIMING_COMPLETE " + utc(), flush=True)
    resume_path = os.environ.get("QI_SYSTEM_IO_RESUME")
    if resume_path:
        deadline = time.monotonic() + 120
        while not Path(resume_path).is_file():
            if time.monotonic() > deadline:
                raise TimeoutError("Post-sampling resume signal was not received")
            time.sleep(0.05)
    for item in samples:
        work = output / item["label"]
        shutil.copytree(item["temporary_work"], work)
        for suffix in (".stdout.log", ".stderr.log", ".io.json", ".process.json"):
            filename = item["label"] + "-process" + suffix
            shutil.copyfile(jfr_temp / filename, output / filename)
        for iteration in item["iterations"]:
            iteration["report"] = BASE.identity(work / f"measured-{iteration['number']}.json")
        if item["recorder_original_path"]:
            copied = work / "recording.jfr"
            shutil.copyfile(item["recorder_original_path"], copied)
            item["recording"] = BASE.identity(copied)
    manifest = BASE.load(BASE.MANIFEST)
    audit = []
    storage = []
    for item in samples:
        for iteration in item["iterations"]:
            data = Path(iteration["data"])
            selected = manifest if item["mode"] == "full" else dict(snapshot_cases=manifest["snapshot_cases"][:22], operation_suites=[])
            audit.extend(BASE.audit_round(data, selected))
            if item["mode"] == "full":
                storage.extend(BASE.audit_storage(data))
    assert sources_before == source_inventory()
    assert preparation["protected_inputs"] == preserved_inputs()
    save(output / "database-audit.json", dict(status="passed", read_only=True, static_expected_count=len(audit),
         storage_probe_count=len(storage), databases=audit, storage_probes=storage))
    reproduced = any(iteration["historical_scale_reproduced"] for item in samples for iteration in item["iterations"])
    result = dict(requirements_version=394, change_event=392, status="collected", functional_passed=True,
        timing_window_started_utc=window_started, timing_window_completed_utc=window_completed,
        historical_scale_reproduced=reproduced, feedback_exit_code=10 if reproduced else 0,
        prefix_cases=sum(iteration["case_count"] for item in samples if item["mode"] == "prefix" for iteration in item["iterations"]),
        full_cases=103, failures=0, samples=samples, active_human_hours=None,
        preparation=BASE.identity(prepared / "prepare-result.json"), diagnostic_sources=sources_before,
        original_inputs=preparation["protected_inputs"], temp_recording_directory=str(jfr_temp),
        static_expected_databases=len(audit), storage_probe_databases=len(storage),
        observation_scope="Owned JVM I/O counters include file, device and other process I/O. PDH disk counters aggregate the observed physical disk instances. JFR Java file events follow JDK instrumentation; SQLite JNI I/O is correlated through SQL spans and OS counters.")
    save(output / "result.json", result)
    print(json.dumps({key: result[key] for key in ("status", "functional_passed", "prefix_cases", "full_cases", "historical_scale_reproduced", "feedback_exit_code")}, ensure_ascii=True))
    return result["feedback_exit_code"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("prepare", "sample"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--prepared", type=Path)
    parser.add_argument("--cycles", type=int, default=3, choices=(1, 2, 3))
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    try:
        if args.action == "prepare":
            prepare(output)
            return 0
        if args.prepared is None:
            raise ValueError("sample requires --prepared")
        return sample(output, args.prepared.resolve(), args.cycles)
    except BaseException as error:
        if not (output / "result.json").exists():
            save(output / "result.json", dict(requirements_version=394, status="failed", completed_utc=utc(), error=repr(error)))
        raise


if __name__ == "__main__":
    raise SystemExit(main())
