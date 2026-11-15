"""Read-only contract fixture checks using only the Python standard library."""

from __future__ import annotations

import copy
import json
import sys
from pathlib import Path


FIXTURE_ROOT = Path(__file__).resolve().parent
MAX_I64 = 9_223_372_036_854_775_807
MAX_RECORDS = 1000
MAX_IMPORT_BYTES = 16 * 1024 * 1024


class ContractError(ValueError):
    def __init__(self, code: str, layer: str):
        super().__init__(code)
        self.code = code
        self.layer = layer


def reject(code: str, layer: str = "business") -> None:
    raise ContractError(code, layer)


def unique_object(pairs: list[tuple[str, object]]) -> dict:
    result = {}
    for key, value in pairs:
        if key in result:
            reject("DuplicateJsonKey", "input")
        result[key] = value
    return result


def invalid_constant(value: str) -> None:
    reject("InvalidJson", "input")


def read_json(path: Path) -> object:
    raw = path.read_bytes()
    if len(raw) > MAX_IMPORT_BYTES:
        reject("ImportTooLarge", "input")
    try:
        text = raw.decode("utf-8", errors="strict")
    except UnicodeDecodeError:
        reject("InvalidUtf8", "input")
    try:
        return json.loads(
            text, object_pairs_hook=unique_object, parse_constant=invalid_constant
        )
    except json.JSONDecodeError:
        reject("InvalidJson", "input")


def fixture_path(relative_path: str) -> Path:
    path = (FIXTURE_ROOT / relative_path).resolve()
    if not path.is_relative_to(FIXTURE_ROOT):
        raise ValueError(f"Fixture path leaves fixture directory: {relative_path}")
    return path


def require_keys(value: object, keys: set[str]) -> None:
    if type(value) is not dict or set(value) != keys:
        reject("InvalidShape", "input")


def require_integer(value: object) -> None:
    if type(value) is not int or not -MAX_I64 - 1 <= value <= MAX_I64:
        reject("InvalidInteger", "input")


def require_text(value: object) -> None:
    if type(value) is not str:
        reject("InvalidType", "input")
    if any(0xD800 <= ord(character) <= 0xDFFF for character in value):
        reject("InvalidUnicodeScalar", "input")


def validate_field(value: object, field: str, limit: int, required: bool) -> None:
    require_text(value)
    invalid = len(value) > limit or "\x00" in value
    if required:
        invalid = invalid or not value or not value.strip(" \t")
        invalid = invalid or "\r" in value or "\n" in value
    if invalid:
        reject({"title": "InvalidTitle", "category": "InvalidCategory", "notes": "InvalidNotes"}[field])


def validate_draft(draft: object) -> None:
    require_keys(draft, {"title", "category", "status", "notes"})
    validate_field(draft["title"], "title", 120, True)
    validate_field(draft["category"], "category", 40, True)
    validate_field(draft["notes"], "notes", 2000, False)
    if type(draft["status"]) is not str or draft["status"] not in ("open", "resolved"):
        reject("InvalidStatus", "input")


def validate_snapshot(snapshot: object) -> dict:
    require_keys(snapshot, {"format_version", "next_id", "records"})
    require_integer(snapshot["format_version"])
    if snapshot["format_version"] != 1:
        reject("UnsupportedFormatVersion", "input")
    require_integer(snapshot["next_id"])
    if not 1 <= snapshot["next_id"] <= MAX_I64:
        reject("InvalidNextId")
    if type(snapshot["records"]) is not list:
        reject("InvalidType", "input")
    if len(snapshot["records"]) > MAX_RECORDS:
        reject("RecordLimitExceeded")
    seen_ids = set()
    for record in snapshot["records"]:
        require_keys(record, {"id", "title", "category", "status", "notes"})
        require_integer(record["id"])
        if not 1 <= record["id"] < MAX_I64:
            reject("InvalidId")
        validate_draft({key: record[key] for key in ("title", "category", "status", "notes")})
        if record["id"] in seen_ids:
            reject("DuplicateId")
        seen_ids.add(record["id"])
    if seen_ids and snapshot["next_id"] <= max(seen_ids):
        reject("InvalidNextId")
    result = copy.deepcopy(snapshot)
    result["records"].sort(key=lambda record: record["id"])
    return result


def read_snapshot(relative_path: str) -> dict:
    return validate_snapshot(read_json(fixture_path(relative_path)))


