//! GPL-3.0-only. Explicit diagnostic derivative; absent from ordinary adapter.
use kouphonic_ffmpeg_abi::*;
use std::sync::atomic::{AtomicU64,AtomicU32,AtomicI32,Ordering::*};
struct Control{generation:AtomicU64,mode:AtomicU32,issued:AtomicU32,native:AtomicI32}
static CONTROL:Control=Control{generation:AtomicU64::new(0),mode:AtomicU32::new(0),issued:AtomicU32::new(0),native:AtomicI32::new(i32::MIN)};
const _:()=assert!(size_of::<Control>()==24);
fn mode(g:u64)->u32{if CONTROL.generation.load(Acquire)==g{CONTROL.mode.load(Acquire)}else{0}}
pub fn before_issue(o:crate::backing::Owner){
 let m=mode(o.generation);if m==0{return;}let mut c=o.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
 if c.generation!=o.generation||c.faulted||c.format_url.phase!=0||c.format_url.nonce!=0||!c.format_default.work_done{return;}
 CONTROL.issued.fetch_add(1,AcqRel);match m{3=>c.format_url.next_nonce=u64::MAX,4=>c.format_url.next_work=u64::MAX,_=>{}}
}
pub fn before_alloc(g:u64){if matches!(mode(g),1|2){unsafe{ffmpeg_sys_next::av_max_alloc(0)};}}
pub fn after_null(g:u64)->bool{let m=mode(g);if matches!(m,1|2){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)};}m==2}
pub fn before_return(input:&mut crate::format_url::Input,code:i32){
 let m=mode(input.generation);if m==0{return;}CONTROL.native.store(code,Release);
 if m==5&&code>=0{if let Some(g)=input.generation.checked_add(1){input.generation=g;}}
}
#[unsafe(no_mangle)]pub unsafe extern "C" fn kp_s1a_url_control_v1(action:u32,id:u64,value:u32)->u32{
 crate::boundary(||{let c=crate::OWNER.verification_counts();if id==0||c.generation!=id{return INVALID;}
  match action{
   1=>{if !(1..=5).contains(&value)||c.format_url.nonce!=0||c.format_url.phase!=0{return INVALID;}CONTROL.generation.store(0,Release);CONTROL.mode.store(value,Relaxed);CONTROL.issued.store(0,Relaxed);CONTROL.native.store(i32::MIN,Relaxed);CONTROL.generation.store(id,Release);OK},
   2=>{if value!=0||CONTROL.generation.load(Acquire)!=id{return INVALID;}CONTROL.generation.store(0,Release);CONTROL.mode.store(0,Release);OK},_=>INVALID}
 })
}
#[unsafe(no_mangle)]pub unsafe extern "C" fn kp_s1a_verify_format_url_v1(id:u64,out:*mut u64,capacity:u32)->u32{
 crate::boundary(||{if out.is_null()||capacity!=48{return INVALID;}let c=crate::OWNER.verification_counts();if id==0||c.generation!=id{return INVALID;}let f=c.format_url;let(pb,pn,pp)=c.format_packets.counts();let mut a=[0u64;48];
  a[..35].copy_from_slice(&[1,48,id,f.counts.bytes as u64,f.counts.count as u64,f.counts.pending as u64,f.phase as u64,f.status as u64,f.dead as u64,f.work_done as u64,f.nonce,f.work,f.parent as u64,f.pointer as u64,f.creates,f.frees,f.nulls,f.parents,f.primary.is_some()as u64,f.retirement.is_some()as u64,c.faulted as u64,c.format.bytes as u64,c.format.count as u64,c.format.pending as u64,pb as u64,pn as u64,pp as u64,size_of::<crate::slot::Slot>()as u64,size_of::<crate::format_url::Family>()as u64,(size_of::<crate::slot::Slot>()+3520)as u64,1072,121249,1,152,109]);
  a[35..43].copy_from_slice(&[c.format_default.counts.bytes as u64,c.format_default.counts.count as u64,c.format_default.counts.pending as u64,c.format_default.frees,c.format_default.parents,mode(id)as u64,CONTROL.issued.load(Acquire)as u64,CONTROL.native.load(Acquire)as i64 as u64]);a[47]=size_of::<Control>()as u64;
  unsafe{out.copy_from_nonoverlapping(a.as_ptr(),48);}OK
 })
}
