# SPDX-License-Identifier: GPL-3.0-only
"""One-shot compatible-header/mapping continuation. Component agreement only;
independent official codec proof is reused only for the identical archive."""
from pathlib import Path
from array import array
import hashlib,json,struct,subprocess,shutil,runpy,math
R=Path(__file__).resolve().parents[2]
W=R/'dev/target/application-working/opus-headers-r1'
N=R/'dev/target/application-working/opus-avheap-r2'
shared=runpy.run_path(str(R/'dev/scripts/application-opus-multichannel-inputs.py'))
packets,change,ORDER=shared['packets'],shared['header_change'],shared['ORDER']
sha=lambda b:hashlib.sha256(b).hexdigest().upper()
def record(p):
 b=p.read_bytes();return dict(path=p.relative_to(R).as_posix(),bytes=len(b),sha256=sha(b))
def save(n,v):
 with (W/n).open('x',encoding='utf8') as f:json.dump(v,f,indent=2)
def run(n,args):
 with (W/(n+'.log')).open('xb') as log:
  p=subprocess.Popen([str(x) for x in args],cwd=R,stdout=log,stderr=subprocess.STDOUT);code=p.wait()
 save(n+'-result.json',dict(original_pid=p.pid,original_wait_completed=True,exit_code=code));assert code==0,n
