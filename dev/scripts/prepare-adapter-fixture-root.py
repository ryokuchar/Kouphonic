"""Prepare a small, isolated mapping root for selected synthetic decoder tests.

This is not a complete adapter test corpus. Output is a new child of local-private/fixture-maps;
original fixture keys are mapped beneath it, never written to original paths.
"""
from pathlib import Path, PurePosixPath
import argparse, hashlib, json, os, stat, zipfile
root=Path(__file__).resolve().parents[2]
p=argparse.ArgumentParser();p.add_argument('--output',required=True,type=Path);args=p.parse_args()
target=Path(os.path.abspath(root/args.output if not args.output.is_absolute() else args.output));allowed=Path(os.path.abspath(root/'local-private/fixture-maps'))
try:target.relative_to(allowed)
except ValueError:raise SystemExit('Output must be a fresh child of local-private/fixture-maps')
if target==allowed or target.exists():raise SystemExit('Output must be a fresh child of local-private/fixture-maps')
probe=target.parent
while probe!=root.parent:
 if probe.exists() and getattr(os.lstat(probe),'st_file_attributes',0)&stat.FILE_ATTRIBUTE_REPARSE_POINT:raise SystemExit('Reparse point in output path: '+str(probe))
 if probe==root:break
 probe=probe.parent
def digest(b):return hashlib.sha256(b).hexdigest().upper()
def pathkey(key):
 q=PurePosixPath(key)
 if q.is_absolute() or not q.parts or q.parts[0]!='dev' or '..' in q.parts:raise SystemExit('Unsafe key')
 return Path(*q.parts)
items={}
def add(key,data,size,h,source):
 if len(data)!=size or digest(data)!=h.upper():raise SystemExit('Identity mismatch: '+key)
 pathkey(key)
 if key in items:raise SystemExit('Duplicate key: '+key)
 items[key]=(data,{'original_key':key,'bytes':size,'sha256':h.upper(),'source':source})
recovery=json.loads((root/'dev/fixtures/final-input-recovery-20261108/IDENTITIES.json').read_text())
for x in recovery['files']:
 key=x['path']
 if key.startswith('dev/artifacts/playback-generalization-20261102-r1/'):
  add(key,(root/key).read_bytes(),x['bytes'],x['sha256'],key)
 elif key=='dev/fixtures/aac-presentation-boundary/legal-fractional-prefix.m4a':
  add(x['record']['original_path'],(root/key).read_bytes(),x['bytes'],x['sha256'],key)
q=json.loads((root/'dev/fixtures/validation-recovery-20261108/IDENTITIES.json').read_text())
for x in q['files']:
 if x['path'].endswith('/fixtures-qualified-r2/aac-mp4.m4a'):add(x['path'],(root/x['path']).read_bytes(),x['bytes'],x['sha256'],x['path'])
aacbase=root/'dev/fixtures/native-continuation-aac';aac=json.loads((aacbase/'INDEX.json').read_text())
for x in aac['files']:
 key='dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining/origin-fixtures-r1/'+x['file']
 add(key,(aacbase/x['file']).read_bytes(),x['bytes'],x['sha256'],'dev/fixtures/native-continuation-aac/'+x['file'])
idx=json.loads((root/'dev/fixtures/qualification-closure-20261108/INDEX.json').read_text());archive=root/'dev/fixtures/qualification-closure-20261108/objects.zip'
if archive.stat().st_size!=idx['archive_bytes'] or digest(archive.read_bytes())!=idx['archive_sha256']:raise SystemExit('Qualification archive mismatch')
names={f'encoded-c{i}-n32777-q960-canonical.opus' for i in (2,3)}
with zipfile.ZipFile(archive) as z:
 matches=[x for x in idx['references'] if PurePosixPath(x['original_key']).name in names]
 if len(matches)!=2 or {PurePosixPath(x['original_key']).name for x in matches}!=names:raise SystemExit('Opus entries missing or ambiguous')
 for x in matches:
  if x['storage']!='archive':raise SystemExit('Unexpected Opus storage')
  add(x['original_key'],z.read('objects/'+x['sha256']),x['bytes'],x['sha256'],'qualification-closure objects.zip')
if len(items)!=11:raise SystemExit('Unexpected fixture count: '+str(len(items)))
target.mkdir(parents=True,exist_ok=False)
for key,(data,record) in sorted(items.items()):
 dest=target/pathkey(key);dest.parent.mkdir(parents=True,exist_ok=True)
 with dest.open('xb') as f:f.write(data)
(target/'fixture-map.json').write_text(json.dumps({'scope':'selected synthetic fixtures only; not complete adapter qualification','files':[v[1] for k,v in sorted(items.items())]},indent=2)+'\n',encoding='utf-8')
print('Mapped',len(items),'verified fixtures beneath',target)
