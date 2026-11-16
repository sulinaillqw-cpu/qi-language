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
USERDATA_BYTES = 6 * 1024 ** 3
PROTECTED_SDK_PACKAGES = {"ndk;" + NDK_VERSION, "platforms;android-35", "build-tools;35.0.0",
                          "emulator", "platform-tools", IMAGE}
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


def userdata_size(configuration: Path) -> int:
    values = [line.partition("=")[2].strip() for line in configuration.read_text(encoding="utf-8").splitlines()
              if line.partition("=")[0].strip() == "disk.dataPartition.size"]
    if values != [str(USERDATA_BYTES)]:
        raise AssertionError("The owned AVD must have one explicit 6GiB userdata size entry")
    return USERDATA_BYTES


def configure_avd(configuration: Path) -> int:
    settings = {"hw.keyboard": "no", "showDeviceFrame": "no", "disk.dataPartition.size": str(USERDATA_BYTES)}
    lines = [line for line in configuration.read_text(encoding="utf-8").splitlines()
             if line.partition("=")[0].strip() not in settings]
    lines.extend(key + "=" + value for key, value in settings.items())
    configuration.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return userdata_size(configuration)


def hosted_sdk_cleanup_allowed(env):
    return (os.name == "posix" and env.get("GITHUB_ACTIONS") == "true"
            and env.get("RUNNER_ENVIRONMENT") == "github-hosted" and env.get("RUNNER_OS") == "Linux")


def sdk_cleanup_path(sdk: Path, selected_ndk: Path, package: str) -> Path:
    if package in PROTECTED_SDK_PACKAGES or not re.fullmatch(
            r"(?:ndk;\d+\.\d+\.\d+|platforms;android-\d+|build-tools;\d+\.\d+\.\d+)", package):
        raise AssertionError("SDK cleanup must select an explicit unused NDK, platform or build-tools package")
    category, version = package.split(";")
    base, path = sdk / category, sdk / category / version
    if (base.is_symlink() or path.is_symlink() or base.resolve() != sdk.resolve() / category
            or path.resolve().parent != base.resolve() or not path.is_dir() or path.resolve() == selected_ndk.resolve()):
        raise AssertionError("SDK cleanup path is outside the permitted unselected component directory")
    properties = dict(line.split("=", 1) for line in (path / "source.properties").read_text(encoding="utf-8").splitlines()
                      if "=" in line and not line.lstrip().startswith("#"))
    properties = {key.strip(): value.strip() for key, value in properties.items()}
    expected = version.removeprefix("android-") if category == "platforms" else version
    actual = properties.get("AndroidVersion.ApiLevel") if category == "platforms" else properties.get("Pkg.Revision")
    if actual != expected:
        raise AssertionError("SDK component metadata differs from its explicit package identifier")
    return path.resolve()