def page(packet,seq,granule,flags):
 laces=bytes([255]*(len(packet)//255)+[len(packet)%255]);assert len(laces)<=255
 b=bytearray(b'OggS'+bytes([0,flags])+struct.pack('<QII',granule,0x4b505633,seq)+bytes(4)+bytes([len(laces)])+laces+packet);crc=0
 for x in b:
  crc^=x<<24
  for _ in range(8):crc=((crc<<1)^(0x04c11db7 if crc&0x80000000 else 0))&0xffffffff
 b[22:26]=crc.to_bytes(4,'little');return bytes(b)
def self_delimit(p):
 # RFC6716 Appendix B code0, independently generated transport framing.
 assert p[0]&3==0;n=len(p)-1;assert n<=1275
 length=bytes([n]) if n<252 else bytes([252+(n&3),(n-252-(n&3))//4])
 return p[:1]+length+p[1:]
def main():
 assert (W/'BEFORE.json').exists() and not (W/'reference').exists()
 out=W/'reference';out.mkdir();shutil.copyfile(N/'sdk/bin/avutil-60.dll',out/'avutil-60.dll')
 archive=N/'opus-sdk/lib/opus.lib';assert record(archive)['sha256']=='0048F31B80D2C43A00FB00C6AA3EC097960A19DC1420E25AAEE4DB1223CCAE2B'
 cl=['cl','/nologo','/std:c17','/W4','/WX','/O2','/MT','/I'+str(N/'opus-sdk/include/opus'),'/I'+str(R/'native/optional-ffmpeg/c-heap'),str(R/'dev/tests/opus_headers_pcm.c'),str(archive),str(N/'sdk/lib/avutil.lib'),'/Fo'+str(out/'capture.obj'),'/Fe'+str(out/'capture.exe')]
 cmd=W/'reference-build.cmd';cmd.write_text('@echo off\ncall "%ProgramFiles%\\Microsoft Visual Studio\\18\\Community\\VC\\Auxiliary\\Build\\vcvars64.bat" >nul\nif errorlevel 1 exit /b 1\n'+subprocess.list2cmdline(cl)+'\nexit /b %errorlevel%\n');run('reference-build',['cmd.exe','/d','/c',cmd])
 m=json.loads((R/'dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/ordinary-provider-preparation-r16/OPUS_MATRIX.json').read_text());by={x['id']:x for x in m};rows=[];captures=[]
 def add(name,data,frames,targets=None):
  media=out/(name+'.opus');media.write_bytes(data);stream=packets(data);h=stream[0];channels=h[9];pre=int.from_bytes(h[10:12],'little')
  binary=out/(name+'.bin');binary.write_bytes(struct.pack('<I',len(h))+h+b''.join(struct.pack('<I',len(p))+p for p in stream[2:]));raw=out/(name+'-raw.f32');run(name+'-component',[out/'capture.exe',binary,raw])
  b=raw.read_bytes();width=4*channels;retained=b[pre*width:(pre+frames)*width];assert len(retained)==frames*width
  # Copy sample bytes in declared-to-native speaker order; no fitted transform.
  presented=out/(name+'-presented.f32');presented.write_bytes(b''.join(retained[i+4*j:i+4*j+4] for i in range(0,len(retained),width) for j in ORDER[channels-1]));values=array('f',presented.read_bytes());assert all(math.isfinite(x) for x in values)
  row=dict(id=name,media=record(media),oracle=record(presented),repr='F32',rate=48000,channels=channels,bits=32,tolerance=0.0,relative_rms=0.0,targets=targets or [0,frames],reference_scope='Exact configured component; independent official codec proof remains separate')
  rows.append(row);captures.append(dict(id=name,header=h.hex() if len(h)<=29 else h[:29].hex(),header_bytes=len(h),header_sha256=sha(h),media=record(media),packet_stream=record(binary),raw=record(raw),presented=record(presented),component_heap=json.loads((W/(name+'-component.log')).read_text()),zero_output=all(x==0 for x in values),raw_peak=max(map(abs,array('f',b)),default=0)))
 def original(name):
  row=by[name];p=R/row['media']['path'];assert record(p)['sha256']==row['media']['sha256'];return row,p.read_bytes()
 for name in ['map-c1-mixed','map-c2-reverse','map-c3-duplicate','map-c4-forward','map-c5-reverse','map-c6-mixed','map-c7-silent','map-c8-mixed']:
  row,data=original(name);frames=row['expected_spec']['presentation_frames'];add(name,data,frames,[0,1,frames-1,frames] if name=='map-c8-mixed' else None)
 for c,kind in [(2,'swap'),(3,'swap'),(8,'duplicate'),(8,'silent')]:
  row,data=original(f'encoded-c{c}-n32777-q960-canonical')
  def mutate(h):
   if kind=='swap':h[21],h[22]=h[22],h[21]
   else:h[22]=h[21] if kind=='duplicate' else 255
  add(f'canonical-count-c{c}-{kind}',change(data,mutate),32777)
 base,data=original('encoded-c2-n32777-q960-canonical')
 for gain in [-32768,32767,-7680,7680,-257,257]:add(f'gain-q{gain}',change(data,lambda h:h.__setitem__(slice(16,18),struct.pack('<h',gain))),32777)
 for skip in [0,1,311,3840,65535]:
  row,data=original(f'preskip-{skip}');n=row['expected_spec']['presentation_frames'];add(f'preskip-{skip}',data,n,[0,n//2,n])
 for name in ['minor-c2-v0-e1','minor-c3-v2-e333','minor-c8-v15-e64995','family0-c1-v2','family0-c2-v15']:
  row,data=original(name);add(name,data,row['expected_spec']['presentation_frames'])
 mono=packets(original('encoded-c1-n32777-q960-canonical')[1]);stereo=packets(original('encoded-c2-n32777-q960-canonical')[1]);mp=mono[2];sp=min(stereo[2:],key=len)
 for name,streams,coupled,mapping,audio in [('max-mono-255',255,0,[254],self_delimit(mp)*254+mp),('max-coupled-127',128,127,[0,1,253,254,255,252,2,200],self_delimit(sp)*127+mp)]:
  c=len(mapping);h=bytearray(stereo[0][:21]);h[9]=c;h[19]=streams;h[20]=coupled;h[21:]=bytes(mapping);h[10:12]=struct.pack('<H',312);h[16:18]=bytes(2)
  media=page(bytes(h),0,0,2)+page(mono[1],1,0,0)+page(audio,2,328,4);assert len(audio)<=65536;add(name,media,16,[0,7,16])
 # Two inherited canonical controls; do not repeat the accepted full matrix.
 old=json.loads((R/'dev/target/application-working/opus-multichannel-r1/COHORT_INPUTS.json').read_text())
 for name in ['canonical-c1-gain0','canonical-c8-gain1536']:
  row=dict(next(x for x in old if x['id']==name));row['targets']=[0];rows.append(row)
 # Compatible minor headers are now positive. Major/family remain unsupported.
 base,data=original('encoded-c2-n32777-q960-canonical')
 for name,offset,value in [('major-version16',8,16),('unknown-family255',18,255)]:
  p=out/(name+'.opus');p.write_bytes(change(data,lambda h:h.__setitem__(offset,value)));rows.append(dict(id=name,media=record(p),refusal=True,expected='Unsupported'))
 save('COHORT_INPUTS.json',rows);save('COMPONENT_CAPTURES.json',captures);save('COMPONENT_SUMMARY.json',dict(component_captures=len(captures),positive_media=len(rows)-2,refusal_media=2,archive=record(archive),tool=record(out/'capture.exe'),all_original_component_waits_zero=True,all_guarded_component_storage_freed=True,max_state=max(x['component_heap']['heap_peak'] for x in captures)))
 print(json.dumps(dict(component_captures=len(captures),inputs=len(rows))))
if __name__=='__main__':main()
