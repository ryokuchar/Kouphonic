"""Build a test-only exact PE graph manifest; never changes production approval."""
import argparse, hashlib, json, pathlib, subprocess
p=argparse.ArgumentParser(); p.add_argument('--probe',type=pathlib.Path,required=True); p.add_argument('--output',type=pathlib.Path,required=True); p.add_argument('--sdk-identity',type=pathlib.Path,required=True); p.add_argument('dll',nargs=4,type=pathlib.Path); a=p.parse_args()
allowed={'kernel32.dll','ntdll.dll','msvcrt.dll','bcrypt.dll','advapi32.dll','ws2_32.dll','userenv.dll','api-ms-win-core-synch-l1-2-0.dll'}
if a.output.exists(): raise SystemExit('Output exists; preserve previous manifest')
nodes=[]
for path in sorted(a.dll,key=lambda x:x.name.lower()):
 data=path.read_bytes(); proc=subprocess.run([str(a.probe),'--inspect',str(path.resolve())],capture_output=True,text=True,check=True,timeout=30)
 nodes.append({'name':path.name.lower(),'sha256':hashlib.sha256(data).hexdigest().upper(),'bytes':len(data),'image':json.loads(proc.stdout),'dynamic':[]})
names={n['name'] for n in nodes}; outside=set()
for n in nodes:
 for i in n['image']['imports']:
  if i['dll'] not in names: outside.add(i['dll'])
 for v in n['image']['exports'].values():
  if v['forward']:
   dll=v['forward'].rsplit('.',1)[0].lower().removesuffix('.dll')+'.dll'
   if dll not in names: outside.add(dll)
if outside-allowed: raise SystemExit('Unreviewed imports: '+repr(sorted(outside-allowed)))
m={'set_id':'c-native-reconstruction-isolated-test','abi':2,'adapter':'kouphonic_ffmpeg_adapter.dll','nodes':nodes,'os':sorted(outside),'sdk_manifest_sha256':hashlib.sha256(a.sdk_identity.read_bytes()).hexdigest().upper()}
a.output.write_text(json.dumps(m,indent=2)+'\n',encoding='utf-8'); print('test manifest nodes',len(nodes),'OS imports',sorted(outside))
