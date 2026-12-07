#!/usr/bin/env python3
"""Verifies that a packaged Qi (鳍) release archive runs on a zero-environment
machine with zero Rust/Cargo/Python/Node/VC++ Redistributable/glibc-mismatch
dependencies.

Checks:
  1. Native binary dependency audit:
     - windows-x64: PE import table contains zero VCRUNTIME/MSVCP/UCRT DLLs
       (only built-in Windows OS DLLs).
     - linux-x64: `bin/qi` is a 100% statically linked ELF binary (no PT_INTERP).
     - macos-arm64: `bin/qi` links only Apple system libraries (/usr/lib or /System/Library).
  2. Clean-room execution from an isolated temp directory with stripped OS-only PATH:
     - `qi --version`
     - `qi eval "[10, 20, 30][1] + 22"` -> `42`
     - standalone `.qi` using embedded `qi_std.json` + `qi_std.list` + `qi_std.pattern`
       + `for x in xs` + `%` + `r#"..."#` + `f"..."`
     - `qi replay` against the bundled 26-case official AI security policy pack
"""
from __future__ import annotations

import argparse
import os
import pathlib
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile


def pe_imports(path: pathlib.Path) -> list[str]:
    data = path.read_bytes()
    pe_off = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe_off : pe_off + 4] != b"PE\0\0":
        raise RuntimeError(f"Not a valid PE binary: {path}")
    num_sec = struct.unpack_from("<H", data, pe_off + 6)[0]
    opt_size = struct.unpack_from("<H", data, pe_off + 20)[0]
    opt_off = pe_off + 24
    magic = struct.unpack_from("<H", data, opt_off)[0]
    dd_off = opt_off + (112 if magic == 0x20B else 96)
    imp_rva, _ = struct.unpack_from("<II", data, dd_off + 8)
    if imp_rva == 0:
        return []
    sec_off = opt_off + opt_size
    sections = [
        struct.unpack_from("<IIII", data, sec_off + i * 40 + 8)
        for i in range(num_sec)
    ]

    def rva_to_off(rva: int) -> int | None:
        for vsize, va, rsize, rptr in sections:
            if va <= rva < va + max(vsize, rsize):
                return rptr + (rva - va)
        return None

    dlls: list[str] = []
    cur = rva_to_off(imp_rva)
    while cur is not None:
        orig_first, _, _, name_rva, first = struct.unpack_from("<IIIII", data, cur)
        if orig_first == 0 and name_rva == 0 and first == 0:
            break
        noff = rva_to_off(name_rva)
        if noff is None:
            break
        dlls.append(data[noff : data.index(b"\0", noff)].decode("ascii", "replace"))
        cur += 20
    return dlls


def elf_is_static(path: pathlib.Path) -> tuple[bool, list[int]]:
    data = path.read_bytes()
    if data[:4] != b"\x7fELF":
        raise RuntimeError(f"Not a valid ELF binary: {path}")
    ei_class = data[4]
    if ei_class != 2:  # 64-bit ELF
        raise RuntimeError(f"Unexpected ELF class {ei_class}: {path}")
    e_phoff = struct.unpack_from("<Q", data, 32)[0]
    e_phentsize = struct.unpack_from("<H", data, 54)[0]
    e_phnum = struct.unpack_from("<H", data, 56)[0]
    ptypes = [
        struct.unpack_from("<I", data, e_phoff + i * e_phentsize)[0]
        for i in range(e_phnum)
    ]
    # PT_INTERP = 3, PT_DYNAMIC = 2; a static musl binary has no PT_INTERP.
    has_interp = 3 in ptypes
    return (not has_interp, ptypes)


