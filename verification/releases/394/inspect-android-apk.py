"""Inspect an existing APK through an ASCII copy; preserve the failed build receipt."""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import shutil
import tempfile
import zipfile


def identity(path):
    path = Path(path).resolve()
    return dict(path=str(path), bytes=path.stat().st_size,
                sha256=hashlib.sha256(path.read_bytes()).hexdigest())


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--build-output', type=Path, required=True)
    parser.add_argument('--aapt', type=Path, required=True)
    args = parser.parse_args()
    output = args.build_output / 'apk-inspection-recovery'
    output.mkdir(exist_ok=False)
    build_path = args.build_output / 'result.json'
    build = json.loads(build_path.read_text(encoding='utf-8-sig'))
    assert build['platform'] == 'Android' and build['requirements_version'] == 394
    for name in ('build-arm64-v8a.log', 'build-x86_64.log', 'assemble.log'):
        assert any(p['exit_code'] == 0 and Path(p['log_path']).name == name for p in build['processes']), name
    apk = args.build_output / 'qi-inspection-android-394.apk'
    original = identity(apk)
    scratch = Path(tempfile.mkdtemp(prefix='qi-apk-394-')) / 'candidate.apk'
    assert str(scratch).isascii(), scratch
    shutil.copy2(apk, scratch)
    assert identity(scratch)['sha256'] == original['sha256']
    result = subprocess.run([str(args.aapt), 'dump', 'badging', str(scratch)], capture_output=True)
    (output/'aapt.stdout.log').write_bytes(result.stdout)
    (output/'aapt.stderr.log').write_bytes(result.stderr)
    assert result.returncode == 0, result.stderr
    badging = result.stdout.decode('utf-8')
    assert "package: name='dev.qi.inspection'" in badging
    libraries = []
    with zipfile.ZipFile(apk) as archive:
        paths = sorted(p for p in archive.namelist() if p.startswith('lib/') and p.endswith('.so'))
        assert paths == ['lib/arm64-v8a/libqi_inspection_android.so', 'lib/x86_64/libqi_inspection_android.so'], paths
        for path in paths:
            data = archive.read(path)
            assert data[:6] == b'\x7fELF\x02\x01'
            offset = struct.unpack_from('<Q', data, 32)[0]
            size, count = struct.unpack_from('<HH', data, 54)
            alignments = [struct.unpack_from('<Q', data, offset+i*size+48)[0]
                          for i in range(count) if struct.unpack_from('<I', data, offset+i*size)[0] == 1]
            assert alignments and all(a >= 16384 for a in alignments), (path, alignments)
            libraries.append(dict(path=path, bytes=len(data), sha256=hashlib.sha256(data).hexdigest(),
                                  pt_load_alignments=alignments))
    assert identity(apk) == original
    receipt = dict(requirements_version=394, status='passed',
                   scope='Post-build APK inspection recovery; first build receipt remains failed at non-ASCII aapt inspection.',
                   apk=original, ascii_inspection_copy=identity(scratch), aapt=identity(args.aapt),
                   original_build_receipt=identity(build_path), libraries=libraries,
                   native_builds='both passed', gradle_assemble='passed', signing='debug',
                   physical_arm64_validation='deferred_by_user', actual_16k_device='not_run')
    (output/'result.json').write_text(json.dumps(receipt, ensure_ascii=False, indent=2)+'\n',encoding='utf-8')
    print(json.dumps(dict(status='passed', apk=original, abis=len(libraries)), ensure_ascii=True))


if __name__ == '__main__':
    main()
