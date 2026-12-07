"""Inspect candidate import tables and bind CRT observations to both program hashes."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess


def identity(path):
    path = Path(path).resolve()
    return dict(path=str(path), bytes=path.stat().st_size,
                sha256=hashlib.sha256(path.read_bytes()).hexdigest())


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--build-output', type=Path, required=True)
    parser.add_argument('--readobj', type=Path, required=True)
    args = parser.parse_args()
    receipt_path = args.build_output / 'toolchain-receipt.json'
    if receipt_path.exists():
        raise SystemExit('Choose a build output with no existing inspection receipt')
    build = json.loads((args.build_output / 'result.json').read_text(encoding='utf-8-sig'))
    assert build['status'] == 'passed' and build['exit_code'] == 0
    programs = []
    for entry in build['artifacts']:
        assert identity(entry['path']) == entry
        result = subprocess.run([str(args.readobj), '--coff-imports', entry['path']],
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
        log = args.build_output / (Path(entry['path']).name + '.imports.log')
        log.write_bytes(result.stdout + result.stderr)
        assert result.returncode == 0, log
        names = re.findall(r'^  Name: (.+)$', result.stdout.decode('utf-8'), re.M)
        assert names, log
        crt = [n for n in names if re.match(r'^(VCRUNTIME|MSVCP|ucrtbase|api-ms-win-crt)', n, re.I)]
        programs.append(dict(program=entry, import_dlls=names,
                             dynamic_crt_detected=bool(crt), dynamic_crt_imports=crt,
                             raw_imports=identity(log)))
    passed = not any(p['dynamic_crt_detected'] for p in programs)
    receipt = dict(requirements_version=build['requirements_version'], status='passed' if passed else 'failed',
                   target='x86_64-pc-windows-msvc', rustc='1.95.0',
                   requested_crt_linkage=build['requested_crt_linkage'],
                   crt_linkage='static' if passed else 'dynamic_crt_imports_detected',
                   validation='PE import tables inspected for VCRUNTIME/MSVCP/ucrtbase/api-ms-win-crt',
                   limitation='Import inspection is not independent execution on an OS without installed redistributables.',
                   import_inspector=identity(args.readobj), programs=programs,
                   build_receipt=identity(args.build_output / 'result.json'))
    receipt_path.write_text(json.dumps(receipt, ensure_ascii=False, indent=2)+'\n', encoding='utf-8')
    print(json.dumps(dict(status=receipt['status'], programs=len(programs), receipt=str(receipt_path))))
    return 0 if passed else 1


if __name__ == '__main__':
    raise SystemExit(main())
