"""Assemble a requirement 431 Windows CLI and VSIX from verified build inputs."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
from pathlib import Path, PurePosixPath
import re
import sys
import tomllib
import zipfile


ROOT = Path(__file__).resolve().parents[3]
VERSION = 431
SPEC = importlib.util.spec_from_file_location(
    "qi_candidate_394", ROOT / "verification/releases/394/package-windows-candidate.py"
)
LEGACY = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(LEGACY)


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def identity(path: Path) -> dict:
    path = path.resolve()
    data = path.read_bytes()
    return {"path": str(path), "bytes": len(data), "sha256": digest(data)}


def write_json(path: Path, value: dict) -> None:
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def relative_path(value: str) -> Path:
    relative = PurePosixPath(value)
    if not relative.parts or relative.is_absolute() or any(
        part in ("..", ".") or ":" in part or "\\" in part for part in relative.parts
    ) or relative.as_posix() != value:
        raise ValueError(f"Unsafe payload path: {value}")
    return Path(*relative.parts)


def verified_inventory(path: Path, editor_files: list[Path]) -> dict:
    inventory = json.loads(path.read_text(encoding="utf-8-sig"))
    entries = inventory["files"]
    if not entries or inventory["file_count"] != len(entries):
        raise ValueError("Source inventory file count is invalid")
    canonical = json.dumps(entries, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if digest(canonical) != inventory["sha256"]:
        raise ValueError("Source inventory canonical digest is invalid")
    locations = {"qi": ROOT, "shared": ROOT.parent / "lianyi编程语言"}
    seen = set()
    qi_paths = set()
    for entry in entries:
        group, relative = entry["group"], relative_path(entry["path"])
        key = (group, relative.as_posix().casefold())
        if group not in locations or key in seen:
            raise ValueError("Unknown source group or duplicate inventory entry")
        seen.add(key)
        source_root = locations[group].resolve()
        source = source_root / relative
        if source.is_symlink() or not source.is_file() or not source.resolve().is_relative_to(source_root):
            raise ValueError(f"Inventory input is not a regular file within its source root: {source}")
        current = identity(source)
        if current["bytes"] != entry["bytes"] or current["sha256"] != entry["sha256"]:
            raise ValueError(f"Current source differs from verified inventory: {source}")
        if group == "qi":
            qi_paths.add(relative.as_posix())
    required = {"Cargo.toml", "Cargo.lock", "crates/qi_cli/Cargo.toml", "crates/qi_cli/src/main.rs"}
    required.update(path.relative_to(ROOT).as_posix() for path in editor_files)
    if not required.issubset(qi_paths):
        raise ValueError(f"Inventory is missing toolchain inputs: {sorted(required - qi_paths)}")
    return inventory


def verified_build(path: Path, executable: Path) -> dict:
    receipt = json.loads(path.read_text(encoding="utf-8-sig"))
    if receipt.get("requirements_version") != VERSION or receipt.get("status") != "passed":
        raise ValueError("Expected a passed requirement 431 Windows build receipt")
    if receipt.get("target") != "x86_64-pc-windows-msvc":
        raise ValueError("Expected a Windows x64 MSVC build")
    current = identity(executable)
    artifacts = receipt.get("artifacts", []) + [item["program"] for item in receipt.get("programs", [])]
    matches = [item for item in artifacts if Path(item["path"]).name.casefold() == "qi.exe"]
    if not matches or any(item["bytes"] != current["bytes"] or item["sha256"] != current["sha256"] for item in matches):
        raise ValueError("Build receipt does not identify the supplied qi.exe bytes")
    data = executable.read_bytes()
    offset = int.from_bytes(data[60:64], "little")
    if data[:2] != b"MZ" or data[offset:offset + 6] != b"PE\0\0\x64\x86":
        raise ValueError("qi.exe is not a Windows x64 PE image")
    if receipt.get("crt_linkage") == "static":
        if not re.search(r"PE.*import", receipt.get("validation", ""), re.IGNORECASE):
            raise ValueError("Static CRT declaration requires PE import inspection")
        inspections = [item for item in receipt.get("programs", []) if Path(item["program"]["path"]).name.casefold() == "qi.exe"]
        if len(inspections) != 1:
            raise ValueError("Expected one qi.exe PE import inspection")
        inspection = inspections[0]
        imports = inspection.get("import_dlls")
        if inspection.get("dynamic_crt_detected") is not False or not imports or not all(isinstance(name, str) for name in imports):
            raise ValueError("Incomplete qi.exe PE import inspection")
        if any(re.match(r"^(?:vcruntime|msvcp|msvcr|ucrtbase|concrt|vcomp|api-ms-win-crt-)", name, re.IGNORECASE) for name in imports):
            raise ValueError("PE import inspection lists dynamic CRT imports")
    return receipt


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--qi-executable", type=Path, required=True)
    parser.add_argument("--output-directory", type=Path, required=True)
    parser.add_argument("--editor-template", type=Path, required=True)
    parser.add_argument("--source-inventory", type=Path, required=True)
    parser.add_argument("--toolchain-receipt", type=Path, required=True)
    args = parser.parse_args()
    executable, output = args.qi_executable.resolve(), args.output_directory.resolve()
    archive = Path(str(output) + ".zip")
    receipt_path = Path(str(output) + ".package-receipt.json")
    if any(path.exists() for path in (output, archive, receipt_path)):
        parser.error("Choose new output paths so existing candidates are preserved")
    if executable.name.casefold() != "qi.exe" or output == ROOT or output.is_relative_to(executable.parent):
        raise ValueError("Invalid executable name or overlapping output path")
    editor = ROOT / "editors/vscode-qi"
    package = json.loads((editor / "package.json").read_text(encoding="utf-8-sig"))
    if (package.get("publisher"), package.get("name")) != ("qi-local", "qi-language"):
        raise ValueError("Expected the Qi extension identity")
    if not re.fullmatch(r"\d+\.\d+\.\d+", str(package.get("version", ""))):
        raise ValueError("Expected a numeric VSIX semantic version")
    selected_editor = LEGACY.editor_inputs(editor, package)
    inventory = verified_inventory(args.source_inventory, selected_editor)
    build = verified_build(args.toolchain_receipt, executable)
    copies = [(executable, Path("qi.exe")), (args.source_inventory.resolve(), Path("provenance/source-inventory.json")),
              (args.toolchain_receipt.resolve(), Path("provenance/toolchain-receipt.json"))]
    for relative in ("docs/language-toolchain", "docs/language-reference", "docs/host-sdk", "libraries/qi_std"):
        directory = ROOT / relative
        if output.is_relative_to(directory.resolve()):
            raise ValueError("Output overlaps packaged source")
        copies.extend((path, path.relative_to(ROOT)) for path in LEGACY.regular_files(directory))
    copies.extend((path, path.relative_to(ROOT)) for path in selected_editor)
    compatibility_files, compatibility = LEGACY.compatibility_inputs()
    destinations = {relative.as_posix().casefold() for _, relative in copies}
    copies.extend((path, relative) for path, relative in compatibility_files if relative.as_posix().casefold() not in destinations)
    destinations = [relative.as_posix().casefold() for _, relative in copies]
    if len(destinations) != len(set(destinations)):
        raise ValueError("Payload has duplicate destinations")
    sources = list(dict.fromkeys([source for source, _ in copies] + [args.editor_template.resolve(),
        ROOT / "crates/qi_cli/Cargo.toml", ROOT / "crates/qi_host_sdk/Cargo.toml"]))
    if any(path.is_symlink() or not path.is_file() for path in sources):
        raise ValueError("Packaging input must be a regular file")
    before = [identity(path) for path in sources]
    versions = {"cli": tomllib.loads((ROOT / "crates/qi_cli/Cargo.toml").read_text(encoding="utf-8-sig"))["package"]["version"],
        "sdk": tomllib.loads((ROOT / "crates/qi_host_sdk/Cargo.toml").read_text(encoding="utf-8-sig"))["package"]["version"],
        "editor": package["version"]}
    output.mkdir(parents=True, exist_ok=False)
    for source, relative in copies:
        relative_path(relative.as_posix())
        destination = output / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_bytes(source.read_bytes())
        if identity(destination)["sha256"] != next(item["sha256"] for item in before if item["path"] == str(source.resolve())):
            raise ValueError(f"Copied payload differs from its input snapshot: {source}")
    vsix = output / f"{package['name']}-{package['version']}.vsix"
    vsix_build = LEGACY.build_vsix(args.editor_template.resolve(), vsix, editor, selected_editor, package)
    rewritten = sum(LEGACY.rewrite_links(path, output) for path in sorted(output.rglob("*.md")))
    example = output / "examples/hello"
    (example / "src").mkdir(parents=True)
    (example / "qi.toml").write_text('[project]\nname = "hello"\nversion = "0.1.0"\n', encoding="utf-8", newline="\n")
    (example / "src/main.qi").write_text('fun main() {\n    println("你好，Qi")\n}\n', encoding="utf-8", newline="\n")
    instructions = f"""# Qi Windows 工具链 431

