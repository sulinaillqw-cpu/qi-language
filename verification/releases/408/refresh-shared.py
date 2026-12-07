"""Refresh the existing shared source bundle from verified adjacent inputs."""
from datetime import datetime, timezone
import argparse
import hashlib
import json
from pathlib import Path
import shutil

ROOT=Path(__file__).resolve().parents[3]
SHARED=ROOT.parent/'lianyi编程语言'
BUNDLE=ROOT/'_ci/shared-source'

def identity(path):
    data=path.read_bytes()
    return dict(bytes=len(data),sha256=hashlib.sha256(data).hexdigest())

parser=argparse.ArgumentParser()
parser.add_argument('--output',type=Path,required=True)
args=parser.parse_args()
args.output.mkdir(parents=True,exist_ok=False)
manifest_path=BUNDLE/'MANIFEST.json'
manifest=json.loads(manifest_path.read_text(encoding='utf-8-sig'))
paths=sorted(entry['path'] for entry in manifest['files'])
actual={'Cargo.toml','Cargo.lock'}
for path in (SHARED/'crates').rglob('*'):
    if path.is_symlink() or path.is_junction():
        raise ValueError(f'Reparse shared input: {path}')
    if path.is_file() and not any(part in {'target','__pycache__','.git'} for part in path.relative_to(SHARED).parts):
        actual.add(path.relative_to(SHARED).as_posix())
assert actual==set(paths),'Review the changed shared file set before bundling'
shutil.copy2(manifest_path,args.output/'manifest-before.json')
entries=[]
changed=[]
for relative in paths:
    source=SHARED/relative
    destination=BUNDLE/relative
    current=identity(source)
    if current!=identity(destination):
        backup=args.output/'before'/relative
        backup.parent.mkdir(parents=True,exist_ok=True)
        shutil.copy2(destination,backup)
        shutil.copy2(source,destination)
        changed.append(relative)
    assert identity(destination)==current
    entries.append(dict(path=relative,**current))
canonical=''.join(f"{entry['path']}\t{entry['bytes']}\t{entry['sha256']}\n" for entry in entries).encode('utf-8')
manifest.update(files=entries,source_snapshot=hashlib.sha256(canonical).hexdigest(),
    source_scope='Exact current shared manifests, lockfile and crate inputs for requirement408.')
manifest_path.write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+'\n',encoding='utf-8',newline='\n')
result=dict(requirements_version=408,status='passed',created_utc=datetime.now(timezone.utc).isoformat(),
    files=len(entries),changed_files=changed,source_snapshot=manifest['source_snapshot'],manifest=identity(manifest_path))
(args.output/'result.json').write_text(json.dumps(result,indent=2)+'\n',encoding='utf-8')
print(json.dumps(result))
