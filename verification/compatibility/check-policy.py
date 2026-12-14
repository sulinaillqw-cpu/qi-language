"""Read-only consistency gate for the registered Qi release compatibility contract.

This gate checks source declarations and frozen inputs. Actual consumption and
public API behavior are tested by release_compatibility and release_consumer_v0.
It never regenerates fixtures, changes the policy, or invokes Cargo.
"""
from __future__ import annotations
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import sys
import tomllib


def identity(path: Path) -> dict:
    data = path.read_bytes()
    return {"path": str(path), "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def inside(root: Path, relative: str) -> Path:
    part = PurePosixPath(relative)
    if part.is_absolute() or ".." in part.parts or "\\" in relative or ":" in relative:
        raise ValueError(f"Unsafe relative contract path: {relative}")
    resolved = (root / relative).resolve()
    if not resolved.is_relative_to(root.resolve()):
        raise ValueError(f"Contract path escapes root: {relative}")
    return resolved


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--project-root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--shared-root", type=Path)
    parser.add_argument("--policy", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("Choose a new output JSON path; existing evidence is never replaced")
    root = args.project_root.resolve()
    shared = (args.shared_root or root.parent / "lianyi编程语言").resolve()
    policy_path = args.policy or root / "verification/compatibility/policy.json"
    checks: list[dict] = []
    inputs: dict[str, dict] = {}

    def read(path: Path) -> bytes:
        item = identity(path)
        inputs[str(path)] = item
        return path.read_bytes()

    def check(name: str, actual, expected) -> None:
        checks.append({"name": name, "passed": actual == expected, "actual": actual, "expected": expected})

    def constant(path: Path, name: str) -> int:
        text = read(path).decode("utf-8-sig")
        matches = re.findall(r"pub\s+const\s+" + re.escape(name) + r"\s*:\s*[A-Za-z0-9_]+\s*=\s*([0-9_]+)\s*;", text)
        if len(matches) != 1:
            raise ValueError(f"Expected exactly one public constant {name} in {path}")
        return int(matches[0].replace("_", ""))

    fatal = None
    try:
        policy = json.loads(read(policy_path).decode("utf-8-sig"))
        check("policy_schema", policy["policy_schema"], 1)
        check("declared_reader_set", policy["artifact"]["read_versions"], [10, 11, 12, 13, 14, 15, 16, 17])
        check("declared_product_journal", policy["storage"]["journal_mode"], "DELETE")
        versions = {}
        for component, relative in policy["component_manifests"].items():
            manifest = tomllib.loads(read(inside(root, relative)).decode("utf-8-sig"))
            section = "project" if component == "qi_std" else "package"
            versions[component] = manifest[section]["version"]
            if component != "qi_std":
                check(f"{component}_not_publicly_published", manifest[section].get("publish"), False)
        check("component_versions", versions, policy["component_versions"])
        codec_path = shared / "crates/lyi_build/src/codec.rs"
        for name, expected in {
            "NEW_ARTIFACT_FORMAT_VERSION": policy["artifact"]["typed_writer_version"],
            "FLOAT_ARTIFACT_FORMAT_VERSION": policy["artifact"]["float_writer_version"],
            "V13_ARTIFACT_FORMAT_VERSION": policy["artifact"]["v13_writer_version"],
            "V14_ARTIFACT_FORMAT_VERSION": policy["artifact"]["v14_writer_version"],
            "V15_ARTIFACT_FORMAT_VERSION": policy["artifact"]["v15_writer_version"],
            "V16_ARTIFACT_FORMAT_VERSION": policy["artifact"]["v16_writer_version"],
            "LATEST_ARTIFACT_FORMAT_VERSION": policy["artifact"]["default_writer_version"],
        }.items():
            check(name, constant(codec_path, name), expected)
        check("legacy_writer", constant(shared / "crates/lyi_build/src/lib.rs", "ARTIFACT_FORMAT_VERSION"), policy["artifact"]["legacy_writer_version"])
        check("in_memory_bytecode_model", constant(shared / "crates/lyi_bytecode/src/model.rs", "BYTECODE_VERSION"), policy["artifact"]["legacy_model_version"])
        text = read(codec_path).decode("utf-8-sig")
        # This bounds the check to the dispatch function; opcode numbers elsewhere do not count.
        dispatch = text[text.index("pub fn decode_artifact("):text.index("pub fn write_new_artifact(")]
        actual_readers = sorted(int(value) for value in re.findall(r"^\s*(\d+)\s*=>", dispatch, re.MULTILINE))
        check("actual_reader_dispatch", actual_readers, policy["artifact"]["read_versions"])
        for name, section in (("FORMAT_VERSION", "exchange_version"), ("PROTOCOL_VERSION", "request_version")):
            check(name, constant(root / "crates/qi_inspection_core/src/codec.rs", name), policy["storage"][section])
        check("STORAGE_VERSION", constant(root / "crates/qi_inspection_core/src/store.rs", "STORAGE_VERSION"), policy["storage"]["version"])
        fixture_root = root / "verification/compatibility/fixtures"
        manifest_path = fixture_root / "manifest.json"
        manifest_bytes = read(manifest_path)
        check("fixture_manifest_pin", hashlib.sha256(manifest_bytes).hexdigest(), policy["fixture_manifest_sha256"])
        manifest = json.loads(manifest_bytes)
        fixtures = manifest["fixtures"]
        check("fixture_versions", sorted(f["version"] for f in fixtures), policy["artifact"]["read_versions"])
        check("unique_fixture_paths", len({f["path"] for f in fixtures}), len(fixtures))
        for item in fixtures:
            data = read(inside(fixture_root, item["path"]))
            check(f"v{item['version']}_length", len(data), item["bytes"])
            check(f"v{item['version']}_sha256", hashlib.sha256(data).hexdigest(), item["sha256"])
            check(f"v{item['version']}_magic", data[:6].hex(), policy["artifact"]["magic_hex"])
            check(f"v{item['version']}_header", int.from_bytes(data[6:8], "little"), item["version"])
            source = read(inside(fixture_root, item["source"]))
            check(f"v{item['version']}_source_sha256", hashlib.sha256(source).hexdigest(), item["source_sha256"])
            if not isinstance(item["expected_stdout"], str) or not item["expected_stdout"]:
                raise ValueError("Frozen fixtures must have a nonempty exact output oracle")
        for item in policy["frozen_callers"]:
            data = read(inside(root, item["path"]))
            check(f"caller:{item['path']}", hashlib.sha256(data).hexdigest(), item["sha256"])
        legacy_root = root / "verification/artifact-v10"
        legacy = read(legacy_root / "golden/manifest.json")
        check("original_v10_manifest_pin", hashlib.sha256(legacy).hexdigest(), policy["legacy_golden_manifest_sha256"])
        old_cases = json.loads(legacy)["cases"]
        check("original_v10_case_count", len(old_cases), 6)
        for item in old_cases:
            data = read(inside(legacy_root, item["artifact"]))
            check(f"original_v10:{item['name']}", hashlib.sha256(data).hexdigest().upper(), item["sha256"])
            for source in item["sources"]:
                data = read(inside(legacy_root, source["path"]))
                check(f"original_v10_source:{source['path']}", hashlib.sha256(data).hexdigest().upper(), source["sha256"])
        for key, before in list(inputs.items()):
            check(f"input_unchanged:{key}", identity(Path(key)), before)
    except Exception as exc:
        fatal = f"{type(exc).__name__}: {exc}"
    failures = [item for item in checks if not item["passed"]]
    status = "passed" if checks and not failures and fatal is None else "failed"
    result = {
        "format_version": 1, "requirements_version": 391, "status": status,
        "checked_utc": datetime.now(timezone.utc).isoformat(), "project_root": str(root),
        "shared_root": str(shared), "python": sys.version,
        "scope": "Read-only source declaration, frozen artifact and registered caller consistency. Runtime compatibility is verified separately by Rust CLI/SDK acceptance targets.",
        "checks": checks, "check_count": len(checks), "failure_count": len(failures),
        "fatal_error": fatal, "inputs": list(inputs.values()), "fixtures_regenerated": False,
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open("x", encoding="utf-8", newline="\n") as handle:
        json.dump(result, handle, ensure_ascii=False, indent=2)
        handle.write("\n")
    print(json.dumps({"status": status, "checks": len(checks), "failures": len(failures), "fatal_error": fatal, "output": str(args.output)}, ensure_ascii=True))
    return 0 if status == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
