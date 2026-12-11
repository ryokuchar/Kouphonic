//! GPL-3.0-only. Self-process diagnostic counters, never production telemetry.
use std::{alloc::{GlobalAlloc, Layout, System}, sync::{Arc, atomic::{AtomicU64, Ordering}}};
pub static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
pub static LIVE_ALLOCS: AtomicU64 = AtomicU64::new(0);
pub static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
pub static APP_TICKS: AtomicU64 = AtomicU64::new(0);
pub static PUBLISHES: AtomicU64 = AtomicU64::new(0);
pub static PROVIDER_TICKS: AtomicU64 = AtomicU64::new(0);
pub static THREADS: AtomicU64 = AtomicU64::new(0);
pub static DECODERS: AtomicU64 = AtomicU64::new(0);
pub static SLOTS: AtomicU64 = AtomicU64::new(0);
pub static POOLS: AtomicU64 = AtomicU64::new(0);
pub static PREPARED_BYTES: AtomicU64 = AtomicU64::new(0);
pub static MAX_THREADS: AtomicU64 = AtomicU64::new(0);
pub static MAX_DECODERS: AtomicU64 = AtomicU64::new(0);
pub static MAX_SLOTS: AtomicU64 = AtomicU64::new(0);
pub static MAX_POOLS: AtomicU64 = AtomicU64::new(0);
struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p=unsafe {System.alloc(l)};
        if !p.is_null() { LIVE_BYTES.fetch_add(l.size() as u64,Ordering::Relaxed); LIVE_ALLOCS.fetch_add(1,Ordering::Relaxed); ALLOCATIONS.fetch_add(1,Ordering::Relaxed); }
        p
    }
    unsafe fn alloc_zeroed(&self,l:Layout)->*mut u8 {
        let p=unsafe {System.alloc_zeroed(l)};
        if !p.is_null() { LIVE_BYTES.fetch_add(l.size() as u64,Ordering::Relaxed); LIVE_ALLOCS.fetch_add(1,Ordering::Relaxed); ALLOCATIONS.fetch_add(1,Ordering::Relaxed); }
        p
    }
    unsafe fn dealloc(&self,p:*mut u8,l:Layout) {
        unsafe {System.dealloc(p,l)};
        LIVE_BYTES.fetch_sub(l.size() as u64,Ordering::Relaxed); LIVE_ALLOCS.fetch_sub(1,Ordering::Relaxed);
    }
    unsafe fn realloc(&self,p:*mut u8,l:Layout,n:usize)->*mut u8 {
        let q=unsafe {System.realloc(p,l,n)};
        if !q.is_null() { LIVE_BYTES.fetch_add(n as u64,Ordering::Relaxed); LIVE_BYTES.fetch_sub(l.size() as u64,Ordering::Relaxed); ALLOCATIONS.fetch_add(1,Ordering::Relaxed); }
        q
    }
}
pub struct Guard(&'static AtomicU64);
impl Guard {
    fn new(c:&'static AtomicU64,max:&AtomicU64)->Self {let n=c.fetch_add(1,Ordering::Relaxed)+1;max.fetch_max(n,Ordering::Relaxed);Self(c)}
    pub fn thread()->Self {Self::new(&THREADS,&MAX_THREADS)}
    pub fn decoder()->Self {Self::new(&DECODERS,&MAX_DECODERS)}
    pub fn slot()->Self {Self::new(&SLOTS,&MAX_SLOTS)}
}
impl Drop for Guard {fn drop(&mut self){self.0.fetch_sub(1,Ordering::Relaxed);}}
pub struct Pool(u64);
impl Pool {pub fn new(bytes:usize)->Arc<Self> {let n=POOLS.fetch_add(1,Ordering::Relaxed)+1;MAX_POOLS.fetch_max(n,Ordering::Relaxed);PREPARED_BYTES.fetch_add(bytes as u64,Ordering::Relaxed);Arc::new(Self(bytes as u64))}}
impl Drop for Pool {fn drop(&mut self){POOLS.fetch_sub(1,Ordering::Relaxed);PREPARED_BYTES.fetch_sub(self.0,Ordering::Relaxed);}}

pub fn sample()->serde_json::Value {
    use windows_sys::Win32::{System::{ProcessStatus::{GetProcessMemoryInfo,PROCESS_MEMORY_COUNTERS_EX},Threading::{GetCurrentProcess,GetProcessHandleCount,GetProcessTimes}},Foundation::FILETIME};
    unsafe {
        let p=GetCurrentProcess();
        let mut m:PROCESS_MEMORY_COUNTERS_EX=std::mem::zeroed();
        m.cb=std::mem::size_of_val(&m) as u32;
        assert_ne!(GetProcessMemoryInfo(p,&mut m as *mut _ as *mut _,m.cb),0);
        let mut handles=0;
        assert_ne!(GetProcessHandleCount(p,&mut handles),0);
        let mut c:FILETIME=std::mem::zeroed();let mut e=c;let mut k=c;let mut u=c;
        static ORIGIN:std::sync::OnceLock<std::time::Instant>=std::sync::OnceLock::new();
        let origin=ORIGIN.get_or_init(std::time::Instant::now);
        let wall_before=origin.elapsed().as_nanos() as u64;
        assert_ne!(GetProcessTimes(p,&mut c,&mut e,&mut k,&mut u),0);
        let wall_after=origin.elapsed().as_nanos() as u64;
        let ticks=|v:FILETIME| (u64::from(v.dwHighDateTime)<<32)|u64::from(v.dwLowDateTime);
        let read=|a:&AtomicU64|a.load(Ordering::Relaxed);
        serde_json::json!({"wall_before_cpu_ns":wall_before,"wall_after_cpu_ns":wall_after,"cpu_100ns":ticks(k)+ticks(u),"kernel_100ns":ticks(k),"user_100ns":ticks(u),"process_created_100ns":ticks(c),"private_bytes":m.PrivateUsage,"working_set":m.WorkingSetSize,"process_handles":handles,"owned_threads":read(&THREADS),"max_owned_threads":read(&MAX_THREADS),"live_decoders":read(&DECODERS),"max_live_decoders":read(&MAX_DECODERS),"prepared_slots":read(&SLOTS),"max_prepared_slots":read(&MAX_SLOTS),"prepared_pools":read(&POOLS),"max_prepared_pools":read(&MAX_POOLS),"prepared_reserved_bytes":read(&PREPARED_BYTES),"rust_live_bytes":read(&LIVE_BYTES),"rust_live_allocations":read(&LIVE_ALLOCS),"rust_allocation_calls":read(&ALLOCATIONS),"application_iterations":read(&APP_TICKS),"application_publications":read(&PUBLISHES),"provider_idle_iterations":read(&PROVIDER_TICKS)})
    }
}
