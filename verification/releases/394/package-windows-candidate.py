"""Build a Windows development candidate from explicitly supplied binaries."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import sys
import tomllib
from urllib.parse import unquote
import xml.etree.ElementTree as ET
import zipfile


ROOT = Path(__file__).resolve().parents[3]
REQUIREMENTS_VERSION = 394
EXCLUDED_DIRECTORIES = {".git", ".cache", "__pycache__", "node_modules", "target", ".pytest_cache"}
VSIX_NAMESPACE = "http://schemas.microsoft.com/developer/vsx-schema/2011"


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def identity(path: Path) -> dict:
    data = path.read_bytes()
    return {"path": str(path), "bytes": len(data), "sha256": digest(data)}


def write_json(path: Path, value) -> None:
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def regular_files(directory: Path) -> list[Path]:
    files = []
    for current, directories, names in os.walk(directory, followlinks=False):
        parent = Path(current)
        for name in directories + names:
            if (parent / name).is_symlink():
                raise ValueError(f"Source contains a symbolic link: {parent / name}")
        directories[:] = sorted(name for name in directories if name not in EXCLUDED_DIRECTORIES)
        files.extend(parent / name for name in sorted(names))
    return files


def editor_inputs(directory: Path, package: dict) -> list[Path]:
    selected = {directory / "package.json"}
    for pattern in package["files"]:
        relative = PurePosixPath(pattern)
        if relative.is_absolute() or ".." in relative.parts or "\\" in pattern or ":" in pattern:
            raise ValueError(f"Unsafe editor files pattern: {pattern}")
        matches = list(directory.glob(pattern))
        if not matches:
            raise ValueError(f"Editor files pattern selects nothing: {pattern}")
        for match in matches:
            if match.is_symlink():
                raise ValueError(f"Editor source is a symbolic link: {match}")
            selected.update(regular_files(match) if match.is_dir() else [match])
    excluded = EXCLUDED_DIRECTORIES | {"test", "tests", "coverage"}
    selected = {path for path in selected if not (set(path.relative_to(directory).parts) & excluded)}
    for path in selected:
        if not path.is_file() or not path.resolve().is_relative_to(directory.resolve()):
            raise ValueError(f"Invalid editor input: {path}")
    return sorted(selected, key=lambda path: path.relative_to(directory).as_posix())


def compatibility_inputs() -> tuple[list[tuple[Path, Path]], dict]:
    policy_path = ROOT / "verification/compatibility/policy.json"
    fixture_root = ROOT / "verification/compatibility/fixtures"
    manifest_path = fixture_root / "manifest.json"
    policy = json.loads(policy_path.read_text(encoding="utf-8-sig"))
    manifest = json.loads(manifest_path.read_text(encoding="utf-8-sig"))
    if policy.get("requirements_version") != 391 or manifest.get("requirements_version") != 391:
        raise ValueError("Expected the frozen requirement 391 compatibility policy and fixtures")
    if digest(manifest_path.read_bytes()) != policy["fixture_manifest_sha256"]:
        raise ValueError("Compatibility fixture manifest differs from the frozen policy identity")
    fixtures = manifest["fixtures"]
    if sorted(item["version"] for item in fixtures) != [10, 11, 12, 13]:
        raise ValueError("Expected exactly the four registered compatibility versions")
    selected = [policy_path, manifest_path]
    for item in fixtures:
        version = item["version"]
        if item["path"] != f"v{version}.lybc" or item["source"] != f"v{version}.qi":
            raise ValueError("Unexpected frozen compatibility fixture path")
        artifact = fixture_root / item["path"]
        source = fixture_root / item["source"]
        artifact_identity = identity(artifact)
        if artifact_identity["bytes"] != item["bytes"] or artifact_identity["sha256"] != item["sha256"]:
            raise ValueError(f"Frozen compatibility artifact changed: {artifact}")
        if digest(source.read_bytes()) != item["source_sha256"]:
            raise ValueError(f"Frozen compatibility source changed: {source}")
        selected.extend((artifact, source))
    callers = policy["frozen_callers"]
    expected_callers = {"crates/qi_cli/tests/release_compatibility.rs",
        "crates/qi_host_sdk/tests/release_consumer_v0.rs", "libraries/qi_std/examples/consumer/qi.toml",
        "libraries/qi_std/examples/consumer/src/main.qi"}
    if len(callers) != 4 or {item["path"] for item in callers} != expected_callers:
        raise ValueError("Expected the four registered frozen compatibility callers")
    for item in callers:
        path = ROOT / item["path"]
        if digest(path.read_bytes()) != item["sha256"]:
            raise ValueError(f"Frozen compatibility caller changed: {path}")
        selected.append(path)
    return [(path, path.relative_to(ROOT)) for path in selected], {
        "policy_sha256": digest(policy_path.read_bytes()),
        "fixture_manifest_sha256": digest(manifest_path.read_bytes()),
        "artifact_versions": [10, 11, 12, 13], "frozen_callers": callers}


def build_vsix(template: Path, target: Path, editor: Path, selected: list[Path], package: dict) -> dict:
    metadata = []
    with zipfile.ZipFile(template) as previous, zipfile.ZipFile(target, "x", compression=zipfile.ZIP_DEFLATED) as result:
        names = previous.namelist()
        if len(names) != len(set(names)):
            raise ValueError("VSIX template has duplicate names")
        if "extension.vsixmanifest" not in names or "[Content_Types].xml" not in names:
            raise ValueError("VSIX template is missing container metadata")
        manifest = ET.fromstring(previous.read("extension.vsixmanifest"))
        namespace = {"v": VSIX_NAMESPACE}
        package_identity = manifest.find("v:Metadata/v:Identity", namespace)
        if package_identity is None:
            raise ValueError("VSIX template is missing extension identity")
        package_identity.set("Id", package["name"])
        package_identity.set("Version", package["version"])
        package_identity.set("Publisher", package["publisher"])
        for name, value in (("DisplayName", package["displayName"]), ("Description", package["description"])):
            element = manifest.find("v:Metadata/v:" + name, namespace)
            if element is None:
                raise ValueError(f"VSIX template is missing {name}")
            element.text = value
        engine = manifest.find("v:Metadata/v:Properties/v:Property[@Id='Microsoft.VisualStudio.Code.Engine']", namespace)
        if engine is None:
            raise ValueError("VSIX template is missing VS Code engine metadata")
        engine.set("Value", package["engines"]["vscode"])
        for asset in manifest.findall("v:Assets/v:Asset", namespace):
            if asset.get("Type") == "Microsoft.VisualStudio.Services.Content.Details":
                asset.set("Path", "extension/README.md")
        ET.register_namespace("", VSIX_NAMESPACE)
        rewritten = ET.tostring(manifest, encoding="utf-8", xml_declaration=True)
        for item in previous.infolist():
            relative = PurePosixPath(item.filename)
            if relative.is_absolute() or ".." in relative.parts or "\\" in item.filename:
                raise ValueError("VSIX template contains an unsafe member")
            if relative.parts and relative.parts[0] == "extension":
                continue
            original = previous.read(item.filename)
            content = rewritten if item.filename == "extension.vsixmanifest" else original
            result.writestr(item, content)
            metadata.append({"path": item.filename, "template_sha256": digest(original),
                "candidate_sha256": digest(content), "bytes": len(content)})
        for path in selected:
            result.writestr("extension/" + path.relative_to(editor).as_posix(), path.read_bytes())
    with zipfile.ZipFile(target) as result:
        actual = {name for name in result.namelist() if name.startswith("extension/")}
        expected = {"extension/" + path.relative_to(editor).as_posix() for path in selected}
        if actual != expected:
            raise ValueError("Candidate VSIX extension file set mismatch")
        for path in selected:
            if result.read("extension/" + path.relative_to(editor).as_posix()) != path.read_bytes():
                raise ValueError("Candidate VSIX source content mismatch")
    return {"name": package["name"], "publisher": package["publisher"], "version": package["version"],
        "source_files": [identity(path) for path in selected], "template_metadata": metadata}


def rewrite_links(path: Path, output: Path) -> int:
    """Resolve copied documents against the same relative source-tree location."""
    source_location = ROOT / path.relative_to(output)
    changed = 0

    def replacement(match: re.Match) -> str:
        nonlocal changed
        label, raw = match.group(1), match.group(2).strip()
        target = raw[1:-1] if raw.startswith("<") and raw.endswith(">") else raw
        if target.startswith(("https://", "http://", "mailto:", "#", "data:")):
            return match.group(0)
        # These documents use local paths, optionally followed by a line or fragment.
        target, separator, fragment = target.partition("#")
        target = re.sub(r":\d+$", "", unquote(target))
        source_target = Path(target) if re.match(r"^[A-Za-z]:[/\\]", target) else source_location.parent / target
        source_target = source_target.resolve()
        changed += 1
        if source_target.is_relative_to(ROOT):
            relative_source = source_target.relative_to(ROOT)
            copied_target = output / relative_source
            if copied_target.exists():
                relative = Path(os.path.relpath(copied_target, path.parent)).as_posix()
                if separator:
                    relative += "#" + fragment
                return f"[{label}](<{relative}>)" if " " in relative else f"[{label}]({relative})"
            description = relative_source.as_posix()
        else:
            description = str(source_target)
        return f"{label}（开发者源码路径 {description}）"

    text = path.read_text(encoding="utf-8-sig")
    updated = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", replacement, text)
    path.write_text(updated, encoding="utf-8", newline="\n")
    return changed


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build-directory", required=True, type=Path)
    parser.add_argument("--output-directory", required=True, type=Path)
    parser.add_argument("--editor-template", required=True, type=Path)
    parser.add_argument("--source-inventory", type=Path)
    parser.add_argument("--toolchain-receipt", type=Path)
    parser.add_argument("--requirements-version", type=int, default=REQUIREMENTS_VERSION)
    args = parser.parse_args()
    version = args.requirements_version
    build = args.build_directory.resolve()
    output = args.output_directory.resolve()
    archive = Path(str(output) + ".zip")
    receipt_path = Path(str(output) + ".package-receipt.json")
    if any(path.exists() for path in (output, archive, receipt_path)):
        parser.error("Choose a new output directory, archive and external receipt path")
    editor = ROOT / "editors/vscode-qi"
    package = json.loads((editor / "package.json").read_text(encoding="utf-8"))
    for field in ("name", "version", "publisher"):
        if not isinstance(package[field], str) or not re.fullmatch(r"[A-Za-z0-9_.-]+", package[field]):
            raise ValueError(f"Invalid editor {field}")
    selected_editor = editor_inputs(editor, package)
    copies = [(build / "qi-inspection.exe", Path("Qi巡检记录.exe")), (build / "qi.exe", Path("qi.exe"))]
    for relative in ("docs/language-toolchain", "docs/language-reference", "docs/host-sdk", "libraries/qi_std"):
        directory = ROOT / relative
        if output.is_relative_to(directory.resolve()):
            raise ValueError("Output directory overlaps packaged source inputs")
        copies.extend((path, path.relative_to(ROOT)) for path in regular_files(directory))
    copies.extend((path, path.relative_to(ROOT)) for path in selected_editor)
    for relative in ("docs/inspection-records/RULE_CALLBACKS_385.md", "docs/RELEASE_COMPATIBILITY_391.md",
            "docs/inspection-records/STORAGE_RECOVERY_391.md"):
        copies.append((ROOT / relative, Path(relative)))
    if version >= 417:
        relative = "docs/inspection-records/DELETE_417.md"
        copies.append((ROOT / relative, Path(relative)))
    compatibility_files, compatibility = compatibility_inputs()
    existing_destinations = {relative.as_posix() for _, relative in copies}
    copies.extend((path, relative) for path, relative in compatibility_files
        if relative.as_posix() not in existing_destinations)
    runtime_dependencies = {"crt_linkage": "unverified", "dependency_inspection": "pending",
        "requested_crt_linkage": None}
    for argument, name in ((args.source_inventory, "source-inventory.json"), (args.toolchain_receipt, "toolchain-receipt.json")):
        if argument:
            supplied = json.loads(argument.read_text(encoding="utf-8-sig"))
            if argument == args.toolchain_receipt:
                if supplied.get("requirements_version") != version or supplied.get("status") != "passed" or supplied.get("platform", "Windows") != "Windows":
                    raise ValueError(f"Expected a passed requirement {version} Windows build receipt")
                programs = supplied.get("programs", [])
                artifacts = supplied.get("artifacts", []) + [item["program"] for item in programs]
                built_artifacts = {Path(item["path"]).name.casefold(): item for item in artifacts}
                for source, _ in copies[:2]:
                    built = built_artifacts.get(source.name.casefold())
                    actual = identity(source)
                    if built is None or built["bytes"] != actual["bytes"] or built["sha256"].lower() != actual["sha256"]:
                        raise ValueError(f"Build receipt does not identify the supplied binary: {source}")
                runtime_dependencies["requested_crt_linkage"] = supplied.get("requested_crt_linkage")
                if supplied.get("crt_linkage") == "static":
                    validation = supplied.get("validation", "")
                    if not isinstance(validation, str) or not re.search(r"PE.*import", validation, re.IGNORECASE):
                        raise ValueError("Static CRT receipt needs explicit PE import inspection validation")
                    inspections = {Path(item["program"]["path"]).name.casefold(): item for item in programs}
                    matched = []
                    for source, _ in copies[:2]:
                        inspection = inspections.get(source.name.casefold())
                        actual = identity(source)
                        if inspection is None or inspection["program"]["bytes"] != actual["bytes"] or inspection["program"]["sha256"].lower() != actual["sha256"]:
                            raise ValueError(f"Static CRT inspection does not identify the supplied binary: {source}")
                        imports = inspection.get("import_dlls")
                        if inspection.get("dynamic_crt_detected") is not False or not isinstance(imports, list) or not all(isinstance(name, str) for name in imports):
                            raise ValueError(f"Static CRT inspection is incomplete: {source}")
                        if any(re.search(r"^(?:vcruntime|msvcp|msvcr|ucrtbase|concrt|vcomp|api-ms-win-crt-)", name, re.IGNORECASE) for name in imports):
                            raise ValueError(f"Static CRT inspection lists a dynamic CRT dependency: {source}")
                        matched.append(inspection)
                    runtime_dependencies.update(crt_linkage="static", dependency_inspection="passed",
                        validation=validation, programs=matched)
            copies.append((argument.resolve(), Path("provenance") / name))
    if output.is_relative_to(editor.resolve()) or output == ROOT or output == build:
        raise ValueError("Output directory overlaps a source or build directory")
    destinations = [target.as_posix().casefold() for _, target in copies]
    if len(destinations) != len(set(destinations)):
        raise ValueError("Duplicate candidate payload destination")
    sources = list(dict.fromkeys([source for source, _ in copies] + [args.editor_template.resolve(),
        ROOT / "crates/qi_cli/Cargo.toml", ROOT / "crates/qi_host_sdk/Cargo.toml", ROOT / "apps/inspection-records/src/main.qi"]))
    for source in sources:
        if source.is_symlink() or not source.is_file():
            raise ValueError(f"Required regular input file is missing: {source}")
    before = [identity(source) for source in sources]
    versions = {"cli": tomllib.loads((ROOT / "crates/qi_cli/Cargo.toml").read_text(encoding="utf-8-sig"))["package"]["version"],
        "sdk": tomllib.loads((ROOT / "crates/qi_host_sdk/Cargo.toml").read_text(encoding="utf-8-sig"))["package"]["version"],
        "editor": package["version"]}
    output.mkdir(parents=True, exist_ok=False)
    for source, relative in copies:
        destination = output / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_bytes(source.read_bytes())
    vsix_name = f"{package['name']}-{package['version']}-{version}.vsix"
    vsix = output / vsix_name
    vsix_details = build_vsix(args.editor_template.resolve(), vsix, editor, selected_editor, package)
    # Package-local editor documentation is navigable; the VSIX retains exact source bytes.
    rewrites = sum(rewrite_links(path, output) for path in sorted(output.rglob("*.md")))
    example = output / "examples/hello"
    (example / "src").mkdir(parents=True)
    (example / "qi.toml").write_text('[project]\nname = "hello"\nversion = "0.1.0"\n', encoding="utf-8", newline="\n")
    (example / "src/main.qi").write_text('fun make_offset(base: Int) -> fun(Int)->Int {\n    return fun(value: Int) -> Int { return base + value }\n}\nfun main() {\n    let callback = make_offset(40)\n    assert(callback(2) == 42)\n    println("你好，Qi")\n}\n', encoding="utf-8", newline="\n")
    dependency_note = ("已按工具链收据核对两程序的PE导入表与SHA256，CRT链接检查为static。检查范围与导入DLL清单见BUILD_INFO.json和provenance/toolchain-receipt.json。"
        if runtime_dependencies["crt_linkage"] == "static" else
        "CRT链接与外部运行依赖尚待独立导入检查，BUILD_INFO.json将其标为unverified。构建请求的crt-static仅记录为请求值。")
    instructions = f"""# Qi Windows x64 候选包{version}

