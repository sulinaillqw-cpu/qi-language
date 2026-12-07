"""Prepare and independently verify the original full-capacity notes GUI case."""
import argparse
from contextlib import closing
import hashlib
import json
from pathlib import Path
import sqlite3

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('mode', choices=['prepare', 'verify'])
parser.add_argument('--fixture', required=True, type=Path)
parser.add_argument('--database', type=Path)
parser.add_argument('--export', type=Path)
parser.add_argument('--output', type=Path)
args = parser.parse_args()
expected = {'format_version': 1, 'next_id': 1001, 'records': [
    {'id': number, 'title': f'容量巡检{number:04d}😀', 'category': '设备',
     'status': 'resolved', 'notes': ' ' * 1999 + '😀'} for number in range(1, 1001)]}
if args.mode == 'prepare':
    with args.fixture.open('x', encoding='utf-8') as output:
        json.dump(expected, output, ensure_ascii=False)
else:
    if args.database is None or args.export is None or args.output is None:
        parser.error('verify requires --database, --export and --output')
    assert json.loads(args.fixture.read_text(encoding='utf-8')) == expected
    with closing(sqlite3.connect(args.database.resolve().as_uri() + '?mode=ro', uri=True)) as connection:
        assert connection.execute('PRAGMA quick_check').fetchone()[0] == 'ok'
        version, revision, payload = connection.execute(
            'SELECT storage_version,revision,payload FROM inspection_snapshot WHERE slot=1').fetchone()
    assert version == 1 and revision == 1
    assert json.loads(payload.decode('utf-8')) == expected
    assert json.loads(args.export.read_text(encoding='utf-8')) == expected
    result = {'requirements_version': 417, 'status': 'passed', 'records': 1000,
              'notes_scalars': 2000, 'revision': revision, 'storage_version': version,
              'full_database_and_export_match_fixture': True,
              'payload_sha256': hashlib.sha256(payload).hexdigest()}
    args.output.write_text(json.dumps(result, indent=2) + '\n', encoding='utf-8')
    print(json.dumps(result))
