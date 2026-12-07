"""Build source-bound Android 424 native libraries and a separately staged APK."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import time
import tomllib
import zipfile


ROOT = Path(__file__).resolve().parents[3]
TOOLS = ROOT / "target/android-toolchain"
NDK = TOOLS / "android-ndk-r27d/toolchains/llvm/prebuilt/windows-x86_64/bin"
JAVA = Path("C:/Program Files (x86)/Android/openjdk/jdk-17.0.14")
VERSION = 424


def identity(path: Path) -> dict:
    path = path.resolve()
    data = path.read_bytes()
    return {"path": str(path), "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def digest(entries: list[dict]) -> str:
    return hashlib.sha256(json.dumps(entries, sort_keys=True, ensure_ascii=False).encode()).hexdigest()


def native_sources() -> list[dict]:
    manifests = set()

    def collect(manifest: Path) -> None:
        manifest = manifest.resolve()
        if manifest in manifests:
            return
        manifests.add(manifest)
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        sections = [data, *data.get("target", {}).values()]
        for section in sections:
            for group in ("dependencies", "build-dependencies"):
                for dependency in section.get(group, {}).values():
                    if isinstance(dependency, dict) and "path" in dependency:
                        collect(manifest.parent / dependency["path"] / "Cargo.toml")

    collect(ROOT / "crates/qi_inspection_android/Cargo.toml")
    files = {ROOT / "Cargo.toml", ROOT / "Cargo.lock", ROOT / "apps/inspection-records/src/main.qi", *manifests}
    for manifest in manifests:
        files.update(path for path in (manifest.parent / "src").rglob("*") if path.is_file())
        if (manifest.parent / "build.rs").exists():
            files.add(manifest.parent / "build.rs")
    for name in (".cargo/config", ".cargo/config.toml"):
        if (ROOT / name).exists():
            files.add(ROOT / name)
    return [identity(path) for path in sorted(files)]


def android_sources() -> list[dict]:
    project = ROOT / "platforms/inspection-android"
    names = ["settings.gradle.kts", "build.gradle.kts", "gradle.properties", "app/build.gradle.kts"]
    files = [project / name for name in names]
    files.extend(path for path in (project / "app/src").rglob("*")
                 if path.is_file() and "jniLibs" not in path.parts)
    return [identity(path) for path in sorted(files)]


def run(command: list[str], output: Path, name: str, processes: list, *, env=None, cwd=ROOT) -> bytes:
    started = time.monotonic()
    completed = subprocess.run(command, cwd=cwd, env=env, capture_output=True)
    stdout = output / (name + ".stdout.log")
    stderr = output / (name + ".stderr.log")
    stdout.write_bytes(completed.stdout)
    stderr.write_bytes(completed.stderr)
    processes.append({"arguments": command, "cwd": str(cwd), "exit_code": completed.returncode,
                      "elapsed_seconds": round(time.monotonic() - started, 3),
                      "stdout": str(stdout), "stderr": str(stderr)})
    print(json.dumps({"process": name, "exit_code": completed.returncode,
                      "elapsed_seconds": processes[-1]["elapsed_seconds"]}), flush=True)
    if completed.returncode:
        raise RuntimeError("Command failed, inspect " + str(stderr))
    return completed.stdout


def elf(data: bytes) -> list[int]:
    assert data[:6] == b"\x7fELF\x02\x01"
    offset = struct.unpack_from("<Q", data, 32)[0]
    size, count = struct.unpack_from("<HH", data, 54)
    alignments = [struct.unpack_from("<Q", data, offset + index * size + 48)[0]
                  for index in range(count) if struct.unpack_from("<I", data, offset + index * size)[0] == 1]
    assert alignments and all(alignment >= 16384 for alignment in alignments), alignments
    return alignments


def native(output: Path, receipt: dict) -> None:
    run([str(Path.home() / ".cargo/bin/cargo.exe"), "--version"], output, "cargo-version", receipt["processes"])
    run([str(Path.home() / ".cargo/bin/rustc.exe"), "--version"], output, "rustc-version", receipt["processes"])
    run([str(NDK / "clang.exe"), "--version"], output, "clang-version", receipt["processes"])
    before = native_sources()
    receipt["sources"] = before
    receipt["source_digest"] = digest(before)
    receipt["cache_provenance"] = "Copied the 394 build directory before this run. Cargo validates freshness in the new independent build directory."
    libraries = []
    for abi, target, clang_target in (("arm64-v8a", "aarch64-linux-android", "aarch64-linux-android26"),
                                      ("x86_64", "x86_64-linux-android", "x86_64-linux-android26")):
        env = os.environ.copy()
        key = target.upper().replace("-", "_")
        cc_key = target.replace("-", "_")
        env.update({"CARGO_TARGET_DIR": str(output / "build"),
                    "CARGO_TARGET_" + key + "_LINKER": str(NDK / "clang.exe"),
                    "CARGO_TARGET_" + key + "_RUSTFLAGS": "-C link-arg=--target=" + clang_target + " -C link-arg=-Wl,-z,max-page-size=16384",
                    "CC_" + cc_key: str(NDK / "clang.exe"), "CFLAGS_" + cc_key: "--target=" + clang_target,
                    "AR_" + cc_key: str(NDK / "llvm-ar.exe")})
        abi_before = native_sources()
        if abi_before != before:
            raise AssertionError("Native source changed before " + abi)
        run([str(Path.home() / ".cargo/bin/cargo.exe"), "build", "-p", "qi_inspection_android",
             "--target", target, "--release", "--locked"], output, "build-" + abi, receipt["processes"], env=env)
        after = native_sources()
        if after != abi_before:
            raise AssertionError("Native source changed during " + abi)
        library = output / "build" / target / "release/libqi_inspection_android.so"
        libraries.append({"abi": abi, **identity(library), "source_digest_before": digest(abi_before),
                          "source_digest_after": digest(after), "pt_load_alignments": elf(library.read_bytes())})
    receipt["libraries"] = libraries


def assemble(output: Path, receipt: dict, native_path: Path, apk_destination: Path) -> None:
    built = json.loads(native_path.read_text(encoding="utf-8"))
    assert built["status"] == "passed" and built["requirements_version"] == VERSION
    assert native_sources() == built["sources"], "Inherited native inputs changed"
    receipt.update({"native_receipt": identity(native_path), "native_sources": built["sources"],
                    "native_source_digest": built["source_digest"], "libraries": built["libraries"],
                    "native_inheritance": "Reuses the source-verified 424 two-ABI native libraries without rebuilding Rust."})
    sources = android_sources()
    receipt["android_sources"] = sources
    receipt["source_digest"] = digest(built["sources"] + sources)
    staged = output / "android-project"
    staged.mkdir(exist_ok=False)
    original = ROOT / "platforms/inspection-android"
    for entry in sources:
        path = Path(entry["path"])
        destination = staged / path.relative_to(original)
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, destination)
    (staged / "local.properties").write_text("sdk.dir=F\\:\\\\qi-android-tools-379\\\\sdk\n", encoding="utf-8")
    for library in built["libraries"]:
        path = Path(library["path"])
        assert identity(path)["sha256"] == library["sha256"]
        destination = staged / "app/src/main/jniLibs" / library["abi"] / path.name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, destination)
    env = os.environ.copy()
    env.update({"JAVA_HOME": str(JAVA), "GRADLE_USER_HOME": str(ROOT / "target/gradle-home")})
    run([str(JAVA / "bin/java.exe"), "-version"], output, "java-version", receipt["processes"])
    run([str(TOOLS / "gradle-8.11.1/bin/gradle.bat"), "-p", str(staged), "--no-daemon", ":app:assembleDebug"],
        output, "assemble", receipt["processes"], env=env)
    assert android_sources() == sources, "Android source changed while assembling"
    staged_apk = staged / "app/build/outputs/apk/debug/app-debug.apk"
    if apk_destination.exists():
        raise FileExistsError("Preserving existing APK " + str(apk_destination))
    badging = run([str(TOOLS / "sdk/build-tools/35.0.0/aapt.exe"), "dump", "badging", staged_apk.name],
                  output, "aapt", receipt["processes"], cwd=staged_apk.parent).decode("utf-8")
    assert "versionCode='424'" in badging and "versionName='0.1.424'" in badging
    assert "application-debuggable" in badging.splitlines()
    run([str(TOOLS / "sdk/build-tools/35.0.0/zipalign.exe"), "-c", "-P", "16", "-v", "4", staged_apk.name],
        output, "zipalign-16k", receipt["processes"], cwd=staged_apk.parent)
    run([str(TOOLS / "sdk/build-tools/35.0.0/apksigner.bat"), "verify", "--verbose", "--print-certs", staged_apk.name],
        output, "apksigner", receipt["processes"], cwd=staged_apk.parent, env=env)
    with zipfile.ZipFile(staged_apk) as archive:
        for library in built["libraries"]:
            data = archive.read("lib/" + library["abi"] + "/libqi_inspection_android.so")
            assert hashlib.sha256(data).hexdigest() == library["sha256"]
            elf(data)
    shutil.copy2(staged_apk, apk_destination)
    receipt.update({"apk": identity(apk_destination), "version_code": VERSION, "version_name": "0.1.424",
                    "signing": "Android debug signing for local emulator acceptance", "debuggable": True,
                    "apk_signature_verified": True, "apk_zipalign_16k_verified": True})


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--phase", choices=["native", "assemble"], required=True)
    parser.add_argument("--native-receipt", type=Path, help="Verified native receipt to inherit for assembly")
    parser.add_argument("--apk-output", type=Path, default=ROOT / "dist/qi-inspection-android-424.apk")
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    receipt_path = args.output / ("native-result.json" if args.phase == "native" else "result.json")
    if receipt_path.exists():
        raise FileExistsError(receipt_path)
    gate = ROOT / "target/verification/continuation-next-start/result.json"
    gate_data = json.loads(gate.read_text(encoding="utf-8-sig"))
    assert gate_data["requirements_version"] == VERSION and gate_data["status"] == "ready"
    old_apk = ROOT / "dist/qi-inspection-android-394.apk"
    old_identity = identity(old_apk)
    first_apk = ROOT / "dist/qi-inspection-android-424.apk"
    first_identity = identity(first_apk) if first_apk.exists() else None
    receipt = {"requirements_version": VERSION, "platform": "Android", "phase": args.phase,
               "started_utc": datetime.now(timezone.utc).isoformat(), "processes": [],
               "requirements_gate": identity(gate), "helper": identity(Path(__file__)),
               "historical_394_apk_before": old_identity}
    receipt["first_424_apk_before"] = first_identity
    error = None
    try:
        if args.phase == "native":
            native(args.output, receipt)
        else:
            native_path = (args.native_receipt or args.output / "native-result.json").resolve()
            assemble(args.output, receipt, native_path, args.apk_output.resolve())
        assert identity(old_apk) == old_identity, "Historical APK changed"
        if first_identity:
            assert identity(first_apk) == first_identity, "First 424 APK changed"
    except Exception as failure:
        error = {"type": type(failure).__name__, "message": str(failure)}
    receipt.update({"status": "failed" if error else "passed", "error": error,
                    "completed_utc": datetime.now(timezone.utc).isoformat(),
                    "historical_394_apk_after": identity(old_apk)})
    receipt["first_424_apk_after"] = identity(first_apk) if first_identity else None
    receipt_path.write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"phase": args.phase, "status": receipt["status"], "output": str(args.output), "error": error}), flush=True)
    return 1 if error else 0


if __name__ == "__main__":
    sys.exit(main())
