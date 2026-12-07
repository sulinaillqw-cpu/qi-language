"""Independently inspect completed Rust recovery fixtures using Python SQLite."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import sqlite3
import sys
from datetime import datetime, timezone


def read_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8-sig"))


def identity(path: Path) -> dict:
    data = path.read_bytes()
    return {"path": str(path), "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def normalized(path: Path | str) -> Path:
    value = str(path)
    if value.startswith("\\\\?\\"):
        value = value[4:]
    return Path(value).resolve()


def read_database(path: Path) -> dict:
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True, timeout=1.0) as connection:
        connection.execute("PRAGMA query_only=ON")
        check = connection.execute("PRAGMA quick_check").fetchall()
        assert check == [("ok",)], (path, check)
        rows = connection.execute(
            "SELECT slot,storage_version,revision,payload FROM inspection_snapshot"
        ).fetchall()
        assert len(rows) == 1, (path, rows)
        slot, version, revision, payload = rows[0]
        assert type(slot) is int and slot == 1
        assert type(version) is int and version == 1
        assert type(revision) is int and revision >= 0
        assert type(payload) is bytes
        snapshot = json.loads(payload.decode("utf-8", errors="strict"))
        assert snapshot["format_version"] == 1
        return {"revision": revision, "snapshot": snapshot, "quick_check": "ok"}


def fixture_snapshot() -> dict:
    return {
        "format_version": 1,
        "next_id": 2,
        "records": [{
            "id": 1,
            "title": "强杀恢复验收😀",
            "category": "设备",
            "status": "open",
            "notes": "保留\r\n组合 e\u0301",
        }],
    }


def compare_snapshot(actual: dict, expected: dict) -> None:
    assert actual == {"format_version": 1, **expected}, (actual, expected)


def probe_wal_copy(directory: Path, source: Path, wal_bytes: bytes) -> dict:
    directory.mkdir()
    database = directory / "inspection.sqlite3"
    shutil.copyfile(source, database)
    (directory / "inspection.sqlite3-wal").write_bytes(wal_bytes)
    try:
        state = read_database(database)
        return {"status": "readable", **state}
    except (sqlite3.Error, AssertionError, UnicodeError, ValueError) as error:
        return {"status": "rejected", "error": str(error)}


def audit(input_root: Path, output_root: Path) -> dict:
    assert input_root.is_dir()
    assert not output_root.resolve().is_relative_to(input_root.resolve()), "Keep the new audit output outside the original evidence directory"
    output_root.mkdir(parents=True, exist_ok=False)
    cases = sorted(input_root.glob("*/result.json"))
    assert len(cases) == 15, f"Expected 15 completed synthetic fixtures, got {len(cases)}"
    originals = sorted(path for path in input_root.rglob("*") if path.is_file())
    before = [identity(path) for path in originals]
    database_checks = []
    wal_checks = []
    child_checks = []
    case_checks = []
    for receipt_path in cases:
        receipt = read_json(receipt_path)
        assert receipt["requirements_version"] == 391
        assert receipt["status"] == "passed"
        directory = receipt_path.parent
        assert normalized(receipt["directory"]) == normalized(directory)
        details = receipt["details"]
        scenario = details["scenario"]
        database = directory / "inspection.sqlite3"
        if scenario.startswith("wal-"):
            for suffix, archive in [("", "main-before-open.sqlite3"), ("-wal", "wal-before-open.bin"), ("-shm", "shm-before-open.bin")]:
                assert Path(str(database) + suffix).read_bytes() == (directory / archive).read_bytes()
            valid_wal = (directory / "wal-before-corruption.bin").read_bytes()
            current_wal = Path(str(database) + "-wal").read_bytes()
            if scenario == "wal-valid":
                assert valid_wal == current_wal
                assert details["mutation_offset"] is None
            else:
                differences = [i for i, pair in enumerate(zip(valid_wal, current_wal)) if pair[0] != pair[1]]
                assert len(valid_wal) == len(current_wal)
                assert differences == [details["mutation_offset"]]
                assert valid_wal[differences[0]] ^ current_wal[differences[0]] == 0x40
            original_probe = probe_wal_copy(
                output_root / f"{scenario}-original",
                directory / "main-before-open.sqlite3", valid_wal
            )
            assert original_probe["status"] == "readable"
            assert original_probe["revision"] == 1
            assert original_probe["snapshot"] == fixture_snapshot()
            corrupted_probe = None
            if scenario != "wal-valid":
                corrupted_probe = probe_wal_copy(
                    output_root / f"{scenario}-mutated",
                    directory / "main-before-open.sqlite3", current_wal
                )
            assert details["error_code"] == "UnexpectedWal"
            wal_checks.append({
                "scenario": scenario,
                "guard_error": details["error_code"],
                "main_wal_shm_preserved": True,
                "mutation_offset": details["mutation_offset"],
                "original_wal_copy_sqlite": original_probe,
                "mutated_wal_copy_sqlite": corrupted_probe,
            })
        elif scenario == "nonfile-wal":
            assert details["error_code"] == "InspectWalFailed"
            assert Path(str(database) + "-wal").is_dir()
        else:
            state = read_database(database)
            expected_revision = details.get("final_revision", details.get("revision"))
            assert state["revision"] == expected_revision, (scenario, state)
            compare_snapshot(state["snapshot"], details["snapshot"])
            database_checks.append({"scenario": scenario, "path": str(database), **state})
        if scenario.startswith("kill-") or scenario.startswith("wal-"):
            owned = read_json(directory / "owned-child-identity.json")
            killed = read_json(directory / "child-killed.json")
            ready = owned["verified_ready"]
            assert owned["pid"] == ready["pid"] == killed["pid"]
            assert ready["nonce"] == receipt["nonce"]
            assert not killed["success"]
            assert int(ready["child_started_unix_nanos"]) >= int(owned["spawn_unix_nanos"])
            if sys.platform == "win32":
                assert owned["os_identity"]["pid"] == owned["pid"]
                assert owned["os_identity"]["creation_ticks"] > 0
            child_checks.append({"scenario": scenario, "pid": owned["pid"], "stage": ready["stage"], "retained_handle_kill": True})
        case_checks.append({"scenario": scenario, "receipt": identity(receipt_path)})
    after = [identity(path) for path in originals]
    assert before == after, "Input evidence changed during independent audit"
    assert len(database_checks) == 11
    assert len(wal_checks) == 3
    assert len(child_checks) == 8
    return {
        "requirements_version": 391,
        "status": "passed",
        "audited_utc": datetime.now(timezone.utc).isoformat(),
        "input_root": str(input_root.resolve()),
        "python": sys.version,
        "sqlite_version": sqlite3.sqlite_version,
        "case_receipts": len(cases),
        "independent_readonly_databases": len(database_checks),
        "wal_preservation_cases": len(wal_checks),
        "owned_children_verified": len(child_checks),
        "unchanged_input_files": len(originals),
        "database_checks": database_checks,
        "wal_checks": wal_checks,
        "owned_child_checks": child_checks,
        "case_checks": case_checks,
        "input_identities": before,
        "scope": "Completed synthetic 391 fixtures. Original evidence inspected read-only, WAL pairs inspected through isolated new copies.",
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    arguments = parser.parse_args()
    result = audit(arguments.input.resolve(), arguments.output.resolve())
    (arguments.output / "result.json").write_text(
        json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps({key: result[key] for key in (
        "status", "case_receipts", "independent_readonly_databases",
        "wal_preservation_cases", "owned_children_verified", "unchanged_input_files"
    )}, ensure_ascii=False))


if __name__ == "__main__":
    main()
