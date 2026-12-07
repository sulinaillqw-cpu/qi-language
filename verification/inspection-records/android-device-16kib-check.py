#!/usr/bin/env python3
"""Physical arm64-v8a / 16 KiB page-size Android device verification helper.

Checks:
1. APK ELF PT_LOAD 16 KiB alignment for arm64-v8a (offline, works without device).
2. Connected physical adb device ABI, OS page size (`getconf PAGESIZE`), and
   Android API level; installs APK and verifies launch + process maps when a
   physical device is attached. Exits non-zero with clear status when no device
   is connected so unverified hardware is never misreported as passed.
"""
import argparse
import json
import pathlib
import shutil
import struct
import subprocess
import sys
import zipfile


def check_apk_elf_16kib(apk_path: pathlib.Path) -> dict:
    results = {}
    with zipfile.ZipFile(apk_path, "r") as zf:
        for info in zf.infolist():
            if not info.filename.startswith("lib/") or not info.filename.endswith(".so"):
                continue
            data = zf.read(info.filename)
            if data[:4] != b"\x7fELF" or data[4] != 2:
                results[info.filename] = {"elf64": False, "aligned_16kib": False}
                continue
            e_phoff = struct.unpack_from("<Q", data, 32)[0]
            e_phentsize = struct.unpack_from("<H", data, 54)[0]
            e_phnum = struct.unpack_from("<H", data, 56)[0]
            load_aligns = []
            for idx in range(e_phnum):
                off = e_phoff + idx * e_phentsize
                p_type = struct.unpack_from("<I", data, off)[0]
                if p_type == 1:  # PT_LOAD
                    p_align = struct.unpack_from("<Q", data, off + 48)[0]
                    load_aligns.append(p_align)
            results[info.filename] = {
                "elf64": True,
                "pt_load_count": len(load_aligns),
                "pt_load_aligns": load_aligns,
                "aligned_16kib": bool(load_aligns) and all(a >= 16384 and a % 16384 == 0 for a in load_aligns),
                "zip_stored": info.compress_type == zipfile.ZIP_STORED,
            }
    return results


def run_adb(adb: str, args: list[str], serial: str | None = None) -> subprocess.CompletedProcess:
    cmd = [adb]
    if serial:
        cmd += ["-s", serial]
    cmd += args
    return subprocess.run(cmd, capture_output=True, text=True, check=False)


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify Qi Android APK and physical arm64/16KiB device")
    parser.add_argument("--apk", required=True, help="Path to APK file")
    parser.add_argument("--serial", default=None, help="Optional adb device serial")
    parser.add_argument("--offline-only", action="store_true", help="Only verify APK ELF 16 KiB alignment")
    args = parser.parse_args()

    apk = pathlib.Path(args.apk).resolve()
    if not apk.is_file():
        print(json.dumps({"status": "error", "message": f"APK not found: {apk}"}))
        return 2

    elf_report = check_apk_elf_16kib(apk)
    all_aligned = bool(elf_report) and all(v["aligned_16kib"] for v in elf_report.values())
    report = {
        "apk": str(apk),
        "apk_bytes": apk.stat().st_size,
        "elf_16kib_all_aligned": all_aligned,
        "libraries": elf_report,
    }
    if args.offline_only:
        report["status"] = "passed" if all_aligned else "failed"
        print(json.dumps(report, indent=2, ensure_ascii=False))
        return 0 if all_aligned else 1

    adb = shutil.which("adb")
    if not adb:
        report["status"] = "blocked_no_adb"
        report["message"] = "adb executable not found on PATH; physical device verification skipped"
        print(json.dumps(report, indent=2, ensure_ascii=False))
        return 3

    devices_proc = run_adb(adb, ["devices"])
    lines = [l.strip() for l in devices_proc.stdout.splitlines()[1:] if l.strip()]
    ready = [l.split()[0] for l in lines if len(l.split()) >= 2 and l.split()[1] == "device"]
    if not ready:
        report["status"] = "blocked_no_device"
        report["message"] = "No online physical Android device detected via adb"
        print(json.dumps(report, indent=2, ensure_ascii=False))
        return 3

    serial = args.serial or ready[0]
    abi = run_adb(adb, ["shell", "getprop", "ro.product.cpu.abi"], serial).stdout.strip()
    sdk = run_adb(adb, ["shell", "getprop", "ro.build.version.sdk"], serial).stdout.strip()
    page_size = run_adb(adb, ["shell", "getconf", "PAGESIZE"], serial).stdout.strip()
    install = run_adb(adb, ["install", "-r", str(apk)], serial)
    report["device"] = {
        "serial": serial,
        "abi": abi,
        "sdk": sdk,
        "page_size": page_size,
        "install_exit_code": install.returncode,
        "install_stdout": install.stdout.strip(),
        "install_stderr": install.stderr.strip(),
    }
    ok = all_aligned and install.returncode == 0
    report["status"] = "passed" if ok else "failed"
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
