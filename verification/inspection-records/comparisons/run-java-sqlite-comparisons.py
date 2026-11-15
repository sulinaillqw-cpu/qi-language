"""Build and execute the independent Java 388 SQLite fixture comparison.

Python orchestrates processes and reads static expected data and SQLite files.
The Java implementation owns parsing, business operations, and store commits.
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import os
import platform
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import time
from datetime import datetime, timezone
import urllib.request


HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
FIXTURES = HERE.parent / "fixtures"
MANIFEST = FIXTURES / "manifest.json"
JAVA = HERE / "java"
LOCK = JAVA / "dependencies.lock.json"
DEFAULT_HOME = Path(r"C:\Program Files (x86)\Android\openjdk\jdk-17.0.14")
DEFAULT_CACHE = REPO / "target/verification/continuation-388-java-sqlite-cache"
DEFAULT_OUTPUT = REPO / "target/verification/continuation-388-java-sqlite-first"


def load(path: Path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def save(path: Path, value):
    with path.open("x", encoding="utf-8", newline="\n") as handle:
        json.dump(value, handle, ensure_ascii=False, indent=2)
        handle.write("\n")


def identity(path: Path):
    raw = path.read_bytes()
    return {"path": str(path), "bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest()}


def inventory(paths):
    return [identity(path) for path in sorted(paths)]


def execute(arguments, prefix: Path, timeout=180, cwd=REPO):
    start = time.perf_counter_ns()
    process = subprocess.run([str(item) for item in arguments], cwd=cwd, capture_output=True, timeout=timeout)
    elapsed = (time.perf_counter_ns() - start) / 1_000_000
    prefix.with_suffix(".stdout.log").write_bytes(process.stdout)
    prefix.with_suffix(".stderr.log").write_bytes(process.stderr)
    receipt = {"argv": [str(item) for item in arguments], "cwd": str(cwd),
               "exit_code": process.returncode, "elapsed_ms": elapsed,
               "stdout_path": str(prefix.with_suffix(".stdout.log")),
               "stderr_path": str(prefix.with_suffix(".stderr.log"))}
    save(prefix.with_suffix(".process.json"), receipt)
    if process.returncode:
        raise RuntimeError(f"Process exited {process.returncode}, see {prefix}.stderr.log")
    return receipt


def dependencies(cache: Path, output: Path):
    cache.mkdir(parents=True, exist_ok=True)
    receipts = []
    for entry in load(LOCK)["artifacts"]:
        destination = cache / entry["filename"]
        start = time.perf_counter_ns()
        cached = destination.exists()
        if not cached:
            # Windows urllib uses the configured system proxy through getproxies().
            with urllib.request.urlopen(entry["url"], timeout=90) as response:
                raw = response.read(entry["bytes"] + 1)
            if len(raw) != entry["bytes"] or hashlib.sha256(raw).hexdigest() != entry["sha256"]:
                raise RuntimeError("Official dependency download differs from pinned lock " + entry["filename"])
            with destination.open("xb") as handle:
                handle.write(raw)
        actual = identity(destination)
        if actual["bytes"] != entry["bytes"] or actual["sha256"] != entry["sha256"]:
            raise RuntimeError("Dependency cache differs from lock " + entry["filename"])
        receipts.append({**actual, "name": entry["name"], "version": entry["version"],
                         "url": entry["url"], "cache_hit": cached,
                         "this_run_download_or_verify_ms": (time.perf_counter_ns() - start) / 1_000_000})
    setup_path = cache / "setup.json"
    setup = load(setup_path) if setup_path.exists() else None
    save(output / "dependency-verification.json", {"status": "passed", "dependencies": receipts,
                                                   "original_measured_setup": setup})
    return receipts, setup


def database(path: Path):
    before = identity(path)
    connection = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
    try:
        connection.execute("PRAGMA query_only=ON")
        connection.execute("BEGIN")
        check = connection.execute("PRAGMA quick_check").fetchall()
        rows = connection.execute("SELECT slot,storage_version,revision,payload,typeof(payload) FROM inspection_snapshot").fetchall()
    finally:
        connection.close()
    assert check == [("ok",)], (path, check)
    assert len(rows) == 1 and rows[0][0] == 1, (path, rows)
    assert before == identity(path), "Read-only audit changed database bytes"
    slot, version, revision, payload, kind = rows[0]
    assert kind == "blob" and type(payload) is bytes
    return {**before, "slot": slot, "storage_version": version, "revision": revision,
            "quick_check": "ok", "payload": payload}


def audit_round(data: Path, manifest):
    receipts = []
    for index, fixture in enumerate(manifest["snapshot_cases"]):
        expectation = fixture["expected"]
        accepted = expectation["result"] == "accepted"
        expected_path = expectation["normalized_snapshot"] if accepted else "expected/valid-empty.json"
        actual = database(data / f"snapshot-{index:02d}.sqlite3")
        assert actual["storage_version"] == 1 and actual["revision"] == int(accepted)
        assert json.loads(actual.pop("payload")) == load(FIXTURES / expected_path), fixture["id"]
        receipts.append({**actual, "fixture_id": fixture["id"], "expected": expected_path, "status": "passed"})
    for index, suite in enumerate(manifest["operation_suites"]):
        revision = sum(step["expected"]["result"] == "accepted" and step["operation"] in ("add", "edit", "import_replace")
                       for step in suite["steps"])
        expected_path = suite["steps"][-1]["expected"]["snapshot"]
        actual = database(data / f"suite-{index:02d}.sqlite3")
        assert actual["storage_version"] == 1 and actual["revision"] == revision
        assert json.loads(actual.pop("payload")) == load(FIXTURES / expected_path), suite["id"]
        receipts.append({**actual, "fixture_id": suite["id"], "expected": expected_path, "status": "passed"})
    return receipts


def audit_storage(data: Path):
    # Fixed storage probes have independent literals, separate from the 74/25 static fixtures.
    details = []
    for filename, title, revision in (("busy.sqlite3", "重试草稿😀", 1), ("conflict.sqlite3", "实例B", 2)):
        actual = database(data / filename)
        expected = {"format_version": 1, "next_id": 2, "records": [
            {"id": 1, "title": title, "category": "设备", "status": "open", "notes": "第一行\r\n第二行 😀"}]}
        assert actual["storage_version"] == 1 and actual["revision"] == revision
        assert json.loads(actual.pop("payload")) == expected
        details.append({**actual, "status": "passed"})
    version = database(data / "corrupt-version.sqlite3")
    assert version["storage_version"] == 2 and version["revision"] == 0
    assert json.loads(version.pop("payload")) == load(FIXTURES / "expected/valid-empty.json")
    details.append({**version, "status": "passed", "expected_rejection": "UnsupportedStorageVersion"})
    payload = database(data / "corrupt-payload.sqlite3")
    assert payload["storage_version"] == 1 and payload["revision"] == 0 and payload.pop("payload") == b"{"
    details.append({**payload, "status": "passed", "expected_rejection": "CorruptPayload"})
    return details


def source_paths():
    return [*JAVA.rglob("*.java"), LOCK, Path(__file__).resolve()]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--java-home", type=Path, default=DEFAULT_HOME)
    parser.add_argument("--cache", type=Path, default=DEFAULT_CACHE)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    arguments = parser.parse_args()
    output = arguments.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    started = time.perf_counter_ns()
    result = {"format_version": 1, "requirements_version": 388, "change_event": 386,
              "created_utc": datetime.now(timezone.utc).isoformat(), "status": "running"}
    try:
        fixtures_before = inventory(path for path in FIXTURES.rglob("*") if path.is_file())
        sources_before = inventory(source_paths())
        jars, setup = dependencies(arguments.cache.resolve(), output)
        javac = arguments.java_home / "bin/javac.exe"
        java = arguments.java_home / "bin/java.exe"
        java_version = execute([java, "-version"], output / "java-version")
        compiler_version = execute([javac, "-version"], output / "javac-version")
        classes = output / "classes"
        classes.mkdir()
        native = output / "native"
        native.mkdir()
        jar_classpath = os.pathsep.join(entry["path"] for entry in jars)
        sources = sorted(JAVA.glob("src/*.java"))
        build = execute([javac, "--release", "17", "-encoding", "UTF-8", "-Xlint:all", "-Werror",
                         "-cp", jar_classpath, "-d", classes, *sources], output / "build")
        classpath = str(classes) + os.pathsep + jar_classpath
        command = [java, "-Dfile.encoding=UTF-8", f"-Djava.io.tmpdir={native}", f"-Dorg.sqlite.tmpdir={native}",
                   "-cp", classpath, "FixtureMain"]
        manifest = load(MANIFEST)
        rounds = []
        audit = []
        storage_audit = []
        for index in range(1, 4):
            report_path = output / f"round-{index}.json"
            data = output / f"round-{index}-data"
            process = execute([*command, "sqlite-fixtures", MANIFEST, report_path, data], output / f"round-{index}")
            report = load(report_path)
            assert report["status"] == "passed" and report["failures"] == 0 and report["case_count"] == 103
            assert report["snapshot_cases"] == 74 and report["operation_steps"] == 25 and len(report["storage_cases"]) == 4
            probe_path = output / f"round-{index}-restart.json"
            restart = execute([*command, "sqlite-inspect", report["restart_probe_database"], probe_path],
                              output / f"round-{index}-restart")
            probe = load(probe_path)
            assert probe["quick_check"] == "ok" and probe["stored"] == report["restart_probe_expected"]
            audit.extend(audit_round(data, manifest))
            storage_audit.extend(audit_storage(data))
            rounds.append({"round": index, "report_path": str(report_path), "process": process,
                           "restart_process": restart, "internal_elapsed_ms": report["elapsed_ms"],
                           "cases": report["case_count"], "failures": report["failures"],
                           "sqlite_version": report["sqlite_version"], "storage_cases": report["storage_cases"]})
        fixtures_after = inventory(path for path in FIXTURES.rglob("*") if path.is_file())
        assert fixtures_before == fixtures_after, "Original fixture inventory changed"
        assert sources_before == inventory(source_paths()), "Java source changed during execution"
        save(output / "fixture-inventory.json", {"status": "unchanged", "files": fixtures_after})
        save(output / "source-inventory.json", {"status": "unchanged_during_execution", "files": sources_before})
        save(output / "compiled-inventory.json", {"files": inventory(classes.rglob("*.class"))})
        save(output / "independent-database-audit.json", {"status": "passed", "python_version": sys.version,
             "python_sqlite_version": sqlite3.sqlite_version, "read_only": True,
             "static_expected_database_count": len(audit), "storage_probe_database_count": len(storage_audit),
             "databases": audit, "storage_probes": storage_audit})
        source_lines = sum(len(path.read_text(encoding="utf-8").splitlines()) for path in sources)
        setup_ms = sum(entry["download_and_verification_ms"] for entry in setup["artifacts"]) if setup else None
        result.update({"status": "passed", "implementation": "Java", "total_cases": 309, "failures": 0,
                       "round_count": 3, "fresh_process_reopens": 3, "static_expected_databases": len(audit),
                       "storage_probe_databases": len(storage_audit), "rounds": rounds,
                       "manifest": identity(MANIFEST), "source_lines_java": source_lines,
                       "jdk": {"java": identity(java), "javac": identity(javac), "java_version": java_version,
                               "compiler_version": compiler_version, "setup": "Existing local JDK; installation cost unmeasured"},
                       "environment": {"platform": platform.platform(), "machine": platform.machine(),
                                       "processor": platform.processor(), "python": sys.version},
                       "build": build, "dependencies": jars, "original_dependency_setup_ms": setup_ms,
                       "active_human_hours": None, "elapsed_ms": (time.perf_counter_ns() - started) / 1_000_000,
                       "comparison_baseline": "target/verification/continuation-385-sqlite-comparison-first/result.json",
                       "scope": "Original 74 snapshots and 25 operations plus 4 SQLite probes per round",
                       "unmeasured_scope": ["Java GUI", "Android or independent target deployment", "Actual process interruption",
                                            "Full V1 application request protocol", "Rules callbacks", "Active human work hours"]})
        with (output / "java-cost-record.csv").open("x", encoding="utf-8", newline="") as handle:
            writer = csv.DictWriter(handle, fieldnames=["implementation", "phase", "requirements_version", "change_event",
                "environment", "active_human_hours", "elapsed_ms", "source_lines", "dependencies", "evidence", "notes"])
            writer.writeheader()
            common = {"implementation": "Java", "requirements_version": 388, "change_event": 386,
                      "environment": "Windows x64 / Microsoft OpenJDK 17.0.14+7", "active_human_hours": "",
                      "source_lines": source_lines, "dependencies": "Xerial 3.50.3.0 / Jackson-core 2.18.2 / SLF4J 2.0.17"}
            writer.writerow({**common, "phase": "dependency_download_and_verification", "elapsed_ms": setup_ms,
                             "evidence": str(arguments.cache / "setup.json"), "notes": "Official Maven jar+SHA1+POM download and local verification; existing JDK installation unmeasured"})
            writer.writerow({**common, "phase": "javac_build", "elapsed_ms": build["elapsed_ms"],
                             "evidence": str(output / "build.process.json"), "notes": "Fresh output classes; -Xlint:all -Werror"})
            for sample in rounds:
                writer.writerow({**common, "phase": f"sqlite_round_{sample['round']}", "elapsed_ms": sample["process"]["elapsed_ms"],
                                 "evidence": sample["report_path"], "notes": "Whole JVM process wall time; internal elapsed and restart separately recorded"})
    except Exception as error:
        result.update({"status": "failed", "error": repr(error), "elapsed_ms": (time.perf_counter_ns() - started) / 1_000_000})
        save(output / "result.json", result)
        raise
    save(output / "result.json", result)
    print(f"passed Java 309 cases / 0 failures / {len(audit)} static-expected DB audits / 3 fresh-process reopens")


if __name__ == "__main__":
    main()
