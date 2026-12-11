"""GPL-3.0-only. Self-contained selected-package/native notice identity audit.

Uses delivered source, locks, exact-text catalog and offline Cargo metadata.
Does not assert semantic attribution completeness, linker retention or licensing
qualification. No private upstream receipts, cache, evidence or credentials.
"""
from pathlib import Path
import argparse,hashlib,json,os,re,subprocess,sys
from private_output import private_output
from native_notice_accounting import load_checked,verify_catalog
def digest(b):return hashlib.sha256(b).hexdigest()
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--root',type=Path,required=True);p.add_argument('--cargo',type=Path,required=True);p.add_argument('--run-name',required=True);a=p.parse_args();root=a.root.resolve();out=private_output(Path(__file__).resolve().parents[2]/'local-private/verification'/a.run_name,area='verification',fresh=True);out.mkdir(parents=True);env=os.environ.copy();env['CARGO_HOME']=str(out/'cargo-home');Path(env['CARGO_HOME']).mkdir();env['CARGO_NET_OFFLINE']='true';env['CARGO_TARGET_DIR']=str(out/'target');env['TEMP']=str(out/'tmp');env['TMP']=env['TEMP'];Path(env['TEMP']).mkdir()
 args=[str(a.cargo.resolve()),'metadata','--locked','--offline','--format-version','1','--filter-platform','x86_64-pc-windows-msvc'];r=subprocess.run(args,cwd=root,env=env,capture_output=True);(out/'metadata.json').write_bytes(r.stdout);(out/'metadata-stderr.log').write_bytes(r.stderr)
 if r.returncode:raise RuntimeError('Offline metadata failed: '+str(r.returncode))
 data=json.loads(r.stdout);catalog=json.loads((root/'assets/licenses/catalog.json').read_text());packages={x['id']:x for x in data['packages']};selected=set()
 # Metadata's unified feature graph includes development/build selections.
 # Cargo tree applies the catalog's explicit normal/no-proc-macro edge scope.
 tree_args=[str(a.cargo.resolve()),'tree','--locked','--offline','--target','x86_64-pc-windows-msvc','--edges','normal,no-proc-macro','--prefix','none','--format','{p}'];tree=subprocess.run(tree_args,cwd=root,env=env,capture_output=True);(out/'runtime-tree.txt').write_bytes(tree.stdout);(out/'runtime-tree-stderr.log').write_bytes(tree.stderr)
 if tree.returncode:raise RuntimeError('Runtime tree failed')
 keys={(m[1],m[2])for line in tree.stdout.decode().splitlines()if(m:=re.match(r'([^ ]+) v([^ ]+)',line))}
 selected={id for id,x in packages.items()if(x['name'],x['version'])in keys}
 selected|={id for id,x in packages.items()if x['name']=='i-slint-compiler'}
 entries={(x['name'],x['version']):x for x in catalog['entries']};checked=[]
 for id in sorted(selected):
  package=packages[id]
  if package['name'].startswith('kouphonic'):continue
  key=(package['name'],package['version']);entry=entries[key];manifest=Path(package['manifest_path'])
  assert digest(manifest.read_bytes())==entry['manifest_sha256'],key
  assert package['license']==entry['expression'],key
  checked.append({'name':key[0],'version':key[1],'manifest_sha256':entry['manifest_sha256']})
 for h,row in catalog['objects'].items():
  b=(root/'assets/licenses/text'/(h+'.txt')).read_bytes();assert digest(b)==h and len(b)==row['bytes']
 for source,binding in [('Cargo.toml','binding-cargo.toml'),('Cargo.lock','binding-cargo.lock'),('native/optional-ffmpeg/host/src/source-set.json','binding-native.json')]:assert(root/source).read_bytes()==(root/'assets/licenses'/binding).read_bytes()
 assert catalog['cargo_lock_sha256']==digest((root/'Cargo.lock').read_bytes())
 assert catalog['native_graph_sha256']==digest((root/'native/optional-ffmpeg/host/src/source-set.json').read_bytes())
 native=load_checked(root);verify_catalog(catalog,native,root);assert catalog['native_source_notices_sha256']==digest((root/'assets/licenses/native-source-notices.json').read_bytes())
 result={'status':'passed','metadata_exit_code':r.returncode,'arguments':args,'packages':checked,'exact_text_objects':len(catalog['objects']),'native_project_notice_spans':len(native['source_notices']),'qualification':'Selected dependency/source identity audit only; semantic attribution, linker retention and legal qualification remain separate'}
 (out/'RESULT.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps({k:v for k,v in result.items()if k!='packages'},indent=2));return 0
if __name__=='__main__':sys.exit(main())
