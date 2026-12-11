"""Verify/extract the deduplicated historical Opus PCM references without D.

Output is fresh and constrained under local-private/fixture-maps; original keys are mapped below
that output rather than written to their former paths. No files are overwritten.
"""
from pathlib import Path,PureWindowsPath
import argparse,hashlib,json,os,stat,zipfile
root=Path(__file__).resolve().parents[2];base=root/'dev/fixtures/opus-matrix'
p=argparse.ArgumentParser();g=p.add_mutually_exclusive_group(required=True);g.add_argument('--verify-only',action='store_true');g.add_argument('--output',type=Path);p.add_argument('--case');a=p.parse_args()
if a.case and a.verify_only:raise SystemExit('--case requires --output')
def digest(data):return hashlib.sha256(data).hexdigest().upper()
idx=json.loads((base/'pcm-reference-index.json').read_text(encoding='utf-8'));matrix_bytes=(base/'OPUS_MATRIX-original.json').read_bytes();matrix=json.loads(matrix_bytes)
if idx['format']!='kouphonic-opus-pcm-objects-v1' or digest(matrix_bytes)!=idx['matrix_sha256']:raise SystemExit('Matrix identity mismatch')
archive=base/'pcm-reference-objects.zip'
if archive.stat().st_size!=idx['archive_bytes'] or digest(archive.read_bytes())!=idx['archive_sha256']:raise SystemExit('Archive identity mismatch')
expected={(x['id'],role,x[role]['path'],x[role]['bytes'],x[role]['sha256'].upper()) for x in matrix for role in ('expected','independent_reference') if x.get(role)}
actual={(x['case_id'],x['role'],x['original_key'],x['bytes'],x['sha256']) for x in idx['references']}
if expected!=actual or len(actual)!=len(idx['references']):raise SystemExit('Reference index differs from matrix')
objects={};paths={}
for x in idx['references']:
 key=PureWindowsPath(x['original_key']);parts=key.parts
 if key.drive or key.root or not parts or parts[0].lower()!='dev' or any(v in ('..','.') for v in parts):raise SystemExit('Unsafe original key')
 rel=Path(*parts);old=paths.setdefault(rel,x['sha256'])
 if old!=x['sha256'] or x['object']!='objects/'+x['sha256']+'.f32':raise SystemExit('Conflicting reference identity')
 old=objects.setdefault(x['object'],(x['sha256'],x['bytes']))
 if old!=(x['sha256'],x['bytes']):raise SystemExit('Conflicting object identity')
if len(objects)!=idx['unique_objects'] or sum(n for _,n in objects.values())!=idx['unique_uncompressed_bytes']:raise SystemExit('Object counts differ')
with zipfile.ZipFile(archive) as z:
 infos=z.infolist()
 if len(infos)!=len(objects) or {x.filename for x in infos}!=set(objects):raise SystemExit('Unexpected archive entries')
 for info in infos:
  h,n=objects[info.filename]
  if info.file_size!=n or digest(z.read(info))!=h:raise SystemExit('Bad object '+info.filename)
 if a.verify_only:print('Verified',len(idx['references']),'references and',len(objects),'distinct PCM objects');raise SystemExit(0)
 target=Path(os.path.abspath(root/a.output if not a.output.is_absolute() else a.output));allowed=Path(os.path.abspath(root/'local-private/fixture-maps'))
 try:target.relative_to(allowed)
 except ValueError:raise SystemExit('Output must be a fresh directory beneath local-private/fixture-maps')
 if target==allowed or target.exists():raise SystemExit('Output must be a fresh child directory')
 probe=target.parent
 while probe!=root.parent:
  if probe.exists() and getattr(os.lstat(probe),'st_file_attributes',0)&stat.FILE_ATTRIBUTE_REPARSE_POINT:raise SystemExit('Reparse point in output path: '+str(probe))
  if probe==root:break
  probe=probe.parent
 selected=[x for x in idx['references'] if not a.case or x['case_id']==a.case]
 if not selected:raise SystemExit('Unknown case id')
 chosen={Path(*PureWindowsPath(x['original_key']).parts):x['sha256'] for x in selected}
 target.mkdir(parents=True,exist_ok=False)
 for rel,h in sorted(chosen.items(),key=lambda x:str(x[0])):
  dest=target/rel;dest.parent.mkdir(parents=True,exist_ok=True)
  with dest.open('xb') as f:f.write(z.read('objects/'+h+'.f32'))
 (target/'reference-map.json').write_text(json.dumps({'archive_sha256':idx['archive_sha256'],'references':selected},indent=2)+'\n',encoding='utf-8')
 print('Extracted',len(chosen),'original keys beneath',target,'; references',len(selected))
