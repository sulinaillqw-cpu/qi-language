"""Read-only SQLite and artifact audit of the Qi Session upgrade acceptance."""
from __future__ import annotations

import argparse
import hashlib
import json
import sqlite3
from pathlib import Path


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def local_path(value: str | Path) -> Path:
    text = str(value)
    if text.startswith("\\\\?\\"):
        text = text[4:]
    return Path(text).resolve()


def read_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8-sig"))


def identity(path: Path) -> dict:
    data = path.read_bytes()
    return {"path": str(path), "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def read_database(path: Path) -> dict:
    with sqlite3.connect(path.as_uri() + "?mode=ro", uri=True) as connection:
        quick_check = connection.execute("PRAGMA quick_check").fetchone()[0]
        journal_mode = connection.execute("PRAGMA journal_mode").fetchone()[0]
        rows = connection.execute(
            "SELECT slot,storage_version,revision,payload FROM inspection_snapshot"
        ).fetchall()
    require(quick_check == "ok", f"SQLite quick_check failed for {path}")
    require(journal_mode == "delete", f"Unexpected journal mode for {path}")
    require(len(rows) == 1 and rows[0][0] == 1, f"Unexpected snapshot rows in {path}")
    _, version, revision, payload = rows[0]
    require(version == 1, f"Unexpected storage version for {path}")
    return {
        "database": str(path),
        "quick_check": quick_check,
        "journal_mode": journal_mode,
        "storage_version": version,
        "revision": revision,
        "payload": json.loads(payload),
    }


def audit(evidence: Path) -> dict:
    fixtures = Path(__file__).resolve().parent / "fixtures"
    manifest = read_json(fixtures / "manifest.json")
    main_result = read_json(evidence / "result.json")
    require(main_result["status"] == "passed", "Qi Session acceptance did not pass")
    results = [read_json(path) for path in sorted(evidence.glob("historical-*/result.json"))]
    names = sorted(result["fixture"] for result in results)
    require(names == sorted(item["name"] for item in manifest["fixtures"]), "Fixture coverage mismatch")
    by_name = {result["fixture"]: result for result in results}
    checks = []
    database_count = 0

    for fixture in manifest["fixtures"]:
        name = fixture["name"]
        copied_fixture = fixtures / fixture["database"]
        fixture_identity = identity(copied_fixture)
        require(fixture_identity["sha256"] == fixture["sha256"], f"Fixture hash mismatch for {name}")
        require(fixture_identity["bytes"] == fixture["bytes"], f"Fixture length mismatch for {name}")
        checks.append({"kind": "manifest-fixture-identity", "fixture": name, **fixture_identity})
        expected = read_json(fixtures / fixture["expected"])
        original = read_database(copied_fixture)
        database_count += 1
        expected_payload = {"format_version": expected["format_version"], **expected["snapshot"]}
        require(original["revision"] == expected["revision"], f"Historical revision mismatch for {name}")
        require(original["payload"] == expected_payload, f"Historical fields mismatch for {name}")
        checks.append({"kind": "historical-fixture-sqlite", "fixture": name, **original})

        result = by_name[name]
        require(result["status"] == "passed", f"Scenario did not pass for {name}")
        require(len(result["steps"]) == 10, f"Scenario check count mismatch for {name}")
        require(all(step["status"] == "passed" for step in result["steps"]), f"Failed step for {name}")
        steps = {step["name"]: step for step in result["steps"]}
        live = steps["close-and-reopen-retains-full-state-revision-and-export"]["disk"]
        rollback = steps["byte-exact-backup-rollback-restores-original-revision-and-next-id-then-accepts-write"]["after"]
        restored = steps["confirmed-export-restore-increments-destination-revision-once-and-survives-reopen"]["disk"]
        for kind, recorded in [("live", live), ("backup-rollback", rollback), ("export-restore", restored)]:
            database = local_path(recorded["database"])
            require(database.is_relative_to(evidence), f"Database outside owned evidence directory: {database}")
            actual = read_database(database)
            database_count += 1
            for field in ["quick_check", "journal_mode", "storage_version", "revision", "payload"]:
                require(actual[field] == recorded[field], f"Recorded {field} mismatch in {database}")
            checks.append({"kind": kind, "fixture": name, **actual})

        scenario_directory = local_path(live["database"]).parent.parent
        backup = scenario_directory / "backup" / "inspection.sqlite3"
        backup_identity = identity(backup)
        require(backup_identity["sha256"] == fixture["sha256"], f"Backup bytes changed for {name}")
        require(backup.read_bytes() == copied_fixture.read_bytes(), f"Backup byte comparison failed for {name}")
        checks.append({"kind": "byte-exact-backup", "fixture": name, **backup_identity})
        exported = read_json(scenario_directory / "exported-v1.json")
        require(exported == live["payload"], f"Export and committed SQLite payload differ for {name}")
        require(exported == restored["payload"], f"Export and restored SQLite payload differ for {name}")
        checks.append({"kind": "export-document", "fixture": name, "payload": exported})

    protected = read_json(evidence / "protected-before.json")
    after = read_json(evidence / "protected-after.json")
    require(protected == after, "Historical source preservation receipts differ")
    for receipt in protected:
        actual = identity(local_path(receipt["path"]))
        require(actual["bytes"] == receipt["bytes"] and actual["sha256"] == receipt["sha256"], "Historical source changed")
        checks.append({"kind": "historical-source-preserved", **actual})
    for receipt in main_result["test_executables"]:
        actual = identity(local_path(receipt["path"]))
        require(actual["sha256"] == receipt["sha256"], "Test executable identity changed")
        checks.append({"kind": "test-executable-identity", **actual})
    return {
        "requirements_version": 401,
        "status": "passed",
        "scope": "Read-only raw SQLite, full-field artifact consistency, historical fixture identities and byte-exact backup verification",
        "fixtures": names,
        "sqlite_databases_checked": database_count,
        "checks_passed": len(checks),
        "historical_source_files_preserved": len(protected),
        "checks": checks,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--evidence-root", required=True, type=Path)
    arguments = parser.parse_args()
    evidence_root = local_path(arguments.evidence_root)
    report = audit(evidence_root)
    output = evidence_root / "independent-audit.json"
    with output.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(report, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    print(f"PASS independent v1 upgrade audit, {report['sqlite_databases_checked']} SQLite databases, {report['checks_passed']} checks")
