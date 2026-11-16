"""Independently verify requirement 401 exported fields and retained SQLite data."""

import argparse
import hashlib
import json
import pathlib
import sqlite3


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("evidence_directory", type=pathlib.Path)
    parser.add_argument("--cargo-log", type=pathlib.Path)
    parser.add_argument("--test-binary", type=pathlib.Path)
    args = parser.parse_args()
    directory = args.evidence_directory.resolve(strict=True)
    root = pathlib.Path(__file__).resolve().parents[3]
    report_path = directory / "report.json"
    report = json.loads(report_path.read_bytes())
    exported_path = directory / "exported-1000.json"
    payload_path = directory / "sqlite-payload-after-reopen.json"
    maximum = {
        "title": "😀" * 120,
        "category": "😀" * 40,
        "status": "open",
        "notes": "😀" * 2000,
    }
    mixed = {
        "title": "e\u0301" * 60,
        "category": "e\u0301" * 20,
        "status": "resolved",
        "notes": "😀e\u0301\r\n" * 400,
    }
    expected = {
        "format_version": 1,
        "next_id": 1001,
        "records": [{"id": identifier, **(mixed if identifier == 500 else maximum)}
                    for identifier in range(1, 1001)],
    }
    exported = json.loads(exported_path.read_bytes())
    payload = json.loads(payload_path.read_bytes())
    database = directory / "product-session" / "inspection.sqlite3"
    connection = sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)
    try:
        revision, stored_payload = connection.execute(
            "SELECT revision,payload FROM inspection_snapshot WHERE slot=1"
        ).fetchone()
        quick_check = connection.execute("PRAGMA quick_check").fetchone()[0]
        row_count = connection.execute("SELECT count(*) FROM inspection_snapshot").fetchone()[0]
    finally:
        connection.close()
    required_engine = [step for step in report["steps"]
                       if step["layer"] == "engine" and not step.get("observation_only")]
    required_session = [step for step in report["steps"] if step["layer"] == "session"]
    rejections = [step for step in required_session if "expected_code" in step]
    observations = [step for step in report["steps"] if step.get("observation_only")]
    checks = {
        "requirement_401": report["requirement"] == 401,
        "no_required_failures": report["failures"] == [],
        "required_engine_steps_17": len(required_engine) == 17,
        "required_engine_uses_all_three_stages": all(
            all(step.get("usage", {}).get(stage) is not None
                for stage in ("input_values", "runtime_values", "output_values"))
            for step in required_engine
        ),
        "session_steps_16": len(required_session) == 16,
        "business_rejections_8_preserve_complete_state": len(rejections) == 8 and all(
            step["outcome"] == step["expected_code"]
            and step["full_snapshot_and_sqlite_payload_unchanged"]
            and step["revision_before"] == step["revision_after"]
            and step["next_id_before"] == step["next_id_after"]
            for step in rejections
        ),
        "independent_all_1000_export_fields": exported == expected,
        "independent_all_1000_saved_fields": payload == expected,
        "sqlite_payload_matches_export_bytes": stored_payload == exported_path.read_bytes(),
        "sqlite_payload_matches_reopened_capture": stored_payload == payload_path.read_bytes(),
        "sqlite_revision_3": revision == 3,
        "sqlite_single_snapshot_row": row_count == 1,
        "sqlite_quick_check_ok": quick_check == "ok",
        "unicode_scalar_limits": len(maximum["title"]) == len(mixed["title"]) == 120
            and len(maximum["category"]) == len(mixed["category"]) == 40
            and len(maximum["notes"]) == len(mixed["notes"]) == 2000,
        "rule_enabled_observation_recorded": len(observations) == 1,
        "default_product_profile": report["profile"]["operation_timeout_ms"] == 60000
            and report["profile"]["max_instructions"] == 50000000
            and report["profile"]["max_work"] == 100000000,
    }
    identities = [
        root / "apps/inspection-records/src/main.qi",
        root / "crates/qi_host_sdk/src/limits.rs",
        root / "crates/qi_inspection_core/src/session.rs",
        root / "crates/qi_inspection_core/tests/capacity_profile.rs",
        pathlib.Path(__file__).resolve(),
        report_path,
        exported_path,
        payload_path,
        database,
    ]
    if args.cargo_log:
        identities.append(args.cargo_log.resolve(strict=True))
    if args.test_binary:
        identities.append(args.test_binary.resolve(strict=True))
    result = {
        "requirement": 401,
        "passed": all(checks.values()),
        "checks": checks,
        "rule_enabled_observation": observations,
        "file_identities": [{"path": str(path), "bytes": path.stat().st_size,
                             "sha256": sha256(path)} for path in identities],
    }
    output = directory / "independent-check.json"
    output.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"passed": result["passed"], "checks": checks,
                      "output": str(output)}, ensure_ascii=False))
    raise SystemExit(0 if result["passed"] else 1)


if __name__ == "__main__":
    main()
