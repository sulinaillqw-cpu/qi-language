"""Exercise inspection UI/DocumentUI, or only inspect an explicitly selected target."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import time
import uuid
import xml.etree.ElementTree as ET


DEVICE = "emulator-5580"
PACKAGE = "dev.qi.inspection"
ACTIVITY = PACKAGE + "/.MainActivity"


def default_sdk_root(project: Path) -> Path:
    configured = os.environ.get("QI_ANDROID_SDK_ROOT")
    local = project / "target/android-toolchain/sdk"
    if configured:
        return Path(configured)
    if local.is_dir():
        return local
    return Path(os.environ.get("ANDROID_SDK_ROOT") or os.environ.get("ANDROID_HOME") or local)


def sdk_tool(sdk: Path, directory: str, name: str) -> Path:
    suffix = ".exe" if os.name == "nt" else ""
    return sdk / directory / (name + suffix)


class AndroidSmoke:
    def __init__(self, project: Path, output: Path, device: str = DEVICE, adb: Path | None = None,
                 sdk_root: Path | None = None) -> None:
        self.project = project
        self.output = output
        self.sdk_root = sdk_root or default_sdk_root(project)
        self.adb = adb or sdk_tool(self.sdk_root, "platform-tools", "adb")
        self.serial = device
        self.device_facts: dict = {}
        self.apk_facts: dict = {}
        self.marker = "qi_ui_" + uuid.uuid4().hex[:10]
        self.commands: list[dict] = []
        self.stages: list[dict] = []
        self.dump_path = "/data/local/tmp/" + self.marker + ".xml"
        self.tree = ET.Element("hierarchy")
        self.xml_index = 0
        self.snapshot_index = 0
        self.width = 1080
        self.height = 2400

    def command(self, command: list[str], *, timeout: int = 45, check: bool = True, cwd: Path | None = None) -> bytes:
        index = len(self.commands) + 1
        try:
            result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout, cwd=cwd)
        except (OSError, subprocess.TimeoutExpired) as error:
            stdout = getattr(error, "stdout", None) or b""
            stderr = getattr(error, "stderr", None) or b""
            (self.output / f"command-{index:04d}-stdout.bytes").write_bytes(stdout)
            (self.output / f"command-{index:04d}-stderr.bytes").write_bytes(stderr)
            self.commands.append({"command": command, "cwd": str(cwd) if cwd else None, "exit_code": None, "error": str(error)})
            raise
        (self.output / f"command-{index:04d}-stdout.bytes").write_bytes(result.stdout)
        (self.output / f"command-{index:04d}-stderr.bytes").write_bytes(result.stderr)
        self.commands.append({"command": command, "cwd": str(cwd) if cwd else None, "exit_code": result.returncode})
        if check and result.returncode:
            raise RuntimeError(result.stderr.decode("utf-8", errors="replace") + result.stdout.decode("utf-8", errors="replace"))
        return result.stdout

    def device(self, *arguments: str, timeout: int = 45, check: bool = True) -> bytes:
        return self.command([str(self.adb), "-s", self.serial, *arguments], timeout=timeout, check=check)

    def preflight(self, apk: Path, aapt: Path, physical_arm64: bool) -> None:
        self.apk_facts = {"path": str(apk), "sha256": hashlib.sha256(apk.read_bytes()).hexdigest()}
        # Legacy Windows aapt cannot open our absolute Unicode project path.
        # Run beside the APK and pass only its filename, without copying the APK.
        badging = self.command([str(aapt.resolve()), "dump", "badging", apk.name], cwd=apk.resolve().parent).decode("utf-8", errors="replace")
        package = re.search(r"^package: name='([^']+)'", badging, re.MULTILINE)
        minimum = re.search(r"^sdkVersion:'(\d+)'", badging, re.MULTILINE)
        native = re.search(r"^native-code: (.*)$", badging, re.MULTILINE)
        if not package or not minimum or not native:
            raise AssertionError("aapt badging did not expose APK package, minSdk and native ABIs")
        self.apk_facts.update({"package": package[1], "min_sdk": int(minimum[1]),
                               "abis": re.findall(r"'([^']+)'", native[1]),
                               "debuggable": "application-debuggable" in badging.splitlines(),
                               "metadata_source": "aapt dump badging of the selected APK"})
        if package[1] != PACKAGE:
            raise AssertionError(f"Expected APK package {PACKAGE}, got {package[1]}")
        if not self.apk_facts["debuggable"]:
            raise AssertionError("This UI/storage harness requires a debuggable APK for run-as SQLite/candidate reads")
        self.device_facts = {"serial": self.serial, "available": False, "physical": None}
        if self.device("get-state", timeout=15).strip() != b"device":
            raise AssertionError("The explicitly selected Android target is unavailable or unauthorized")
        self.device_facts["available"] = True
        properties = {}
        for key in ("ro.product.model", "ro.build.fingerprint", "ro.build.version.sdk",
                    "ro.product.cpu.abilist", "ro.product.cpu.abilist64", "ro.product.cpu.abi",
                    "ro.kernel.qemu", "ro.boot.qemu"):
            properties[key] = self.device("shell", "getprop", key, timeout=15).decode("utf-8", errors="replace").strip()
        qemu = [properties["ro.kernel.qemu"], properties["ro.boot.qemu"]]
        emulator_serial = self.serial.startswith("emulator-")
        physical = False if emulator_serial or "1" in qemu else True if all(flag in ("", "0") for flag in qemu) else None
        abis = list(dict.fromkeys(abi for key in ("ro.product.cpu.abilist", "ro.product.cpu.abilist64", "ro.product.cpu.abi")
                                  for abi in properties[key].split(",") if abi))
        api_text = properties["ro.build.version.sdk"]
        self.device_facts.update({"properties": properties, "model": properties["ro.product.model"],
                                  "fingerprint": properties["ro.build.fingerprint"],
                                  "api": int(api_text) if api_text.isdecimal() else None,
                                  "abis": abis, "physical": physical,
                                  "physical_detection": "qemu getprop flags and adb serial; not hardware attestation"})
        installed = self.device("shell", "pm", "path", PACKAGE, timeout=15, check=False).decode("utf-8", errors="replace").strip()
        self.device_facts["package_installed_before_run"] = installed.startswith("package:")
        self.device_facts["package_paths_before_run"] = installed.splitlines()
        if self.device_facts["api"] is None or self.device_facts["api"] < self.apk_facts["min_sdk"]:
            raise AssertionError(f"Selected device SDK must be >= selected APK minSdk {self.apk_facts['min_sdk']}")
        if not set(abis).intersection(self.apk_facts["abis"]):
            raise AssertionError("Selected APK has no native ABI supported by this device")
        if physical_arm64:
            if physical is not True:
                raise AssertionError("--physical-arm64 requires a non-emulator target with neither qemu flag enabled or unrecognized")
            if "arm64-v8a" not in abis or "arm64-v8a" not in self.apk_facts["abis"]:
                raise AssertionError("--physical-arm64 requires arm64-v8a in both device and selected APK")
        elif self.serial == DEVICE and self.device_facts["api"] != 35:
            raise AssertionError("The default emulator-5580 target must retain its API-35 baseline")

    def dump(self) -> ET.Element:
        last_error: Exception | None = None
        data = b""
        for attempt in range(15):
            dump_out = self.device("shell", "uiautomator", "dump", "--compressed", self.dump_path, check=False)
            if dump_out.strip() and b"ERROR:" not in dump_out:
                data = self.device("exec-out", "cat", self.dump_path, check=False)
                if data.lstrip().startswith(b"<"):
                    try:
                        self.tree = ET.fromstring(data)
                        break
                    except ET.ParseError as error:
                        last_error = error
                else:
                    last_error = ET.ParseError(
                        "uiautomator dump did not produce XML: "
                        + data.decode("utf-8", errors="replace").strip()[:200]
                    )
            else:
                last_error = RuntimeError(
                    "uiautomator dump failed transiently: "
                    + dump_out.decode("utf-8", errors="replace").strip()[:200]
                )
            if attempt < 14:
                time.sleep(1.0)
        else:
            raise last_error or RuntimeError("uiautomator dump failed after retries")
        self.xml_index += 1
        (self.output / f"ui-{self.xml_index:03d}.xml").write_bytes(data)
        bounds = [self.bounds(node) for node in self.tree.iter("node")]
        self.width = max((bound[2] for bound in bounds), default=self.width)
        self.height = max((bound[3] for bound in bounds), default=self.height)
        return self.tree

    @staticmethod
    def bounds(node: ET.Element) -> tuple[int, int, int, int]:
        values = re.findall(r"\d+", node.get("bounds", ""))
        return tuple(map(int, values)) if len(values) == 4 else (0, 0, 0, 0)

    def match(self, predicate) -> ET.Element | None:
        for node in self.tree.iter("node"):
            left, top, right, bottom = self.bounds(node)
            if right > left and bottom > top and predicate(node):
                return node
        return None

    def wait(self, predicate, timeout: int = 45) -> ET.Element:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            self.dump()
            node = self.match(predicate)
            if node is not None:
                return node
            time.sleep(0.2)
        raise AssertionError("UI condition timed out; inspect the final ui XML")

    def tap(self, node: ET.Element) -> None:
        left, top, right, bottom = self.bounds(node)
        self.device("shell", "input", "tap", str((left + right) // 2), str((top + bottom) // 2))

    def swipe(self, down: bool) -> None:
        start, end = (0.77, 0.30) if down else (0.30, 0.77)
        self.device("shell", "input", "swipe", str(self.width // 2), str(int(self.height * start)),
                    str(self.width // 2), str(int(self.height * end)), "280")

    def top(self) -> None:
        self.dump()
        for _ in range(5):
            self.swipe(False)
        self.dump()

    def locate(self, predicate, *, scroll: bool = True) -> ET.Element:
        self.dump()
        for attempt in range(13 if scroll else 1):
            node = self.match(predicate)
            if node is not None:
                return node
            if attempt < 12 and scroll:
                self.swipe(True)
                self.dump()
        raise AssertionError("UI element was not found; inspect the final ui XML")

    def click_text(self, text: str, *, scroll: bool = True) -> None:
        node = self.locate(lambda node: node.get("text") == text and node.get("enabled") == "true", scroll=scroll)
        self.tap(node)

    def hide_keyboard(self) -> None:
        state = self.device("shell", "dumpsys", "input_method").decode("utf-8", errors="replace")
        if re.search(r"(?:mInputShown|mIsInputViewShown|isInputViewShown)=true", state):
            self.device("shell", "input", "keyevent", "KEYCODE_BACK")

    def fill(self, previous: str, value: str) -> None:
        node = self.locate(lambda node: node.get("class") == "android.widget.EditText" and node.get("text") == previous)
        self.set_node_text(node, value)

    def set_node_text(self, node: ET.Element, value: str) -> None:
        if not re.fullmatch(r"[A-Za-z0-9_. -]+", value):
            raise ValueError("ADB text input fixtures must use the supported ASCII subset")
        predicate = lambda candidate: candidate.get("class") == "android.widget.EditText" and candidate.get("text") == value
        for attempt in range(3):
            self.tap(node)
            self.device("shell", "input", "keycombination", "113", "29")
            self.device("shell", "input", "keyevent", "KEYCODE_DEL")
            self.device("shell", "input", "text", value.replace(" ", "%s"))
            self.hide_keyboard()
            try:
                self.wait(predicate, timeout=10 if attempt < 2 else 30)
                return
            except AssertionError:
                if attempt == 2:
                    raise
                time.sleep(0.5)

    def ready(self) -> None:
        self.top()
        self.wait(lambda node: node.get("text") == "导出" and node.get("enabled") == "true")

    def start(self) -> None:
        self.device("shell", "am", "start", "-n", ACTIVITY)
        self.ready()

    def snapshot(self, label: str) -> dict:
        self.snapshot_index += 1
        path = self.output / f"state-{self.snapshot_index:02d}-{label}.sqlite3"
        path.write_bytes(self.device("exec-out", "run-as", PACKAGE, "cat", "files/inspection.sqlite3"))
        with sqlite3.connect(f"file:{path.as_posix()}?mode=ro", uri=True) as database:
            storage_version, revision, payload = database.execute(
                "SELECT storage_version, revision, payload FROM inspection_snapshot WHERE slot=1"
            ).fetchone()
            if database.execute("PRAGMA quick_check").fetchone()[0] != "ok":
                raise AssertionError("Copied SQLite snapshot failed quick_check")
        snapshot = json.loads(payload)
        (self.output / f"state-{self.snapshot_index:02d}-{label}.json").write_text(
            json.dumps({"storage_version": storage_version, "revision": revision, "snapshot": snapshot}, ensure_ascii=False, indent=2),
            encoding="utf-8",
        )
        return snapshot

    def caches(self) -> list[str]:
        data = self.device("exec-out", "run-as", PACKAGE, "ls", "-1", "files/pending-exports")
        return [line for line in data.decode("utf-8").splitlines() if line]

    def assert_candidate(self, expected: dict) -> str:
        candidates = self.caches()
        if len(candidates) != 1 or not re.fullmatch(r"[0-9a-f-]{36}\.json", candidates[0]):
            raise AssertionError(f"Expected exactly one bounded export candidate, got {candidates}")
        data = self.device("exec-out", "run-as", PACKAGE, "cat", "files/pending-exports/" + candidates[0])
        if not 0 < len(data) <= 16 * 1024 * 1024 or json.loads(data) != expected:
            raise AssertionError("Private export candidate differs from the committed snapshot")
        (self.output / ("candidate-" + candidates[0])).write_bytes(data)
        return candidates[0]

    def stage(self, name: str, **details) -> None:
        entry = {"stage": name, **details}
        self.stages.append(entry)
        self.dump()
        (self.output / f"stage-{len(self.stages):02d}-{name}.png").write_bytes(self.device("exec-out", "screencap", "-p"))
        print(json.dumps(entry, ensure_ascii=True), flush=True)

    def picker(self) -> None:
        self.wait(lambda node: node.get("package", "").endswith(".documentsui"))

    def begin_export(self, expected: dict) -> str:
        self.ready()
        self.click_text("导出", scroll=False)
        self.picker()
        return self.assert_candidate(expected)

    def save_picker(self, filename: str) -> None:
        self.dump()
        drawer = self.match(lambda node: node.get("content-desc") in {"Show roots", "显示根目录", "Open navigation drawer"})
        if drawer is not None:
            self.tap(drawer)
            downloads = self.wait(lambda node: node.get("text") in {"Downloads", "下载", "下载内容"})
            self.tap(downloads)
        editor = self.wait(lambda node: node.get("class") == "android.widget.EditText")
        self.set_node_text(editor, filename)
        save = self.wait(lambda node: node.get("text", "").upper() in {"SAVE", "保存"} and node.get("enabled") == "true")
        self.tap(save)
        self.wait(lambda node: node.get("package") == PACKAGE and node.get("text") in {"已导出", "记录已载入", "正在处理…"})
        self.ready()

    def check_export(self, filename: str, expected: dict) -> None:
        data = self.device("exec-out", "cat", "/sdcard/Download/" + filename)
        (self.output / filename).write_bytes(data)
        if json.loads(data) != expected:
            raise AssertionError("DocumentsUI output differs from the committed snapshot")
        if self.caches():
            raise AssertionError("Completed export retained a private candidate")

    def edit_record(self, title: str) -> None:
        for _ in range(4):
            heading = self.locate(lambda node: node.get("text", "").endswith("  " + title))
            nodes = list(self.tree.iter("node"))
            # Compressed UIAutomator XML can flatten each record's layout container.
            following = nodes[nodes.index(heading) + 1:]
            edit = next((node for node in following if node.get("text") == "编辑"), None)
            if edit is not None:
                left, top, right, bottom = self.bounds(edit)
                if right > left and bottom > top and (top + bottom) // 2 < self.height - 80:
                    self.tap(edit)
                    return
            self.swipe(True)
        raise AssertionError("The synthetic record's edit button did not become visible")

    def rotate(self, rotation: int) -> None:
        self.device("shell", "settings", "put", "system", "accelerometer_rotation", "0")
        self.device("shell", "settings", "put", "system", "user_rotation", str(rotation))
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            self.dump()
            if self.tree.get("rotation") == str(rotation):
                return
        raise AssertionError("Requested device rotation did not become visible")

    def kill_background_app(self) -> tuple[str, str]:
        before = self.device("shell", "pidof", PACKAGE).decode().strip()
        if not re.fullmatch(r"\d+", before):
            raise AssertionError("Expected one live application process before the kill test")
        self.device("shell", "am", "kill", PACKAGE)
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            current = self.device("shell", "pidof", PACKAGE, check=False).decode().strip()
            if not current:
                return before, "am kill"
            time.sleep(0.2)
        self.device("shell", "run-as", PACKAGE, "kill", "-9", before)
        self.wait(lambda node: node.get("package", "").endswith(".documentsui"))
        if self.device("shell", "pidof", PACKAGE, check=False).strip():
            raise AssertionError("Background application process remained alive")
        return before, "run-as kill -9"

    def run(self) -> None:
        self.device("shell", "input", "keyevent", "KEYCODE_WAKEUP")
        self.device("shell", "wm", "dismiss-keyguard")
        self.rotate(0)
        self.start()
        baseline = self.snapshot("baseline")
        title = self.marker + "_new"
        edited = self.marker + "_edited"
        category = self.marker + "_category"
        notes = self.marker + " notes"
        self.click_text("新增", scroll=False)
        self.fill("标题", title)
        self.fill("类别", category)
        self.fill("备注", notes)
        self.click_text("保存记录")
        self.ready()
        added = self.snapshot("added")
        record = next(record for record in added["records"] if record["title"] == title)
        if record != {"id": baseline["next_id"], "title": title, "category": category, "status": "open", "notes": notes}:
            raise AssertionError("Added UI record differs from the requested fields")
        if added["records"][:-1] != baseline["records"] or added["next_id"] != baseline["next_id"] + 1:
            raise AssertionError("Adding the synthetic record changed pre-existing records")
        self.stage("add", record_id=record["id"])

        self.edit_record(title)
        self.fill(title, edited)
        self.fill(notes, notes + " edited")
        spinner = self.locate(lambda node: node.get("class") == "android.widget.Spinner" and
                              any(child.get("text") == "待处理" for child in node.iter("node")))
        self.tap(spinner)
        self.click_text("已处理", scroll=False)
        self.click_text("保存记录")
        self.ready()
        expected = self.snapshot("edited")
        edited_record = next(record for record in expected["records"] if record["id"] == baseline["next_id"])
        if edited_record != {**record, "title": edited, "status": "resolved", "notes": notes + " edited"}:
            raise AssertionError("Edited UI record differs from the requested fields")
        if expected["records"][:-1] != baseline["records"] or expected["next_id"] != added["next_id"]:
            raise AssertionError("Editing the synthetic record changed pre-existing records")
        self.stage("edit")

        self.fill("标题包含", self.marker)
        self.fill("类别筛选，留空为全部", category)
        spinner = self.locate(lambda node: node.get("class") == "android.widget.Spinner" and
                              any(child.get("text") == "全部状态" for child in node.iter("node")))
        self.tap(spinner)
        self.click_text("已处理", scroll=False)
        self.click_text("筛选")
        self.wait(lambda node: node.get("text") == "显示1条记录")
        self.stage("filter-match")
        self.top()
        self.fill(self.marker, self.marker + "_missing")
        self.click_text("筛选")
        self.wait(lambda node: node.get("text") == "显示0条记录")
        self.stage("filter-empty")

        self.device("shell", "am", "force-stop", PACKAGE)
        self.start()
        self.locate(lambda node: node.get("text", "").endswith("  " + edited))
        if self.snapshot("restarted") != expected:
            raise AssertionError("Restart changed the committed synthetic records")
        self.stage("restart")

        candidate = self.begin_export(expected)
        self.rotate(1)
        if self.assert_candidate(expected) != candidate:
            raise AssertionError("Rotation replaced the pending export candidate")
        self.stage("picker-landscape")
        self.rotate(0)
        filename = self.marker + "-rotation.json"
        self.save_picker(filename)
        self.check_export(filename, expected)
        self.stage("export-rotation", filename=filename)

        self.begin_export(expected)
        old_pid, kill_method = self.kill_background_app()
        self.assert_candidate(expected)
        filename = self.marker + "-process.json"
        self.save_picker(filename)
        new_pid = self.device("shell", "pidof", PACKAGE).decode().strip()
        if not new_pid or new_pid == old_pid:
            raise AssertionError("Returning from DocumentsUI did not recreate the killed app process")
        self.check_export(filename, expected)
        self.stage("export-process-recreation", old_pid=old_pid, new_pid=new_pid, kill_method=kill_method)

        self.begin_export(expected)
        for _ in range(4):
            self.device("shell", "input", "keyevent", "KEYCODE_BACK")
            self.dump()
            if self.match(lambda node: node.get("package") == PACKAGE) is not None:
                break
        self.ready()
        if self.caches():
            raise AssertionError("Cancelled DocumentsUI export retained a private candidate")
        if self.snapshot("final") != expected:
            raise AssertionError("Export lifecycle checks modified committed business data")
        self.stage("export-cancel-cleanup")


def main() -> int:
    project = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(
        description="Inspection UI/SQLite/DocumentsUI smoke on one selected target; --preflight is read-only on the device.",
        epilog="A full run installs/updates the debug APK, adds one synthetic record, rotates the screen and recreates the app process. No app data is cleared.",
    )
    parser.add_argument("--output", type=Path, help="New evidence directory (existing paths are rejected)")
    parser.add_argument("--apk", type=Path, default=project / "platforms/inspection-android/app/build/outputs/apk/debug/app-debug.apk",
                        help="Debuggable inspection APK; its actual minSdk and ABIs are inspected")
    parser.add_argument("--device", default=DEVICE, help=f"Explicit adb serial (default: {DEVICE}, API 35)")
    parser.add_argument("--sdk-root", type=Path, default=default_sdk_root(project),
                        help="SDK root; defaults to QI_ANDROID_SDK_ROOT, the existing local SDK, then standard Android SDK environment variables")
    parser.add_argument("--adb", type=Path,
                        help="adb executable; no device discovery or emulator launch is performed")
    parser.add_argument("--aapt", type=Path,
                        help="Android build-tools aapt used to read the selected APK metadata")
    parser.add_argument("--physical-arm64", action="store_true",
                        help="Require a non-emulator target, qemu flags absent/0, and arm64-v8a support in device and APK")
    parser.add_argument("--preflight", action="store_true",
                        help="Only inspect APK/device facts; do not install, launch, rotate, stop processes or alter app data")
    parser.add_argument("--requirements-version", type=int, default=382,
                        help="Requirements identity for this run (default: 382)")
    arguments = parser.parse_args()
    output = arguments.output or project / "target/verification" / ("android-ui-smoke-" + uuid.uuid4().hex)
    output.mkdir(parents=True, exist_ok=False)
    smoke = AndroidSmoke(project, output, arguments.device, arguments.adb, arguments.sdk_root)
    started = datetime.now(timezone.utc).isoformat()
    rotation = None
    automatic = None
    preflight_passed = False
    ui_started = False
    success = False
    error = None
    cleanup_errors = []
    try:
        aapt = arguments.aapt or sdk_tool(arguments.sdk_root, "build-tools/35.0.0", "aapt")
        smoke.preflight(arguments.apk, aapt, arguments.physical_arm64)
        preflight_passed = True
        if not arguments.preflight:
            rotation = smoke.device("shell", "settings", "get", "system", "user_rotation").decode().strip()
            automatic = smoke.device("shell", "settings", "get", "system", "accelerometer_rotation").decode().strip()
            if rotation not in {"0", "1", "2", "3"} or automatic not in {"0", "1"}:
                raise AssertionError("Cannot safely restore the selected device's original rotation settings")
            smoke.device("install", "-r", str(arguments.apk), timeout=180)
            ui_started = True
            smoke.run()
            success = True
    except (Exception, KeyboardInterrupt) as failure:
        error = {"type": type(failure).__name__, "message": str(failure)}
    finally:
        if ui_started:
            for command in (("shell", "settings", "put", "system", "user_rotation", rotation),
                            ("shell", "settings", "put", "system", "accelerometer_rotation", automatic),
                            ("shell", "rm", "-f", smoke.dump_path)):
                try:
                    smoke.device(*command)
                except Exception as failure:
                    cleanup_errors.append({"command": list(command), "message": str(failure)})
        if cleanup_errors:
            success = False
        result = {
            "passed": success,
            "status": ("preflight_passed" if preflight_passed else "preflight_failed") if arguments.preflight else "passed" if success else "failed",
            "requirements_version": arguments.requirements_version,
            "started_utc": started,
            "completed_utc": datetime.now(timezone.utc).isoformat(),
            "mode": "preflight" if arguments.preflight else "ui_smoke",
            "preflight_passed": preflight_passed,
            "ui_status": "passed" if success else "failed" if ui_started else "not_run",
            "physical_arm64_required": arguments.physical_arm64,
            "device": smoke.serial,
            "device_facts": smoke.device_facts,
            "package": PACKAGE,
            "marker": smoke.marker,
            "apk_sha256": smoke.apk_facts.get("sha256"),
            "apk_facts": smoke.apk_facts,
            "rotation_before_run": {"user_rotation": rotation, "accelerometer_rotation": automatic},
            "error": error,
            "cleanup_errors": cleanup_errors,
            "stages": smoke.stages,
            "commands": smoke.commands,
        }
        (output / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
        print(str(output), flush=True)
    if error:
        print(f"{error['type']}: {error['message']}", file=sys.stderr)
    return 0 if success or arguments.preflight and preflight_passed else 1


if __name__ == "__main__":
    sys.exit(main())
