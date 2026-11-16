"""Build both Android ABIs and execute all 16 UI stages on an owned API35 AVD."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import tomllib
import uuid
import zipfile


ROOT = Path(__file__).resolve().parents[1]
SHARED = ROOT.parent / "lianyi编程语言"
IMAGE = "system-images;android-35;google_apis;x86_64"
NDK_VERSION = "27.3.13750724"
STAGES = ["add", "edit", "filter-match", "filter-empty", "restart", "picker-landscape",
          "export-rotation", "export-process-recreation", "export-cancel-cleanup", "delete-cancel-dialog",
          "delete-cancel-keeps-record", "delete-storage-failure-feedback", "delete-confirmed",
          "delete-reopen-consistent", "delete-export-consistent", "delete-next-id-preserved"]


def identity(path: Path) -> dict:
    path = path.resolve()
    data = path.read_bytes()
    return {"path": str(path), "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def inventory() -> list[dict]:
    manifests = set()

    def collect(manifest):
        manifest = manifest.resolve()
        if manifest in manifests:
            return
        manifests.add(manifest)
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        for section in [data, *data.get("target", {}).values()]:
            for group in ("dependencies", "build-dependencies"):
                for dependency in section.get(group, {}).values():
                    if isinstance(dependency, dict) and "path" in dependency:
                        collect(manifest.parent / dependency["path"] / "Cargo.toml")

    collect(ROOT / "crates/qi_inspection_android/Cargo.toml")
    paths = {ROOT / "Cargo.toml", ROOT / "Cargo.lock", ROOT / "apps/inspection-records/src/main.qi", *manifests}
    for manifest in manifests:
        paths.update(path for path in (manifest.parent / "src").rglob("*") if path.is_file())
        if (manifest.parent / "build.rs").exists():
            paths.add(manifest.parent / "build.rs")
    android = ROOT / "platforms/inspection-android"
    paths.update(android / name for name in ("settings.gradle.kts", "build.gradle.kts", "gradle.properties",
                                             "app/build.gradle.kts", "gradlew", "gradlew.bat"))
    paths.update(path for path in (android / "app/src").rglob("*") if path.is_file() and "jniLibs" not in path.parts)
    paths.update(path for path in (android / "gradle").rglob("*") if path.is_file())
    paths.update(ROOT / name for name in ("scripts/ci-android.py", ".github/workflows/qi-android-ui.yml",
                                          "verification/inspection-records/android-ui-smoke.py",
                                          "verification/inspection-records/android-delete-ui-smoke.py"))
    paths.update(ROOT / name for name in (".cargo/config", ".cargo/config.toml") if (ROOT / name).exists())
    entries = []
    for path in sorted(paths):
        path = path.resolve()
        group, base = ("qi", ROOT) if path.is_relative_to(ROOT) else ("shared", SHARED)
        entry = identity(path)
        entries.append({"group": group, "relative_path": path.relative_to(base).as_posix(), **entry})
    return entries


def source_digest(entries):
    canonical = [{key: item[key] for key in ("group", "relative_path", "bytes", "sha256")} for item in entries]
    canonical.sort(key=lambda item: (item["group"], item["relative_path"]))
    return hashlib.sha256(json.dumps(canonical, sort_keys=True, ensure_ascii=False).encode()).hexdigest()


def elf_alignments(data):
    if data[:6] != b"\x7fELF\x02\x01":
        raise AssertionError("Expected a little-endian ELF64 native library")
    offset = struct.unpack_from("<Q", data, 32)[0]
    size, count = struct.unpack_from("<HH", data, 54)
    alignments = [struct.unpack_from("<Q", data, offset + index * size + 48)[0]
                  for index in range(count) if struct.unpack_from("<I", data, offset + index * size)[0] == 1]
    if not alignments or any(alignment < 16384 for alignment in alignments):
        raise AssertionError("Native PT_LOAD alignment must support 16KB")
    return alignments


class AndroidCI:
    def __init__(self, args):
        self.args = args
        self.output = args.output.resolve()
        self.sdk = args.sdk_root.resolve()
        self.ndk = (args.ndk or self.sdk / "ndk" / NDK_VERSION).resolve()
        self.env = os.environ.copy()
        java = args.java_home or self.env.get("JAVA_HOME_17_X64") or self.env.get("JAVA_HOME")
        if java:
            self.env["JAVA_HOME"] = str(java)
        self.env.update({"ANDROID_HOME": str(self.sdk), "ANDROID_SDK_ROOT": str(self.sdk),
                         "CARGO_TARGET_DIR": str(self.output.parent / "native-build"),
                         "GRADLE_USER_HOME": str(ROOT / "target/gradle-home")})
        self.exe = ".exe" if os.name == "nt" else ""
        self.adb = self.sdk / "platform-tools" / ("adb" + self.exe)
        self.processes = []
        self.emulator = None
        self.avd_name = "qi_ci_" + uuid.uuid4().hex[:12]
        self.emulator_stdout = self.emulator_stderr = None

    def run(self, command, name, *, cwd=ROOT, env=None, timeout=1200, check=True, input=None):
        command = [str(argument) for argument in command]
        started = time.monotonic()
        try:
            completed = subprocess.run(command, cwd=cwd, env=env or self.env, input=input,
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
            stdout, stderr = completed.stdout, completed.stderr
            code = completed.returncode
        except (OSError, subprocess.TimeoutExpired) as failure:
            stdout = getattr(failure, "stdout", None) or b""
            stderr = getattr(failure, "stderr", None) or str(failure).encode()
            code = None
        stdout_path, stderr_path = self.output / (name + ".stdout.log"), self.output / (name + ".stderr.log")
        stdout_path.write_bytes(stdout)
        stderr_path.write_bytes(stderr)
        self.processes.append({"arguments": command, "cwd": str(cwd), "exit_code": code,
                               "elapsed_seconds": round(time.monotonic() - started, 3),
                               "stdout": str(stdout_path), "stderr": str(stderr_path)})
        print(json.dumps({"process": name, "exit_code": code, "elapsed_seconds": self.processes[-1]["elapsed_seconds"]}), flush=True)
        if check and code != 0:
            raise RuntimeError("Command failed, inspect " + str(stderr_path))
        return stdout

    def device(self, *args, name, check=True, timeout=45):
        return self.run([self.adb, "-s", self.args.device, *args], name, check=check, timeout=timeout)

    def build(self, receipt):
        sources = inventory()
        receipt.update({"sources": sources, "source_digest": source_digest(sources)})
        host = "windows-x86_64" if os.name == "nt" else "linux-x86_64"
        compiler = self.ndk / "toolchains/llvm/prebuilt" / host / "bin"
        self.run(["cargo", "--version"], "cargo-version")
        self.run(["rustc", "--version"], "rustc-version")
        java = Path(self.env["JAVA_HOME"]) / "bin" / ("java" + self.exe)
        self.run([java, "-version"], "java-version")
        self.run([compiler / ("clang" + self.exe), "--version"], "clang-version")
        libraries = []
        for abi, target, clang_target in (("arm64-v8a", "aarch64-linux-android", "aarch64-linux-android26"),
                                          ("x86_64", "x86_64-linux-android", "x86_64-linux-android26")):
            env = self.env.copy()
            key, cc_key = target.upper().replace("-", "_"), target.replace("-", "_")
            env.update({"CARGO_TARGET_" + key + "_LINKER": str(compiler / ("clang" + self.exe)),
                        "CARGO_TARGET_" + key + "_RUSTFLAGS": "-C link-arg=--target=" + clang_target + " -C link-arg=-Wl,-z,max-page-size=16384",
                        "CC_" + cc_key: str(compiler / ("clang" + self.exe)), "CFLAGS_" + cc_key: "--target=" + clang_target,
                        "AR_" + cc_key: str(compiler / ("llvm-ar" + self.exe))})
            self.run(["cargo", "build", "-p", "qi_inspection_android", "--target", target, "--release", "--locked"],
                     "native-" + abi, env=env)
            if inventory() != sources:
                raise AssertionError("Build inputs changed during native compilation")
            original = Path(env["CARGO_TARGET_DIR"]) / target / "release/libqi_inspection_android.so"
            destination = self.output / "native" / abi / original.name
            destination.parent.mkdir(parents=True)
            shutil.copy2(original, destination)
            data = destination.read_bytes()
            machine = struct.unpack_from("<H", data, 18)[0]
            if machine != {"arm64-v8a": 183, "x86_64": 62}[abi]:
                raise AssertionError("Native ELF machine differs from the selected ABI")
            libraries.append({"abi": abi, **identity(destination), "elf_machine": machine,
                              "pt_load_alignments": elf_alignments(data)})
        receipt["libraries"] = libraries
        staged = self.output / "android-project"
        android = ROOT / "platforms/inspection-android"
        staged_files = []
        for entry in sources:
            path = Path(entry["path"])
            if not path.is_relative_to(android):
                continue
            destination = staged / path.relative_to(android)
            destination.parent.mkdir(parents=True, exist_ok=True)
            data = path.read_bytes()
            if path.name == "gradlew" and os.name != "nt":
                data = data.replace(b"\r\n", b"\n")
            destination.write_bytes(data)
            staged_files.append({"source": entry, "staged": identity(destination)})
        sdk_value = str(self.sdk).replace("\\", "\\\\").replace(":", "\\:")
        (staged / "local.properties").write_text("sdk.dir=" + sdk_value + "\n", encoding="utf-8")
        for library in libraries:
            destination = staged / "app/src/main/jniLibs" / library["abi"] / "libqi_inspection_android.so"
            destination.parent.mkdir(parents=True)
            shutil.copy2(library["path"], destination)
        wrapper = [str(staged / "gradlew.bat")] if os.name == "nt" else ["sh", str(staged / "gradlew")]
        self.run([*wrapper, "-p", staged, "--no-daemon", ":app:assembleDebug"], "gradle-assemble")
        built_apk = staged / "app/build/outputs/apk/debug/app-debug.apk"
        aapt = self.sdk / "build-tools/35.0.0" / ("aapt" + self.exe)
        badging = self.run([aapt, "dump", "badging", built_apk.name], "aapt", cwd=built_apk.parent).decode("utf-8")
        if "package: name='dev.qi.inspection'" not in badging or "application-debuggable" not in badging.splitlines():
            raise AssertionError("APK package/debuggable metadata differs from the UI harness contract")
        version = re.search(r"versionCode='(\d+)' versionName='([^']+)'", badging)
        if not version:
            raise AssertionError("APK version metadata is missing")
        self.run([self.sdk / "build-tools/35.0.0" / ("zipalign" + self.exe), "-c", "-P", "16", "-v", "4", built_apk.name],
                 "zipalign-16k", cwd=built_apk.parent)
        signer = self.sdk / "build-tools/35.0.0" / ("apksigner.bat" if os.name == "nt" else "apksigner")
        self.run([signer, "verify", "--verbose", "--print-certs", built_apk.name], "apksigner", cwd=built_apk.parent)
        with zipfile.ZipFile(built_apk) as archive:
            for library in libraries:
                data = archive.read("lib/" + library["abi"] + "/libqi_inspection_android.so")
                if hashlib.sha256(data).hexdigest() != library["sha256"]:
                    raise AssertionError("Packaged native library differs from its source-bound build")
                elf_alignments(data)
        apk = self.output / ("qi-inspection-android-ci-" + str(self.args.requirements_version) + ".apk")
        shutil.copy2(built_apk, apk)
        if inventory() != sources:
            raise AssertionError("Build inputs changed during Gradle assembly")
        receipt.update({"apk": identity(apk), "staged_sources": staged_files,
                        "version_code": int(version[1]), "version_name": version[2],
                        "apk_signature_verified": True, "apk_zipalign_16k_verified": True,
                        "signing": "Android debug signing for automated emulator acceptance"})
        build_path = self.output / "build-result.json"
        build_path.write_text(json.dumps({**receipt, "status": "passed"}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        return apk, build_path

    def start_emulator(self, receipt):
        emulator_path = self.sdk / "emulator" / ("emulator" + self.exe)
        self.run([emulator_path, "-version"], "emulator-version", timeout=60)
        self.run([emulator_path, "-accel-check"], "emulator-acceleration", timeout=60)
        self.device("get-state", name="selected-target-before-start", check=False)
        if self.processes[-1]["exit_code"] == 0:
            raise RuntimeError("The selected serial already exists; CI only operates on its own fresh AVD")
        avd_directory = Path(tempfile.mkdtemp(prefix="qi-ci-avd-", dir=ROOT / "target"))
        self.env["ANDROID_AVD_HOME"] = str(avd_directory / "avd")
        self.env["ANDROID_USER_HOME"] = str(avd_directory / "user")
        Path(self.env["ANDROID_AVD_HOME"]).mkdir()
        Path(self.env["ANDROID_USER_HOME"]).mkdir()
        manager = self.sdk / "cmdline-tools/latest/bin" / ("avdmanager.bat" if os.name == "nt" else "avdmanager")
        self.run([manager, "create", "avd", "--name", self.avd_name, "--package", IMAGE, "--device", "pixel_6"],
                 "create-avd", input=b"no\n")
        configuration = Path(self.env["ANDROID_AVD_HOME"]) / (self.avd_name + ".avd/config.ini")
        with configuration.open("a", encoding="utf-8") as stream:
            stream.write("\nhw.keyboard=no\nshowDeviceFrame=no\n")
        command = [str(emulator_path), "-avd", self.avd_name, "-port", self.args.device.split("-")[1],
                   "-no-window", "-no-audio", "-no-snapshot", "-no-boot-anim", "-gpu", "swiftshader",
                   "-accel", "on", "-memory", "2048", "-cores", "2", "-camera-front", "none", "-camera-back", "none"]
        self.emulator_stdout = (self.output / "emulator.stdout.log").open("wb")
        self.emulator_stderr = (self.output / "emulator.stderr.log").open("wb")
        self.emulator = subprocess.Popen(command, env=self.env, stdout=self.emulator_stdout, stderr=self.emulator_stderr)
        receipt["emulator_launch"] = {"arguments": command, "pid": self.emulator.pid, "avd": self.avd_name,
                                      "configuration": identity(configuration), "image": IMAGE}
        deadline = time.monotonic() + 240
        attempt = 0
        while time.monotonic() < deadline:
            if self.emulator.poll() is not None:
                raise RuntimeError("Owned Android emulator exited before boot completion")
            attempt += 1
            state = self.device("shell", "getprop", "sys.boot_completed", name=f"boot-{attempt:03d}", check=False, timeout=15)
            if state.strip() == b"1":
                break
            time.sleep(2)
        else:
            raise TimeoutError("Owned Android emulator did not boot within 240 seconds")
        for index, setting in enumerate(("window_animation_scale", "transition_animation_scale", "animator_duration_scale")):
            self.device("shell", "settings", "put", "global", setting, "0", name="animation-" + str(index))
        receipt["sdk_packages"] = [identity(path) for path in
            (self.sdk / "platform-tools/source.properties", self.sdk / "emulator/source.properties",
             self.sdk / "build-tools/35.0.0/source.properties", self.ndk / "source.properties",
             self.sdk / "system-images/android-35/google_apis/x86_64/source.properties")]

    def run_ui(self, apk, build_path, receipt):
        ui_output = self.output / "ui"
        self.run([sys.executable, ROOT / "verification/inspection-records/android-delete-ui-smoke.py",
                  "--output", ui_output, "--apk", apk, "--build-receipt", build_path,
                  "--requirements-version", self.args.requirements_version, "--device", self.args.device,
                  "--sdk-root", self.sdk], "ui-16-stages", timeout=1500)
        ui_path = ui_output / "result.json"
        ui = json.loads(ui_path.read_text(encoding="utf-8"))
        if ui["status"] != "passed" or [stage["stage"] for stage in ui["stages"]] != STAGES:
            raise AssertionError("The expected 16 Android UI stages did not pass")
        if ui["device_facts"]["avd_name"] != self.avd_name:
            raise AssertionError("UI evidence belongs to a different AVD than the one launched by this job")
        if ui["apk_facts"]["installed_sha256"] != receipt["apk"]["sha256"] or not ui["runtime_native_library"]["pt_load_mappings"]:
            raise AssertionError("Actual installed APK/native mappings are not bound to this build")
        receipt.update({"ui_receipt": identity(ui_path), "stage_count": len(ui["stages"]),
                        "device_facts": ui["device_facts"], "cleanup_facts": ui["cleanup_facts"],
                        "runtime_native_library": ui["runtime_native_library"]})

    def cleanup(self):
        errors = []
        if self.emulator is not None:
            try:
                if self.emulator.poll() is None:
                    self.device("logcat", "-d", name="logcat-final", check=False)
                    self.device("shell", "dumpsys", "window", name="window-final", check=False)
                    self.device("exec-out", "screencap", "-p", name="screen-final", check=False)
                    screenshot = (self.output / "screen-final.stdout.log").read_bytes()
                    if screenshot.startswith(b"\x89PNG\r\n\x1a\n"):
                        (self.output / "screen-final.png").write_bytes(screenshot)
                    self.device("emu", "kill", name="stop-owned-emulator", check=False)
                    self.emulator.wait(timeout=30)
            except Exception as failure:
                errors.append(str(failure))
                if self.emulator.poll() is None:
                    try:
                        self.emulator.terminate()
                        self.emulator.wait(timeout=30)
                    except Exception as termination_failure:
                        errors.append(str(termination_failure))
            finally:
                self.emulator_stdout.close()
                self.emulator_stderr.close()
        elif self.emulator_stdout is not None:
            self.emulator_stdout.close()
            self.emulator_stderr.close()
        return errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--requirements-version", required=True, type=int)
    parser.add_argument("--sdk-root", type=Path, default=os.environ.get("ANDROID_SDK_ROOT") or os.environ.get("ANDROID_HOME"))
    parser.add_argument("--ndk", type=Path)
    parser.add_argument("--java-home", type=Path)
    parser.add_argument("--device", default="emulator-5580")
    args = parser.parse_args()
    if args.sdk_root is None or not re.fullmatch(r"emulator-\d+", args.device):
        parser.error("An Android SDK root and explicit emulator serial are required")
    args.output.mkdir(parents=True, exist_ok=False)
    ci = AndroidCI(args)
    receipt = {"requirements_version": args.requirements_version, "platform": "Android", "status": "failed",
               "started_utc": datetime.now(timezone.utc).isoformat(), "host": platform.platform(),
               "github": {key: os.environ.get(key) for key in ("GITHUB_ACTIONS", "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_SHA", "GITHUB_EVENT_NAME")},
               "helper": identity(Path(__file__)), "processes": ci.processes,
               "physical_arm64_validation": "not_run", "actual_16k_device": "not_run"}
    error = None
    try:
        receipt["checkout_commit"] = ci.run(["git", "rev-parse", "HEAD"], "checkout-commit").decode().strip()
        apk, build_path = ci.build(receipt)
        ci.start_emulator(receipt)
        ci.run_ui(apk, build_path, receipt)
        if inventory() != receipt["sources"]:
            raise AssertionError("Source inputs changed during emulator acceptance")
    except Exception as failure:
        error = {"type": type(failure).__name__, "message": str(failure)}
    finally:
        cleanup_errors = ci.cleanup()
        receipt.update({"status": "passed" if error is None and not cleanup_errors else "failed", "error": error,
                        "cleanup_errors": cleanup_errors, "completed_utc": datetime.now(timezone.utc).isoformat()})
        (ci.output / "result.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(json.dumps({"status": receipt["status"], "stage_count": receipt.get("stage_count"), "error": error}), flush=True)
    return 0 if receipt["status"] == "passed" else 1


if __name__ == "__main__":
    sys.exit(main())
