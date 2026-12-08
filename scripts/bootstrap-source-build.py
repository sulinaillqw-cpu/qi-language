#!/usr/bin/env python3
"""Cross-platform standalone source-build bootstrap for Qi (鳍).

Materializes the sibling shared-VM workspace (`../lianyi编程语言`) directly from
the SHA-256-verified snapshot bundled inside `_ci/shared-source/` so external
open-source contributors who run `git clone https://github.com/sulinaillqw-cpu/qi-language`
can build and test Qi from source on Windows, Linux, or macOS without needing
any private companion repository or PowerShell 7.

Usage:
  python3 scripts/bootstrap-source-build.py
  python3 scripts/bootstrap-source-build.py --verify-only
  python3 scripts/bootstrap-source-build.py --force
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import sys
from pathlib import Path

VALID_REL_PATH = re.compile(r"^(Cargo\.toml|Cargo\.lock|crates/[^/]+/.+)$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
WIN_RESERVED = re.compile(r"^(?:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|$)", re.IGNORECASE)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> tuple[int, str]:
    h = hashlib.sha256()
    total = 0
    with path.open("rb") as f:
        while True:
            chunk = f.read(65536)
            if not chunk:
                break
            total += len(chunk)
            h.update(chunk)
    return total, h.hexdigest()


def validate_rel_path(root: Path, rel: str) -> Path:
    if (
        not isinstance(rel, str)
        or not VALID_REL_PATH.match(rel)
        or "\\" in rel
        or ":" in rel
        or "//" in rel
        or rel.endswith("/")
    ):
        raise ValueError(f"Invalid shared-source relative path: {rel!r}")
    parts = rel.split("/")
    for part in parts:
        if part in ("", ".", "..") or part.endswith((" ", ".")) or WIN_RESERVED.match(part):
            raise ValueError(f"Unsafe path component in shared-source path: {rel!r}")
    resolved = (root / rel).resolve()
    root_resolved = root.resolve()
    if not resolved.is_relative_to(root_resolved):
        raise ValueError(f"Shared-source path escapes root: {rel!r}")
    return resolved


def load_and_verify_bundle(bundle_dir: Path) -> tuple[str, list[dict]]:
    manifest_path = bundle_dir / "MANIFEST.json"
    if not manifest_path.is_file() or manifest_path.is_symlink():
        raise FileNotFoundError(f"Missing bundled shared-source manifest: {manifest_path}")

    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest.get("schema_version") != 1:
        raise ValueError(f"Unsupported MANIFEST schema_version: {manifest.get('schema_version')!r}")
    expected_snapshot = manifest.get("source_snapshot", "")
    if not isinstance(expected_snapshot, str) or not HEX64.match(expected_snapshot):
        raise ValueError("Invalid source_snapshot in MANIFEST.json")
    files = manifest.get("files")
    if not isinstance(files, list) or len(files) < 3:
        raise ValueError("MANIFEST.json contains invalid or empty files list")

    canonical_lines: list[str] = []
    seen: set[str] = set()
    prev: str | None = None

    for entry in files:
        rel = entry.get("path")
        expected_bytes = entry.get("bytes")
        expected_sha = entry.get("sha256")
        if (
            not isinstance(rel, str)
            or not isinstance(expected_bytes, int)
            or expected_bytes < 0
            or not isinstance(expected_sha, str)
            or not HEX64.match(expected_sha)
        ):
            raise ValueError(f"Malformed MANIFEST entry: {entry!r}")
        if rel.lower() in seen or (prev is not None and rel <= prev):
            raise ValueError(f"MANIFEST paths must be unique and sorted: {rel!r}")
        seen.add(rel.lower())
        prev = rel

        src_file = validate_rel_path(bundle_dir, rel)
        if not src_file.is_file() or src_file.is_symlink():
            raise FileNotFoundError(f"Bundled shared file missing or symlink: {rel}")
        actual_bytes, actual_sha = sha256_file(src_file)
        if actual_bytes != expected_bytes or actual_sha != expected_sha:
            raise ValueError(
                f"SHA-256 verification failed for bundled '{rel}': "
                f"expected ({expected_bytes} B, {expected_sha}), got ({actual_bytes} B, {actual_sha})"
            )
        canonical_lines.append(f"{rel}\t{actual_bytes}\t{actual_sha}\n")

    actual_snapshot = sha256_bytes("".join(canonical_lines).encode("utf-8"))
    if actual_snapshot != expected_snapshot:
        raise ValueError(
            f"Shared-source snapshot hash mismatch: expected {expected_snapshot}, got {actual_snapshot}"
        )

    # Ensure no unexpected extra files exist inside _ci/shared-source besides MANIFEST.json
    for root_dir, _, filenames in os.walk(bundle_dir):
        for fname in filenames:
            full = Path(root_dir) / fname
            if full.is_symlink():
                raise ValueError(f"Symlink forbidden in bundled shared source: {full}")
            rel = full.relative_to(bundle_dir).as_posix()
            if rel != "MANIFEST.json" and rel.lower() not in seen:
                raise ValueError(f"Unexpected unmanifested file in _ci/shared-source: {rel}")

    return actual_snapshot, files


def verify_existing_dir(target_dir: Path, files: list[dict], expected_snapshot: str) -> bool:
    if not target_dir.is_dir():
        return False
    canonical_lines: list[str] = []
    for entry in files:
        rel = entry["path"]
        dst = target_dir / rel
        if not dst.is_file() or dst.is_symlink():
            return False
        actual_bytes, actual_sha = sha256_file(dst)
        if actual_bytes != entry["bytes"] or actual_sha != entry["sha256"]:
            return False
        canonical_lines.append(f"{rel}\t{actual_bytes}\t{actual_sha}\n")
    return sha256_bytes("".join(canonical_lines).encode("utf-8")) == expected_snapshot


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--target-dir",
        default=None,
        help="Destination directory for shared VM crates (defaults to ../lianyi编程语言)",
    )
    parser.add_argument(
        "--verify-only",
        action="store_true",
        help="Only verify _ci/shared-source/MANIFEST.json integrity without writing files",
    )
    parser.add_argument(
        "--force",
        action="store_true",
        help="Overwrite an existing target directory if it already exists",
    )
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parents[1]
    bundle_dir = repo_root / "_ci" / "shared-source"
    target_dir = (
        Path(args.target_dir).resolve()
        if args.target_dir
        else (repo_root.parent / "lianyi编程语言").resolve()
    )

    snapshot, files = load_and_verify_bundle(bundle_dir)
    print(f"Verified bundled shared VM snapshot: {snapshot} ({len(files)} files)")

    if args.verify_only:
        print("BOOTSTRAP_VERIFY_ONLY_OK")
        return 0

    if target_dir.exists():
        if verify_existing_dir(target_dir, files, snapshot):
            print(f"Target directory already matches verified snapshot: {target_dir}")
            print("BOOTSTRAP_SOURCE_BUILD_OK")
            return 0
        if not args.force:
            print(
                f"error: target directory already exists and differs from bundled snapshot: {target_dir}\n"
                "Re-run with --force only if you intend to replace it (never overwrite an active Jin repo).",
                file=sys.stderr,
            )
            return 2
        shutil.rmtree(target_dir)

    target_dir.mkdir(parents=True, exist_ok=True)
    for entry in files:
        rel = entry["path"]
        src = bundle_dir / rel
        dst = target_dir / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)

    if not verify_existing_dir(target_dir, files, snapshot):
        raise RuntimeError("Post-copy verification failed!")

    print(f"Materialized shared VM crates into: {target_dir}")
    print("BOOTSTRAP_SOURCE_BUILD_OK")
    print("")
    print("Next steps:")
    print("  cargo build --release -p qi_cli")
    print("  cargo test --workspace")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
