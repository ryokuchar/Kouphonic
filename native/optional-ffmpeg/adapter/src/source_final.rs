// GPL-3.0-only. Same-Rust-link final source receipt; no exported C ABI/admission.
use crate::{slot,reqopt_authority as a};
use kouphonic_ffmpeg_abi::{Source,OK,POISONED};
use kouphonic_ffmpeg_host::source_final::RetiredSource;
use std::thread::ThreadId;
/// Only successful original Slot close can issue this single-use source receipt.
pub struct ClosedSource{pub(super) slot:&'static slot::Slot,pub(super) id:u64,pub(super) key:a::Key,
    pub(super) source:Source,pub(super) thread:ThreadId}
impl ClosedSource{
    /// Actual host bundle destruction follows its actual original worker join.
    /// The Slot rechecks full original native identity/components under locks.
    pub fn release(self,host:RetiredSource)->u32{
        if !host.matches(self.source,self.id,self.thread){return POISONED;}
        self.slot.release_original_source(self.id,self.key,self.thread)
    }
}
#[cfg(feature="backend-verification")]
pub mod diagnostic{
    use super::*;
    /// Explicit Rust aperture only. Ordinary info/PCM/seek remain blocked.
    pub fn prepare_existing(id:u64)->u32{crate::OWNER.reqopt_prepare_c6(id)}
    /// Copied actual completed facts for registered-retirement controls only.
    /// This is not ordinary stream_info/publication or a C ABI entry.
    pub fn completed_facts(id:u64)->Result<(kouphonic_ffmpeg_abi::StreamInfo,kouphonic_ffmpeg_abi::Spec),u32>{crate::OWNER.completed_final_facts(id)}
    pub fn closed_receipt(id:u64,source:Source)->Result<ClosedSource,u32>{crate::OWNER.closed_source_receipt(id,source)}
    pub fn view()->(u32,u32,u64){let c=crate::OWNER.verification_counts();(c.reqopt.Rc(),c.reqopt.work,c.generation)}
    pub fn retained_open_debt(){crate::OWNER.test_final_open_debt();}
    pub fn changed_original_rust_thread(){crate::OWNER.test_final_thread_debt();}
    pub fn api()->kouphonic_ffmpeg_abi::Api{
        let mut api=kouphonic_ffmpeg_abi::Api::default();
        assert_eq!(unsafe{crate::kp_ffmpeg_get_api(kouphonic_ffmpeg_abi::ABI_VERSION,std::mem::size_of_val(&api)as u32,&mut api)},OK);api
    }
}