本包由需求{version}的当前源码构建，CLI {versions['cli']}、SDK {versions['sdk']}和编辑器{versions['editor']}属于开发快照。具体身份与文件摘要记录在BUILD_INFO.json，接收时同时核对本包的外部package-receipt。

解压到普通用户可写目录，打开Qi巡检记录.exe。程序默认在%LOCALAPPDATA%\\Qi\\Inspection保存inspection.sqlite3。独立数据目录可使用`Qi巡检记录.exe --data-dir "D:\\我的巡检数据"`。移除程序目录可移除便携程序，用户数据由使用者保留。运行目标为Windows x64。{dependency_note}

导出文件使用format_version=1。恢复替换经过校验、预览和确认。关闭并重开后读取已提交SQLite记录。规则开关“已处理记录必须填写备注（本次会话）”默认关闭，启用后的变更按附带规则说明验收。

存储正常模式为DELETE/FULL。数据库旁出现非空-wal时，程序保全main/WAL/SHM并返回UnexpectedWal。属性检查失败或-wal为非普通文件时返回InspectWalFailed。先完整保全这组文件，在独立副本上显式核对恢复，确认revision与完整快照后再建立受支持数据库。CommitUnknown需要暂停写入并Reload核对提交结果。操作步骤见docs/inspection-records/STORAGE_RECOVERY_391.md和docs/RELEASE_COMPATIBILITY_391.md。

