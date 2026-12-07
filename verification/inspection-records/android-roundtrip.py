"""Run actual Windows JNI -> Android JNI -> Windows JNI exchange with synthetic data."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import uuid


def main() -> None:
    if not __debug__:
        raise RuntimeError("Run verification with Python assertions enabled")
    project = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser()
    parser.add_argument("--device", default="emulator-5580")
    parser.add_argument("--java-home", type=Path, default=Path(r"C:\Program Files (x86)\Android\openjdk\jdk-17.0.14"))
    parser.add_argument("--output", type=Path)
    parser.add_argument("--windows-export", type=Path)
    arguments = parser.parse_args()
    output = arguments.output or project / "target/verification" / ("cross-platform-" + uuid.uuid4().hex)
    output.mkdir(parents=True, exist_ok=False)
    adb = project / "target/android-toolchain/sdk/platform-tools/adb.exe"
    native = project / "target/verification/inspection-p1-build/debug"
    classes = output / "java-classes"
    classes.mkdir()
    java_sources = project / "verification/inspection-records/jni"
    records: list[dict] = []

    def run(command: list[str | Path], *, stdin: bytes | None = None, timeout: int = 180) -> bytes:
        result = subprocess.run(
            [str(part) for part in command],
            input=stdin,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=timeout,
            check=False,
        )
        index = len(records) + 1
        (output / f"{index:02d}-stdout.bytes").write_bytes(result.stdout)
        (output / f"{index:02d}-stderr.bytes").write_bytes(result.stderr)
        records.append({"command": [str(part) for part in command], "exit_code": result.returncode})
        if result.returncode:
            raise RuntimeError(result.stderr.decode("utf-8", errors="replace") + result.stdout.decode("utf-8", errors="replace"))
        return result.stdout

    def device(*command: str, stdin: bytes | None = None, timeout: int = 180) -> bytes:
        return run([adb, "-s", arguments.device, *command], stdin=stdin, timeout=timeout)

    def java(class_name: str, *values: Path) -> bytes:
        return run([arguments.java_home / "bin/java.exe", "-Xcheck:jni", "-Djava.library.path=" + str(native), "-cp", classes, class_name, *values])

    try:
        sources = sorted(java_sources.rglob("*.java"))
        run([arguments.java_home / "bin/javac.exe", "-encoding", "UTF-8", "-d", classes, *sources])
        windows_envelope = output / "windows-export-envelope.json"
        java("NativeBridgeSmoke", output / "windows-origin", windows_envelope)
        initial = json.loads(windows_envelope.read_bytes())["snapshot"]
        if arguments.windows_export:
            initial = json.loads(arguments.windows_export.read_bytes())
        assert initial["records"][0]["title"] == "JNI中文😀"
        assert "\r\n" in initial["records"][0]["notes"]
        initial_bytes = json.dumps(initial, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        (output / "windows-export.json").write_bytes(initial_bytes)
        apk = project / "platforms/inspection-android/app/build/outputs/apk/debug/app-debug.apk"
        test_apk = project / "platforms/inspection-android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
        device("install", "-r", str(apk))
        device("install", "-r", str(test_apk))
        device("shell", "run-as", "dev.qi.inspection", "mkdir", "-p", "files")
        device("shell", "run-as dev.qi.inspection sh -c 'cat > files/cross-input.json'", stdin=initial_bytes)
        instrumented = device(
            "shell", "am", "instrument", "-w", "-e", "cross_device", "1",
            "dev.qi.inspection.test/dev.qi.inspection.test.BridgeInstrumentation", timeout=300,
        )
        if b"PASS Android JNI" not in instrumented:
            raise RuntimeError(instrumented.decode("utf-8", errors="replace"))
        returned_bytes = device("exec-out", "run-as", "dev.qi.inspection", "cat", "files/cross-output.json")
        returned_path = output / "android-export.json"
        returned_path.write_bytes(returned_bytes)
        returned = json.loads(returned_bytes)
        expected = json.loads(initial_bytes)
        expected["records"][0].update(title="安卓回传😀", status="resolved", notes=initial["records"][0]["notes"] + "\nAndroid")
        assert returned == expected, (returned, expected)
        committed_path = output / "windows-reimport-envelope.json"
        java("NativeBridgeImportSmoke", output / "windows-return", returned_path, committed_path)
        committed = json.loads(committed_path.read_bytes())
        assert committed["outcome"] == "committed"
        assert committed["snapshot"] == {key: value for key, value in expected.items() if key != "format_version"}
        result = {
            "ok": True,
            "device": arguments.device,
            "android_abi": device("shell", "getprop", "ro.product.cpu.abi").decode().strip(),
            "android_api": device("shell", "getprop", "ro.build.version.sdk").decode().strip(),
            "business_source_sha256": hashlib.sha256((project / "apps/inspection-records/src/main.qi").read_bytes()).hexdigest(),
            "windows_gui_export": str(arguments.windows_export) if arguments.windows_export else None,
            "exchanged_snapshot": expected,
            "commands": records,
        }
        (output / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
        print("PASS Windows JNI -> Android JNI edit/export -> Windows JNI import")
        print(output)
    except BaseException:
        (output / "commands.json").write_text(json.dumps(records, ensure_ascii=False, indent=2), encoding="utf-8")
        raise


if __name__ == "__main__":
    main()
