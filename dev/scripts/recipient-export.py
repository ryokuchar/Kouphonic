"""GPL-3.0-only. Make a plain source extraction; no historical junctions or caches.

Explicit source areas include all application/build inputs. Missing diagnostic
inputs stay missing and are not acceptance. Review the export before distribution.
"""
from pathlib import Path
import argparse,hashlib,json,shutil,concurrent.futures
from private_output import private_output
from publication_inputs import PUBLIC_CORRESPONDENCE, is_local_project_input
AREAS=('src','crates','assets','native/optional-ffmpeg','native/recipient-correspondence','native/portable','native/ffmpeg-decoder-correctness','native/ffmpeg-guardfix','native/ffmpeg-guardfix-bounded','native/ffmpeg-pcmu8','dev/build','dev/scripts','dev/tests','dev/examples','dev/diagnostics','dev/verification','docs','.agents')
TOP=('Cargo.toml','Cargo.lock','build.rs','LICENSE','README.md','AGENTS.md','.gitattributes','.gitignore','.cargo/config.toml','recipient-expectation.json')
def digest(p):return hashlib.sha256(p.read_bytes()).hexdigest().upper()
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--source-root',type=Path);p.add_argument('--output',type=Path,required=True);p.add_argument('--vendor',type=Path,required=True);p.add_argument('--ffmpeg',type=Path,required=True);p.add_argument('--opus',type=Path,required=True);p.add_argument('--adapter-input',type=Path);a=p.parse_args();root=a.source_root.resolve()if a.source_root else Path(__file__).resolve().parents[2];out=a.output.absolute()
 out=private_output(out,area='native-builds',fresh=True)
 out.mkdir(parents=True);rows=[];copies=[]
 def copy(source,target,project=False):
  if project and is_local_project_input(source.relative_to(root)):return
  if source.is_symlink()or source.is_junction():raise ValueError('Reparse source '+str(source))
  if source.is_dir():
   if project and source.name=='target' and (source/'CACHEDIR.TAG').is_file():return
   target.mkdir(parents=True,exist_ok=True)
   for q in sorted(source.iterdir()):
    if q.name not in ('__pycache__','.git'):copy(q,target/q.name,project)
  elif source.is_file():
   copies.append((source,target))
 for rel in AREAS+TOP:
  source=root/rel
  if rel=='native/recipient-correspondence'and source.exists():
   for name in sorted(PUBLIC_CORRESPONDENCE):
    q=source/name
    if q.is_file():copy(q,out/rel/name,project=True)
  elif source.exists():copy(source,out/rel,project=True)
 public_identity=root/'native/optional-ffmpeg/host/src/recipient-build.json'
 if public_identity.exists():
  identity=json.loads(public_identity.read_text())
  if identity.get('schema')!=2:raise ValueError('Private build receipts cannot be exported; generate a public successor identity first')
 copy(a.vendor.resolve(),out/'vendor')
 copy(a.ffmpeg.resolve(),out/'native/build-inputs/source');copy(a.opus.resolve(),out/'native/build-inputs/opus-source')
 if a.adapter_input:copy(a.adapter_input.resolve(),out/'third-party/adapter-input')
 def transfer(pair):
  source,target=pair;target.parent.mkdir(parents=True,exist_ok=True);before=digest(source);shutil.copyfile(source,target)
  if digest(source)!=before or digest(target)!=before:raise ValueError('Concurrent edit '+str(source))
  return {'path':target.relative_to(out).as_posix(),'bytes':target.stat().st_size,'sha256':before}
 with concurrent.futures.ThreadPoolExecutor(max_workers=8)as pool:rows=list(pool.map(transfer,copies))
 import tomllib
 config=out/'.cargo/config.toml';original=config.read_text();configuration=tomllib.loads(original)
 replacement='\n[source.crates-io]\nreplace-with = "recipient-vendor"\n[source.recipient-vendor]\ndirectory = "vendor"\n'
 if 'source'in configuration:
  if configuration['source']!={'crates-io':{'replace-with':'recipient-vendor'},'recipient-vendor':{'directory':'vendor'}}:raise ValueError('Review existing Cargo source replacements')
  replacement=''
 config.write_text(original+replacement,newline='\n')
 rows=[r for r in rows if r['path']!='.cargo/config.toml'];rows.append({'path':'.cargo/config.toml','bytes':config.stat().st_size,'sha256':digest(config)})
 (out/'SOURCE-EXPORT.json').write_text(json.dumps({'schema':1,'scope':'Preferred project, native and registry rebuild inputs','files':sorted(rows,key=lambda x:x['path'])},indent=2)+'\n',newline='\n')
 print('Exported',len(rows),'files to',out)
if __name__=='__main__':main()
