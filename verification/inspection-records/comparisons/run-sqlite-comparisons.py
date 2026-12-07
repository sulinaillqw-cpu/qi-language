"""Build and measure independent Go and C# SQLite fixture implementations."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import sqlite3
import subprocess
import time


PROJECT = Path(__file__).resolve().parents[3]
COMPARISONS = Path(__file__).resolve().parent


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def identities(root: Path, suffixes: set[str] | None = None) -> list[dict]:
    files = []
    for path in sorted(root.rglob("*")):
        if not path.is_file() or any(part in {"obj", "bin", "__pycache__"} for part in path.relative_to(root).parts):
            continue
        if suffixes is not None and path.suffix not in suffixes:
            continue
        data = path.read_bytes()
        files.append({"path": path.relative_to(root).as_posix(), "bytes": len(data),
                      "sha256": hashlib.sha256(data).hexdigest(), "lines": len(data.splitlines())})
    return files


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--samples", type=int, default=3, choices=range(1, 21))
    parser.add_argument("--go", type=Path, default=PROJECT / "target/verification/tools/go1.27.4/go/bin/go.exe")
    parser.add_argument("--dotnet", default=shutil.which("dotnet"))
    parser.add_argument("--dependency-cache", type=Path, default=PROJECT / "target/verification/continuation-385-sqlite-setup-first")
    arguments = parser.parse_args()
    output = arguments.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    started = datetime.now(timezone.utc).isoformat()
    report = {"requirements_version": 385, "change_event": 384, "status": "running", "started_utc": started,
              "scope": "strict fixture business and SQLite persistence", "processes": [], "samples": [],
              "active_human_hours": None, "errors": []}
    manifest = PROJECT / "verification/inspection-records/fixtures/manifest.json"
    fixture_before = identities(manifest.parent)
    source_before = identities(COMPARISONS, {".go", ".cs", ".csproj", ".json", ".mod", ".sum", ".py"})
    environment = os.environ.copy()
    environment["GOTOOLCHAIN"] = "local"
    environment["GOMODCACHE"] = str(arguments.dependency_cache / "go-mod-cache")
    environment["GOCACHE"] = str(arguments.dependency_cache / "go-build-cache")
    environment["NUGET_PACKAGES"] = str(arguments.dependency_cache / "nuget-packages")
    proxy_metadata = arguments.dependency_cache / "go-dependencies.json"
    if proxy_metadata.exists():
        proxy = json.loads(proxy_metadata.read_text(encoding="utf-8-sig"))
        environment.setdefault("HTTPS_PROXY", f"http://{proxy['proxy_host']}:{proxy['proxy_port']}")
        environment.setdefault("HTTP_PROXY", environment["HTTPS_PROXY"])
    system_directory = Path(os.environ.get("SystemRoot", r"C:\Windows"))

    def execute(name: str, command: list[str], cwd: Path, timeout: int = 120) -> dict:
        begin = time.perf_counter()
        process = subprocess.run(command, cwd=cwd, env=environment, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
        elapsed = (time.perf_counter() - begin) * 1000
        (output / (name + ".stdout.log")).write_bytes(process.stdout)
        (output / (name + ".stderr.log")).write_bytes(process.stderr)
        record = {"name": name, "command": command, "working_directory": str(cwd),
                  "exit_code": process.returncode, "elapsed_ms": elapsed,
                  "stdout": process.stdout.decode("utf-8", errors="replace"), "stderr": process.stderr.decode("utf-8", errors="replace")}
        report["processes"].append(record)
        if process.returncode:
            raise RuntimeError(f"{name} exited {process.returncode}; inspect saved stdout/stderr")
        return record

    try:
        go = str(arguments.go.resolve())
        dotnet = str(Path(arguments.dotnet).resolve())
        execute("go-version", [go, "version"], output)
        execute("dotnet-version", [dotnet, "--version"], COMPARISONS / "csharp")
        go_exe = output / "inspection-go.exe"
        cs_bin = output / "csharp-bin"
        cs_obj = output / "csharp-obj"
        execute("go-build", [go, "build", "-mod=readonly", "-trimpath", "-o", str(go_exe), "."], COMPARISONS / "go", 180)
        project = COMPARISONS / "csharp/InspectionComparison.csproj"
        intermediate = "-p:BaseIntermediateOutputPath=" + str(cs_obj) + os.sep
        execute("csharp-restore-locked", [dotnet, "restore", str(project), "--locked-mode", "--source", "https://api.nuget.org/v3/index.json", intermediate], project.parent)
        execute("csharp-build", [dotnet, "build", str(project), "--no-restore", "-c", "Release", "-o", str(cs_bin), intermediate], project.parent)
        cs_dll = cs_bin / "InspectionComparison.dll"
        commands = {"Go": [str(go_exe)], "C#": [dotnet, str(cs_dll)]}
        binary_before = {"Go": digest(go_exe), "C#": digest(cs_dll)}
        native = cs_bin / "runtimes/win-x64/native/e_sqlite3.dll"
        report["binaries"] = {"Go": {"path": str(go_exe), "bytes": go_exe.stat().st_size, "sha256": binary_before["Go"]},
                              "C#": {"path": str(cs_dll), "bytes": cs_dll.stat().st_size, "sha256": binary_before["C#"]},
                              "C# native SQLite": {"path": str(native), "bytes": native.stat().st_size, "sha256": digest(native)}}
        for implementation, command in commands.items():
            label = "go" if implementation == "Go" else "csharp"
            memory = output / (label + "-memory-regression.json")
            execute(label + "-memory-regression", command + ["fixtures", str(manifest), str(memory)], system_directory)
            checked = json.loads(memory.read_text(encoding="utf-8-sig"))
            assert checked["failures"] == 0 and checked["snapshot_cases"] == 74 and checked["operation_steps"] == 25
        for iteration in range(1, arguments.samples + 1):
            for implementation, command in commands.items():
                label = "go" if implementation == "Go" else "csharp"
                name = f"{label}-sqlite-{iteration}"
                result = output / (name + ".json")
                data = output / (name + "-data")
                measured = execute(name, command + ["sqlite-fixtures", str(manifest), str(result), str(data)], system_directory)
                sample = json.loads(result.read_text(encoding="utf-8-sig"))
                assert sample["status"] == "passed" and sample["failures"] == 0
                assert sample["snapshot_cases"] == 74 and sample["operation_suites"] == 4 and sample["operation_steps"] == 25
                assert len(sample["storage_cases"]) == 4 and len(sample["cases"]) == 103
                restarted = output / (name + "-process-reopen.json")
                execute(name + "-process-reopen", command + ["sqlite-inspect", sample["restart_probe_database"], str(restarted)], system_directory)
                actual = json.loads(restarted.read_text(encoding="utf-8-sig"))
                assert actual == sample["restart_probe_expected"]
                with sqlite3.connect(Path(sample["restart_probe_database"]).as_uri() + "?mode=ro", uri=True) as connection:
                    assert connection.execute("PRAGMA quick_check").fetchone()[0] == "ok"
                    revision, payload = connection.execute("SELECT revision,payload FROM inspection_snapshot WHERE slot=1").fetchone()
                    assert revision == actual["revision"] and json.loads(payload) == actual["snapshot"]
                report["samples"].append({"implementation": implementation, "iteration": iteration,
                                          "process_elapsed_ms": measured["elapsed_ms"], "report": sample,
                                          "fresh_process_reopen": "passed", "independent_sqlite_check": "passed"})
        assert fixture_before == identities(manifest.parent)
        assert source_before == identities(COMPARISONS, {".go", ".cs", ".csproj", ".json", ".mod", ".sum", ".py"})
        assert binary_before == {"Go": digest(go_exe), "C#": digest(cs_dll)}
        report["fixtures_unchanged"] = True
        report["sources_unchanged_during_capture"] = True
        report["fixture_manifest_sha256"] = digest(manifest)
        report["fixture_identities"] = fixture_before
        report["source_identities"] = source_before
        report["environment"] = {"os": platform.platform(), "architecture": platform.machine(), "python": platform.python_version(),
                                 "go_module_cache": environment["GOMODCACHE"], "go_build_cache": environment["GOCACHE"],
                                 "nuget_packages": environment["NUGET_PACKAGES"], "cache_condition": "Go reuses first isolated cold build; C# fresh intermediates use restored package cache"}
        report["total_fixture_storage_cases_passed"] = sum(len(s["report"]["cases"]) for s in report["samples"])
        report["fresh_process_reopens"] = len(report["samples"])
        report["status"] = "passed"
    except Exception as error:
        report["status"] = "failed"
        report["errors"].append({"type": type(error).__name__, "message": str(error)})
    finally:
        report["completed_utc"] = datetime.now(timezone.utc).isoformat()
        (output / "result.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({"status": report["status"], "samples": len(report["samples"]), "errors": report["errors"], "result": str(output / "result.json")}, ensure_ascii=False))
    return 0 if report["status"] == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
