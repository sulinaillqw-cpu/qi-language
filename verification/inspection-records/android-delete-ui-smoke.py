"""Run the established nine Android UI stages and verify the deletion workflow."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import struct
import sys
import zipfile


BASE_PATH = Path(__file__).with_name("android-ui-smoke.py")
SPEC = importlib.util.spec_from_file_location("qi_android_ui_smoke", BASE_PATH)
BASE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BASE)


def identity(path: Path) -> dict:
    path = path.resolve()
    data = path.read_bytes()
    return {"path": str(path), "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


class DeletionSmoke(BASE.AndroidSmoke):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.permission_restore = None
        self.last_storage = None

    def snapshot(self, label: str) -> dict:
        snapshot = super().snapshot(label)
        path = self.output / f"state-{self.snapshot_index:02d}-{label}.json"
        self.last_storage = json.loads(path.read_text(encoding="utf-8"))
        return snapshot

    def select_synthetic_record(self, title: str) -> None:
        self.top()
        self.fill("标题包含", title)
        self.click_text("筛选")
        self.wait(lambda node: node.get("text") == "显示1条记录")
        self.locate(lambda node: node.get("text", "").endswith("  " + title))

    def delete_dialog(self, record: dict) -> None:
        if not record["title"].startswith(self.marker):
            raise AssertionError("Deletion is limited to this run's synthetic record")
        self.click_text("删除")
        self.wait(lambda node: node.get("text") == "删除记录")
        message = "确认删除记录 #" + str(record["id"]) + "  " + record["title"] + "？"
        self.wait(lambda node: node.get("text") == message)

    def run(self) -> None:
        super().run()
        before = self.snapshot("before-delete")
        before_revision = self.last_storage["revision"]
        matches = [row for row in before["records"] if row["title"] == self.marker + "_edited"]
        if len(matches) != 1:
            raise AssertionError("Expected this run's single edited synthetic record")
        record = matches[0]
        self.select_synthetic_record(record["title"])
        self.delete_dialog(record)
        self.stage("delete-cancel-dialog", record_id=record["id"])
        self.click_text("取消", scroll=False)
        self.ready()
        if self.snapshot("delete-cancelled") != before or self.last_storage["revision"] != before_revision:
            raise AssertionError("Cancelling deletion changed committed records")
        self.stage("delete-cancel-keeps-record", record_id=record["id"])

        # This runner owns the selected emulator session. Restrict only the app's
        # files directory briefly, so SQLite cannot create its rollback journal.
        original_mode = self.device("shell", "run-as", BASE.PACKAGE, "stat", "-c", "%a", "files").decode().strip()
        if not re.fullmatch(r"[0-7]{3,4}", original_mode):
            raise AssertionError("Cannot safely restore app files directory permissions")
        self.delete_dialog(record)
        self.permission_restore = original_mode
        try:
            self.device("shell", "run-as", BASE.PACKAGE, "chmod", "500", "files")
            self.click_text("确认删除", scroll=False)
            self.wait(lambda node: node.get("text") == "操作详情")
            details = "\n".join(node.get("text", "") for node in self.tree.iter("node"))
            if '"outcome": "storage_failed"' not in details:
                raise AssertionError("Failed deletion did not expose storage_failed in the UI details")
            if self.snapshot("delete-storage-failed") != before or self.last_storage["revision"] != before_revision:
                raise AssertionError("Failed deletion changed committed records")
            self.stage("delete-storage-failure-feedback", record_id=record["id"],
                       injection="app-owned files directory chmod 500 prevents SQLite rollback journal creation",
                       original_mode=original_mode, outcome="storage_failed", revision=before_revision)
        finally:
            self.restore_permissions()
        self.click_text("知道了", scroll=False)
        self.ready()

        self.delete_dialog(record)
        self.click_text("确认删除", scroll=False)
        self.wait(lambda node: node.get("text") == "显示0条记录")
        expected = {**before, "records": [row for row in before["records"] if row["id"] != record["id"]]}
        if self.snapshot("deleted") != expected or self.last_storage["revision"] != before_revision + 1:
            raise AssertionError("Confirmed deletion changed survivors or next_id")
        self.stage("delete-confirmed", record_id=record["id"], next_id=expected["next_id"],
                   survivors=len(expected["records"]), revision=self.last_storage["revision"])

        self.device("shell", "am", "force-stop", BASE.PACKAGE)
        self.start()
        if self.snapshot("delete-reopened") != expected or self.last_storage["revision"] != before_revision + 1:
            raise AssertionError("Reopening changed the confirmed deletion")
        self.stage("delete-reopen-consistent", record_id=record["id"])
        filename = self.marker + "-after-delete.json"
        self.begin_export(expected)
        self.save_picker(filename)
        self.check_export(filename, expected)
        self.stage("delete-export-consistent", filename=filename)

        self.click_text("新增", scroll=False)
        title = self.marker + "_after_delete"
        self.fill("标题", title)
        self.fill("类别", self.marker + "_category")
        self.fill("备注", self.marker + " after delete")
        self.click_text("保存记录")
        self.ready()
        after_add = self.snapshot("add-after-delete")
        added = next(row for row in after_add["records"] if row["title"] == title)
        if added["id"] != expected["next_id"] or after_add["next_id"] != expected["next_id"] + 1:
            raise AssertionError("Adding after deletion reused or skipped the next record ID")
        if after_add["records"][:-1] != expected["records"]:
            raise AssertionError("Adding after deletion changed survivor records")
        self.stage("delete-next-id-preserved", deleted_id=record["id"], new_id=added["id"])

    def restore_permissions(self) -> None:
        if self.permission_restore is not None:
            self.device("shell", "run-as", BASE.PACKAGE, "chmod", self.permission_restore, "files")
            current = self.device("shell", "run-as", BASE.PACKAGE, "stat", "-c", "%a", "files").decode().strip()
            if current != self.permission_restore:
                raise AssertionError("App files directory permissions were not restored")
            self.permission_restore = None


def verify_native_mappings(apk: Path, build: dict, maps: bytes, installed_path: str, page_size: int) -> dict:
    with zipfile.ZipFile(apk) as archive:
        entry = archive.getinfo("lib/x86_64/libqi_inspection_android.so")
        data = archive.read(entry)
    library_hash = hashlib.sha256(data).hexdigest()
    expected = next(library for library in build["libraries"] if library["abi"] == "x86_64")
    if library_hash != expected["sha256"]:
        raise AssertionError("Installed APK native library differs from the source-bound build receipt")
    raw_apk = apk.read_bytes()
    name_length, extra_length = struct.unpack_from("<HH", raw_apk, entry.header_offset + 26)
    zip_offset = entry.header_offset + 30 + name_length + extra_length
    program_offset = struct.unpack_from("<Q", data, 32)[0]
    program_size, program_count = struct.unpack_from("<HH", data, 54)
    mappings = []
    lines = maps.decode("utf-8").splitlines()
    for index in range(program_count):
        header = struct.unpack_from("<IIQQQQQQ", data, program_offset + index * program_size)
        if header[0] != 1:
            continue
        offset = (zip_offset + header[2]) // page_size * page_size
        matches = [line for line in lines if len(line.split()) >= 6 and line.split()[5] == installed_path
                   and int(line.split()[2], 16) == offset]
        if not matches:
            raise AssertionError("A native PT_LOAD segment was not observed in the installed APK process mappings")
        mappings.append({"elf_p_offset": header[2], "apk_map_offset": offset, "process_maps": matches})
    if not mappings:
        raise AssertionError("Native library has no PT_LOAD segments")
    return {"sha256": library_hash, "abi": "x86_64", "pt_load_mappings": mappings}


def main() -> int:
    project = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--apk", required=True, type=Path)
    parser.add_argument("--build-receipt", required=True, type=Path)
    parser.add_argument("--requirements-version", required=True, type=int)
    parser.add_argument("--device", default=BASE.DEVICE)
    parser.add_argument("--sdk-root", type=Path, default=BASE.default_sdk_root(project))
    parser.add_argument("--adb", type=Path)
    parser.add_argument("--aapt", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    smoke = DeletionSmoke(project, args.output, args.device, args.adb, args.sdk_root)
    started = datetime.now(timezone.utc).isoformat()
    success = False
    error = None
    cleanup_errors = []
    rotation = automatic = None
    build = None
    runtime_library = None
    cleanup_facts = {}
    try:
        build = json.loads(args.build_receipt.read_text(encoding="utf-8"))
        if build["status"] != "passed" or build["requirements_version"] != args.requirements_version:
            raise AssertionError("Selected build receipt is incomplete or belongs to different requirements")
        if build["apk"]["sha256"] != identity(args.apk)["sha256"]:
            raise AssertionError("Selected APK differs from the source-bound build receipt")
        smoke.preflight(args.apk, args.aapt or BASE.sdk_tool(args.sdk_root, "build-tools/35.0.0", "aapt"), False)
        if smoke.device_facts["physical"] is not False or smoke.device_facts["api"] != 35:
            raise AssertionError("This failure-injection runner requires the selected API-35 emulator")
        smoke.device_facts["page_size_bytes"] = int(smoke.device("shell", "getconf", "PAGESIZE").decode().strip())
        smoke.device_facts["avd_name"] = smoke.device("emu", "avd", "name").decode().strip().splitlines()[0]
        rotation = smoke.device("shell", "settings", "get", "system", "user_rotation").decode().strip()
        automatic = smoke.device("shell", "settings", "get", "system", "accelerometer_rotation").decode().strip()
        if rotation not in {"0", "1", "2", "3"} or automatic not in {"0", "1"}:
            raise AssertionError("Cannot safely restore original rotation settings")
        smoke.device("install", "-r", str(args.apk), timeout=180)
        installed_path = smoke.device("shell", "pm", "path", BASE.PACKAGE).decode().strip()
        if not installed_path.startswith("package:") or "\n" in installed_path:
            raise AssertionError("Expected one installed base APK")
        installed_bytes = smoke.device("exec-out", "cat", installed_path.removeprefix("package:"))
        smoke.apk_facts["installed_sha256"] = hashlib.sha256(installed_bytes).hexdigest()
        if smoke.apk_facts["installed_sha256"] != smoke.apk_facts["sha256"]:
            raise AssertionError("Device base APK differs from the tested artifact")
        package_dump = smoke.device("shell", "dumpsys", "package", BASE.PACKAGE)
        (args.output / "installed-package.txt").write_bytes(package_dump)
        package_text = package_dump.decode("utf-8", errors="replace")
        primary_abi = re.search(r"primaryCpuAbi=([^\s]+)", package_text)
        smoke.apk_facts["installed_primary_cpu_abi"] = primary_abi[1] if primary_abi else None
        if smoke.apk_facts["installed_primary_cpu_abi"] != "x86_64":
            raise AssertionError("The installed emulator package did not select its x86_64 native library")
        smoke.run()
        if len(smoke.stages) != 16:
            raise AssertionError("Android deletion acceptance must complete all 16 stages")
        pid = smoke.device("shell", "pidof", BASE.PACKAGE).decode().strip()
        if not re.fullmatch(r"\d+", pid):
            raise AssertionError("Expected one running application process")
        maps = smoke.device("exec-out", "run-as", BASE.PACKAGE, "cat", "/proc/" + pid + "/maps")
        (args.output / "running-process-maps.txt").write_bytes(maps)
        if b"/base.apk" not in maps and b"libqi_inspection_android.so" not in maps:
            raise AssertionError("Process mappings did not expose the installed APK or native library")
        smoke.apk_facts["running_pid"] = pid
        smoke.apk_facts["process_maps"] = identity(args.output / "running-process-maps.txt")
        runtime_library = verify_native_mappings(args.apk, build, maps, installed_path.removeprefix("package:"),
                                                  smoke.device_facts["page_size_bytes"])
        success = True
    except (Exception, KeyboardInterrupt) as failure:
        error = {"type": type(failure).__name__, "message": str(failure)}
    finally:
        operations = [("permissions", smoke.restore_permissions)]
        if rotation is not None:
            operations.extend([
                ("rotation", lambda: smoke.device("shell", "settings", "put", "system", "user_rotation", rotation)),
                ("auto_rotation", lambda: smoke.device("shell", "settings", "put", "system", "accelerometer_rotation", automatic)),
                ("uiautomator_dump", lambda: smoke.device("shell", "rm", "-f", smoke.dump_path)),
            ])
        for name, operation in operations:
            try:
                operation()
            except Exception as failure:
                cleanup_errors.append({"operation": name, "message": str(failure)})
        if success:
            try:
                cleanup_facts["files_mode"] = smoke.device("shell", "run-as", BASE.PACKAGE, "stat", "-c", "%a", "files").decode().strip()
                original_mode = next(stage["original_mode"] for stage in smoke.stages if stage["stage"] == "delete-storage-failure-feedback")
                if cleanup_facts["files_mode"] != original_mode:
                    raise AssertionError("Final app files directory permissions differ from the original mode")
                cleanup_facts["pending_export_candidates"] = smoke.caches()
                if cleanup_facts["pending_export_candidates"]:
                    raise AssertionError("Final private export cache is not empty")
                cleanup_facts["rotation"] = {
                    name: smoke.device("shell", "settings", "get", "system", name).decode().strip()
                    for name in ("user_rotation", "accelerometer_rotation")
                }
                if cleanup_facts["rotation"] != {"user_rotation": rotation, "accelerometer_rotation": automatic}:
                    raise AssertionError("Final rotation settings differ from the original settings")
            except Exception as failure:
                cleanup_errors.append({"operation": "verify_cleanup", "message": str(failure)})
        success = success and not cleanup_errors
        result = {"requirements_version": args.requirements_version, "passed": success,
                  "status": "passed" if success else "failed", "mode": "android_ui_delete_smoke",
                  "started_utc": started, "completed_utc": datetime.now(timezone.utc).isoformat(),
                  "build_receipt": identity(args.build_receipt),
                  "build_source_digest": build.get("source_digest") if build else None,
                  "helpers": [identity(Path(__file__)), identity(BASE_PATH)],
                  "device_facts": smoke.device_facts, "apk_facts": smoke.apk_facts,
                  "runtime_native_library": runtime_library, "cleanup_facts": cleanup_facts,
                  "physical_arm64_validation": "not_run", "actual_16k_device": "not_run",
                  "marker": smoke.marker, "stages": smoke.stages, "commands": smoke.commands,
                  "error": error, "cleanup_errors": cleanup_errors}
        (args.output / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(json.dumps({"status": result["status"], "stages": len(smoke.stages), "output": str(args.output), "error": error}), flush=True)
    return 0 if success else 1


if __name__ == "__main__":
    sys.exit(main())
