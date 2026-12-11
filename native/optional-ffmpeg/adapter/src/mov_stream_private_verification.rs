//! GPL-3.0-only. Private MOV SC physical-allocation observer, absent in ordinary DLL.
use kouphonic_ffmpeg_abi::*;
#[unsafe(no_mangle)]pub unsafe extern "C" fn kp_s1a_verify_mov_stream_private_v1(id:u64,out:*mut u64,capacity:u32)->u32{
 crate::boundary(||{
  if out.is_null()||capacity!=64{return INVALID;}let c=crate::OWNER.verification_counts();if id==0||c.generation!=id{return INVALID;}
  let f=c.mov_stream_private;let(b,n,p)=f.counts();let r=f.rows.into_iter().find(|r|r.serial!=0).unwrap_or(crate::mov_stream_private::Row::ZERO);let mut a=[0u64;64];
  a[..20].copy_from_slice(&[1,64,id,b as u64,n as u64,p as u64,r.ticket.status as u64,if r.serial!=0{1704}else{0},r.serial as u64,f.next_serial as u64,r.ticket.pointer as u64,f.enabled as u64,f.creates,f.frees,f.rollbacks,f.pending_frees,f.primary.is_some()as u64,f.retirement.is_some()as u64,f.retirement_failed as u64,c.faulted as u64]);
  let(pb,pn,pp)=c.format_packets.counts();let(sb,sn,sp)=c.stream_objects.counts();let(fb,fn_,fp)=c.format_private.counts();let(ib,in_,ip)=c.mov_index.counts();
  a[20..43].copy_from_slice(&[c.format.bytes as u64,c.format.count as u64,c.format.pending as u64,c.bytes as u64,c.count as u64,c.pending as u64,pb as u64,pn as u64,pp as u64,c.stream_objects.phase as u64,c.stream_objects.nonce,c.stream_objects.parent as u64,size_of::<crate::slot::Slot>()as u64,size_of::<crate::mov_stream_private::Private>()as u64,(size_of::<crate::slot::Slot>()+3520)as u64,1072,121249,48,107,0,sb as u64,sn as u64,sp as u64]);
  a[43..52].copy_from_slice(&[c.mov_index.groups.iter().filter(|g|g.id!=0).count()as u64,fb as u64,fn_ as u64,fp as u64,ib as u64,in_ as u64,ip as u64,c.mov_index.group_gone,c.mov_index.groups.iter().filter(|g|g.phase==2).count()as u64]);
  unsafe{out.copy_from_nonoverlapping(a.as_ptr(),64);}OK
 })
}
