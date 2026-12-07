"""Create a new, explicitly selected adjacent-source delivery; never git-add the live tree."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import shutil
import zipfile

ROOT = Path(__file__).resolve().parents[3]
SHARED = ROOT.parent / 'lianyi编程语言'
EXCLUDED_PARTS = {'.git', '.codexfa', '.gradle', '__pycache__', 'node_modules', 'target', 'build', 'jniLibs'}
EXCLUDED_NAMES = {'local.properties', '.env', 'credentials.toml', 'EXECUTION_BRIEF.en.md',
                  'CONSTRUCTION_LOG.md', 'CODEX_CONTEXT.txt', 'AGENTS.md', 'ENVIRONMENT_AUDIT.md'}

def read(path):
    return json.loads(Path(path).read_text(encoding='utf-8-sig'))

def sha(path):
    h = hashlib.sha256()
    with Path(path).open('rb') as f:
        for block in iter(lambda: f.read(1024 * 1024), b''):
            h.update(block)
    return h.hexdigest()

def permitted(relative):
    return not any(p in EXCLUDED_PARTS for p in relative.parts) and relative.name not in EXCLUDED_NAMES

def files_in(relative):
    directory = ROOT / relative
    if not directory.exists():
        return []
    files = []
    # Prune generated directories before descending rather than scanning caches.
    stack = [directory]
    while stack:
        for p in stack.pop().iterdir():
            rel = p.relative_to(ROOT)
            if not permitted(rel):
                continue
            if p.is_symlink() or p.is_junction():
                raise RuntimeError(f'Reparse input refused: {rel}')
            if p.is_dir():
                stack.append(p)
            elif p.is_file():
                files.append(rel)
    return files

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--ci-inventory', type=Path, required=True)
    parser.add_argument('--baseline-inventory', type=Path, default=ROOT/'target/verification/continuation-391-source-inventory-final.json')
    parser.add_argument('--archive', type=Path)
    args = parser.parse_args()
    output = args.output.resolve()
    if output.exists() or (args.archive and args.archive.exists()):
        raise SystemExit('Choose new source output and archive paths')
    inputs = set()
    for directory in ['crates', 'apps', 'libraries', 'scripts', '_ci', '.github', 'demo', 'gomoku',
                      'docs', 'editors/vscode-qi', 'platforms/inspection-android', 'verification/releases/394',
                      'verification/ci-394', 'verification/inspection-records/comparisons/java-system-io']:
        inputs.update(files_in(directory))
    for name in ['Cargo.toml', 'Cargo.lock', '.gitattributes', '.gitignore', 'README.md', 'CI.md',
                 'SPEC.md', 'SPEC_RECOVERY.md', 'SHARED_COMPATIBILITY.md']:
        if (ROOT/name).is_file():
            inputs.add(Path(name))
    # Retain the explicitly selected old verification sources and all current CI inputs.
    for entry in read(args.baseline_inventory):
        rel = Path(entry['path'])
        if entry['repository'] == 'qi' and str(rel).replace('\\', '/').startswith('verification/') and permitted(rel):
            inputs.add(rel)
    ci = read(args.ci_inventory)
    for entry in ci['files']:
        if entry['group'] == 'qi':
            rel = Path(entry['path'])
            assert permitted(rel), rel
            inputs.add(rel)
            p = ROOT/rel
            assert p.stat().st_size == entry['bytes'] and sha(p) == entry['sha256'], rel
    output.mkdir(parents=True)
    qi = output/'qi'
    qi.mkdir()
    entries = []
    for rel in sorted(inputs, key=lambda p:p.as_posix()):
        source = ROOT/rel
        assert source.is_file() and permitted(rel), rel
        dest = qi/rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, dest)
        assert sha(source) == sha(dest), rel
        entries.append(dict(path=dest.relative_to(output).as_posix(), bytes=dest.stat().st_size, sha256=sha(dest)))
    bundle = read(ROOT/'_ci/shared-source/MANIFEST.json')
    for entry in bundle['files']:
        source = SHARED/entry['path']
        assert source.stat().st_size == entry['bytes'] and sha(source) == entry['sha256']
        dest = output/'lianyi编程语言'/entry['path']
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, dest)
        entries.append(dict(path=dest.relative_to(output).as_posix(), bytes=entry['bytes'], sha256=entry['sha256']))
    instructions = output/'开发者接收说明.md'
    instructions.write_text('''# Qi 394 开发者候选源码

Qi与共享运行时已按Cargo本地依赖要求相邻放置。SOURCES.json列出每份文件的实际字节身份。
这些是当前未发布源码快照，旧本地Git HEAD不能代表本快照。内部会话简报、凭据、缓存和编译制品不在包内。

当前实测Rust/Cargo1.95.0、Windows x64；从qi目录运行 scripts/ci-prepare-shared.ps1 -VerifyOnly，
再执行 scripts/ci.ps1 -RequirementsVersion 394。可显式提供 -CargoPath、-RustcPath 和 -PythonPath。
两个Cargo.lock保持，构建使用--locked。已有Cargo缓存不等于具备离线依赖集，本包不捆绑Rust工具链或第三方registry缓存。

公共SDK接收验证：cargo test -p qi_host_sdk --test release_consumer_v0 --locked。
Windows程序：cargo build -p qi_cli -p qi_inspection_desktop --release --target x86_64-pc-windows-msvc --locked。
Android需要另行安装文档列明的SDK、NDK和JDK，API35 x86_64模拟器实测不代表arm64手机已验。
客户便携包另行提供；debug APK不是生产签名发行。
''',encoding='utf-8',newline='\n')
    entries.append(dict(path=instructions.name,bytes=instructions.stat().st_size,sha256=sha(instructions)))
    manifest = dict(schema_version=1,requirements_version=394,created_utc=datetime.now(timezone.utc).isoformat(),
        scope='Explicit selected Qi delivery tree and exact shared bundle in adjacent layout; not a whole-disk backup.',
        shared_source_snapshot=bundle['source_snapshot'],ci_inventory_sha256=sha(args.ci_inventory),
        files=sorted(entries,key=lambda e:e['path']))
    (output/'SOURCES.json').write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+'\n',encoding='utf-8',newline='\n')
    if args.archive:
        args.archive.parent.mkdir(parents=True,exist_ok=True)
        with zipfile.ZipFile(args.archive,'x',compression=zipfile.ZIP_DEFLATED,compresslevel=6) as z:
            for p in sorted(output.rglob('*')):
                if p.is_file():
                    z.write(p,p.relative_to(output).as_posix())
    print(json.dumps(dict(status='passed',files=len(entries),shared_files=len(bundle['files']),
        output=str(output),manifest_sha256=sha(output/'SOURCES.json')),ensure_ascii=True))

if __name__ == '__main__':
    main()