class AndroidCI:
    def __init__(self, args):
        self.args = args
        self.output = args.output.resolve()
        self.sdk = args.sdk_root.resolve()
        self.ndk = (args.ndk or self.sdk / "ndk" / NDK_VERSION).resolve()
        self.workspace = Path(tempfile.mkdtemp(prefix="qi-ci-build-", dir=ROOT / "target"))
        self.env = os.environ.copy()
        java = args.java_home or self.env.get("JAVA_HOME_17_X64") or self.env.get("JAVA_HOME")
        if java:
            self.env["JAVA_HOME"] = str(java)
        self.env.update({"ANDROID_HOME": str(self.sdk), "ANDROID_SDK_ROOT": str(self.sdk),
                         "CARGO_TARGET_DIR": str(self.workspace / "native-build"),
                         "GRADLE_USER_HOME": str(self.workspace / "gradle-home")})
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
        staged = self.workspace / "android-project"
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

    def release_build_space(self, receipt):
        workspace = self.workspace.resolve()
        if (workspace.parent != (ROOT / "target").resolve() or not workspace.name.startswith("qi-ci-build-")
                or self.workspace.is_symlink()):
            raise AssertionError("Build cleanup must stay inside this invocation's owned temporary workspace")
        archived = [receipt["apk"], *receipt["libraries"]]
        for item in archived:
            path = Path(item["path"]).resolve()
            actual = identity(path)
            if not path.is_relative_to(self.output) or any(actual[key] != item[key] for key in ("path", "bytes", "sha256")):
                raise AssertionError("Verified APK/native evidence must be archived before build cleanup")
        if not (self.output / "build-result.json").is_file():
            raise AssertionError("Build receipt must be archived before build cleanup")
        directories = []
        for name in ("native-build", "gradle-home", "android-project"):
            directory = workspace / name
            files = [path for path in directory.rglob("*") if path.is_file()]
            directories.append({"path": str(directory), "file_count": len(files),
                                "logical_bytes": sum(path.stat().st_size for path in files)})
        storage = {"owned_workspace": str(workspace), "directories": directories,
                   "free_before_bytes": shutil.disk_usage(workspace).free,
                   "archived_artifacts": archived, "build_receipt": identity(self.output / "build-result.json")}
        receipt["build_space_recovery"] = storage
        shutil.rmtree(workspace)
        storage.update({"removed": not workspace.exists(), "free_after_bytes": shutil.disk_usage(ROOT / "target").free})
        (self.output / "build-space-recovery.json").write_text(json.dumps(storage, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    def recover_sdk_space(self, required_free, receipt):
        target = ROOT / "target"
        storage = {"status": "skipped", "required_free_bytes": required_free,
                   "free_before_bytes": shutil.disk_usage(target).free, "protected_packages": sorted(PROTECTED_SDK_PACKAGES),
                   "selected_ndk": str(self.ndk), "environment": {key: self.env.get(key) for key in
                       ("GITHUB_ACTIONS", "RUNNER_ENVIRONMENT", "RUNNER_OS")}, "inventory": [], "operations": []}
        receipt["sdk_space_recovery"] = storage
        evidence = self.output / "sdk-space-recovery.json"

        def save():
            storage["free_after_bytes"] = shutil.disk_usage(target).free
            evidence.write_text(json.dumps(storage, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

        if not hosted_sdk_cleanup_allowed(self.env) or self.sdk.stat().st_dev != target.stat().st_dev:
            storage["reason"] = "SDK recovery requires this GitHub-hosted Linux job and the same filesystem"
            save()
            return
        manager = self.sdk / "cmdline-tools/latest/bin/sdkmanager"
        raw = self.run([manager, "--list_installed"], "sdk-space-inventory", timeout=180)
        installed = {line.split("|", 1)[0].strip() for line in raw.decode("utf-8").splitlines() if "|" in line}
        protected_paths = [self.ndk / "source.properties", self.sdk / "ndk" / NDK_VERSION / "source.properties",
                           self.sdk / "platforms/android-35/source.properties", self.sdk / "build-tools/35.0.0/source.properties",
                           self.sdk / "emulator/source.properties", self.sdk / "platform-tools/source.properties",
                           self.sdk / "system-images/android-35/google_apis/x86_64/source.properties"]
        storage["protected_before"] = [identity(path) for path in sorted(set(protected_paths))]
        for category in ("ndk", "platforms", "build-tools"):
            base = self.sdk / category
            if not base.is_dir():
                continue
            for path in sorted(base.iterdir()):
                if not path.is_dir() or path.is_symlink() or not (path / "source.properties").is_file():
                    continue
                package = category + ";" + path.name
                props = (path / "source.properties").read_text(encoding="utf-8")
                revision = re.search(r"^Pkg.Revision\s*=\s*(.+)$", props, re.MULTILINE)
                api_level = re.search(r"^AndroidVersion.ApiLevel\s*=\s*(.+)$", props, re.MULTILINE)
                files = [file for file in path.rglob("*") if file.is_file()]
                row = {"package": package, "path": str(path.resolve()), "properties": identity(path / "source.properties"),
                       "pkg_revision": revision[1].strip() if revision else None,
                       "android_api_level": api_level[1].strip() if api_level else None, "file_count": len(files),
                       "logical_bytes": sum(file.stat().st_size for file in files), "installed": package in installed}
                try:
                    sdk_cleanup_path(self.sdk, self.ndk, package)
                    row["eligible"] = row["installed"]
                except (AssertionError, OSError):
                    row["eligible"] = False
                storage["inventory"].append(row)
        storage["status"] = "inventoried"
        save()
        priority = {"ndk": 0, "platforms": 1, "build-tools": 2}
        candidates = sorted((row for row in storage["inventory"] if row["eligible"]),
                            key=lambda row: (priority[row["package"].split(";")[0]], -row["logical_bytes"]))
        for index, row in enumerate(candidates[:3], 1):
            if shutil.disk_usage(target).free >= required_free:
                break
            path = sdk_cleanup_path(self.sdk, self.ndk, row["package"])
            if identity(path / "source.properties") != row["properties"]:
                raise AssertionError("SDK component identity changed after the archived inventory")
            operation = {"package": row["package"], "path": str(path), "free_before_bytes": shutil.disk_usage(target).free}
            storage["operations"].append(operation)
            save()
            self.run([manager, "--uninstall", row["package"]], f"sdk-space-uninstall-{index:02d}", timeout=600, check=False)
            operation.update({"exit_code": self.processes[-1]["exit_code"], "stdout": self.processes[-1]["stdout"],
                              "stderr": self.processes[-1]["stderr"], "free_after_bytes": shutil.disk_usage(target).free,
                              "component_directory_removed": not path.exists()})
            self.run([manager, "--list_installed"], f"sdk-space-after-{index:02d}", timeout=180)
            current_protected = [identity(path) for path in sorted(set(protected_paths))]
            if current_protected != storage["protected_before"]:
                raise AssertionError("A protected SDK component changed during space recovery")
            storage["protected_after"] = current_protected
            save()
        storage["status"] = "sufficient" if shutil.disk_usage(target).free >= required_free else "insufficient"
        storage["protected_after"] = [identity(path) for path in sorted(set(protected_paths))]
        if storage["protected_after"] != storage["protected_before"]:
            raise AssertionError("A protected SDK component changed during space recovery")
        save()

    def start_emulator(self, receipt):
        self.release_build_space(receipt)
        emulator_path = self.sdk / "emulator" / ("emulator" + self.exe)
        self.run([emulator_path, "-version"], "emulator-version", timeout=60)
        self.run([emulator_path, "-accel-check"], "emulator-acceleration", timeout=60)
        self.device("get-state", name="selected-target-before-start", check=False)
        if self.processes[-1]["exit_code"] == 0:
            raise RuntimeError("The selected serial already exists; CI only operates on its own fresh AVD")
        required_free = (USERDATA_BYTES * 6 + 4) // 5
        candidates = []
        project_device = (ROOT / "target").stat().st_dev
        for directory in (ROOT / "target", Path("/mnt")):
            if not directory.is_dir() or (directory == Path("/mnt") and os.name == "nt"):
                continue
            device = directory.stat().st_dev
            writable = os.access(directory, os.W_OK | os.X_OK)
            disk = shutil.disk_usage(directory)
            eligible = writable and (directory == ROOT / "target" or device != project_device)
            candidates.append({"path": str(directory.resolve()), "device": device, "writable": writable,
                               "distinct_mount": device != project_device, "free_bytes": disk.free,
                               "total_bytes": disk.total, "eligible": eligible})
        storage = {"userdata_size_bytes": USERDATA_BYTES, "sdk_safety_factor": 1.2,
                   "extra_margin_bytes": 0, "required_free_bytes": required_free, "candidates": candidates}
        receipt["avd_storage"] = storage
        available = [row for row in candidates if row["eligible"] and row["free_bytes"] >= required_free]
        if not available:
            storage["candidates_before_sdk_recovery"] = [dict(row) for row in candidates]
            self.recover_sdk_space(required_free, receipt)
            for row in candidates:
                row["free_bytes"] = shutil.disk_usage(row["path"]).free
            available = [row for row in candidates if row["eligible"] and row["free_bytes"] >= required_free]
        if not available:
            (self.output / "avd-storage.json").write_text(json.dumps(storage, indent=2) + "\n", encoding="utf-8")
            raise RuntimeError("Insufficient measured space for emulator userdata after releasing owned build intermediates")
        selected = available[0]
        avd_directory = Path(tempfile.mkdtemp(prefix="qi-ci-avd-", dir=selected["path"]))
        storage.update({"selected_parent": selected["path"], "avd_directory": str(avd_directory)})
        self.env["ANDROID_AVD_HOME"] = str(avd_directory / "avd")
        self.env["ANDROID_USER_HOME"] = str(avd_directory / "user")
        Path(self.env["ANDROID_AVD_HOME"]).mkdir()
        Path(self.env["ANDROID_USER_HOME"]).mkdir()
        manager = self.sdk / "cmdline-tools/latest/bin" / ("avdmanager.bat" if os.name == "nt" else "avdmanager")
        self.run([manager, "create", "avd", "--name", self.avd_name, "--package", IMAGE, "--device", "pixel_6"],
                 "create-avd", input=b"no\n")
        configuration = Path(self.env["ANDROID_AVD_HOME"]) / (self.avd_name + ".avd/config.ini")
        storage["configured_userdata_size_bytes"] = configure_avd(configuration)
        config_copy = self.output / "avd-config.ini"
        shutil.copy2(configuration, config_copy)
        storage["configuration"] = identity(config_copy)
        command = [str(emulator_path), "-avd", self.avd_name, "-port", self.args.device.split("-")[1],
                   "-no-window", "-no-audio", "-no-snapshot", "-no-boot-anim", "-gpu", "swiftshader",
                   "-accel", "on", "-memory", "2048", "-cores", "2", "-camera-front", "none", "-camera-back", "none"]
        self.emulator_stdout = (self.output / "emulator.stdout.log").open("wb")
        self.emulator_stderr = (self.output / "emulator.stderr.log").open("wb")
        storage["free_immediately_before_boot_bytes"] = shutil.disk_usage(avd_directory).free
        (self.output / "avd-storage.json").write_text(json.dumps(storage, indent=2) + "\n", encoding="utf-8")
        if storage["free_immediately_before_boot_bytes"] < required_free:
            raise RuntimeError("Available userdata space fell below the recorded boot requirement")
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
        storage["booted_userdata_size_bytes"] = userdata_size(configuration)
        config_after = self.output / "avd-config-after-boot.ini"
        shutil.copy2(configuration, config_after)
        storage["configuration_after_boot"] = identity(config_after)
        storage["free_after_boot_bytes"] = shutil.disk_usage(avd_directory).free
        (self.output / "avd-storage.json").write_text(json.dumps(storage, indent=2) + "\n", encoding="utf-8")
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
