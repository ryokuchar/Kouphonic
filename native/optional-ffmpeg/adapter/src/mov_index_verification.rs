//! GPL-3.0-only. Separate version1 private index witness; absent in ordinary DLL.
use kouphonic_ffmpeg_abi::*;
use std::sync::atomic::{AtomicU64,Ordering::*};
static GENERATION:AtomicU64=AtomicU64::new(0);static ENTERED:AtomicU64=AtomicU64::new(0);static RELEASE:AtomicU64=AtomicU64::new(0);static FLAGS:AtomicU64=AtomicU64::new(0);static SEEN:AtomicU64=AtomicU64::new(0);static ERRORS:AtomicU64=AtomicU64::new(0);
#[link(name="kernel32")]unsafe extern "system"{fn SetEvent(p:*mut std::ffi::c_void)->i32;fn WaitForSingleObject(p:*mut std::ffi::c_void,ms:u32)->u32;}
pub fn after_physical(g:u64,op:u32,kind:u32,role:u32)->bool{
 let flags=FLAGS.load(Acquire);if GENERATION.load(Acquire)!=g||flags&255!=op as u64||(flags>>8)&255!=kind as u64||(flags>>16)&255!=role as u64||SEEN.compare_exchange(0,1,AcqRel,Acquire).is_err(){return false;}
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERRORS.store(1,Release);return true;}flags&(1<<24)!=0
}
#[unsafe(no_mangle)]pub unsafe extern "C" fn kp_s1a_verify_indexes_v1(action:u32,id:u64,entered:u64,release:u64,flags:u32,out:*mut u64,capacity:u32)->u32{
 std::panic::catch_unwind(||{
  let c=crate::OWNER.verification_counts();if id==0||c.generation!=id||(action==1&&crate::OWNER.diagnostic(id).is_err()){return INVALID;}
  match action{
   0=>{if out.is_null()||capacity!=64{return INVALID;}let t=c.mov_index;let mut a=[0;64];a[..24].copy_from_slice(&[1,64,id,t.counts().0 as u64,t.counts().1 as u64,t.counts().2 as u64,t.group_creates,t.group_gone,t.groups.iter().filter(|g|g.id!=0).count()as u64,t.groups.iter().filter(|g|g.phase==4).count()as u64,t.edit_begins,t.edit_ends,t.edit.id,t.txn.id,t.consumes,t.rollbacks,t.pending_frees,t.peak_bytes as u64,t.peak_count as u64,t.peak_detached as u64,SEEN.load(Acquire),ERRORS.load(Acquire),t.work_null as u64,t.retirement_failed as u64]);for k in 1..=4{let(b,n,p)=t.kind_counts(k);let i=24+(k as usize-1)*3;a[i..i+3].copy_from_slice(&[b as u64,n as u64,p as u64]);}a[36..40].copy_from_slice(&t.creates);a[40..44].copy_from_slice(&t.frees);a[52]=1056;a[53]=121233; a[44..52].copy_from_slice(&[size_of::<crate::mov_index::Row>()as u64,size_of::<crate::mov_index::Group>()as u64,size_of::<crate::mov_index::Indexes>()as u64,size_of::<crate::slot::Slot>()as u64,(size_of::<crate::slot::Slot>()+3520)as u64,838860800,276824064,120]);unsafe{out.copy_from_nonoverlapping(a.as_ptr(),64);}OK},
   1=>{let op=flags&255;let k=(flags>>8)&255;let r=(flags>>16)&255;if !out.is_null()||capacity!=0||entered==0||release==0||flags&!0x01ff_ffff!=0||!matches!(op,4|10)||if op==4{k!=0||r!=0}else{!(1..=4).contains(&k)||!(1..=4).contains(&r)}{return INVALID;}GENERATION.store(0,Release);ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store(flags as u64,Relaxed);SEEN.store(0,Relaxed);ERRORS.store(0,Relaxed);GENERATION.store(id,Release);OK},
   2=>{GENERATION.store(0,Release);ENTERED.store(0,Relaxed);RELEASE.store(0,Relaxed);OK},_=>INVALID,
  }
 }).unwrap_or(POISONED)
}
