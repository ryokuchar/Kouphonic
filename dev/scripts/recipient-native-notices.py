"""GPL-3.0-only. Refresh a recipient's native notice/source binding explicitly.

Original recorded notices must remain byte-identical in their original files.
This updates source hashes/ranges after recipient edits; it grants no publisher
approval or legal qualification. New or removed notice text needs separate review.
"""
from pathlib import Path
import argparse,hashlib,json
from native_notice_accounting import project_ranges
def digest(b):return hashlib.sha256(b).hexdigest()
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--apply',action='store_true');a=p.parse_args();root=Path(__file__).resolve().parents[2];q=root/'assets/licenses/native-source-notices.json';before=q.read_bytes();data=json.loads(before);observed=project_ranges(root);old=data['source_notices'];mapping={}
 for path,first,last,h in observed:mapping.setdefault((path,h),[]).append((first,last))
 if len(observed)!=len(old):raise ValueError('Notice additions/removals require explicit review; source terms are not inferred')
 for row in old:
  spans=mapping.get((row['path'],row['sha256']),[])
  if len(spans)!=1:raise ValueError('Original notice missing or ambiguous: '+row['path'])
  first,last=spans[0];row.update(first_line=first,last_line=last,source_sha256=digest((root/row['path']).read_bytes()))
 for row in data['build_evidence']:
  source=(root/row['path']).read_bytes();row['source_sha256']=digest(source)
  for name in row['unconditional_objects']:
   if name.encode()not in source:raise ValueError('Native object selection changed; review build configuration')
 data['source_notices'].sort(key=lambda row:(row['path'],row['first_line']))
 after=(json.dumps(data,ensure_ascii=False,indent=2)+'\n').encode()
 print(json.dumps({'before_sha256':digest(before),'after_sha256':digest(after),'original_notice_texts_preserved':True,'status':'applied'if a.apply else'preview; rerun --apply after reviewing your source changes'},indent=2))
 if a.apply:q.write_bytes(after)
if __name__=='__main__':main()
