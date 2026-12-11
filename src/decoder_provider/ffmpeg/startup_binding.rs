//! One post-load credential predicate, shared by original startup and controls.
//! File/graph preflight remains before loading in the original StartupGate.
use super::*;
pub(super) fn validate(m:&kouphonic_ffmpeg_host::Manifest,installation_set:&str,api:abi::Api,c:abi::Capabilities)->std::result::Result<crate::eq_contract::RuntimePolicyIdentity,&'static str>{
    if !header_gain::manifest_matches(m)||installation_set!=m.set_id{return Err("Installation and compiled runtime credentials differ");}
    if !api.complete(){return Err("Optional ABI table is incomplete");}
    if c.size as usize!=size_of::<abi::Capabilities>()||c.abi_version!=abi::ABI_VERSION||c.production_codecs!=ACCEPTED_MASK||c.boundary_codecs!=ACCEPTED_MASK{return Err("Capabilities differ from the exact reviewed runtime");}
    header_gain::runtime_policy(m,c).ok_or("Runtime/header policy credentials differ")
}

#[cfg(feature="native-owner-hooks")]
pub(crate) fn controls()->serde_json::Value{
    #[cfg(feature="external-lifecycle-verification")]return serde_json::json!({"actual_compiled_external_set":kouphonic_ffmpeg_adapter::set_id(),"ordinary_manifest_refused":!header_gain::manifest_matches(&kouphonic_ffmpeg_host::candidate::manifest().unwrap()),"numerical_policy":false,"ordinary_admission":false});
    let m=kouphonic_ffmpeg_host::approved().unwrap();
    // Actual same-link function table for a finite scalar predicate control.
    // It is deliberately not an external installation or a startup credential.
    let api=unsafe{kouphonic_ffmpeg_adapter::source_publication::same_link_playback_api()};
    let mut c=abi::Capabilities{size:size_of::<abi::Capabilities>()as u32,..Default::default()};
    assert_eq!(unsafe{api.capabilities.unwrap()(&mut c)},abi::OK);
    let policy=validate(&m,&m.set_id,api,c).unwrap();let mut refused=0;
    macro_rules! reject{($m:expr,$set:expr,$api:expr,$c:expr)=>{{assert!(validate($m,$set,$api,$c).is_err());refused+=1;}}}
    let mut a=api;a.size=0;reject!(&m,&m.set_id,a,c);
    a=api;a.version+=1;reject!(&m,&m.set_id,a,c);
    a=api;a.close=None;reject!(&m,&m.set_id,a,c);
    let mut v=c;v.size=0;reject!(&m,&m.set_id,api,v);
    v=c;v.abi_version+=1;reject!(&m,&m.set_id,api,v);
    v=c;v.production_codecs^=abi::CAP_AAC;reject!(&m,&m.set_id,api,v);
    v=c;v.boundary_codecs^=abi::CAP_OPUS;reject!(&m,&m.set_id,api,v);
    v=c;v.avcodec_version+=1;reject!(&m,&m.set_id,api,v);
    reject!(&m,"foreign installation",api,c);
    let mut changed=m.clone();changed.nodes[0].sha256="0".repeat(64);reject!(&changed,&changed.set_id,api,c);
    changed=m.clone();changed.nodes.push(changed.nodes[0].clone());reject!(&changed,&changed.set_id,api,c);
    serde_json::json!({"positive":1,"refused":refused,"policy_revision":policy.policy_revision.get(),"copy_projections":source_resources::copy_projection_controls(),"scope":"Actual startup credential predicate only; same-link table/capability facts, no external installation/load/source/task/required-option admission","external_admission":false})
}
