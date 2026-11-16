"""Read committed snapshots and hold a bounded read transaction for GUI acceptance."""
import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import time


def write(path, value):
    temporary = path.with_name(path.name + '.tmp')
    with temporary.open('x', encoding='utf-8') as output:
        output.write(json.dumps(value, ensure_ascii=True, indent=2) + '\n')
    os.replace(temporary, path)


def snapshot(connection):
    assert connection.execute('PRAGMA quick_check').fetchone()[0] == 'ok'
    version, revision, payload = connection.execute(
        'SELECT storage_version,revision,payload FROM inspection_snapshot WHERE slot=1').fetchone()
    assert isinstance(payload, bytes)
    return {'storage_version': version, 'revision': revision,
            'payload_sha256': hashlib.sha256(payload).hexdigest(),
            'snapshot': json.loads(payload.decode('utf-8'))}


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('mode', choices=['read', 'hold'])
parser.add_argument('--database', required=True, type=Path)
parser.add_argument('--output', required=True, type=Path)
parser.add_argument('--ready', type=Path)
parser.add_argument('--release', type=Path)
parser.add_argument('--max-seconds', type=float, default=120)
args = parser.parse_args()
if args.mode == 'hold' and (args.ready is None or args.release is None):
    parser.error('hold requires --ready and --release')
with closing(sqlite3.connect(args.database.resolve().as_uri() + '?mode=ro', uri=True, timeout=2)) as connection:
    if args.mode == 'read':
        result = {'status': 'passed', **snapshot(connection)}
    else:
        assert connection.execute('PRAGMA journal_mode').fetchone()[0].lower() == 'delete'
        connection.execute('BEGIN')
        before = snapshot(connection)
        write(args.ready, {'status': 'ready', 'lock': 'SHARED', 'pid': os.getpid(), 'stored': before})
        deadline = time.monotonic() + args.max_seconds
        while not args.release.exists():
            if time.monotonic() >= deadline:
                raise TimeoutError('bounded shared-reader release handshake expired')
            time.sleep(0.05)
        connection.execute('ROLLBACK')
        result = {'status': 'released', 'pid': os.getpid(), 'stored_before': before}
write(args.output, result)
print(json.dumps(result, ensure_ascii=True))