本包面向 Windows x64，包含 Qi CLI {versions['cli']}、VS Code 扩展 {versions['editor']}、标准库、工具链与 SDK 说明。源码文件使用 `.qi` 后缀。构建、源码输入和每个文件的摘要记录在 BUILD_INFO.json 与 provenance 目录。

解压到普通用户可写目录。在 examples/hello 中执行 `..\\..\\qi.exe check` 与 `..\\..\\qi.exe run --bounded`。进入 libraries/qi_std 执行 `..\\..\\qi.exe test`。

在 VS Code 的扩展菜单选择从 VSIX 安装，指定 `{vsix.name}`。将设置 `qi.executablePath` 指向本包 qi.exe 的完整路径，然后打开含 qi.toml 的项目文件夹。重命名使用 F2，查找引用使用 Shift+F12。扩展使用后台分析与当前文档版本。跨文件修改应用后可保存并运行 `qi.exe check`。

离线依赖和签名发布操作见 docs/language-toolchain。历史制品 v10 至 v13 与冻结调用者位于 verification/compatibility 及各自原始路径。完整政策检查需要配套完整源码和相邻共享运行时。

此包为开发快照。构建收据中的 CRT 与 PE 导入核验范围可在 provenance/toolchain-receipt.json 查阅。GUI 操作、自动托管测试及运行结果由配套验收报告记录。
"""
    (output / "使用说明.md").write_text(instructions, encoding="utf-8", newline="\n")
    if before != [identity(path) for path in sources]:
        raise ValueError("Packaging inputs changed during assembly")
    verified_inventory(args.source_inventory, selected_editor)
    payload = [{**identity(path), "path": path.relative_to(output).as_posix()} for path in sorted(LEGACY.regular_files(output))]
    info = {"requirements_version": VERSION, "created_utc": datetime.now(timezone.utc).isoformat(),
        "release_status": "development_candidate", "target": "x86_64-pc-windows-msvc", "component_versions": versions,
        "source_inventory_sha256": inventory["sha256"], "source_inventory": "provenance/source-inventory.json",
        "toolchain_receipt": "provenance/toolchain-receipt.json", "crt_linkage": build.get("crt_linkage", "unverified"),
        "compatibility": compatibility, "artifact_reader_versions": [10, 11, 12, 13], "artifact_writer_version": 13,
        "files": payload}
    write_json(output / "BUILD_INFO.json", info)
    files = sorted(LEGACY.regular_files(output))
    with zipfile.ZipFile(archive, "x", compression=zipfile.ZIP_DEFLATED) as zipped:
        for path in files:
            zipped.write(path, output.name + "/" + path.relative_to(output).as_posix())
    with zipfile.ZipFile(archive) as zipped:
        names = zipped.namelist()
        if len(names) != len(set(name.casefold() for name in names)) or len(names) != len(files):
            raise ValueError("Archive has duplicate or missing members")
        for path, name in zip(files, names):
            relative_path(name)
            if zipped.read(name) != path.read_bytes():
                raise ValueError(f"Archive content differs from payload: {name}")
    if before != [identity(path) for path in sources]:
        raise ValueError("Packaging inputs changed before receipt")
    receipt = {"requirements_version": VERSION, "status": "packaged", "runtime_validation": "pending",
        "created_utc": datetime.now(timezone.utc).isoformat(), "bundle_directory": str(output), "archive": identity(archive),
        "manifest": identity(output / "BUILD_INFO.json"), "program": identity(output / "qi.exe"), "editor": identity(vsix),
        "payload_files": len(payload), "total_bundle_files": len(files), "editor_build": vsix_build,
        "rewritten_local_links": rewritten, "source_inventory_sha256": inventory["sha256"], "inputs_unchanged": True,
        "inputs": before, "packager": identity(Path(__file__)), "reused_packager": identity(Path(LEGACY.__file__))}
    write_json(receipt_path, receipt)
    print(json.dumps({"status": "packaged", "bundle": str(output), "receipt": str(receipt_path), "archive": identity(archive)}))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile) as error:
        print(json.dumps({"status": "failed", "error": f"{type(error).__name__}: {error}"}), file=sys.stderr)
        raise SystemExit(1)
