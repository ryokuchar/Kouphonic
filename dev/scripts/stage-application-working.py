# GPL-3.0-only. Stage this working graph; no historical approval is edited.
from pathlib import Path
import sys,json,hashlib,shutil
R=Path(__file__).resolve().parents[2]
P=R/'dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-required-option-external-seek-r1'
sys.dont_write_bytecode=True
sys.path.insert(0,str(P/'support'))
from manifest import image
W=R/'dev/target/application-working';runtime=W/'runtime';native=runtime/'native/ffmpeg';native.mkdir(parents=True,exist_ok=True)
stages=[v.split('=',1)[1]for v in sys.argv if v.startswith('--native-stage=')]
assert len(stages)<=1
stage=stages[0]if stages else 'opus-avheap-r2'
assert stage and all(c in 'abcdefghijklmnopqrstuvwxyz0123456789-'for c in stage)
native_work=W/stage
if '--native' in sys.argv:
 p=R/'dev/target/native-required-option-init-attachments-r1/worker/release/kouphonic_ffmpeg_adapter.dll'
 if '--native' in sys.argv:p=native_work/'rust/release/kouphonic_ffmpeg_adapter.dll'
 graph=R/'native/optional-ffmpeg/host/src/source-set.json';old=graph.read_bytes();m=json.loads(old)
 backup=W/'before/source-set-initial.json'
 if not backup.exists():backup.write_bytes(old)
 m['nodes'][0]=dict(name=p.name,bytes=p.stat().st_size,sha256=hashlib.sha256(p.read_bytes()).hexdigest().upper(),image=image(p),dynamic=[])
 assert graph.read_bytes()==old
 graph.write_text(json.dumps(m,indent=2)+'\n')
 shutil.copyfile(p,native/p.name)
 # Other graph members are the unchanged matched SDK; the loader verifies all.
 for row in json.loads((P/'CANDIDATE_IMAGES.json').read_text())[1:]:
  source=Path(row['path']);source=native_work/'sdk/bin'/source.name if '--native' in sys.argv else source
  shutil.copyfile(source,native/source.name)
 if '--native' in sys.argv:
  for i,node in enumerate(m['nodes'][1:],1):
   source=native/node['name'];m['nodes'][i]=dict(name=source.name,bytes=source.stat().st_size,sha256=hashlib.sha256(source.read_bytes()).hexdigest().upper(),image=image(source),dynamic=node['dynamic'])
  inventory={p.relative_to(native_work/'sdk').as_posix():dict(bytes=p.stat().st_size,sha256=hashlib.sha256(p.read_bytes()).hexdigest().upper())for p in sorted((native_work/'sdk').rglob('*'))if p.is_file()}
  inventory_bytes=(json.dumps(inventory,indent=2)+'\n').encode();(native_work/'SDK_CURRENT.json').write_bytes(inventory_bytes);m['sdk_manifest_sha256']=hashlib.sha256(inventory_bytes).hexdigest().upper()
  graph.write_text(json.dumps(m,indent=2)+'\n')
 print('Bound current adapter to working graph; historical credentials unchanged.')
else:
 profile='release' if '--release' in sys.argv else 'debug'
 names=[x for x in sys.argv[1:]if not x.startswith('--')]or['application_native_smoke']
 for name in names:shutil.copyfile(R/f'dev/target/native-required-option-init-attachments-r1/worker/{profile}/{name}.exe',runtime/f'{name}.exe')
 print('Staged',', '.join(names),profile)
