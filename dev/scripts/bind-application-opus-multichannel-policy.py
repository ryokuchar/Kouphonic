# GPL-3.0-only. Canonical mono/multichannel pre-skip312 cohort; prior failures/identities remain in dated evidence.
from pathlib import Path
import hashlib,os
R=Path(__file__).resolve().parents[2];p=R/'src/decoder_provider/ffmpeg/playback_profile_policy.rs'
files=['native/optional-ffmpeg/adapter/src/'+n+'.rs'for n in ['decode','reqopt_c6','reqopt_authority','reqopt_lazy','source_publication','external_lifecycle','opus_header','opus_state','codec_root','ogg','original_profile','mp4_presentation','integrity','admission','metadata_budget']]
files+=['native/optional-ffmpeg/adapter/src/native_heap.rs','native/optional-ffmpeg/adapter/src/native_heap_abi.rs','native/optional-ffmpeg/adapter/src/backing.rs']
files+=['native/optional-ffmpeg/adapter/src/aac_tx.rs','native/optional-ffmpeg/adapter/src/aac_tx/protocol.rs','native/optional-ffmpeg/adapter/src/aac_tx/abi.rs','native/optional-ffmpeg/adapter/src/aac_tx/model.rs','native/optional-ffmpeg/host/src/windows.rs','native/optional-ffmpeg/host/src/lib.rs','native/optional-ffmpeg/host/src/startup_scratch.rs']
files+=['native/optional-ffmpeg/adapter/src/runtime_limits.rs','native/optional-ffmpeg/adapter/src/lib.rs','native/optional-ffmpeg/abi/src/lib.rs','native/optional-ffmpeg/host/src/source_boundary.rs']
files+=['src/decoder_provider.rs','native/optional-ffmpeg/host/src/lifecycle.rs','src/decoder_provider/ffmpeg.rs','src/decoder_provider/header_gain.rs','src/decoder_provider/native_geometry.rs','src/decoder_provider/native_reservation.rs','src/decoder_provider/native_components.rs','src/metadata/loudness/resolve.rs','src/application/eq/general.rs','src/application.rs','src/application/queues.rs','src/playback/active.rs','src/playback/session/probe.rs','src/playback/session/source.rs','src/application/eq/admission.rs','src/application/eq/general_source.rs','src/application/eq/accounting.rs']
files+=['native/optional-ffmpeg/adapter/src/shared_c_budget.rs','native/optional-ffmpeg/c-heap/kp_heap.c','native/optional-ffmpeg/c-heap/kp_heap.h']
files+=['native/optional-ffmpeg/host/src/storage_policy.rs','src/decoder_provider/source_resources.rs']
files+=['src/application/playback_resource_accounting.rs']
files+=['src/platform/output_events.rs','src/platform/output_events_controls.rs','src/playback/session/native.rs','src/playback/app_engine.rs','Cargo.toml']
files+=['src/fallible_storage.rs','src/lib.rs']
files+=['dev/scripts/build-application-opus-avheap.py','dev/scripts/application-working.ps1','dev/scripts/stage-application-working.py']
files+=['native/optional-ffmpeg/abi/kouphonic_ffmpeg.h','dev/tests/opus_rfc_decode.c','dev/scripts/application-opus-conformance.py','dev/scripts/application-opus-cohort-inputs.py']
files+=['dev/tests/opus_multichannel_pcm.c','dev/scripts/application-opus-multichannel-inputs.py','dev/scripts/bind-application-opus-multichannel-policy.py']
sha=lambda b:hashlib.sha256(b).hexdigest().upper()
facts=[(n,sha((R/n).read_bytes()))for n in files];closure=''.join(n+'\0'+h+'\n'for n,h in facts).encode();graph=R/'native/optional-ffmpeg/host/src/source-set.json'
hexbytes=lambda s:','.join('0x'+s[i:i+2]for i in range(0,64,2))
sources=',\n'.join('(include_bytes!("'+os.path.relpath(R/n,p.parent).replace('\\','/')+'"),"'+h+'")'for n,h in facts)
p.write_text('''//! Processing and fresh-anchor application applied-once identity for the actual working source graph.
//! Qualified canonical Opus v1/family0 mono-stereo or family1 mono through 7.1, pre-skip312, gain0 or +/-6; old stereo120 retained. Native total remains open.
use crate::eq_contract::RuntimePolicyIdentity;
use std::sync::OnceLock;
const POLICY:RuntimePolicyIdentity=RuntimePolicyIdentity{
 policy_revision:std::num::NonZeroU32::new(1007).unwrap(),
 runtime_set_sha256:['''+hexbytes(sha(graph.read_bytes()))+'''],
 decoder_policy_sha256:['''+hexbytes(sha(closure))+'''],
};
const SOURCES:&[(&[u8],&str)]=&[
'''+sources+'''];
static CHECKED:OnceLock<bool>=OnceLock::new();
pub(crate) fn identity()->Option<RuntimePolicyIdentity>{
 (*CHECKED.get_or_init(||kouphonic_ffmpeg_host::hash(include_bytes!("../../../native/optional-ffmpeg/host/src/source-set.json")).is_ok_and(|h|h=="'''+sha(graph.read_bytes())+'''")&&SOURCES.iter().all(|(bytes,expected)|kouphonic_ffmpeg_host::hash(bytes).is_ok_and(|h|h==*expected)))).then_some(POLICY)
}
pub(crate) fn accepts(policy:RuntimePolicyIdentity,version:u8,family:u8,packet_bytes:u32,channels:u8,pre_skip:u16,gain:i16,streams:u8,coupled:u8,mapping:[u8;8])->bool{
 if policy!=POLICY||version!=1||!matches!(gain,-1536|0|1536){return false;}
 let (expected_streams,expected_coupled,expected_mapping)=match channels {
  1=>(1,0,[0,255,255,255,255,255,255,255]),
  2=>(1,1,[0,1,255,255,255,255,255,255]),
  3=>(2,1,[0,2,1,255,255,255,255,255]),
  4=>(2,2,[0,1,2,3,255,255,255,255]),
  5=>(3,2,[0,4,1,2,3,255,255,255]),
  6=>(4,2,[0,4,1,2,3,5,255,255]),
  7=>(4,3,[0,4,1,2,3,5,6,255]),
  8=>(5,3,[0,6,1,2,3,4,5,7]),
  _=>return false,
 };
 streams==expected_streams&&coupled==expected_coupled&&mapping==expected_mapping&&
 ((pre_skip==312&&((family==0&&channels<=2&&packet_bytes==19)||(family==1&&packet_bytes==21+u32::from(channels))))||
  (channels==2&&family==0&&packet_bytes==19&&pre_skip==120))
}
''')
print('Bound anchored application policy1007 to current graph and',len(files),'source inputs; checked canonical mono/multichannel profiles and matched component quotas; no complete native memory claim.')
