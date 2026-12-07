"""Stage the original Go comparison and the pilot adapter without building it."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import platform
import sys


def identity(path: Path, data: bytes) -> dict[str, object]:
    return {
        "path": str(path.resolve()),
        "size_bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", required=True, type=Path)
    arguments = parser.parse_args()
    if not arguments.stage.is_absolute():
        parser.error("--stage must be an absolute path to a new directory")

    adapter_directory = Path(__file__).resolve().parent
    source_directory = adapter_directory.parents[1] / "go"
    stage = arguments.stage.resolve()
    original_paths = sorted(source_directory.glob("*.go"))
    original_paths.extend([source_directory / "go.mod", source_directory / "go.sum"])
    if not original_paths or not (source_directory / "main.go").is_file():
        raise RuntimeError(f"original Go comparison is missing at {source_directory}")

    # Read and validate every input before creating the requested fresh directory.
    staged_files: list[tuple[Path, bytes, bytes, str | None]] = []
    for source_path in original_paths:
        original = source_path.read_bytes()
        staged = original
        change = None
        if source_path.name == "main.go":
            signature = b"func main() {"
            if original.count(signature) != 1:
                raise RuntimeError("expected exactly one original Go main signature")
            staged = original.replace(signature, b"func legacyMain() {", 1)
            change = "rename the single func main() entry to func legacyMain()"
        staged_files.append((source_path, original, staged, change))

    adapter_path = adapter_directory / "Adapter.go"
    adapter_bytes = adapter_path.read_bytes()
    builder_path = Path(__file__).resolve()
    builder_bytes = builder_path.read_bytes()
    contract_path = adapter_directory.parent / "CONTRACT.md"
    contract_bytes = contract_path.read_bytes()
    stage.mkdir(parents=True, exist_ok=False)

    receipt_files = []
    for source_path, original, staged, change in staged_files:
        destination = stage / source_path.name
        destination.write_bytes(staged)
        receipt_files.append({
            "original": identity(source_path, original),
            "staged": identity(destination, staged),
            "byte_identical": original == staged,
            "change": change,
        })

    adapter_destination = stage / adapter_path.name
    adapter_destination.write_bytes(adapter_bytes)
    receipt_files.append({
        "original": identity(adapter_path, adapter_bytes),
        "staged": identity(adapter_destination, adapter_bytes),
        "byte_identical": True,
        "change": "new command, preparation, timing, handshake and storage diagnostics glue",
    })
    receipt = {
        "schema_version": 1,
        "implementation": "go",
        "operation": "stage_only",
        "python": platform.python_version(),
        "argv": sys.argv,
        "stage_directory": str(stage),
        "source_directory": str(source_directory),
        "builder": identity(builder_path, builder_bytes),
        "contract": identity(contract_path, contract_bytes),
        "files": receipt_files,
        "timing_boundary": (
            "prepared input through business result materialization and lightweight consumption"
        ),
        "import_preparation": (
            "ReadJSON before ready; timed Apply callback calls original Restore on the parsed value"
        ),
        "maximum_calls_per_scenario": 10_000_000,
    }
    receipt_path = stage / "stage_receipt.json"
    receipt_path.write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"stage": str(stage), "receipt": str(receipt_path)}, ensure_ascii=False))


if __name__ == "__main__":
    main()