def reference_operation(state: dict, step: dict) -> tuple[dict, object]:
    operation = step["operation"]
    if operation == "filter":
        query = step["query"]
        records = [
            record
            for record in state["records"]
            if query["title_contains"] in record["title"]
            and (query["category"] is None or record["category"] == query["category"])
            and (query["status"] is None or record["status"] == query["status"])
        ]
        return state, records
    if operation == "export":
        return state, copy.deepcopy(state)
    if operation == "cancel_draft":
        return state, None
    if operation == "import_replace":
        candidate = read_snapshot(step["snapshot"])
        return candidate, None
    if operation not in ("add", "edit"):
        raise ValueError(f"Unknown fixture operation: {operation}")
    validate_draft(step["draft"])
    candidate = copy.deepcopy(state)
    if operation == "add":
        if len(candidate["records"]) >= MAX_RECORDS:
            reject("RecordLimitExceeded")
        if candidate["next_id"] == MAX_I64:
            reject("IdExhausted")
        record = copy.deepcopy(step["draft"])
        record["id"] = candidate["next_id"]
        record["status"] = "open"
        candidate["records"].append(record)
        candidate["next_id"] += 1
    else:
        require_integer(step["id"])
        record = next((item for item in candidate["records"] if item["id"] == step["id"]), None)
        if record is None:
            reject("RecordNotFound")
        record.update(step["draft"])
    return validate_snapshot(candidate), None


def verify_snapshot_case(case: dict) -> None:
    expected = case["expected"]
    try:
        actual = read_snapshot(case["path"])
    except ContractError as error:
        assert expected["result"] == "rejected", f"unexpected {error.code}"
        assert error.code == expected["code"], f"expected {expected['code']}, got {error.code}"
        assert error.layer == expected["layer"], f"expected layer {expected['layer']}, got {error.layer}"
        return
    assert expected["result"] == "accepted", "invalid fixture was accepted"
    reference = read_json(fixture_path(expected["normalized_snapshot"]))
    assert actual == reference, "normalized snapshot differs from literal expected snapshot"


def verify_operation_suite(suite: dict) -> int:
    state = read_snapshot(suite["initial_snapshot"])
    for index, step in enumerate(suite["steps"], start=1):
        context = f"{suite['id']} step {index} ({step['operation']})"
        before = copy.deepcopy(state)
        expected = step["expected"]
        try:
            candidate, output = reference_operation(state, step)
        except ContractError as error:
            assert expected["result"] == "rejected", f"{context}: unexpected {error.code}"
            assert error.code == expected["code"], f"{context}: expected {expected['code']}, got {error.code}"
            assert error.layer == expected["layer"], f"{context}: incorrect error layer"
            assert state == before, f"{context}: rejection mutated committed state"
        else:
            assert expected["result"] == "accepted", f"{context}: invalid operation was accepted"
            state = candidate
            if "output" in expected:
                assert output == read_json(fixture_path(expected["output"])), f"{context}: output mismatch"
        literal_state = read_json(fixture_path(expected["snapshot"]))
        assert state == literal_state, f"{context}: committed state mismatch"
    return len(suite["steps"])


def main() -> int:
    if not __debug__:
        print("FAIL: run Python without -O so contract assertions remain enabled.", file=sys.stderr)
        return 1
    manifest = read_json(FIXTURE_ROOT / "manifest.json")
    if manifest["fixture_format_version"] != 1:
        raise ValueError("Unsupported fixture manifest version")
    failures = []
    operations = 0
    for case in manifest["snapshot_cases"]:
        try:
            verify_snapshot_case(case)
        except (AssertionError, ContractError, KeyError, OSError, ValueError) as error:
            failures.append(f"snapshot {case['id']}: {error}")
    for suite in manifest["operation_suites"]:
        try:
            operations += verify_operation_suite(suite)
        except (AssertionError, ContractError, KeyError, OSError, ValueError) as error:
            failures.append(f"operations {suite['id']}: {error}")
    if failures:
        for failure in failures:
            print(f"FAIL {failure}", file=sys.stderr)
        return 1
    print(f"PASS {len(manifest['snapshot_cases'])} snapshot fixtures, {len(manifest['operation_suites'])} operation suites, {operations} operation steps")
    print("Reference contract fixture consistency only. Product execution status is recorded separately.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