def audit_binary_dependencies(bundle_dir: pathlib.Path, target: str) -> None:
    if target == "windows-x64":
        for rel in (
            "bin/qi.exe",
            "native/qi_runtime_capi.dll",
            "native/qi_runtime_jni.dll",
            "native/qi_runtime_napi.dll",
        ):
            p = bundle_dir / rel
            if not p.is_file():
                raise FileNotFoundError(f"Missing expected binary in archive: {rel}")
            imps = pe_imports(p)
            forbidden = [
                d
                for d in imps
                if any(
                    tok in d.lower()
                    for tok in ("vcruntime", "msvcp", "msvcr", "ucrt", "api-ms-win-crt")
                )
            ]
            print(f"[audit] {rel} imports={imps}")
            if forbidden:
                raise RuntimeError(
                    f"{rel} requires non-static CRT DLLs {forbidden}; "
                    "rebuild with RUSTFLAGS='-C target-feature=+crt-static'"
                )
    elif target == "linux-x64":
        qi_bin = bundle_dir / "bin" / "qi"
        if not qi_bin.is_file():
            raise FileNotFoundError("Missing bin/qi in archive")
        is_static, ptypes = elf_is_static(qi_bin)
        print(f"[audit] bin/qi static={is_static} phdr_types={sorted(set(ptypes))}")
        if not is_static:
            raise RuntimeError(
                "bin/qi is dynamically linked (PT_INTERP present); "
                "build qi_cli with --target x86_64-unknown-linux-musl"
            )
    elif target == "macos-arm64":
        qi_bin = bundle_dir / "bin" / "qi"
        if not qi_bin.is_file():
            raise FileNotFoundError("Missing bin/qi in archive")
        out = subprocess.check_output(["otool", "-L", str(qi_bin)], text=True)
        lines = [line.strip().split(" ")[0] for line in out.splitlines()[1:] if line.strip()]
        print(f"[audit] bin/qi dylibs={lines}")
        bad = [
            lib
            for lib in lines
            if not (lib.startswith("/usr/lib/") or lib.startswith("/System/Library/"))
        ]
        if bad:
            raise RuntimeError(f"bin/qi links non-system dylibs on macOS: {bad}")


def clean_minimal_env(workdir: pathlib.Path, target: str) -> dict[str, str]:
    if target == "windows-x64":
        return {
            "SystemRoot": os.environ.get("SystemRoot", r"C:\Windows"),
            "PATH": r"C:\Windows\System32",
            "TEMP": str(workdir),
            "TMP": str(workdir),
        }
    return {
        "PATH": "/usr/bin:/bin",
        "HOME": str(workdir),
        "TMPDIR": str(workdir),
    }


def extract_archive(archive: pathlib.Path, dest: pathlib.Path) -> pathlib.Path:
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive, "r") as zf:
            zf.extractall(dest)
    else:
        with tarfile.open(archive, "r:gz") as tf:
            tf.extractall(dest)
    roots = [p for p in dest.iterdir() if p.is_dir()]
    if len(roots) != 1:
        raise RuntimeError(f"Expected single root directory inside {archive}, found {roots}")
    return roots[0]


