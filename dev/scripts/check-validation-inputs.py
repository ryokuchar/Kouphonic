"""Check the selected restored validation inputs against the C-local identity index."""
from pathlib import Path,PurePosixPath,PureWindowsPath
import hashlib,json
root=Path(__file__).resolve().parents[2]
index=root/'dev/fixtures/validation-recovery-20261108/IDENTITIES.json';record=json.loads(index.read_text(encoding='utf-8'));bad=[];seen=set()
for row in record['files']:
 rel=PurePosixPath(row['path'])
 if rel.is_absolute() or '..' in rel.parts or not rel.parts or rel.parts[0]!='dev' or rel in seen:raise SystemExit('Unsafe or duplicate index path: '+str(rel))
 seen.add(rel);p=root.joinpath(*rel.parts)
 if not p.is_file():bad.append('missing '+str(rel));continue
 data=p.read_bytes()
 if len(data)!=row['bytes'] or hashlib.sha256(data).hexdigest().upper()!=row['sha256']:bad.append('identity mismatch '+str(rel))
for table,cols in [('dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r73-adts-profiles/MAX_PCE_CASES.tsv',(1,2,3)),('dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r70-vorbis-full-constructor/TAIL_CASES.tsv',(1,2))]:
 for line in (root/table).read_text(encoding='utf-8').splitlines():
  fields=line.split('\t')
  for n in cols:
   key=PureWindowsPath(fields[n]);parts=key.parts
   if key.drive or key.root or not parts or parts[0]!='dev' or '..' in parts or not root.joinpath(*parts).is_file():bad.append('missing or unsafe table path '+str(key))
print('Checked',len(record['files']),'indexed files and both case-table closures; failures:',len(bad))
for error in bad:print(error)
raise SystemExit(bool(bad))
