"""Measure frozen Java 388 fixture execution with per-case and JDBC phase timing."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import importlib.util
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import time

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
OLD = ROOT / "target/verification/continuation-388-java-sqlite-first"
DEFAULT_OUTPUT = ROOT / "target/verification/continuation-391-java-latency-r2"
SPEC = importlib.util.spec_from_file_location("java388_comparison", HERE / "run-java-sqlite-comparisons.py")
BASE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BASE)


def utc():
    return datetime.now(timezone.utc).isoformat()


def closing_brace(text: str, start: int):
    depth = 0
    mode = "code"
    escaped = False
    index = start
    while index < len(text):
        char = text[index]
        pair = text[index:index + 2]
        if mode in ("string", "character"):
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif (mode == "string" and char == '"') or (mode == "character" and char == "'"):
                mode = "code"
        elif mode == "line_comment":
            if char == "\n":
                mode = "code"
        elif mode == "block_comment":
            if pair == "*/":
                mode = "code"
                index += 1
        elif pair in ("//", "/*"):
            mode = "line_comment" if pair == "//" else "block_comment"
            index += 1
        elif char in ('"', "'"):
            mode = "string" if char == '"' else "character"
        elif char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return index
        index += 1
    raise AssertionError("Unbalanced pinned Java method")


def wrap_method(text: str, signature: str, phase: str, detail: str):
    assert text.count(signature) == 1, signature
    start = text.index("{", text.index(signature))
    end = closing_brace(text, start)
    body = text[start + 1:end]
    wrapped = (f'\n        LatencyTrace.Span diagnosticSpan391 = LatencyTrace.begin("{phase}", {detail});\n'
               f'        try {{{body}\n        }} finally {{ diagnosticSpan391.close(); }}\n    ')
    return text[:start + 1] + wrapped + text[end:]


def generated_sources(output: Path):
    destination = output / "instrumented-src"
    destination.mkdir()
    transformations = []
    methods = [
        ("static Connection connect(Path path, boolean readOnly)", "jdbc.connect", 'path.toString() + " readOnly=" + readOnly'),
        ("static void exec(Connection connection, String sql)", "sqlite.exec", "sql"),
        ("static String scalar(Connection connection, String sql)", "sqlite.scalar", "sql"),
        ("static SqliteStore open(Path path, InspectionContract.Snapshot initial)", "store.open", "path.toString()"),
        ("static Stored read(Connection connection)", "store.read", '"read stored snapshot"'),
        ("static Stored independentRead(Path path)", "store.independent_read", "path.toString()"),
        ("Commit commit(long expected, InspectionContract.Snapshot candidate)", "store.commit", '"expected=" + expected'),
        ("public void close()", "jdbc.close", "path.toString()"),
    ]
    for source in sorted((HERE / "java/src").glob("*.java")):
        text = source.read_text(encoding="utf-8")
        applied = []
        if source.name == "FixtureMain.java":
            signature = "private void run(String id, String kind, Check check)"
            start = text.index("{", text.index(signature))
            end = closing_brace(text, start)
            body = text[start + 1:end]
            text = (text[:start + 1] + '\n        LatencyTrace.enterCase(id, kind);\n        try {' + body
                    + '\n        } finally { LatencyTrace.leaveCase(); }\n    ' + text[end:])
            applied.append(dict(signature=signature, phase="case.<kind>"))
        elif source.name == "SqliteStore.java":
            for signature, phase, detail in methods:
                text = wrap_method(text, signature, phase, detail)
                applied.append(dict(signature=signature, phase=phase))
        elif source.name == "JsonCodec.java":
            signature = "static Object read(Path path)"
            text = wrap_method(text, signature, "json.file_read_and_parse", "path.toString()")
            applied.append(dict(signature=signature, phase="json.file_read_and_parse"))
        target = destination / source.name
        target.write_text(text, encoding="utf-8", newline="\n")
        transformations.append(dict(original=BASE.identity(source), generated=BASE.identity(target), wrappers=applied))
    BASE.save(output / "instrumentation.json", dict(status="generated", transformations=transformations,
        method="Pinned original bodies wrapped in diagnostic try/finally spans; original assertions and business/storage code retained."))
    return sorted(destination.glob("*.java")) + sorted((HERE / "java-latency/src").glob("*.java"))


def execute(argv, prefix: Path, timeout=180):
    begin_utc = utc()
    begin = time.perf_counter_ns()
    process = subprocess.run([str(part) for part in argv], cwd=ROOT, capture_output=True, timeout=timeout)
    elapsed = (time.perf_counter_ns() - begin) / 1_000_000
    prefix.with_suffix(".stdout.log").write_bytes(process.stdout)
    prefix.with_suffix(".stderr.log").write_bytes(process.stderr)
    receipt = dict(argv=[str(part) for part in argv], cwd=str(ROOT), started_utc=begin_utc, completed_utc=utc(),
        elapsed_ms=elapsed, exit_code=process.returncode, stdout=str(prefix.with_suffix(".stdout.log")),
        stderr=str(prefix.with_suffix(".stderr.log")))
    BASE.save(prefix.with_suffix(".process.json"), receipt)
    if process.returncode:
        raise RuntimeError(f"Exit {process.returncode}, inspect {prefix}.stderr.log")
    return receipt


def historical_analysis():
    rounds = [BASE.load(OLD / f"round-{index}.json") for index in range(1, 4)]
    original = BASE.load(OLD / "result.json")
    first, second, _ = rounds
    difference = sum(a["elapsed_ms"] - b["elapsed_ms"] for a, b in zip(first["cases"], second["cases"]))
    early_difference = sum(a["elapsed_ms"] - b["elapsed_ms"] for a, b in zip(first["cases"][:22], second["cases"][:22]))
    return dict(status="localized", external_first_ms=original["rounds"][0]["process"]["elapsed_ms"],
        first_internal_ms=first["elapsed_ms"], first_cases_ms=sum(item["elapsed_ms"] for item in first["cases"]),
        first_22_snapshot_ms=sum(item["elapsed_ms"] for item in first["cases"][:22]),
        first_minus_second_case_ms=difference, first_22_excess_ms=early_difference,
        early_excess_fraction=early_difference / difference,
        source_fact="FixtureMain.main Class.forName(org.sqlite.JDBC) precedes the execute elapsed timer. Native extraction may happen on first connect inside a case.",
        historical_physical_cause="unresolved: original receipts lack per-operation CPU, SQL phase, OS I/O and scheduling traces",
        rounds=[dict(round=index + 1, internal_ms=report["elapsed_ms"],
            case_sum_ms=sum(item["elapsed_ms"] for item in report["cases"]),
            cases_at_least_100_ms=sum(item["elapsed_ms"] >= 100 for item in report["cases"])) for index, report in enumerate(rounds)],
        first_cases=[dict(position=index + 1, **item) for index, item in enumerate(first["cases"][:26])])


def trace_summary(trace):
    groups = {}
    for event in trace["events"]:
        key = event["phase"]
        if key.startswith("sqlite."):
            key += " " + event["detail"]
        group = groups.setdefault(key, dict(count=0, wall_ms=0.0, self_wall_ms=0.0, thread_cpu_ms=0.0))
        group["count"] += 1
        for field in ("wall_ms", "self_wall_ms", "thread_cpu_ms"):
            if event[field] is not None:
                group[field] += event[field]
    cases = [event for event in trace["events"] if event["phase"].startswith("case.")]
    return dict(events=len(trace["events"]), phases=groups,
        slowest_events=sorted(trace["events"], key=lambda item:item["self_wall_ms"], reverse=True)[:20],
        case_count=len(cases), cases_at_least_100_ms=sum(item["wall_ms"] >= 100 for item in cases),
        process_cpu_ms=trace["process_cpu_ms"], main_to_trace_write_ms=trace["main_to_trace_write_ms"],
        gc=trace["gc"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--java-home", type=Path, default=BASE.DEFAULT_HOME)
    parser.add_argument("--cache", type=Path, default=BASE.DEFAULT_CACHE)
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    started = utc()
    result = dict(requirements_version=391, change_event=389, status="running", started_utc=started,
        active_human_hours=None)
    try:
        old_inventory = BASE.load(OLD / "source-inventory.json")["files"]
        for pinned in old_inventory:
            assert BASE.identity(Path(pinned["path"])) == pinned, "Frozen 388 source identity differs"
        protected = [Path(item["path"]) for item in old_inventory]
        protected += [HERE / "JAVA_388.md", OLD / "result.json", *[OLD / f"round-{n}.json" for n in range(1, 4)]]
        fixtures = sorted(path for path in BASE.FIXTURES.rglob("*") if path.is_file())
        protected += fixtures
        jars = []
        for entry in BASE.load(BASE.LOCK)["artifacts"]:
            path = args.cache.resolve() / entry["filename"]
            actual = BASE.identity(path)
            assert actual["bytes"] == entry["bytes"] and actual["sha256"] == entry["sha256"], str(path)
            jars.append(path)
        protected += jars
        protected_before = BASE.inventory(protected)
        own_sources = [Path(__file__).resolve(), *sorted((HERE / "java-latency/src").glob("*.java"))]
        own_before = BASE.inventory(own_sources)
        source_capsule = output / "diagnostic-sources"
        source_capsule.mkdir()
        for path in own_sources:
            (source_capsule / path.name).write_bytes(path.read_bytes())
        BASE.save(output / "historical-analysis.json", historical_analysis())
        java = args.java_home / "bin/java.exe"
        javac = args.java_home / "bin/javac.exe"
        classpath_jars = os.pathsep.join(str(path) for path in jars)
        control_classes = output / "control-classes"
        control_classes.mkdir()
        diagnostic_classes = output / "instrumented-classes"
        diagnostic_classes.mkdir()
        generated = generated_sources(output)
        compile_options = [javac, "--release", "17", "-encoding", "UTF-8", "-Xlint:all", "-Werror", "-cp", classpath_jars]
        builds = [execute([*compile_options, "-d", control_classes, *sorted((HERE / "java/src").glob("*.java"))], output / "control-build"),
                  execute([*compile_options, "-d", diagnostic_classes, *generated], output / "diagnostic-build")]
        BASE.save(output / "versions.json", dict(java=BASE.identity(java), javac=BASE.identity(javac),
            dependencies=[BASE.identity(path) for path in jars]))
        manifest = BASE.load(BASE.MANIFEST)
        samples = []
        databases = []
        storage = []
        sample_window_start = utc()

        def sample(label, diagnostic, iterations):
            native = output / (label + "-native")
            native.mkdir()
            assert not any(native.iterdir())
            classes = diagnostic_classes if diagnostic else control_classes
            command = [java, "-Dfile.encoding=UTF-8", f"-Djava.io.tmpdir={native}", f"-Dorg.sqlite.tmpdir={native}",
                       "-cp", str(classes) + os.pathsep + classpath_jars]
            work = output / label
            if diagnostic:
                process = execute([*command, "LatencyProbe", BASE.MANIFEST, work, iterations], output / (label + "-process"))
                trace = BASE.load(work / "latency-trace.json")
                reports = [(work / f"iteration-{n}.json", work / f"iteration-{n}-data") for n in range(1, iterations + 1)]
                summary = trace_summary(trace)
                summary["trace_output_cost"] = BASE.load(work / "latency-overhead.json")
                BASE.save(work / "latency-summary.json", summary)
            else:
                work.mkdir()
                reports = [(work / "iteration-1.json", work / "iteration-1-data")]
                process = execute([*command, "FixtureMain", "sqlite-fixtures", BASE.MANIFEST, *reports[0]], output / (label + "-process"))
                summary = None
            iteration_results = []
            for report_path, data in reports:
                report = BASE.load(report_path)
                assert report["status"] == "passed" and report["case_count"] == 103 and report["failures"] == 0
                assert report["snapshot_cases"] == 74 and report["operation_steps"] == 25 and len(report["storage_cases"]) == 4
                iteration_results.append(dict(report=BASE.identity(report_path), internal_ms=report["elapsed_ms"],
                    first_22_snapshot_ms=sum(item["elapsed_ms"] for item in report["cases"][:22]), cases=103, failures=0,
                    case_sum_ms=sum(item["elapsed_ms"] for item in report["cases"])))
            samples.append(dict(label=label, diagnostic=diagnostic, iterations=iteration_results, process=process,
                native_directory=str(native), native_directory_empty_before=True, fresh_jvm=True, trace_summary=summary))

        for pair in range(1, 4):
            sample(f"control-{pair}", False, 1)
            sample(f"fresh-trace-{pair}", True, 1)
        for pair in range(1, 4):
            sample(f"same-jvm-{pair}", True, 2)
        sample_window_end = utc()
        # All database reads happen after the timing window to limit audit I/O overlap.
        for item in samples:
            for iteration in item["iterations"]:
                report_path = Path(iteration["report"]["path"])
                data = report_path.parent / (report_path.stem + "-data")
                databases.extend(BASE.audit_round(data, manifest))
                storage.extend(BASE.audit_storage(data))
        assert len(databases) == 936 and len(storage) == 48  # 12 rounds * (78 fixture + 4 storage databases)
        assert protected_before == BASE.inventory(protected), "Protected original sources, fixtures, cache or evidence changed"
        assert own_before == BASE.inventory(own_sources), "Diagnostic source changed during execution"
        BASE.save(output / "preservation.json", dict(status="passed", files=protected_before,
            diagnostic_sources=own_before, original_fixture_count=len(fixtures)))
        BASE.save(output / "database-audit.json", dict(status="passed", read_only=True,
            static_expected_database_count=len(databases), storage_probe_database_count=len(storage), databases=databases, storage_probes=storage))
        controls = [item["process"]["elapsed_ms"] for item in samples if not item["diagnostic"]]
        fresh = [item["process"]["elapsed_ms"] for item in samples if item["label"].startswith("fresh-trace")]
        result.update(status="passed", completed_utc=utc(), timing_window_started_utc=sample_window_start,
            timing_window_completed_utc=sample_window_end, builds=builds, samples=samples, total_cases=1236, failures=0,
            fresh_jvm_count=9, measured_fixture_rounds=12, static_expected_databases=len(databases), storage_probe_databases=len(storage),
            control_process_median_ms=statistics.median(controls), fresh_instrumented_process_median_ms=statistics.median(fresh),
            instrumentation_and_entry_overhead_median_difference_ms=statistics.median(fresh)-statistics.median(controls),
            historical_physical_cause="unresolved", os_cache_state="uncontrolled; no OS cache flush performed",
            sampling_context="Parent paused Cargo, GUI and broad hashing during this sampling window. Other OS/application activity is uncontrolled.",
            trace_scope="SQL phases include connect, PRAGMA/scalar/exec statements, store read/commit/open/close, JSON file reads and per-case thread CPU. JNI/OS storage and scheduling require a further trace if latency recurs.")
    except Exception as error:
        result.update(status="failed", completed_utc=utc(), error=repr(error))
        BASE.save(output / "result.json", result)
        raise
    BASE.save(output / "result.json", result)
    print(json.dumps({key:result[key] for key in ("status","total_cases","failures","fresh_jvm_count","measured_fixture_rounds",
        "static_expected_databases","storage_probe_databases","control_process_median_ms","fresh_instrumented_process_median_ms")}, ensure_ascii=False))


if __name__ == "__main__":
    main()
