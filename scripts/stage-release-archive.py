#!/usr/bin/env python3
"""Cross-platform Qi Language enterprise release archive & prebuilt SDK packager.

Produces (under target/release-bundle/ without touching historical dist/):
  1. Self-contained platform bundle (.zip on Windows, .tar.gz on Linux/macOS) + SHA256SUMS.txt
  2. PEP 427 self-contained Python binary wheel (.whl) with bundled qi_runtime_capi native library
  3. Self-contained Node.js @qi-lang/runtime (.tgz) with bundled N-API .node addon and qi-mcp-guardrail CLI
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

TARGET_MAP = {
    "windows-x64": {
        "cli": "qi.exe",
        "capi": "qi_runtime_capi.dll",
        "jni": "qi_runtime_jni.dll",
        "napi": "qi_runtime_napi.dll",
        "archive_ext": "zip",
        "wheel_plat": "win_amd64",
    },
    "linux-x64": {
        "cli": "qi",
        "capi": "libqi_runtime_capi.so",
        "jni": "libqi_runtime_jni.so",
        "napi": "libqi_runtime_napi.so",
        "archive_ext": "tar.gz",
        "wheel_plat": "manylinux2014_x86_64",
    },
    "macos-arm64": {
        "cli": "qi",
        "capi": "libqi_runtime_capi.dylib",
        "jni": "libqi_runtime_jni.dylib",
        "napi": "libqi_runtime_napi.dylib",
        "archive_ext": "tar.gz",
        "wheel_plat": "macosx_13_0_arm64",
    },
}

EXCLUDED_DIRS = {"bin", "obj", "out", "__pycache__", "node_modules", ".git", ".build"}


def detect_target() -> str:
    if sys.platform == "win32":
        return "windows-x64"
    if sys.platform == "darwin":
        return "macos-arm64"
    return "linux-x64"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def copy_filtered_tree(src: Path, dst: Path) -> None:
    for root, dirs, files in os.walk(src):
        dirs[:] = [d for d in sorted(dirs) if d not in EXCLUDED_DIRS]
        rel_root = Path(root).relative_to(src)
        for name in sorted(files):
            if name.endswith(".pyc"):
                continue
            target_file = dst / rel_root / name
            target_file.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(Path(root) / name, target_file)


def pep440_version(ver: str) -> str:
    v = ver.lstrip("v")
    m = re.match(r"^(\d+\.\d+\.\d+)(?:-(?:preview|rc)(\d*))?$", v)
    if m:
        return m.group(1) if "-" not in v else f"{m.group(1)}rc{m.group(2) or '0'}"
    return re.sub(r"[^0-9A-Za-z.]", "", v) or "0.4.0"


def build_python_wheel(repo: Path, release_dir: Path, out_dir: Path, version: str, spec: dict) -> Path:
    ver = pep440_version(version)
    plat = spec["wheel_plat"]
    dist_info = f"qi_runtime-{ver}.dist-info"
    whl_path = out_dir / f"qi_runtime-{ver}-py3-none-{plat}.whl"

    capi_src = release_dir / spec["capi"]
    if not capi_src.is_file():
        raise FileNotFoundError(f"Missing native C ABI library: {capi_src}")

    entries: list[tuple[str, bytes]] = []
    py_pkg_dir = repo / "sdk" / "python" / "qi_runtime"
    for py_file in sorted(py_pkg_dir.glob("*.py")):
        entries.append((f"qi_runtime/{py_file.name}", py_file.read_bytes()))
    entries.append((f"qi_runtime/_native/{spec['capi']}", capi_src.read_bytes()))

    metadata = (
        f"Metadata-Version: 2.1\n"
        f"Name: qi-runtime\n"
        f"Version: {ver}\n"
        f"Summary: Deterministic sandboxed Qi business rule & AI guardrail runtime (prebuilt native C ABI)\n"
        f"Home-page: https://github.com/sulinaillqw-cpu/qi-language\n"
        f"Project-URL: Repository, https://github.com/sulinaillqw-cpu/qi-language\n"
        f"Requires-Python: >=3.9\n"
        f"License: MIT\n"
    ).encode("utf-8")
    wheel_meta = (
        f"Wheel-Version: 1.0\n"
        f"Generator: qi-stage-release-archive\n"
        f"Root-Is-Purelib: false\n"
        f"Tag: py3-none-{plat}\n"
    ).encode("utf-8")
    entries.append((f"{dist_info}/METADATA", metadata))
    entries.append((f"{dist_info}/WHEEL", wheel_meta))

    record_lines: list[str] = []
    with zipfile.ZipFile(whl_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for arcname, data in entries:
            zf.writestr(arcname, data)
            digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode("ascii")
            record_lines.append(f"{arcname},sha256={digest},{len(data)}")
        record_name = f"{dist_info}/RECORD"
        record_lines.append(f"{record_name},,")
        zf.writestr(record_name, ("\n".join(record_lines) + "\n").encode("utf-8"))

    return whl_path


def build_node_tarball(repo: Path, release_dir: Path, out_dir: Path, version: str, target: str, spec: dict) -> Path:
    napi_src = release_dir / spec["napi"]
    if not napi_src.is_file():
        raise FileNotFoundError(f"Missing native N-API addon: {napi_src}")

    clean_ver = version.lstrip("v")
    tgz_path = out_dir / f"qi-lang-runtime-{clean_ver}-{target}.tgz"
    pkg_json = json.loads((repo / "sdk" / "node" / "package.json").read_text(encoding="utf-8"))
    pkg_json["version"] = clean_ver
    pkg_json["bin"] = {"qi-mcp-guardrail": "./bin/qi-mcp-guardrail.mjs"}
    pkg_json["files"] = ["index.mjs", "wire.mjs", "index.d.ts", "bin/", "native/"]

    with tempfile.TemporaryDirectory(prefix="qi-node-pkg-") as tmp:
        pkg_dir = Path(tmp) / "package"
        (pkg_dir / "native").mkdir(parents=True)
        (pkg_dir / "bin").mkdir(parents=True)
        (pkg_dir / "package.json").write_text(json.dumps(pkg_json, indent=2) + "\n", encoding="utf-8")
        shutil.copy2(repo / "sdk" / "node" / "index.mjs", pkg_dir / "index.mjs")
        shutil.copy2(repo / "sdk" / "node" / "wire.mjs", pkg_dir / "wire.mjs")
        shutil.copy2(repo / "sdk" / "node" / "index.d.ts", pkg_dir / "index.d.ts")
        shutil.copy2(napi_src, pkg_dir / "native" / "qi_runtime_napi.node")
        shutil.copy2(
            repo / "examples" / "mcp_guardrail_proxy" / "mcp_guardrail_proxy.mjs",
            pkg_dir / "bin" / "qi-mcp-guardrail.mjs",
        )
        def _tar_filter(info: tarfile.TarInfo) -> tarfile.TarInfo:
            if info.name.endswith("bin/qi-mcp-guardrail.mjs"):
                info.mode = 0o755
            return info

        with tarfile.open(tgz_path, "w:gz") as tf:
            tf.add(pkg_dir, arcname="package", filter=_tar_filter)

    return tgz_path


def verify_wheel_standalone(whl_path: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="qi-whl-verify-") as tmp:
        extract_dir = Path(tmp) / "site"
        with zipfile.ZipFile(whl_path, "r") as zf:
            zf.extractall(extract_dir)
        env = os.environ.copy()
        env.pop("QI_RUNTIME_CAPI_LIB", None)
        env["PYTHONPATH"] = str(extract_dir)
        code = (
            "from qi_runtime import QiRuntime; "
            "rt = QiRuntime(); "
            "reg = rt.registry(); "
            "reg.deploy('t', 'v1', 'fun add1(x: Int) -> Int { return x + 1 }\\nfun main() {}'); "
            "reg.deploy_shadow('t', 'v2', 'fun add1(x: Int) -> Int { return x + 2 }\\nfun main() {}'); "
            "r = reg.invoke('t', 'add1', [41]); "
            "assert r['value'] == 42 and r['shadow']['shadow_value'] == 43 and r['shadow']['matched'] is False; "
            "assert reg.invoke_bin('t', 'add1', [41]) == 42; "
            "reg.close(); "
            "assert rt.live_handle_count() == 0; "
            "print('STANDALONE_WHEEL_OK')"
        )
        completed = subprocess.run(
            [sys.executable, "-c", code],
            cwd=tmp,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        if completed.returncode != 0 or "STANDALONE_WHEEL_OK" not in completed.stdout:
            raise RuntimeError(
                f"Standalone wheel verification failed (exit {completed.returncode}):\n"
                f"stdout={completed.stdout}\nstderr={completed.stderr}"
            )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", default="1.5.0")
    parser.add_argument("--target", default=detect_target(), choices=sorted(TARGET_MAP))
    parser.add_argument("--package-sdks", action="store_true", help="Also build self-contained Python .whl and Node .tgz")
    parser.add_argument("--verify-wheel", action="store_true", help="Verify generated Python wheel in an isolated temp dir")
    args = parser.parse_args()

    repo = Path(__file__).resolve().parents[1]
    release_dir = repo / "target" / "release"
    out_root = repo / "target" / "release-bundle"
    out_root.mkdir(parents=True, exist_ok=True)
    spec = TARGET_MAP[args.target]

    clean_ver = args.version.lstrip("v")
    bundle_name = f"qi-enterprise-{clean_ver}-{args.target}"
    stage_dir = out_root / bundle_name
    if stage_dir.exists():
        shutil.rmtree(stage_dir)
    (stage_dir / "bin").mkdir(parents=True)
    (stage_dir / "native").mkdir(parents=True)

    for sub, filename in (
        ("bin", spec["cli"]),
        ("native", spec["capi"]),
        ("native", spec["jni"]),
        ("native", spec["napi"]),
    ):
        src = release_dir / filename
        if not src.is_file():
            raise FileNotFoundError(f"Missing release artifact: {src}")
        shutil.copy2(src, stage_dir / sub / filename)
    shutil.copy2(
        repo / "crates" / "qi_runtime_capi" / "include" / "qi_runtime_capi.h",
        stage_dir / "native" / "qi_runtime_capi.h",
    )

    for rel in ("libraries/qi_std", "policies", "sdk", "examples", "editors/vscode-qi"):
        copy_filtered_tree(repo / rel, stage_dir / rel)
    shutil.copy2(repo / "README.md", stage_dir / "README.md")
    for extra_doc in ("README_EN.md", "llms.txt", "LICENSE"):
        if (repo / extra_doc).is_file():
            shutil.copy2(repo / extra_doc, stage_dir / extra_doc)
    (stage_dir / "docs").mkdir(exist_ok=True)
    for src_rel, dst_name in (
        ("docs/QUICKSTART.md", "QUICKSTART.md"),
        ("docs/language-reference/REFERENCE.md", "REFERENCE.md"),
    ):
        doc_path = repo / src_rel
        if doc_path.is_file():
            shutil.copy2(doc_path, stage_dir / "docs" / dst_name)

    staged_files = sorted(
        (p for p in stage_dir.rglob("*") if p.is_file()),
        key=lambda p: p.relative_to(stage_dir).as_posix(),
    )
    sum_lines = [f"{sha256_file(p)}  {p.relative_to(stage_dir).as_posix()}" for p in staged_files]
    (stage_dir / "SHA256SUMS.txt").write_text("\n".join(sum_lines) + "\n", encoding="utf-8")

    artifacts: list[Path] = []
    if spec["archive_ext"] == "zip":
        archive = out_root / f"{bundle_name}.zip"
        if archive.exists():
            archive.unlink()
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            for p in sorted(stage_dir.rglob("*")):
                if p.is_file():
                    zf.write(p, f"{bundle_name}/{p.relative_to(stage_dir).as_posix()}")
        artifacts.append(archive)
    else:
        archive = out_root / f"{bundle_name}.tar.gz"
        if archive.exists():
            archive.unlink()
        with tarfile.open(archive, "w:gz") as tf:
            tf.add(stage_dir, arcname=bundle_name)
        artifacts.append(archive)

    if args.package_sdks:
        whl = build_python_wheel(repo, release_dir, out_root, clean_ver, spec)
        artifacts.append(whl)
        if args.verify_wheel:
            verify_wheel_standalone(whl)
        tgz = build_node_tarball(repo, release_dir, out_root, clean_ver, args.target, spec)
        artifacts.append(tgz)

    manifest = {
        "version": clean_ver,
        "target": args.target,
        "artifacts": [
            {"name": p.name, "bytes": p.stat().st_size, "sha256": sha256_file(p)}
            for p in artifacts
        ],
    }
    (out_root / f"release-manifest-{args.target}.json").write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8"
    )
    print("STAGE_RELEASE_OK", json.dumps(manifest))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
