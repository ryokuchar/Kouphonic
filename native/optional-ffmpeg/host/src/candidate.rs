//! Explicit compile-bound diagnostic graph. Never the ordinary approval/policy.
use crate::{Manifest,StartupGate,source_boundary::SourceInstallation};
use kouphonic_ffmpeg_abi as a;
pub fn manifest()->Result<Manifest,String>{serde_json::from_slice(include_bytes!("candidate-set.json")).map_err(|e|e.to_string())}
/// # Safety
/// Actual original process startup before any COM/UI/worker/private loader.
/// Candidate verification only; no ordinary or numerical-policy admission.
pub unsafe fn initialize()->Result<SourceInstallation,String>{
 let m=manifest()?;crate::source_boundary::graph(&m)?;
 let loaded=unsafe{StartupGate::begin()}?.load_candidate(m)?.into_source()?;
 let mut c=a::Capabilities{size:std::mem::size_of::<a::Capabilities>()as u32,..Default::default()};
 if unsafe{loaded.api().capabilities.unwrap()(&mut c)}!=a::OK||c.size as usize!=std::mem::size_of::<a::Capabilities>()||c.abi_version!=2||c.boundary_codecs!=31||c.production_codecs!=31||(c.avutil_version,c.avcodec_version,c.avformat_version)!=(3934311,4066151,4064103){return Err("Candidate graph/capabilities differ".into());}Ok(loaded)
}
