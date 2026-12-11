"""GPL-3.0-only. Build a release adapter from an explicit frozen source workspace.

The input workspace has native/optional-ffmpeg/{Cargo.toml,Cargo.lock,...}.
Keep that preferred snapshot in the delivered source to avoid a circular graph:
the application embeds the output adapter hash; the adapter's host source
dependency is built from the separately recorded pre-binding input snapshot.
"""
from pathlib import Path
import argparse,hashlib,json,os,shutil,subprocess,sys
from private_output import private_output
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest().upper()
def write(p,v):
 with p.open('x',encoding='utf-8',newline='\n')as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n')
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--native',type=Path,required=True);p.add_argument('--source',type=Path,required=True);p.add_argument('--libclang',type=Path,required=True);p.add_argument('--cargo',type=Path,required=True);p.add_argument('--rustc',type=Path,required=True);p.add_argument('--run-name',required=True);p.add_argument('--vendor',type=Path,help='Cargo vendor directory for a checkout without bundled registry sources');a=p.parse_args();root=Path(__file__).resolve().parents[2];native=a.native.resolve();out=root/'local-private/native-builds'/a.run_name
 import re
 if not re.fullmatch('[A-Za-z0-9_-]+',a.run_name)or out.exists():raise ValueError('Fresh safe run required')
 out=private_output(out,area='native-builds',fresh=True)
 out.mkdir(parents=True);(out/'tmp').mkdir();env={k.upper():v for k,v in os.environ.items()};env.update({k.upper():v for k,v in json.loads((native/'build-environment.json').read_text()).items()})
 for k in ('CARGO_ENCODED_RUSTFLAGS','CL','_CL_','LINK','_LINK_'):env.pop(k,None)
 for k,q in {'CARGO_HOME':out/'cargo-home','CARGO_TARGET_DIR':out/'target','CARGO_BUILD_BUILD_DIR':out/'intermediates','TEMP':out/'tmp','TMP':out/'tmp'}.items():q.mkdir(exist_ok=True);env[k]=str(q)
 if a.vendor:
  vendor=a.vendor.resolve(strict=True)
  if not vendor.is_dir():raise ValueError('Cargo vendor source must be a directory')
  (Path(env['CARGO_HOME'])/'config.toml').write_text('[source.crates-io]\nreplace-with = "recipient-vendor"\n[source.recipient-vendor]\ndirectory = '+json.dumps(str(vendor))+'\n',encoding='utf-8')
 source=a.source.resolve()
 rust_flags=['-Ctarget-feature=+crt-static','-Clink-arg=/PDBALTPATH:%_PDB%']
 for directory, alias in ((root,'kouphonic'),(source,'adapter-source'),(out,'adapter-build')):
  rust_flags.extend(f'--remap-path-prefix={prefix}={alias}' for prefix in dict.fromkeys((str(directory),directory.as_posix())))
 if a.vendor:
  rust_flags.extend(f'--remap-path-prefix={prefix}=registry-source' for prefix in dict.fromkeys((str(vendor),vendor.as_posix())))
 env.pop('RUSTFLAGS',None)
 env.update(FFMPEG_DIR=str(native/'sdk'),FFMPEG_MATCHED_SOURCE=str(native/'ffmpeg-source'),LIBCLANG_PATH=str(a.libclang.resolve()),CARGO_ENCODED_RUSTFLAGS='\x1f'.join(rust_flags),RUSTC=str(a.rustc.resolve()),CARGO_NET_OFFLINE='true')
 native_tools=json.loads((native/'tools.json').read_text());cl_parent=Path(native_tools['cl.exe']['path']).parent
 env['PATH']=str(a.rustc.resolve().parent)+';'+str(cl_parent)+';'+env['PATH'];rows=[]
 for q in sorted(source.rglob('*')):
  if q.is_symlink()or q.is_junction():raise ValueError('Reparse adapter input')
  if q.is_file():rows.append({'path':q.relative_to(source).as_posix(),'bytes':q.stat().st_size,'sha256':sha(q)})
 write(out/'adapter-source-input.json',rows)
 tools={}
 for name,q in [('cargo',a.cargo.resolve()),('rustc',a.rustc.resolve()),('libclang',a.libclang.resolve()/'libclang.dll')]:tools[name]={'path':str(q),'sha256':sha(q)}
 tools['rustc_version']=subprocess.run([str(a.rustc.resolve()),'-Vv'],env=env,capture_output=True,text=True,check=True).stdout
 tools['cargo_version']=subprocess.run([str(a.cargo.resolve()),'-V'],env=env,capture_output=True,text=True,check=True).stdout
 sysroot=Path(subprocess.run([str(a.rustc.resolve()),'--print','sysroot'],env=env,capture_output=True,text=True,check=True).stdout.strip())
 tool_inputs={}
 for base in (sysroot/'bin',sysroot/'lib/rustlib/x86_64-pc-windows-msvc/lib',a.libclang.resolve()):
  tool_inputs[str(base)]=[{'path':q.relative_to(base).as_posix(),'bytes':q.stat().st_size,'sha256':sha(q)}for q in sorted(base.rglob('*'))if q.is_file()]
 write(out/'adapter-tool-inputs.json',tool_inputs)
 write(out/'adapter-tools.json',tools)
 args=[str(a.cargo.resolve()),'build','--locked','--offline','--release','--target','x86_64-pc-windows-msvc','--manifest-path',str(source/'native/optional-ffmpeg/Cargo.toml'),'-p','kouphonic-ffmpeg-adapter','--lib','--features','source-lifecycle']
 with(out/'adapter.log').open('xb')as log:r=subprocess.run(args,cwd=root,env=env,stdout=log,stderr=subprocess.STDOUT)
 record={'arguments':args,'exit_code':r.returncode,'original_wait_completed':True,'log_sha256':sha(out/'adapter.log'),'source_manifest_sha256':sha(out/'adapter-source-input.json'),'tools':tools,'flags':rust_flags,'sdk_files_sha256':sha(native/'sdk-files.json')}
 if r.returncode==0:
  dll=out/'target/x86_64-pc-windows-msvc/release/kouphonic_ffmpeg_adapter.dll';record['output']={'path':str(dll),'bytes':dll.stat().st_size,'sha256':sha(dll)}
  after=[{'path':q.relative_to(source).as_posix(),'bytes':q.stat().st_size,'sha256':sha(q)}for q in sorted(source.rglob('*'))if q.is_file()]
  if after!=rows:record['source_drift']=True;r.returncode=1
  write(out/'adapter-build-products.json',[{'path':q.relative_to(out).as_posix(),'bytes':q.stat().st_size,'sha256':sha(q)}for q in sorted((out/'target').rglob('*'))if q.is_file()])
 write(out/'adapter-result.json',record);print(json.dumps(record,indent=2));return r.returncode
if __name__=='__main__':sys.exit(main())
