"""Verify or extract hash-bound historical qualification inputs, without D.

Extraction preserves original keys under a fresh dev/target child and never
writes back to historical paths. Pass --matrix or --key to limit output.
"""
from pathlib import Path, PureWindowsPath
import argparse, hashlib, json, os, stat, zipfile
root=Path(__file__).resolve().parents[2]
base=root/'dev/fixtures/qualification-closure-20261108'
idx=json.loads((base/'INDEX.json').read_text(encoding='utf-8'))
def sha(b):return hashlib.sha256(b).hexdigest().upper()
def safe(key):
 p=PureWindowsPath(key)
 if p.drive or p.root or not p.parts or p.parts[0].lower()!='dev' or any(x in ('.','..') for x in p.parts):raise SystemExit('Unsafe key: '+key)
 return Path(*p.parts)
if idx['format']!='kouphonic-qualification-closure-v1':raise SystemExit('Unknown index format')
for path,h in idx['matrix_sha256'].items():
 if sha((root/safe(path)).read_bytes())!=h:raise SystemExit('Matrix changed: '+path)
# Reconstruct all recorded identity-bearing references from the bound matrices.
expected={}
def add(k,n,h,origin):
 if not isinstance(k,str) or not isinstance(n,int) or not isinstance(h,str) or len(h)!=64:return
 p=PureWindowsPath(k)
 if p.drive or p.root or not p.parts or p.parts[0].lower()!='dev' or '..' in p.parts:return
 key='/'.join(p.parts);entry=(n,h.upper())
 if key in expected and expected[key][0]!=entry:raise SystemExit('Conflicting matrix identity: '+key)
 expected.setdefault(key,(entry,set()))[1].add(origin)
def walk(v,origin):
 if isinstance(v,list):
  for x in v:walk(x,origin)
 elif isinstance(v,dict):
  add(v.get('path'),v.get('bytes'),v.get('sha256'),origin)
  add(v.get('reference'),v.get('reference_bytes'),v.get('reference_sha256'),origin)
  for x in v.values():walk(x,origin)
for m in idx['matrix_sha256']:walk(json.loads((root/safe(m)).read_text(encoding='utf-8')),m)
refs={}
for x in idx['references']:
 key=x['original_key'];safe(key)
 if key in refs:raise SystemExit('Duplicate key '+key)
 refs[key]=x
 if key not in expected or expected[key]!=((x['bytes'],x['sha256']),set(x['matrices'])):raise SystemExit('Reference differs from matrix: '+key)
if set(refs)!=set(expected):raise SystemExit('Incomplete matrix reference index')
for x in idx['direct']:
 p=root/safe(x['path']);data=p.read_bytes()
 if len(data)!=x['bytes'] or sha(data)!=x['sha256']:raise SystemExit('Direct file changed: '+x['path'])
oldidx=json.loads((root/'dev/fixtures/opus-matrix/pcm-reference-index.json').read_text(encoding='utf-8'))
oldobjects={x['sha256']:x['object'] for x in oldidx['references']}
newarchive=base/'objects.zip';oldarchive=root/'dev/fixtures/opus-matrix/pcm-reference-objects.zip';supparchive=base/'provider-extension-objects.zip'
if newarchive.stat().st_size!=idx['archive_bytes'] or sha(newarchive.read_bytes())!=idx['archive_sha256']:raise SystemExit('New archive mismatch')
if sha(oldarchive.read_bytes())!=idx['opus_archive_sha256'] or idx['opus_archive_sha256']!=oldidx['archive_sha256']:raise SystemExit('Opus archive mismatch')
if supparchive.stat().st_size!=idx['supplement_archive_bytes'] or sha(supparchive.read_bytes())!=idx['supplement_archive_sha256']:raise SystemExit('Provider supplement mismatch')
p=argparse.ArgumentParser();g=p.add_mutually_exclusive_group(required=True);g.add_argument('--verify-only',action='store_true');g.add_argument('--output',type=Path);p.add_argument('--matrix',help='Substring of matrix path');p.add_argument('--key',help='Exact original key, slash or backslash');a=p.parse_args()
if a.verify_only and (a.matrix or a.key):raise SystemExit('Selection requires --output')
objects={}
for x in refs.values():
 h=x['sha256']; identity=(x['bytes'],x['storage'])
 if h in objects and objects[h]!=identity:raise SystemExit('Conflicting object '+h)
 objects[h]=identity
with zipfile.ZipFile(newarchive) as nz,zipfile.ZipFile(oldarchive) as oz,zipfile.ZipFile(supparchive) as sz:
 names={x.filename for x in nz.infolist()}
 if len(nz.infolist())!=len(names) or names!={'objects/'+h for h,(n,s) in objects.items() if s=='archive'}:raise SystemExit('New archive entries differ from index')
 names={x.filename for x in sz.infolist()}
 if len(sz.infolist())!=len(names) or names!={'objects/'+h for h,(n,s) in objects.items() if s=='supplement'}:raise SystemExit('Supplement entries differ from index')
 def data(h):
  n,s=objects[h]
  if s=='archive':b=nz.read('objects/'+h)
  elif s=='supplement':b=sz.read('objects/'+h)
  elif s=='opus' and h in oldobjects:b=oz.read(oldobjects[h])
  else:raise SystemExit('Unknown object source '+h)
  if len(b)!=n or sha(b)!=h:raise SystemExit('Object identity mismatch '+h)
  return b
 for h in objects:data(h)
 if a.verify_only:
  print('Verified',len(refs),'matrix paths,',len(objects),'distinct identities and',len(idx['direct']),'direct files');raise SystemExit(0)
 target=Path(os.path.abspath(root/a.output if not a.output.is_absolute() else a.output));allowed=Path(os.path.abspath(root/'local-private/fixture-maps'))
 try:target.relative_to(allowed)
 except ValueError:raise SystemExit('Output must be a fresh child of local-private/fixture-maps')
 if target==allowed or target.exists():raise SystemExit('Output must be a fresh child of local-private/fixture-maps')
 probe=target.parent
 while probe!=root.parent:
  if probe.exists() and getattr(os.lstat(probe),'st_file_attributes',0)&stat.FILE_ATTRIBUTE_REPARSE_POINT:raise SystemExit('Reparse point in output path: '+str(probe))
  if probe==root:break
  probe=probe.parent
 selected=[x for x in refs.values() if (not a.matrix or any(a.matrix.lower() in m.lower() for m in x['matrices'])) and (not a.key or x['original_key'].lower()==a.key.replace('\\','/').lower())]
 if not selected:raise SystemExit('No matching paths')
 target.mkdir(parents=True,exist_ok=False)
 for x in selected:
  dest=target/safe(x['original_key']);dest.parent.mkdir(parents=True,exist_ok=True)
  with dest.open('xb') as f:f.write(data(x['sha256']))
 (target/'reference-map.json').write_text(json.dumps({'index_sha256':sha((base/'INDEX.json').read_bytes()),'references':selected},indent=2)+'\n',encoding='utf-8')
 print('Extracted',len(selected),'keys under',target)
