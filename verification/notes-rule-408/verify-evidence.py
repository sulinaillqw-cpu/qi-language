"""Verify stored inspection results and the required notes-rule capacity cases."""
import argparse
import hashlib
import json
from pathlib import Path
import sqlite3

parser=argparse.ArgumentParser()
parser.add_argument('directory',type=Path)
args=parser.parse_args()
directory=args.directory.resolve(strict=True)
report=json.loads((directory/'report.json').read_bytes())
checks={}
checks['requirement_408']=report['requirement']==408
checks['no_test_failures']=report['failures']==[]
profile=report['profile']
checks['bounded_product_profile']=(profile['max_instructions']==100_000_000
    and profile['max_work']==320_000_000 and profile['values']['max_work']==600_000_000
    and profile['operation_timeout_ms']==60_000)
rules={step['shape']:step for step in report['steps'] if step['operation']=='rule_enabled_import'}
for shape in ['trailing_nonblank','middle_nonblank','carriage_return_prefix']:
    step=rules[shape]
    checks[shape+'_accepted']=step.get('outcome')=='accepted' and step.get('full_snapshot_comparison') is True
    usage=step.get('usage',{})
    checks[shape+'_within_budget']=(usage.get('execution',{}).get('work',320_000_001)<=320_000_000
        and usage.get('execution',{}).get('instructions',100_000_001)<=100_000_000
        and usage.get('runtime_values',{}).get('work',600_000_001)<=600_000_000
        and usage.get('output_values') is not None)
checks['all_ascii_whitespace_rejected']=rules['ascii_whitespace_only'].get('outcome')=='ResolutionNotesRequired'
rejected={step['operation']:step for step in report['steps'] if step.get('expected_code')}
checks['ten_rejected_operations_preserve_data']=len(rejected)==10 and all(
    step['outcome']==step['expected_code'] and step['full_snapshot_and_sqlite_payload_unchanged']
    for step in rejected.values())
checks['rule_title_error_precedence']=rejected['rule_invalid_title_precedence']['outcome']=='InvalidTitle'

maximum=dict(title='😀'*120,category='😀'*40,status='open',notes='😀'*2000)
mixed=dict(title='e\u0301'*60,category='e\u0301'*20,status='resolved',notes='😀e\u0301\r\n'*400)
base_expected=dict(format_version=1,next_id=1001,records=[dict(id=i,**(mixed if i==500 else maximum)) for i in range(1,1001)])
rule_draft=dict(title=' '*119+'😀',category='\t'*39+'😀',status='resolved',notes=' '*1999+'😀')
rule_expected=dict(format_version=1,next_id=1001,records=[dict(id=i,**rule_draft) for i in range(1,1001)])
rule_expected['records'][499]['notes']=' \t\r\n'*250+'\u0301'+' '*999
files=[]
for name,expected,revision,subdir,export_name,payload_name in [
    ('default',base_expected,3,'product-session','exported-1000.json','sqlite-payload-after-reopen.json'),
    ('rule_enabled',rule_expected,2,'notes-rule-session','notes-rule-exported-1000.json','notes-rule-payload-after-reopen.json'),
]:
    exported=json.loads((directory/export_name).read_bytes())
    captured=json.loads((directory/payload_name).read_bytes())
    database=directory/subdir/'inspection.sqlite3'
    connection=sqlite3.connect(database.as_uri()+'?mode=ro',uri=True)
    try:
        actual_revision,payload=connection.execute('SELECT revision,payload FROM inspection_snapshot WHERE slot=1').fetchone()
        quick=connection.execute('PRAGMA quick_check').fetchone()[0]
        rows=connection.execute('SELECT count(*) FROM inspection_snapshot').fetchone()[0]
    finally:
        connection.close()
    checks[name+'_complete_fields']=exported==captured==json.loads(payload)==expected
    checks[name+'_revision_and_integrity']=actual_revision==revision and rows==1 and quick=='ok'
    for path in [database,directory/export_name,directory/payload_name]:
        data=path.read_bytes()
        files.append(dict(path=str(path),bytes=len(data),sha256=hashlib.sha256(data).hexdigest()))
output=directory/'independent-check.json'
assert not output.exists()
result=dict(requirements_version=408,status='passed' if all(checks.values()) else 'failed',
    checks=checks,passed=sum(checks.values()),failed=len(checks)-sum(checks.values()),files=files)
output.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
print(json.dumps(dict(status=result['status'],passed=result['passed'],failed=result['failed']),ensure_ascii=True))
raise SystemExit(0 if result['status']=='passed' else 1)
