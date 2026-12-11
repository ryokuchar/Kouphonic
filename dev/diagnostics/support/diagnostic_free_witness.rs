//! One exact original diagnostic allocation, observed through physical free.
//! Atomics only in GlobalAlloc; no logs, heap, TLS owner or release authority.
use std::sync::atomic::{AtomicUsize,AtomicU32,AtomicBool,Ordering::*};
static STATE:AtomicU32=AtomicU32::new(0); //0 empty,1 armed,2 live,3 freeing,4 freed
static POINTER:AtomicUsize=AtomicUsize::new(0);
static BYTES:AtomicUsize=AtomicUsize::new(0);
static ALLOC_THREAD:AtomicU32=AtomicU32::new(0);
static FREE_THREAD:AtomicU32=AtomicU32::new(0);
static INVALID:AtomicBool=AtomicBool::new(false);
fn thread()->u32{unsafe{windows_sys::Win32::System::Threading::GetCurrentThreadId()}}
pub fn arm(bytes:usize){if STATE.compare_exchange(0,5,AcqRel,Acquire).is_ok(){BYTES.store(bytes,Relaxed);ALLOC_THREAD.store(thread(),Relaxed);STATE.store(1,Release);}}
pub fn allocated(pointer:*mut u8,bytes:usize){
 if STATE.load(Acquire)==1&&ALLOC_THREAD.load(Relaxed)==thread()&&BYTES.load(Relaxed)==bytes&&!pointer.is_null(){POINTER.store(pointer as usize,Relaxed);STATE.store(2,Release);}
}
pub struct FreeWitness{_private:()}
pub fn before_free(pointer:*mut u8)->Option<FreeWitness>{
 if STATE.load(Acquire)==2&&POINTER.load(Relaxed)==pointer as usize&&STATE.compare_exchange(2,3,AcqRel,Acquire).is_ok(){FREE_THREAD.store(thread(),Relaxed);Some(FreeWitness{_private:()})}else{None}
}
pub fn after_free(witness:Option<FreeWitness>){if witness.is_some()&&STATE.compare_exchange(3,4,AcqRel,Acquire).is_err(){INVALID.store(true,Release);}}
pub fn report()->serde_json::Value{let state=STATE.load(Acquire);serde_json::json!({"state":state,"bytes":BYTES.load(Relaxed),"allocated_thread":ALLOC_THREAD.load(Relaxed),"freed_thread":FREE_THREAD.load(Relaxed),"physical_System_dealloc_returned":state==4,"invalid":INVALID.load(Acquire),"authority":false})}
