"""GPL-3.0-only. Freeze explicit preferred adapter/shared-parser source inputs.

The snapshot is delivered as third-party/adapter-input and is independent of
the application's subsequently generated graph. No private source is consulted.
"""
from pathlib import Path
import argparse,concurrent.futures,hashlib,json,shutil
from private_output import private_output
from publication_inputs import is_local_project_input
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--output',type=Path,required=True);a=p.parse_args();root=Path(__file__).resolve().parents[2];out=private_output(a.output,area='native-builds',fresh=True);out.mkdir(parents=True);pairs=[]
 for rel in ('native/optional-ffmpeg','crates/decoder-core-r15','dev/tests','dev/diagnostics','dev/examples'):
  for q in sorted((root/rel).rglob('*')):
   if is_local_project_input(q.relative_to(root)):continue
   if q.is_symlink()or q.is_junction():raise ValueError('Reparse source')
   if q.is_file()and not {'.git','target','__pycache__'}.intersection(q.relative_to(root/rel).parts):pairs.append(q)
 def copy(q):
  rel=q.relative_to(root);dest=out/rel;dest.parent.mkdir(parents=True,exist_ok=True);before=hashlib.sha256(q.read_bytes()).hexdigest();shutil.copyfile(q,dest)
  if hashlib.sha256(q.read_bytes()).hexdigest()!=before or hashlib.sha256(dest.read_bytes()).hexdigest()!=before:raise ValueError('Source changed during snapshot')
  return {'path':rel.as_posix(),'bytes':dest.stat().st_size,'sha256':before}
 with concurrent.futures.ThreadPoolExecutor(max_workers=8)as pool:rows=list(pool.map(copy,pairs))
 (out/'ADAPTER-INPUT.json').write_text(json.dumps({'schema':1,'files':rows},indent=2)+'\n');print('Frozen',len(rows),'preferred source files')
if __name__=='__main__':main()
