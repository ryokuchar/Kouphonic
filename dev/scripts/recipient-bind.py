"""GPL-3.0-only. Explicit source-rebuild graph/notices/successor-policy generation.

Run only in the recipient's separate source extraction. This does not grant
publisher qualification. Existing loader, ABI and resource checks are unchanged.
"""
from pathlib import Path
import argparse,hashlib,json,os,re,shlex,subprocess
def sha(b):return hashlib.sha256(b).hexdigest().upper()
def blob(v):return (json.dumps(v,ensure_ascii=False,indent=2,sort_keys=True)+'\n').encode('utf-8')
def fact(p,root):return {'path':p.relative_to(root).as_posix(),'bytes':p.stat().st_size,'sha256':sha(p.read_bytes())}
OS={'kernel32.dll','ntdll.dll','msvcrt.dll','bcrypt.dll','advapi32.dll','ws2_32.dll','userenv.dll','api-ms-win-core-synch-l1-2-0.dll'}
def main():
 p=argparse.ArgumentParser(description=__doc__)
 p.add_argument('--native',type=Path,required=True);p.add_argument('--adapter',type=Path,required=True);p.add_argument('--adapter-receipt',type=Path,required=True);p.add_argument('--inspector',type=Path,required=True);p.add_argument('--revision',type=int,required=True);p.add_argument('--set-id',required=True);p.add_argument('--adapter-source',type=Path,help='Verified adapter source for publisher staging; defaults to the delivered snapshot');p.add_argument('--check',action='store_true');a=p.parse_args();root=Path(__file__).resolve().parents[2];native=a.native.resolve()
 if a.revision<=1012 or not re.fullmatch('[A-Za-z0-9_.-]{1,96}',a.set_id):raise ValueError('New successor revision and set identity required')
 # A snapshot must explicitly contain the preferred native sources; never read
 # a compatibility path or silently retrieve bytes from private evidence.
 ff=root/'native/build-inputs/source';op=root/'native/build-inputs/opus-source'
 if not(ff/'configure').is_file()or not(op/'COPYING').is_file():raise ValueError('Deliver preferred plain native sources under native/build-inputs/source and opus-source')
 for name,source in [('ffmpeg',ff),('opus',op)]:
  expected=json.loads((native/(name+'-source-used.json')).read_text())
  actual=[fact(q,source)for q in sorted(source.rglob('*'))if q.is_file()]
  if actual!=expected:raise ValueError(name+' source differs from actual native build input')
 outputs={}
 def emit(rel,data):outputs[rel]=data.encode('utf-8')if isinstance(data,str)else data
 # Bind native build inputs/configuration/tools and every selected SDK artifact.
 provenance={};record_bytes={}
 for name in ['tools.json','build-environment.json','ffmpeg-source-used.json','opus-source-used.json','sdk-files.json','native-license-selection.json','license-reporting-change.json','final-import-audit.json','compiler-sdk-inputs.json','build-products.json','RESULT.json']:
  q=native/name;record_bytes[name]=q.read_bytes();provenance[name]={'sha256':sha(record_bytes[name]),'value':json.loads(q.read_text())}
 if provenance['RESULT.json']['value']['status']!='built':raise ValueError('Native build not successful')
 generated=[]
 for area in ('bootstrap-build','ffmpeg-build','opus-build'):
  for q in sorted((native/area).rglob('*')):
   if q.is_file()and (q.suffix in ('.h','.mak','.cmake','.rsp','.d','.asm')or q.name in ('Makefile','CMakeCache.txt','config.log')):
    generated.append(fact(q,native))
 provenance['generated_configuration']=generated
 provenance['adapter']={'bytes':a.adapter.stat().st_size,'sha256':sha(a.adapter.read_bytes())}
 adapter_result=json.loads(a.adapter_receipt.read_text())
 if adapter_result['exit_code']!=0 or adapter_result.get('source_drift') or adapter_result['output']['sha256']!=sha(a.adapter.read_bytes())or adapter_result['sdk_files_sha256']!=sha((native/'sdk-files.json').read_bytes()):raise ValueError('Adapter receipt/output/SDK mismatch')
 for name in ('adapter-result.json','adapter-source-input.json','adapter-tools.json','adapter-tool-inputs.json','adapter-build-products.json'):
  q=a.adapter_receipt.parent/name;record_bytes[name]=q.read_bytes();provenance[name]={'sha256':sha(record_bytes[name]),'value':json.loads(q.read_text())}
 adapter_source=a.adapter_source.resolve() if a.adapter_source else root/'third-party/adapter-input'
 if [fact(q,adapter_source)for q in sorted(adapter_source.rglob('*'))if q.is_file()]!=provenance['adapter-source-input.json']['value']:raise ValueError('Delivered adapter input differs from built source')
 for name in ('EXECUTED-recipient-native.py','EXECUTED-ffmpeg_import_library.py'):
  q=native/name;provenance[name]={'sha256':sha(q.read_bytes())}
 # Raw receipts remain exclusively in their original ignored build directories.
 # Public source contains relative inventories and semantic configuration only.
 public_names=('ffmpeg-source-used.json','opus-source-used.json','sdk-files.json','native-license-selection.json','license-reporting-change.json','final-import-audit.json','adapter-source-input.json')
 for name in public_names:emit('native/recipient-correspondence/'+name,record_bytes[name])
 configuration=next(line.split('=',1)[1]for line in(native/'ffmpeg-build/ffbuild/config.mak').read_text().splitlines()if line.startswith('FFMPEG_CONFIGURATION='))
 flags=[]
 for arg in shlex.split(configuration):
  if arg.startswith('--prefix='):arg='--prefix=${BUILD_ROOT}/sdk'
  elif arg.startswith('--pkg-config='):arg='--pkg-config=${BUILD_ROOT}/pkg-config-opus'
  if re.search(r'[A-Za-z]:[\\/]|/(?:[a-z]/|Users/|home/)',arg):raise ValueError('Unexpected absolute path in public configure flag')
  flags.append(arg)
 selected={'BUILD_SHARED_LIBS','OPUS_BUILD_SHARED_LIBRARY','OPUS_BUILD_PROGRAMS','OPUS_BUILD_TESTING','OPUS_STATIC_RUNTIME','OPUS_ENABLE_FLOAT_API','OPUS_FIXED_POINT','OPUS_FLOAT_APPROX','OPUS_HARDENING','OPUS_DRED','OPUS_OSCE','OPUS_CUSTOM_MODES','OPUS_INSTALL_PKG_CONFIG_MODULE','CMAKE_BUILD_TYPE'};opus_flags={}
 for line in(native/'opus-build/CMakeCache.txt').read_text().splitlines():
  if ':'in line and '='in line:
   key=line.split(':',1)[0]
   if key in selected:
    value=line.split('=',1)[1]
    if value not in ('ON','OFF','Release'):raise ValueError('Unexpected public CMake option value')
    opus_flags[key]=value
 public_config={'schema':1,'target':'x86_64-pc-windows-msvc','ffmpeg_configure_flags':flags,'opus_options':opus_flags,'adapter_features':['source-lifecycle'],'adapter_profile':'release','rust_flags':['-C','target-feature=+crt-static']}
 if 'CL' in provenance['RESULT.json']['value']['environment']:
  public_config['native_source_path_mapping']={
   'compiler_flag':'/experimental:deterministic',
   'prefix':'${BUILD_ROOT}',
   'replacement':'kouphonic-native',
  }
 if isinstance(adapter_result['flags'],list):
  public_rust_flags=[]
  for arg in adapter_result['flags']:
   if arg.startswith('--remap-path-prefix='):
    alias=arg.rsplit('=',1)[-1]
    if alias not in ('kouphonic','adapter-source','adapter-build','registry-source'):
     raise ValueError('Unexpected adapter source path alias')
    root_label=alias.upper().replace('-','_')+'_ROOT'
    arg=f'--remap-path-prefix=${{{root_label}}}={alias}'
   elif arg not in ('-Ctarget-feature=+crt-static','-Clink-arg=/PDBALTPATH:%_PDB%'):
    raise ValueError('Review unexpected adapter compiler flag before export')
   if arg not in public_rust_flags:public_rust_flags.append(arg)
  public_config['rust_flags']=public_rust_flags
 emit('native/recipient-correspondence/build-config.json',blob(public_config))
 tools={key:{'sha256':value['sha256']}for key,value in provenance['tools.json']['value'].items()}
 adapter_tools=provenance['adapter-tools.json']['value'];tools['rust']={key:adapter_tools[key]for key in('rustc_version','cargo_version')}
 for key in('cargo','rustc','libclang'):tools[key]={'sha256':adapter_tools[key]['sha256']}
 public={'schema':2,'scope':'Public path-free native build identity; raw provenance is retained privately','target':'x86_64-pc-windows-msvc','source_inventories':{name:sha(record_bytes[name])for name in public_names},'configuration':public_config,'tool_identities':tools,'private_provenance_sha256':{name:item['sha256']for name,item in provenance.items()if isinstance(item,dict)and 'sha256'in item},'generated_configuration_inventory_sha256':sha(blob(generated)),'adapter':provenance['adapter']}
 provenance_bytes=blob(public)
 if re.search(rb'[A-Za-z]:[\\/]+Users[\\/]+',provenance_bytes,re.I):raise ValueError('User path in public identity')
 emit('native/optional-ffmpeg/host/src/recipient-build.json',provenance_bytes)
 nodes=[]
 for q in [a.adapter,*[native/'sdk/bin'/n for n in ('avcodec-62.dll','avformat-62.dll','avutil-60.dll')]]:
  data=q.read_bytes();inspection=subprocess.run([str(a.inspector.resolve()),'--inspect',str(q.resolve())],capture_output=True,check=True,text=True)
  image=json.loads(inspection.stdout)
  if image['machine']!=0x8664:raise ValueError('x64 graph required')
  nodes.append({'name':q.name.lower(),'bytes':len(data),'sha256':sha(data),'image':image,'dynamic':[]})
 names={n['name']for n in nodes};outside=set()
 for n in nodes:
  for edge in n['image']['imports']:
   if edge['dll']not in names:outside.add(edge['dll'])
  for ex in n['image']['exports'].values():
   if ex['forward']:raise ValueError('Forwarded native export requires separate review')
 if outside-OS:raise ValueError('New OS/dependency classification requires review: '+repr(outside-OS))
 graph={'abi':2,'adapter':'kouphonic_ffmpeg_adapter.dll','set_id':a.set_id,'nodes':sorted(nodes,key=lambda x:x['name']),'os':sorted(outside),'sdk_manifest_sha256':sha(provenance_bytes)}
 graph_bytes=blob(graph);emit('native/optional-ffmpeg/host/src/source-set.json',graph_bytes);emit('assets/licenses/binding-native.json',graph_bytes)
 # Existing Cargo inventory is a delivered reviewed input, not private metadata.
 for source,binding in [('Cargo.toml','binding-cargo.toml'),('Cargo.lock','binding-cargo.lock')]:
  if(root/source).read_bytes()!=(root/'assets/licenses'/binding).read_bytes():raise ValueError('Cargo graph changed; perform a new dependency notice review first')
 catalog=json.loads((root/'assets/licenses/catalog.json').read_text())
 for h,item in catalog['objects'].items():
  data=(root/'assets/licenses/text'/(h+'.txt')).read_bytes()
  if sha(data)!=h.upper()or len(data)!=item['bytes']:raise ValueError('Delivered notice object changed')
 def notice(q,title):
  data=q.read_bytes();data.decode('utf-8');h=sha(data).lower();rel=q.relative_to(root).as_posix();emit('assets/licenses/text/'+h+'.txt',data)
  catalog['objects'].setdefault(h,{'bytes':len(data),'origins':[]})
  if rel not in catalog['objects'][h]['origins']:catalog['objects'][h]['origins'].append(rel)
  return {'title':title,'sha256':h}
 from native_notice_accounting import load_checked,verify_catalog
 accounting=load_checked(root);verify_catalog(catalog,accounting,root)
 if sha((root/'assets/licenses/native-source-notices.json').read_bytes())!=provenance['native-license-selection.json']['value']['reviewed_accounting_sha256']:raise ValueError('Native notice selection differs from build')
 for entry in catalog['entries']:
  if entry['name']in ('FFmpeg','Opus'):entry.update(graph_set_id=a.set_id,graph_sha256=sha(graph_bytes).lower())
 catalog.update(native_graph=graph,native_graph_sha256=sha(graph_bytes).lower(),native_source_notices_sha256=sha((root/'assets/licenses/native-source-notices.json').read_bytes()).lower());catalog['entries'].sort(key=lambda e:(e['name'].lower(),e['version']))
 emit('assets/licenses/catalog.json',blob(catalog))
 lines=['// Generated by dev/scripts/recipient-bind.py. GPL-3.0-only.','const NATIVE_SET_ID: &str = '+json.dumps(a.set_id)+';','static ENTRIES: &[Entry] = &[']
 for entry in catalog['entries']:
  quote=lambda s:json.dumps(s,ensure_ascii=False)
  lines.append('Entry { '+', '.join(k+': '+quote(entry[k])for k in ('name','version','expression','selected','scope'))+', texts: &[')
  for n in entry['texts']:lines.append('Notice { title: '+quote(n['title'])+', text: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/licenses/text/'+n['sha256']+'.txt")) },')
  lines.append('] },')
 lines.append('];');emit('src/ui/oss_catalog.rs','\n'.join(lines)+'\n')
 # Select a new source file through the existing internal module name. Historical
 # policy bytes and all consumers/predicates remain intact.
 provider='src/decoder_provider/ffmpeg.rs';provider_text=(root/provider).read_bytes().decode('utf-8');new='#[path="ffmpeg/playback_profile_'+str(a.revision)+'.rs"]';selection=re.search(r'#\[path="ffmpeg/playback_profile_(\d+)\.rs"\]\s*pub\(crate\) mod playback_profile_1012;',provider_text)
 if not selection:raise ValueError('Unexpected current policy selection')
 current=int(selection[1])
 if a.check:
  if current!=a.revision:raise ValueError('Check must name the active successor')
 elif current>=a.revision:raise ValueError('Choose a fresh increasing successor revision')
 old='#[path="ffmpeg/playback_profile_'+str(current)+'.rs"]';provider_text=provider_text.replace(old,new)
 emit(provider,provider_text)
 predecessor=root/f'src/decoder_provider/ffmpeg/playback_profile_{current}.rs';prior=predecessor.read_text(encoding='utf-8');paths=[]
 for rel in re.findall(r'include_bytes!\("([^"]+)"\),"[A-F0-9]{64}"',prior):
  q=(predecessor.parent/rel).resolve()
  if not q.is_relative_to(root):raise ValueError('Policy path outside source')
  paths.append(q.relative_to(root).as_posix())
 paths+=['native/optional-ffmpeg/host/src/recipient-build.json','assets/licenses/catalog.json','assets/licenses/native-source-notices.json','src/ui/oss_catalog.rs','dev/build/privacy.rs','dev/scripts/recipient-bind.py','dev/scripts/recipient-native.py','dev/scripts/ffmpeg_import_library.py']
 facts=[]
 for rel in sorted(set(paths)):
  data=outputs.get(rel,(root/rel).read_bytes()if(root/rel).is_file()else b'')
  if not data:raise ValueError('Missing policy input '+rel)
  facts.append((rel,sha(data)))
 closure=sha(''.join(n+'\0'+h+'\n'for n,h in facts).encode());hexarray=lambda h:','.join('0x'+h[i:i+2]for i in range(0,64,2))
 generated='''//! Recipient source successor; no publisher qualification. GPL-3.0-only.
use crate::eq_contract::RuntimePolicyIdentity;
use std::sync::OnceLock;
const POLICY:RuntimePolicyIdentity=RuntimePolicyIdentity{
 policy_revision:std::num::NonZeroU32::new(REVISION).unwrap(),
 runtime_set_sha256:[GRAPH],decoder_policy_sha256:[CLOSURE],
};
const SOURCES:&[(&[u8],&str)]=&[
SOURCES
];
static CHECKED:OnceLock<bool>=OnceLock::new();
pub(crate) fn identity()->Option<RuntimePolicyIdentity>{
 (*CHECKED.get_or_init(||kouphonic_ffmpeg_host::hash(include_bytes!("../../../native/optional-ffmpeg/host/src/source-set.json")).is_ok_and(|h|h=="HASH")&&SOURCES.iter().all(|(b,h)|kouphonic_ffmpeg_host::hash(b).is_ok_and(|actual|actual==*h)))).then_some(POLICY)
}
'''.replace('REVISION',str(a.revision)).replace('GRAPH',hexarray(sha(graph_bytes))).replace('CLOSURE',hexarray(closure)).replace('HASH',sha(graph_bytes))
 entries=[]
 for rel,h in facts:entries.append('(include_bytes!("'+os.path.relpath(root/rel,predecessor.parent).replace('\\','/')+'"),"'+h+'"),')
 generated=generated.replace('SOURCES\n','\n'.join(entries)+'\n')+prior[prior.index('pub(crate) fn accepts('):]
 emit('src/decoder_provider/ffmpeg/playback_profile_'+str(a.revision)+'.rs',generated)
 # Harness expectations confer no admission. Its compiled graph must match too.
 emit('dev/verification/recipient-rebuild/harness/source-set.json',graph_bytes)
 expected={'schema':1,'policy_revision':a.revision,'production_mask':31,'set_id':a.set_id,'runtime_set_sha256':sha(graph_bytes),'decoder_policy_sha256':closure}
 emit('recipient-expectation.json',blob(expected))
 for rel in outputs:
  dest=root/rel
  if any(q.is_symlink()or q.is_junction()for q in (dest,*dest.parents)):raise ValueError('Reparse source output: '+rel)
  if not a.check and rel.endswith('playback_profile_'+str(a.revision)+'.rs')and dest.exists():raise ValueError('Preserve previous successor; use --check or a fresh revision')
 for rel,data in sorted(outputs.items()):
  dest=root/rel
  if a.check:
   if not dest.is_file()or dest.read_bytes()!=data:raise ValueError('Generated output differs: '+rel)
  else:
   dest.parent.mkdir(parents=True,exist_ok=True);dest.write_bytes(data)
 print(json.dumps({'outputs':len(outputs),'source_inputs':len(facts),'expectation':expected,'mode':'check'if a.check else'generated'},indent=2))
if __name__=='__main__':main()
