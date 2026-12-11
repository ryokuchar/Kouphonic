//! GPL-3.0-only. Private fixed-default observer; absent from ordinary DLL.
use kouphonic_ffmpeg_abi::*;
#[unsafe(no_mangle)]pub unsafe extern "C" fn kp_s1a_verify_format_default_v1(id:u64,out:*mut u64,capacity:u32)->u32{
 crate::boundary(||{
  if out.is_null()||capacity!=48{return INVALID;}let c=crate::OWNER.verification_counts();if id==0||c.generation!=id{return INVALID;}let f=c.format_default;let (pb,pn,pp)=c.format_packets.counts();let mut a=[0u64;48];
  a[..35].copy_from_slice(&[1,48,id,f.counts.bytes as u64,f.counts.count as u64,f.counts.pending as u64,f.phase as u64,f.status as u64,f.dead as u64,f.work_done as u64,f.nonce,f.work,f.parent as u64,f.pointer as u64,f.creates,f.frees,f.nulls,f.parents,f.primary.is_some()as u64,f.retirement.is_some()as u64,c.faulted as u64,c.format.bytes as u64,c.format.count as u64,c.format.pending as u64,pb as u64,pn as u64,pp as u64,size_of::<crate::slot::Slot>()as u64,size_of::<crate::format_default::Family>()as u64,(size_of::<crate::slot::Slot>()+3520)as u64,1072,121249,3,152,108]);
  unsafe{out.copy_from_nonoverlapping(a.as_ptr(),48);}OK
 })
}
