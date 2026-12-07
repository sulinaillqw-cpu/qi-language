"""Prepare selected Qi 401+408 sources with an adjacent verified shared workspace."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import stat
import zipfile


ROOT = Path(__file__).absolute().parents[3]
SHARED = ROOT.parent / 'lianyi编程语言'
BASELINE = ROOT / 'target/verification/continuation-394-source-receiver-r3/SOURCES.json'
BUNDLE = ROOT / '_ci/shared-source'
EXCLUDED_PARTS = {
    '.git', '.codexfa', '.gradle', '__pycache__', 'node_modules',
    'target', 'dist', 'build', 'cache', 'caches', '.cache', 'jnilibs',
}
EXCLUDED_NAMES = {'local.properties', 'construction_log.md', 'agents.md'}
EXCLUDED_PREFIXES = (
    'execution_brief', 'internalbrief', 'codex_context', 'environment_audit',
)
CANCELLED_CLOUD = Path('verification/inspection-records/cloud-401')


def refuse_reparse(path):
    path = path.absolute()
    for part in [*reversed(path.parents), path]:
        try:
            info = part.lstat()
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(info.st_mode) or getattr(info, 'st_file_attributes', 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise RuntimeError(f'Reparse input refused: {part}')


def read(path):
    refuse_reparse(path)
    return json.loads(path.read_text(encoding='utf-8-sig'))


def identity(path):
    refuse_reparse(path)
    if not path.is_file():
        raise RuntimeError(f'Source file missing: {path}')
    digest = hashlib.sha256()
    size = 0
    with path.open('rb') as source:
        for block in iter(lambda: source.read(1024 * 1024), b''):
            size += len(block)
            digest.update(block)
    return {'bytes': size, 'sha256': digest.hexdigest()}


def relative_path(value):
    if not isinstance(value, str) or not value or '\\' in value or ':' in value:
        raise RuntimeError(f'Invalid relative source path: {value!r}')
    if any(part in {'', '.', '..'} for part in value.split('/')):
        raise RuntimeError(f'Invalid relative source path: {value!r}')
    return Path(value)


def permitted(relative):
    for part in relative.parts:
        name = part.casefold()
        if name in EXCLUDED_PARTS or name in EXCLUDED_NAMES:
            return False
        if name == '.env' or name.startswith('.env.') or name == 'credentials' or name.startswith('credentials.'):
            return False
        if name.startswith(EXCLUDED_PREFIXES):
            return False
    return not relative.is_relative_to(CANCELLED_CLOUD)


def files_in(relative):
    directory = ROOT / relative
    refuse_reparse(directory)
    if not directory.exists():
        return []
    if not directory.is_dir():
        raise RuntimeError(f'Source directory expected: {directory}')
    files = []
    stack = [directory]
    while stack:
        for source in stack.pop().iterdir():
            refuse_reparse(source)
            rel = source.relative_to(ROOT)
            if not permitted(rel):
                continue
            if source.is_dir():
                stack.append(source)
            elif source.is_file():
                files.append(rel)
            else:
                raise RuntimeError(f'Regular source file expected: {source}')
    return files


def expected(entry):
    size, digest = entry['bytes'], entry['sha256']
    if type(size) is not int or size < 0 or not isinstance(digest, str) or not re.fullmatch('[0-9a-f]{64}', digest):
        raise RuntimeError(f'Invalid source identity: {entry["path"]}')
    return {'bytes': size, 'sha256': digest}


def verify(path, wanted):
    if identity(path) != wanted:
        raise RuntimeError(f'Source identity mismatch: {path}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True, help='Fresh adjacent-workspace delivery directory')
    parser.add_argument('--ci-inventory', type=Path, required=True, help='Final core CI source-before.json')
    parser.add_argument('--archive', type=Path, help='Optional fresh ZIP path outside the output directory')
    args = parser.parse_args()
    output = args.output.absolute()
    archive = args.archive.absolute() if args.archive else None
    refuse_reparse(output)
    if output.exists():
        parser.error('Choose a new source output directory')
    if archive:
        refuse_reparse(archive)
        if archive.exists() or archive.is_relative_to(output):
            parser.error('Choose a new archive path outside the source output directory')

    inputs = set()
    for entry in read(BASELINE)['files']:
        rel = relative_path(entry['path'])
        if rel.parts[0] == 'qi':
            rel = relative_path('/'.join(rel.parts[1:]))
            if permitted(rel):
                inputs.add(rel)
    for directory in [
        'crates', 'docs', 'scripts', '.github', '_ci',
        'verification/inspection-records/upgrade-v1',
        'verification/inspection-records/capacity-profile',
        'verification/execution-controls/401', 'verification/releases/408',
        'verification/notes-rule-408',
    ]:
        inputs.update(files_in(directory))

    ci_identity = identity(args.ci_inventory)
    ci = read(args.ci_inventory)
    if ci['file_count'] != len(ci['files']) or not re.fullmatch('[0-9a-f]{64}', ci['sha256']):
        raise RuntimeError('Invalid CI source inventory summary')
    ci_inputs = {'qi': {}, 'shared': {}}
    for entry in ci['files']:
        group = entry['group']
        rel = relative_path(entry['path'])
        if group not in ci_inputs or not permitted(rel):
            raise RuntimeError(f'CI source input refused: {group}/{rel}')
        if rel in ci_inputs[group]:
            raise RuntimeError(f'Duplicate CI source input: {group}/{rel}')
        ci_inputs[group][rel] = expected(entry)
        if group == 'qi':
            inputs.add(rel)

    manifest_identity = identity(BUNDLE / 'MANIFEST.json')
    bundle = read(BUNDLE / 'MANIFEST.json')
    shared_inputs = {}
    for entry in bundle['files']:
        rel = relative_path(entry['path'])
        if not permitted(rel) or rel in shared_inputs:
            raise RuntimeError(f'Shared source input refused: {rel}')
        wanted = expected(entry)
        verify(SHARED / rel, wanted)
        verify(BUNDLE / rel, wanted)
        shared_inputs[rel] = wanted
    canonical = ''.join(
        f'{rel.as_posix()}\t{wanted["bytes"]}\t{wanted["sha256"]}\n'
        for rel, wanted in sorted(shared_inputs.items(), key=lambda item: item[0].as_posix())
    )
    if not shared_inputs or hashlib.sha256(canonical.encode('utf-8')).hexdigest() != bundle['source_snapshot']:
        raise RuntimeError('Shared source snapshot mismatch')
    for rel, wanted in ci_inputs['shared'].items():
        if shared_inputs.get(rel) != wanted:
            raise RuntimeError(f'Shared CI input differs from bundle: {rel}')

    qi_inputs = {}
    for rel in sorted(inputs, key=lambda path: path.as_posix()):
        actual = identity(ROOT / rel)
        if rel in ci_inputs['qi'] and actual != ci_inputs['qi'][rel]:
            raise RuntimeError(f'Qi input differs from final CI: {rel}')
        qi_inputs[rel] = actual

    output.mkdir(parents=True)
    entries = []
    for workspace, source_root, selected in [('qi', ROOT, qi_inputs), ('lianyi编程语言', SHARED, shared_inputs)]:
        for rel, wanted in sorted(selected.items(), key=lambda item: item[0].as_posix()):
            destination = output / workspace / rel
            destination.parent.mkdir(parents=True, exist_ok=True)
            refuse_reparse(destination)
            shutil.copy2(source_root / rel, destination)
            verify(destination, wanted)
            entries.append({'path': destination.relative_to(output).as_posix(), **wanted})

    instructions = output / '开发者接收说明.md'
    instructions.write_text('''# Qi 408 开发者源码

本快照包含 401 与 408 的当前选定源码及 CI。Qi 与 lianyi编程语言按 Cargo 本地依赖要求相邻放置。
SOURCES.json 记录文件的相对路径、字节数、SHA256、CI 聚合身份及共享源码 snapshot。

工具链使用 Rust/Cargo 1.95.0。保留两个 Cargo.lock，构建和测试使用 --locked。
在 qi 目录运行以下命令，工具路径参数见 CI.md。

```powershell
pwsh -NoProfile -File scripts/ci-prepare-shared.ps1 -VerifyOnly
pwsh -NoProfile -File scripts/ci.ps1 -RequirementsVersion 408
```
''', encoding='utf-8', newline='\n')
    entries.append({'path': instructions.name, **identity(instructions)})

    # Recheck the live inputs after copying so a concurrent edit cannot be sealed.
    for source_root, selected in [(ROOT, qi_inputs), (SHARED, shared_inputs), (BUNDLE, shared_inputs)]:
        for rel, wanted in selected.items():
            verify(source_root / rel, wanted)
    verify(args.ci_inventory, ci_identity)
    verify(BUNDLE / 'MANIFEST.json', manifest_identity)
    manifest = {
        'schema_version': 1,
        'requirements_version': 408,
        'included_requirements_versions': [401, 408],
        'created_utc': datetime.now(timezone.utc).isoformat(),
        'ci_source_sha256': ci['sha256'],
        'ci_inventory_sha256': ci_identity['sha256'],
        'shared_source_snapshot': bundle['source_snapshot'],
        'files': sorted(entries, key=lambda entry: entry['path']),
    }
    manifest_path = output / 'SOURCES.json'
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + '\n', encoding='utf-8', newline='\n')
    if archive:
        archive.parent.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(archive, 'x', compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zipped:
            for rel in sorted([entry['path'] for entry in entries] + ['SOURCES.json']):
                zipped.write(output / rel, rel)
    print(json.dumps({
        'status': 'passed', 'output': str(output), 'files': len(entries),
        'shared_files': len(shared_inputs), 'ci_source_sha256': ci['sha256'],
        'manifest_sha256': identity(manifest_path)['sha256'],
    }, ensure_ascii=True))


if __name__ == '__main__':
    main()