qi.exe提供开发工具，源码后缀为.qi。进入examples/hello执行`..\\..\\qi.exe check`和`..\\..\\qi.exe run --bounded`。VS Code中选择“从VSIX安装”并指定{vsix_name}，将qi.executablePath设置为本包qi.exe的完整路径。

本地标准库位于libraries/qi_std。进入该目录执行`..\\..\\qi.exe test`。固定制品和机器政策位于verification/compatibility，四个冻结caller附于其原始相对路径。机器政策一致性检查还需要配套完整源码包、相邻shared源码及公开版本常量，按完整源码交付说明执行检查。
"""
    (output / "使用说明.md").write_text(instructions, encoding="utf-8", newline="\n")
    after = [identity(source) for source in sources]
    if before != after:
        raise ValueError("Packaging inputs changed during candidate assembly")
    payload = []
    for path in sorted(regular_files(output), key=lambda path: path.relative_to(output).as_posix()):
        payload.append({**identity(path), "path": path.relative_to(output).as_posix()})
    build_info = {"requirements_version": version, "created_utc": datetime.now(timezone.utc).isoformat(),
        "release_status": "development_candidate", "target": "x86_64-pc-windows-msvc", "component_versions": versions,
        "runtime_dependencies": runtime_dependencies, "compatibility": compatibility,
        "artifact_reader_versions": [10, 11, 12, 13], "artifact_writer_version": 13,
        "business_source_sha256": digest((ROOT / "apps/inspection-records/src/main.qi").read_bytes()), "files": payload,
        "source_inventory": "provenance/source-inventory.json" if args.source_inventory else None,
        "toolchain_receipt": "provenance/toolchain-receipt.json" if args.toolchain_receipt else None}
    write_json(output / "BUILD_INFO.json", build_info)
    with zipfile.ZipFile(archive, "x", compression=zipfile.ZIP_DEFLATED) as zipped:
        for path in sorted(regular_files(output)):
            zipped.write(path, output.name + "/" + path.relative_to(output).as_posix())
    if before != [identity(source) for source in sources]:
        raise ValueError("Packaging inputs changed before final receipt")
    receipt = {"requirements_version": version, "status": "packaged", "runtime_validation": "pending",
        "created_utc": datetime.now(timezone.utc).isoformat(), "bundle_directory": str(output), "archive": identity(archive),
        "manifest": identity(output / "BUILD_INFO.json"), "payload_files": len(payload), "total_bundle_files": len(payload) + 1,
        "programs": [identity(output / "Qi巡检记录.exe"), identity(output / "qi.exe")], "editor": identity(vsix),
        "editor_build": vsix_details, "rewritten_local_links": rewrites, "inputs_unchanged": before == after, "inputs": before,
        "packager": identity(Path(__file__))}
    write_json(receipt_path, receipt)
    print(json.dumps({"status": "packaged", "bundle": str(output), "receipt": str(receipt_path), "archive": identity(archive)}, ensure_ascii=True))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, KeyError, zipfile.BadZipFile, ET.ParseError) as error:
        print(json.dumps({"status": "failed", "error": f"{type(error).__name__}: {error}"}, ensure_ascii=True), file=sys.stderr)
        raise SystemExit(1)
