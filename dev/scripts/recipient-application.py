"""GPL-3.0-only. Locked offline recipient application and ordinary-engine proof build."""
from pathlib import Path
import argparse,hashlib,json,os,subprocess,sys
from private_output import private_output
from public_build import RELEASE_LINK_ARGS, inspect_image, prepare_environment, public_repository, scan_patterns
import importlib.util
_spec=importlib.util.spec_from_file_location('recipient_export',Path(__file__).with_name('recipient-export.py'));_export=importlib.util.module_from_spec(_spec);_spec.loader.exec_module(_export);AREAS,TOP=_export.AREAS,_export.TOP
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest().upper()
def write(p,v):
 with p.open('x',encoding='utf-8',newline='\n')as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n')
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--native',type=Path,required=True);p.add_argument('--cargo',type=Path,required=True);p.add_argument('--rustc',type=Path,required=True);p.add_argument('--run-name',required=True);p.add_argument('--target-cache',type=Path);a=p.parse_args();root=Path(__file__).resolve().parents[2];out=private_output(root/'local-private/build'/a.run_name,area='build',fresh=True);out.mkdir(parents=True)
 env={k.upper():v for k,v in os.environ.items()};env.update({k.upper():v for k,v in json.loads((a.native/'build-environment.json').read_text()).items()});tools=json.loads((a.native/'tools.json').read_text());rust=a.rustc.resolve();cargo=a.cargo.resolve();env['PATH']=str(rust.parent)+';'+str(Path(tools['cl.exe']['path']).parent)+';'+env['PATH']
 env=prepare_environment(env)
 env.pop('CARGO_ENCODED_RUSTFLAGS',None)
 target=private_output(a.target_cache or out/'target',area='build')
 for k,q in {'CARGO_HOME':out/'cargo-home','CARGO_TARGET_DIR':target,'CARGO_BUILD_BUILD_DIR':out/'intermediates','TEMP':out/'tmp','TMP':out/'tmp'}.items():q.mkdir(parents=True,exist_ok=True);env[k]=str(q)
 rust_flags=['-Ctarget-feature=+crt-static','-Clink-arg=/PDBALTPATH:%_PDB%']
 for directory, alias in ((root,'kouphonic'),(out,'application-build'),(target,'application-target')):
  rust_flags.extend(f'--remap-path-prefix={prefix}={alias}' for prefix in dict.fromkeys((str(directory),directory.as_posix())))
 env.pop('RUSTFLAGS',None)
 env.update(RUSTC=str(rust),CARGO_ENCODED_RUSTFLAGS='\x1f'.join(rust_flags),CARGO_NET_OFFLINE='true',CARGO_BUILD_JOBS='4',RC=tools['rc.exe']['path'],CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=str(Path(tools['cl.exe']['path']).parent/'link.exe'))
 def source():
  paths=[]
  for rel in (*AREAS,*TOP,'vendor','third-party','native/build-inputs'):
   base=root/rel
   if base.is_file():paths.append(base)
   elif base.is_dir():paths.extend(q for q in base.rglob('*')if q.is_file()and '__pycache__'not in q.parts)
  return [{'path':q.relative_to(root).as_posix(),'bytes':q.stat().st_size,'sha256':sha(q)}for q in sorted(set(paths))]
 before=source();write(out/'source-inputs.json',before)
 record={'schema':1,'source_manifest_sha256':sha(out/'source-inputs.json'),'rustc':{'path':str(rust),'sha256':sha(rust),'version':subprocess.run([str(rust),'-Vv'],env=env,capture_output=True,text=True,check=True).stdout},'cargo':{'path':str(cargo),'sha256':sha(cargo)},'flags':rust_flags,'target':'x86_64-pc-windows-msvc','steps':[]}
 for name,extra in [('harness',['--manifest-path',str(root/'dev/verification/recipient-rebuild/harness/Cargo.toml'),'--bin','application_native_smoke']),('application',['--bin','Kouphonic','--features','portable'])]:
  command='rustc' if name=='application' else 'build'
  link_args=RELEASE_LINK_ARGS if name=='application' else ()
  args=[str(cargo),command,'--locked','--offline','--release','--target','x86_64-pc-windows-msvc',*extra,*link_args];log=out/(name+'.log')
  with log.open('xb')as f:r=subprocess.run(args,cwd=root,env=env,stdout=f,stderr=subprocess.STDOUT)
  row={'name':name,'arguments':args,'exit_code':r.returncode,'original_wait_completed':True,'log_sha256':sha(log)};record['steps'].append(row)
  if r.returncode:write(out/'RESULT.json',record);return r.returncode
  image=target/'x86_64-pc-windows-msvc/release'/('Kouphonic.exe'if name=='application'else'application_native_smoke.exe');row['image']={'path':str(image),'bytes':image.stat().st_size,'sha256':sha(image)}
  if name=='application':
   row['privacy']=inspect_image(image,scan_patterns(env),public_repository(env))
   if row['privacy']['findings']:
    record['status']='binary privacy check failed';write(out/'RESULT.json',record);return 1
 record['source_unchanged']=source()==before;record['status']='built'if record['source_unchanged']else'source drift';write(out/'RESULT.json',record);print(json.dumps(record,indent=2));return 0 if record['source_unchanged']else 1
if __name__=='__main__':sys.exit(main())
