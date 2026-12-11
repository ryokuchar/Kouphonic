//! GPL-3.0-only. Separate private64-word format-object witness; absent in ordinary DLL.
use kouphonic_ffmpeg_abi::*;
#[unsafe(no_mangle)]pub unsafe extern "C" fn kp_s1a_verify_format_packets_v1(id:u64,out:*mut u64,capacity:u32)->u32{
 crate::boundary(||{
  if out.is_null()||capacity!=64{return INVALID;}
  let c=crate::OWNER.verification_counts();if id==0||c.generation!=id{return INVALID;}
  let f=c.format_packets;let mut a=[0u64;64];let(b,n,p)=f.counts();
  a[..10].copy_from_slice(&[1,64,id,b as u64,n as u64,p as u64,f.phase as u64,f.nonce,f.parent as u64,f.next_serial as u64]);
  for i in 0..2{let r=f.rows[i];a[10+3*i..13+3*i].copy_from_slice(&[r.counts.bytes as u64,r.counts.count as u64,r.counts.pending as u64]);a[16+i]=r.pointer as u64;a[18+i]=r.key as u64;a[20+i]=r.status as u64;a[22+i]=f.creates[i];a[24+i]=f.frees[i];}
  a[26..46].copy_from_slice(&[f.rollbacks,f.pending_frees,f.parents,f.primary.is_some()as u64,f.retirement.is_some()as u64,c.faulted as u64,c.format.bytes as u64,c.format.count as u64,c.format.pending as u64,c.bytes as u64,c.count as u64,c.pending as u64,size_of::<crate::slot::Slot>()as u64,size_of::<crate::format_packets::Family>()as u64,152,(size_of::<crate::slot::Slot>()+3520)as u64,1072,121249,208,104]);
  unsafe{out.copy_from_nonoverlapping(a.as_ptr(),64);}OK
 })
}
