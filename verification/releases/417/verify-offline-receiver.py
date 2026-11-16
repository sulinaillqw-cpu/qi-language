"""Exercise a packaged Qi CLI in a second local directory with no catalog available."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import time


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def identity(path: Path) -> dict:
    data = path.read_bytes()
    return {"path": str(path), "bytes": len(data), "sha256": sha256(data)}


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.encode("utf-8"))


def snapshot(root: Path) -> dict[str, bytes]:
    files = [root / "qi.toml", *sorted((root / "src").rglob("*.qi"))]
    return {path.relative_to(root).as_posix(): path.read_bytes() for path in files}


def package_digest(files: dict[str, bytes]) -> str:
    encoded = bytearray()
    for relative, data in sorted(files.items()):
        encoded.extend(relative.encode("utf-8"))
        encoded.append(0)
        encoded.extend(len(data).to_bytes(8, "little"))
        encoded.extend(sha256(data).encode("ascii"))
    return sha256(encoded)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    cli = args.cli.resolve(strict=True)
    if not cli.is_file():
        parser.error("--cli must be the packaged Qi executable")
    output = args.output.absolute()
    output.parent.mkdir(parents=True, exist_ok=True)
    output = output.parent.resolve(strict=True) / output.name
    output.mkdir(exist_ok=False)
    started = datetime.now(timezone.utc).isoformat()
    cli_before = identity(cli)
    commands = []
    checks = []
    steps = []
    expected_files = []
    locked_identity = None

    def check(name: str, condition: bool, detail=None) -> None:
        item = {"name": name, "passed": bool(condition)}
        if detail is not None:
            item["detail"] = detail
        checks.append(item)
        if not condition:
            raise AssertionError(name)

    def command(name: str, cwd: Path, arguments: list[str], expected_exit: int = 0) -> dict:
        began = time.monotonic()
        record = {"name": name, "cwd": str(cwd), "argv": [str(cli), *arguments],
                  "expected_exit_code": expected_exit}
        commands.append(record)
        try:
            process = subprocess.run(record["argv"], cwd=cwd, stdin=subprocess.DEVNULL,
                                     capture_output=True, timeout=60)
        except (subprocess.TimeoutExpired, OSError) as error:
            record["error"] = str(error)
            raise
        record.update(exit_code=process.returncode, elapsed_ms=round((time.monotonic() - began) * 1000, 3),
                      stdout=process.stdout.decode("utf-8", errors="replace"),
                      stderr=process.stderr.decode("utf-8", errors="replace"))
        for stream in ("stdout", "stderr"):
            path = output / "commands" / f"{len(commands):02d}-{name}.{stream}.log"
            path.parent.mkdir(exist_ok=True)
            path.write_bytes(getattr(process, stream))
            record[stream + "_file"] = identity(path)
        check(name + "_exit", process.returncode == expected_exit, process.returncode)
        return record

    error = None
    try:
        producer = output / "producer"
        receiver = output / "receiver-separated"
        media = output / "dependency-media"
        manifest = ('[project]\nname = "offline_receiver"\n[dependencies]\n'
                    'math = { registry = "catalog", version = "^1.0" }\n')
        source = ('import math.lib as math\nfun main() {\n'
                  '    println("离线接收 😀")\n    println(math.value())\n}\n')
        write(producer / "qi.toml", manifest)
        write(producer / "src/main.qi", source)
        for version, value in [("1.0.0", 10), ("1.4.0", 42), ("1.8.0-beta.1", 99), ("2.0.0", 200)]:
            root = producer / "catalog/math" / version
            write(root / "qi.toml", f'[project]\nname = "math"\nversion = "{version}"\n')
            write(root / "src/lib.qi", f'module lib\nfun value() -> Int {{\n    return {value}\n}}\n')
        expected = snapshot(producer / "catalog/math/1.4.0")
        expected_files = [{"relative_path": relative, "bytes": len(data), "sha256": sha256(data)}
                          for relative, data in sorted(expected.items())]
        command("resolve-lock", producer, ["deps", "lock"])
        lock_bytes = (producer / "qi.lock").read_bytes()
        locked_identity = {"bytes": len(lock_bytes), "sha256": sha256(lock_bytes)}
        lock = json.loads(lock_bytes)
        node = lock["packages"]["math"]
        check("highest_matching_stable_version_selected", node["version"] == "1.4.0", node["version"])
        check("root_manifest_digest_matches_actual_bytes", lock["manifest_sha256"] == sha256(manifest.encode("utf-8")))
        check("independent_package_digest_matches_lock", package_digest(expected) == node["sha256"], node["sha256"])
        check("producer_installed_bytes_equal_declared_source",
              snapshot(producer / ".qi/packages" / node["sha256"]) == expected)
        baseline = command("producer-run", producer, ["run"])
        expected_stdout = "离线接收 😀\n42"
        check("producer_executes_selected_source", baseline["stdout"].replace("\r\n", "\n").strip() == expected_stdout)
        command("create-offline-bundle", producer, ["deps", "bundle", "--out", "offline"])
        check("bundle_lock_equals_producer_lock", (producer / "offline/qi.lock").read_bytes() == lock_bytes)
        check("bundle_package_source_bytes_match_original",
              snapshot(producer / "offline/packages" / node["sha256"]) == expected)
        catalog_source = producer / "catalog/math/1.4.0/src/lib.qi"
        catalog_before = identity(catalog_source)
        write(catalog_source, 'module lib\nfun value() -> Int {\n    return 999\n}\n')
        steps.append({"name": "original-catalog-source-edited", "before": catalog_before,
                      "after": identity(catalog_source)})
        new_version = producer / "catalog/math/1.6.0"
        write(new_version / "qi.toml", '[project]\nname="math"\nversion="1.6.0"\n')
        write(new_version / "src/lib.qi", 'module lib\nfun value() -> Int {\n    return 66\n}\n')
        command("verify-existing-lock-after-catalog-changes", producer, ["deps", "lock"])
        check("lock_bytes_stable_after_catalog_changes", (producer / "qi.lock").read_bytes() == lock_bytes)
        stable = command("run-after-catalog-changes", producer, ["run"])
        check("source_edits_and_new_versions_preserve_locked_execution",
              stable["stdout"].replace("\r\n", "\n").strip() == expected_stdout)
        shutil.copytree(producer / "offline", media)
        write(receiver / "qi.toml", manifest)
        write(receiver / "src/main.qi", source)
        held = output / "producer-unavailable"
        check("owned_source_move_target_within_fresh_output",
              producer.resolve().parent == output and held.parent == output and not held.exists())
        producer.rename(held)
        steps.append({"name": "original-source-unavailable", "original": str(producer), "held": str(held),
                      "original_path_exists": producer.exists()})
        check("original_catalog_path_is_unavailable", not (producer / "catalog").exists())
        check("receiver_has_no_catalog", not (receiver / "catalog").exists())
        command("receiver-offline-install", receiver, ["deps", "install", "--offline", "--from", str(media)])
        check("receiver_lock_bytes_equal_transferred_lock", (receiver / "qi.lock").read_bytes() == lock_bytes)
        cache_root = receiver / ".qi/packages" / node["sha256"]
        check("receiver_complete_package_bytes_equal_original_source", snapshot(cache_root) == expected)
        check("receiver_package_independent_digest_matches_lock", package_digest(snapshot(cache_root)) == node["sha256"])
        command("receiver-check", receiver, ["check"])
        executed = command("receiver-run", receiver, ["run"])
        check("receiver_runs_without_original_sources",
              executed["stdout"].replace("\r\n", "\n").strip() == expected_stdout)
        installed_files = {relative: sha256(data) for relative, data in snapshot(cache_root).items()}
        command("receiver-repeat-offline-install", receiver, ["deps", "install", "--offline", "--from", str(media)])
        check("repeat_install_preserves_exact_lock", (receiver / "qi.lock").read_bytes() == lock_bytes)
        check("repeat_install_preserves_all_source_bytes",
              {relative: sha256(data) for relative, data in snapshot(cache_root).items()} == installed_files)
        cache_source = cache_root / "src/lib.qi"
        before_tamper = identity(cache_source)
        cache_source.write_bytes(cache_source.read_bytes() + b"\n// deliberate independent receiver corruption\n")
        rejected = command("receiver-reject-tampered-cache", receiver, ["check"], expected_exit=1)
        check("tamper_rejected_with_explicit_checksum_diagnostic", "checksum mismatch" in rejected["stderr"])
        check("tamper_rejection_has_no_stdout", rejected["stdout"] == "")
        check("tamper_rejection_preserves_lock", (receiver / "qi.lock").read_bytes() == lock_bytes)
        check("tamper_rejection_preserves_root_source", (receiver / "src/main.qi").read_bytes() == source.encode("utf-8"))
        steps.append({"name": "deliberate-cache-tamper", "before": before_tamper, "after": identity(cache_source)})
        check("packaged_cli_bytes_preserved", identity(cli) == cli_before)
    except Exception as caught:
        error = {"type": type(caught).__name__, "message": str(caught)}

    result = {
        "requirements_version": 417,
        "status": "passed" if error is None else "failed",
        "started_utc": started,
        "completed_utc": datetime.now(timezone.utc).isoformat(),
        "acceptance_environment": "A second fresh local directory on the same Windows development machine.",
        "package_source": "Packaged qi.exe supplied through --cli.",
        "cli_before": cli_before,
        "cli_after": identity(cli),
        "output": str(output),
        "commands": commands,
        "command_count": len(commands),
        "steps": steps,
        "expected_package_source_files": expected_files,
        "transferred_lock_identity": locked_identity,
        "checks": checks,
        "passed": sum(item["passed"] for item in checks),
        "failed": sum(not item["passed"] for item in checks),
        "error": error,
    }
    destination = output / "result.json"
    destination.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"status": result["status"], "commands": len(commands),
                      "passed": result["passed"], "failed": result["failed"],
                      "receipt": str(destination), "receipt_sha256": sha256(destination.read_bytes()),
                      "error": error}, ensure_ascii=True))
    return 0 if error is None else 1


if __name__ == "__main__":
    raise SystemExit(main())