def run_checked(cmd: list[str], cwd: pathlib.Path, env: dict[str, str]) -> str:
    proc = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        raise RuntimeError(
            f"Command failed (exit {proc.returncode}): {cmd}\n"
            f"stdout={proc.stdout}\nstderr={proc.stderr}"
        )
    return proc.stdout.strip()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=pathlib.Path, required=True)
    parser.add_argument(
        "--target",
        required=True,
        choices=["windows-x64", "linux-x64", "macos-arm64"],
    )
    args = parser.parse_args()

    tmp_dir = pathlib.Path(tempfile.mkdtemp(prefix="qi-zero-env-verify-"))
    try:
        bundle_dir = extract_archive(args.archive.resolve(), tmp_dir)
        audit_binary_dependencies(bundle_dir, args.target)

        qi_bin = bundle_dir / "bin" / ("qi.exe" if args.target == "windows-x64" else "qi")
        if args.target != "windows-x64":
            qi_bin.chmod(qi_bin.stat().st_mode | 0o111)

        sandbox = tmp_dir / "clean-user-folder"
        sandbox.mkdir()
        env = clean_minimal_env(sandbox, args.target)

        ver = run_checked([str(qi_bin), "--version"], sandbox, env)
        print(f"[zero-env] --version => {ver}")

        ev = run_checked([str(qi_bin), "eval", "[10, 20, 30][1] + 22"], sandbox, env)
        if ev != "42":
            raise RuntimeError(f"Expected eval '42', got {ev!r}")
        print(f"[zero-env] eval => {ev}")

        sample = sandbox / "smoke.qi"
        sample.write_text(
            'import qi_std.json as json\n'
            'import qi_std.list as list\n'
            'import qi_std.pattern as pat\n'
            'enum Risk {\n'
            '    Score(Int)\n'
            '    Low\n'
            '    None\n'
            '}\n'
            'fun tag(r: Risk) -> String {\n'
            '    match r {\n'
            '        Risk::Score(n) if n >= 6 => { return "hi" }\n'
            '        Risk::Score(_) => { return "mid" }\n'
            '        Risk::Low | Risk::None => { return "ok" }\n'
            '    }\n'
            '}\n'
            'fun main() {\n'
            '    let raw = r#"{"user":"qi","nums":[3,1,2]}"#\n'
            '    if let json.JsonParseResult::Ok(d) = json.parse(raw) {\n'
            '        let xs = list.sort_int([\n'
            '            json.path_int_or(d, "nums.0", 0),\n'
            '            json.path_int_or(d, "nums.1", 0),\n'
            '            json.path_int_or(d, "nums.2", 0),\n'
            '        ])\n'
            '        let total = 0\n'
            '        for n in xs { total += n }\n'
            '        let ok = false\n'
            '        if let pat.CompileResult::Ok(p) = pat.compile(r"(?i)^qi$") {\n'
            '            ok = pat.is_match(p, json.path_string_or(d, "user", ""))\n'
            '        }\n'
            '        println(f"ok={ok},sum={total},rem={total % 4},tag={tag(Risk::Score(total))}")\n'
            '    }\n'
            '}\n',
            encoding="utf-8",
        )
        run_out = run_checked([str(qi_bin), "run", str(sample)], sandbox, env)
        if run_out != "ok=true,sum=6,rem=2,tag=hi":
            raise RuntimeError(f"Unexpected standalone run output: {run_out!r}")
        print(f"[zero-env] standalone run => {run_out}")

        prof_out = run_checked([str(qi_bin), "run", str(sample), "--profile", "--json"], sandbox, env)
        if '"profile_format_version":1' not in prof_out.replace(" ", ""):
            raise RuntimeError(f"Unexpected --profile --json output: {prof_out!r}")
        print("[zero-env] run --profile --json => ok")

        bench_out = run_checked(
            [str(qi_bin), "bench", "--source", str(sample), "--iterations", "5", "--warmup", "1", "--json"],
            sandbox,
            env,
        )
        if '"bench_format_version":1' not in bench_out.replace(" ", ""):
            raise RuntimeError(f"Unexpected bench --json output: {bench_out!r}")
        print("[zero-env] bench --json => ok")

        replay_out = run_checked(
            [
                str(qi_bin),
                "replay",
                "--source",
                str(bundle_dir / "policies" / "ai_agent_security_pack.qi"),
                "--dataset",
                str(bundle_dir / "policies" / "golden_ai_agent_security_pack.jsonl"),
            ],
            sandbox,
            env,
        )
        print(f"[zero-env] policy pack replay => {replay_out.splitlines()[-1]}")
        print("ZERO_ENV_PACKAGE_VERIFIED_OK")
        return 0
    finally:
        for _ in range(5):
            try:
                shutil.rmtree(tmp_dir)
                break
            except OSError:
                time.sleep(0.2)
        else:
            shutil.rmtree(tmp_dir, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
