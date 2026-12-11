"""GPL-3.0-only. Fresh headless ordinary-decoder modified-library/tamper proof.

No UI or physical endpoint. The application engine, decoder owners, original
joins and accounting run through the existing deterministic-output controls.
"""
from pathlib import Path
import argparse,hashlib,importlib.util,json,os,shutil,subprocess,sys
from private_output import private_output
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest().upper()
def write(p,v):
 with p.open('x',encoding='utf-8',newline='\n')as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n')
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--native',type=Path,required=True);p.add_argument('--adapter',type=Path,required=True);p.add_argument('--exe',type=Path,required=True);p.add_argument('--version-suffix',required=True);p.add_argument('--run-name',required=True);a=p.parse_args();root=Path(__file__).resolve().parents[2];out=private_output(root/'local-private/verification'/a.run_name,area='verification',fresh=True);out.mkdir(parents=True)
 spec=importlib.util.spec_from_file_location('recipient_fixture',Path(__file__).with_name('recipient-fixture.py'));fixture=importlib.util.module_from_spec(spec);spec.loader.exec_module(fixture);flac,pcm,matrix=fixture.generate();f=out/'fixtures';f.mkdir()
 for name,data in [('recipient.flac',flac),('recipient.s16',pcm),('RECIPIENT.json',matrix)]: (f/name).write_bytes(data)
 graph_path=root/'native/optional-ffmpeg/host/src/source-set.json';graph=json.loads(graph_path.read_text());record={'schema':1,'scope':'One synthetic FLAC profile, ordinary application engine; no device, UI, clean-Windows or legal qualification','graph_sha256':sha(graph_path),'exe_sha256':sha(a.exe),'version_suffix':a.version_suffix,'runs':[]}
 try:
  for mode in ('positive','tampered'):
   install=out/mode;runtime=install/'native/ffmpeg';runtime.mkdir(parents=True);exe=install/'application_native_smoke.exe';shutil.copyfile(a.exe,exe)
   for node in graph['nodes']:
    source=a.adapter if node['name']=='kouphonic_ffmpeg_adapter.dll'else a.native/'sdk/bin'/node['name']
    if source.stat().st_size!=node['bytes']or sha(source)!=node['sha256']:raise ValueError('Unbound staging input '+node['name'])
    shutil.copyfile(source,runtime/node['name'])
   if mode=='tampered':
    q=runtime/'avutil-60.dll';data=bytearray(q.read_bytes());data[-1]^=1;q.write_bytes(data);record['tampered_sha256']=sha(q)
   (install/'tmp').mkdir();env=os.environ.copy();env.update(TEMP=str(install/'tmp'),TMP=str(install/'tmp'),KOUPHONIC_PROFILE_EXPECTATION=str(root/'recipient-expectation.json'),KOUPHONIC_PROFILE_FIXTURES=str(f),KOUPHONIC_RECIPIENT_VERSION_SUFFIX=a.version_suffix)
   args=[str(exe),'codecs',str(f/'RECIPIENT.json')]if mode=='positive'else[str(exe),'admission-negative']
   stdout=install/'stdout.log';stderr=install/'stderr.log'
   with stdout.open('xb')as so,stderr.open('xb')as se:
    process=subprocess.Popen(args,cwd=install,env=env,stdout=so,stderr=se);exit_code=process.wait()
   run={'mode':mode,'pid':process.pid,'exit_code':exit_code,'original_wait_completed':True,'stdout_sha256':sha(stdout),'stderr_sha256':sha(stderr),'arguments':args};record['runs'].append(run)
   if exit_code:raise RuntimeError(mode+' failed; retained logs')
   value=json.loads(stdout.read_text().splitlines()[-1]);run['result']=value
   if mode=='positive':
    assert len(value['checks'])==6 and value['original_application_owners']and value['normal_startup']
    assert value['recipient_version'].endswith(a.version_suffix)
    assert value['native_shared_heap']['live_bytes']==value['native_shared_heap']['pending_bytes']==0
    assert value['native_shared_heap']['commits']==value['native_shared_heap']['credits']
    assert value['native_typed_heap']['live_bytes']==value['native_typed_heap']['pending_bytes']==value['native_typed_heap']['active_task_source']==0
    assert value['native_typed_heap']['allocations']==value['native_typed_heap']['frees']
   else:assert value['tampering_refused_before_decoder']and'Hash/set mismatch'in value['reason']
  record['status']='passed'
 except BaseException as e:record.update(status='failed',error=repr(e));raise
 finally:write(out/'RESULT.json',record)
 print(json.dumps(record,indent=2));return 0
if __name__=='__main__':sys.exit(main())
