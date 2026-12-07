"""Verify a shipped candidate CLI, examples, library and frozen artifacts."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import re
import stat
import subprocess
import sys
import time


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def identity(path: Path) -> dict:
    attributes = path.lstat()
    require(stat.S_ISREG(attributes.st_mode), f"Expected a regular file: {path}")
    require(not getattr(attributes, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT,
        f"Reparse-point input is unsupported: {path}")
    content = path.read_bytes()
    return {"path": str(path), "bytes": len(content), "sha256": hashlib.sha256(content).hexdigest()}


def write_json(path: Path, value: dict) -> None:
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def bundle_identity(bundle: Path, requirements_version: int = 394) -> dict:
    manifest_path = bundle / "BUILD_INFO.json"
    manifest_identity = identity(manifest_path)
    manifest = json.loads(manifest_path.read_text(encoding="utf-8-sig"))
    require(manifest.get("requirements_version") == requirements_version and manifest.get("target") == "x86_64-pc-windows-msvc"
        and manifest.get("release_status") == "development_candidate", f"Expected the {requirements_version} Windows x64 candidate manifest")
    entries = manifest.get("files")
    require(isinstance(entries, list) and bool(entries), "Candidate manifest has no payload files")
    expected = {}
    case_insensitive = set()
    for entry in entries:
        require(isinstance(entry, dict), "Payload entries must be objects")
        relative = entry.get("path")
        require(isinstance(relative, str), "Payload path must be a string")
        parts = PurePosixPath(relative)
        require(bool(relative) and not parts.is_absolute() and "\\" not in relative and ":" not in relative
            and all(part not in ("", ".", "..") for part in relative.split("/")), "Invalid relative payload path")
        require(relative.casefold() != "build_info.json" and relative.casefold() not in case_insensitive,
            "Duplicate or reserved payload path")
        require(type(entry.get("bytes")) is int and entry["bytes"] >= 0
            and isinstance(entry.get("sha256"), str) and re.fullmatch(r"[0-9a-fA-F]{64}", entry["sha256"]),
            f"Invalid payload identity: {relative}")
        case_insensitive.add(relative.casefold())
        expected[relative] = entry
    actual_files = set()
    for current, directories, names in os.walk(bundle, followlinks=False):
        parent = Path(current)
        for name in directories + names:
            path = parent / name
            attributes = path.lstat()
            require(not getattr(attributes, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
                and not path.is_symlink(), f"Bundle contains a reparse point or symbolic link: {path}")
        actual_files.update((parent / name).relative_to(bundle).as_posix() for name in names)
    require(actual_files == set(expected) | {"BUILD_INFO.json"}, "Candidate payload file set differs from its manifest")
    files = []
    for relative, entry in sorted(expected.items()):
        actual = identity(bundle / relative)
        require(actual["bytes"] == entry["bytes"] and actual["sha256"] == entry["sha256"].lower(),
            f"Payload identity mismatch: {relative}")
        files.append({**actual, "path": relative})
    require("qi.exe" in expected, "Candidate payload is missing qi.exe")
    return {"manifest": manifest_identity, "cli": identity(bundle / "qi.exe"), "payload_files": len(files), "files": files}


def execute(name: str, arguments: list[str], cwd: Path, output: Path, cli: dict, commands: list[dict]) -> tuple[dict, bytes, bytes]:
    require(identity(Path(cli["path"])) == cli, "The candidate CLI identity changed before execution")
    stdout_path = output / (name + ".stdout.log")
    stderr_path = output / (name + ".stderr.log")
    record = {"name": name, "executable": cli, "arguments": arguments, "working_directory": str(cwd),
        "started_utc": datetime.now(timezone.utc).isoformat(), "exit_code": None, "timed_out": False}
    commands.append(record)
    started = time.perf_counter()
    try:
        with stdout_path.open("xb") as stdout, stderr_path.open("xb") as stderr:
            process = subprocess.run([cli["path"], *arguments], cwd=cwd, stdin=subprocess.DEVNULL,
                stdout=stdout, stderr=stderr, timeout=60, check=False)
        record["exit_code"] = process.returncode
    except subprocess.TimeoutExpired:
        record["timed_out"] = True
        raise ValueError(f"{name} exceeded its 60 second process timeout") from None
    finally:
        record["elapsed_ms"] = (time.perf_counter() - started) * 1000
        record["completed_utc"] = datetime.now(timezone.utc).isoformat()
        record["stdout"] = identity(stdout_path)
        record["stderr"] = identity(stderr_path)
    return record, stdout_path.read_bytes(), stderr_path.read_bytes()


def check_success(record: dict, stdout: bytes, stderr: bytes, expected_stdout: str | None = None) -> None:
    require(record["exit_code"] == 0 and not stderr, f"{record['name']} failed, inspect its native logs")
    if expected_stdout is not None:
        # The human CLI adds one presentation LF after the complete VM buffer.
        require(stdout == expected_stdout.encode("utf-8") + b"\n", f"{record['name']} stdout differs from the expected VM output")


def verify_cli(bundle: Path, output: Path, result: dict) -> None:
    cli = result["bundle_before"]["cli"]
    commands = result["commands"]
    hello = bundle / "examples/hello"
    record, stdout, stderr = execute("hello-check", ["check"], hello, output, cli, commands)
    check_success(record, stdout, stderr)
    require(stdout.startswith(b"check ok:"), "hello check did not report successful analysis")
    record, stdout, stderr = execute("hello-run", ["run", "--bounded"], hello, output, cli, commands)
    check_success(record, stdout, stderr, "你好，Qi\n")

    library = bundle / "libraries/qi_std"
    record, stdout, stderr = execute("qi-std-test", ["test"], library, output, cli, commands)
    check_success(record, stdout, stderr)
    report = stdout.decode("utf-8")
    summaries = re.findall(r"^Qi tests: (\d+) passed, (\d+) failed$", report, re.MULTILINE)
    passed_paths = re.findall(r"^PASS (.+)$", report, re.MULTILINE)
    expected_paths = sorted(path.relative_to(library).as_posix() for path in (library / "tests").rglob("*.qi"))
    require(len(summaries) == 1, "The library test output must contain one actual test count")
    passed, failed = (int(value) for value in summaries[0])
    result["standard_library_tests"] = {"passed": passed, "failed": failed, "passed_paths": passed_paths,
        "packaged_test_files": expected_paths, "stdout_sha256": record["stdout"]["sha256"]}
    require(failed == 0 and passed == len(passed_paths) and sorted(passed_paths) == expected_paths and passed > 0,
        "Library test counts or passed files differ from the packaged tests")

    consumer = library / "examples/consumer"
    record, stdout, stderr = execute("consumer-check", ["check"], consumer, output, cli, commands)
    check_success(record, stdout, stderr)
    require(stdout.startswith(b"check ok:"), "consumer check did not report successful analysis")
    record, stdout, stderr = execute("consumer-run", ["run", "--bounded"], consumer, output, cli, commands)
    check_success(record, stdout, stderr, "Qi / 中文\ncount=3\ntotal=16\n")

    fixture_root = bundle / "verification/compatibility/fixtures"
    fixture_manifest_path = fixture_root / "manifest.json"
    policy = json.loads((bundle / "verification/compatibility/policy.json").read_text(encoding="utf-8-sig"))
    manifest = json.loads(fixture_manifest_path.read_text(encoding="utf-8-sig"))
    require(policy.get("requirements_version") == 391 and manifest.get("requirements_version") == 391
        and identity(fixture_manifest_path)["sha256"] == policy.get("fixture_manifest_sha256"),
        "Fixture manifest identity differs from the frozen policy")
    fixtures = manifest["fixtures"]
    require(sorted(item["version"] for item in fixtures) == [10, 11, 12, 13], "Expected exactly frozen artifact versions 10 through 13")
    result["fixtures"] = []
    for fixture in sorted(fixtures, key=lambda item: item["version"]):
        version = fixture["version"]
        require(fixture["path"] == f"v{version}.lybc" and fixture["source"] == f"v{version}.qi",
            "Unexpected frozen fixture path")
        path = fixture_root / fixture["path"]
        before = identity(path)
        original = path.read_bytes()
        require(before["bytes"] == fixture["bytes"] and before["sha256"] == fixture["sha256"]
            and original[:6] == b"LYIBC\0" and int.from_bytes(original[6:8], "little") == version,
            f"Frozen artifact identity or header differs for v{version}")
        require(identity(fixture_root / fixture["source"])["sha256"] == fixture["source_sha256"],
            f"Frozen artifact source identity differs for v{version}")
        record, stdout, stderr = execute(f"fixture-v{version}", ["run-artifact", str(path)], output, output, cli, commands)
        check_success(record, stdout, stderr, fixture["expected_stdout"])
        require(identity(path) == before and path.read_bytes() == original, f"Frozen artifact v{version} changed during execution")
        result["fixtures"].append({"version": version, "input_before": before, "input_after": identity(path),
            "expected_stdout": fixture["expected_stdout"], "stdout": record["stdout"], "passed": True})

    negative_root = output / "negative-inputs"
    negative_root.mkdir()
    original = (fixture_root / "v13.lybc").read_bytes()
    unsupported = bytearray(original)
    unsupported[6:8] = (14).to_bytes(2, "little")
    result["negative_controls"] = []
    for name, content, diagnostic in (("unsupported-v14", bytes(unsupported), "UnsupportedVersion"),
            ("truncated-v13", original[:8], "Truncated")):
        path = negative_root / (name + ".lybc")
        with path.open("xb") as stream:
            stream.write(content)
        before = identity(path)
        record, stdout, stderr = execute(name, ["run-artifact", str(path)], output, output, cli, commands)
        after = identity(path)
        require(record["exit_code"] == 1 and stdout == b"" and diagnostic.encode("ascii") in stderr,
            f"{name} did not reject with exit 1, empty stdout and the expected decode diagnostic")
        require(before == after and path.read_bytes() == content, f"{name} input bytes changed during rejection")
        result["negative_controls"].append({"name": name, "exit_code": record["exit_code"], "stdout_bytes": len(stdout),
            "decode_diagnostic": diagnostic, "rejected_before_execution": True, "input_before": before,
            "input_after": after, "input_bytes_unchanged": True})


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--requirements-version", type=int, default=394)
    args = parser.parse_args()
    require(not os.path.lexists(args.output), "Choose a new CLI acceptance output directory")
    bundle_attributes = args.bundle.lstat()
    require(stat.S_ISDIR(bundle_attributes.st_mode) and not args.bundle.is_symlink()
        and not getattr(bundle_attributes, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT,
        "Use a regular candidate bundle directory")
    bundle = args.bundle.resolve()
    output = args.output.resolve()
    require(output != bundle and not output.is_relative_to(bundle), "Keep CLI acceptance output outside the candidate bundle")
    output.mkdir(parents=True, exist_ok=False)
    result = {"requirements_version": args.requirements_version, "status": "failed", "passed": False, "scope": "candidate_cli_acceptance",
        "started_utc": datetime.now(timezone.utc).isoformat(), "bundle_directory": str(bundle),
        "output_directory": str(output), "entry_script": identity(Path(__file__)), "commands": [], "errors": [],
        "ui_executed": False, "environment": {"machine_name": platform.node(), "os": platform.platform(),
            "architecture": platform.machine(), "python": sys.version, "python_executable": str(Path(sys.executable).resolve())}}
    checks_completed = False
    try:
        require(sys.platform == "win32", "Candidate CLI acceptance requires Windows")
        result["bundle_before"] = bundle_identity(bundle, args.requirements_version)
        verify_cli(bundle, output, result)
        checks_completed = True
    except Exception as error:
        result["errors"].append(f"{type(error).__name__}: {error}")
    finally:
        if "bundle_before" in result:
            try:
                result["bundle_after"] = bundle_identity(bundle, args.requirements_version)
                result["bundle_unchanged"] = result["bundle_before"] == result["bundle_after"]
                require(result["bundle_unchanged"], "The bundle identity changed during CLI acceptance")
            except Exception as error:
                result["bundle_unchanged"] = False
                result["errors"].append(f"Final bundle verification failed: {type(error).__name__}: {error}")
        if checks_completed and not result["errors"]:
            result["status"] = "passed"
            result["passed"] = True
        result["completed_utc"] = datetime.now(timezone.utc).isoformat()
        result["exit_code"] = 0 if result["passed"] else 1
        write_json(output / "result.json", result)
    print(json.dumps({"status": result["status"], "passed": result["passed"], "commands": len(result["commands"]),
        "result": str(output / "result.json"), "errors": result["errors"]}, ensure_ascii=True))
    return result["exit_code"]


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(json.dumps({"status": "failed", "error": f"{type(error).__name__}: {error}"}, ensure_ascii=True), file=sys.stderr)
        raise SystemExit(1)
