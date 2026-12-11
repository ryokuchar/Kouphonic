//! Actual I worker observer. Entire module and callers are cfg(test) only.
use super::*;
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;
static ENABLED: AtomicBool = AtomicBool::new(false);
struct Entry {
    worker: std::thread::ThreadId,
    source_job: bool,
    key: c::DspKey,
    job: c::CompileJobId,
    stack: StackSample,
    stats: p::CacheStats,
    profile_points: usize,
    allocation_calls: u64,
    allocation_request_bytes: u64,
    joined: bool,
    named_original_worker: bool,
}
static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
pub(super) fn begin() {
    let mut entries = ENTRIES.lock().unwrap();
    assert!(entries.is_empty());
    entries.reserve_exact(64);
    ENABLED.store(true, Ordering::Release);
}
pub(super) fn work<T>(action: impl FnOnce() -> T) -> (T, u64, u64) {
    if ENABLED.load(Ordering::Acquire) {
        crate::performance_support::allocations(action)
    } else {
        (action(), 0, 0)
    }
}
pub(super) fn observe(
    job: &Job,
    source_job: bool,
    allocation_calls: u64,
    allocation_request_bytes: u64,
    stats: p::CacheStats,
) {
    if !ENABLED.load(Ordering::Acquire) {
        return;
    }
    // Query the calling original worker after the real compile returned, before
    // transferring Completion. No proxy thread/function substitutes for work.
    let stack = stack_raw();
    let thread = std::thread::current();
    assert_eq!(thread.name(), Some("kouphonic-eq-compiler"));
    let mut entries = ENTRIES.lock().unwrap();
    assert!(entries.len() < 64);
    entries.push(Entry {
        worker: thread.id(),
        source_job,
        key: job.key.clone(),
        job: job.id,
        stack,
        stats,
        profile_points: job.profile.points.as_slice().len(),
        allocation_calls,
        allocation_request_bytes,
        joined: false,
        named_original_worker: true,
    });
}
pub(super) fn joined(worker: std::thread::ThreadId, joined: bool) {
    if !ENABLED.load(Ordering::Acquire) {
        return;
    }
    assert!(joined, "Original I worker did not join");
    for entry in ENTRIES
        .lock()
        .unwrap()
        .iter_mut()
        .filter(|entry| entry.worker == worker)
    {
        entry.joined = true;
    }
}
pub(super) fn report() -> Value {
    ENABLED.store(false, Ordering::Release);
    let entries = ENTRIES.lock().unwrap();
    assert!(!entries.is_empty());
    assert!(entries.iter().all(|entry| entry.joined));
    json!({"qualification":"Actual original I Service workers only; after real profile/source compile and before result transfer, then original join. Page-granular committed extent includes observer overhead; optimization/debug assertions must match the bound build receipt. Not whole-program memory admission.",
        "debug_assertions":cfg!(debug_assertions),"production_layout_changed":false,"observer_capacity":64,"observer_records_excluded_from_product_charge":true,
        "records":entries.iter().map(|entry|json!({"worker":format!("{:?}",entry.worker),"named_original_worker":entry.named_original_worker,"job":entry.job.get(),"token":entry.key.token.get(),"intent":entry.key.dsp_revision.get(),"document":entry.key.document_revision.get(),"profile":entry.key.profile_id.get(),"source":entry.key.identity.source.to_string(),"output_epoch":entry.key.identity.output_epoch,"source_generation":entry.key.identity.source_generation,"source_key":entry.key.source.object_key.as_slice(),"branch":if entry.source_job {"source_exchange"}else{"profile"},"owner_joined":entry.joined,"profile_points":entry.profile_points,"cache_entries":entry.stats.entries,"cache_stats":format!("{:?}",entry.stats),"rate":entry.key.rate,"layout_mask":entry.key.layout.mask(),"precision":format!("{:?}",entry.key.precision),"allocation_calls":entry.allocation_calls,"allocation_request_bytes":entry.allocation_request_bytes,"allocation_meaning":"Cumulative requests on original worker during actual compile; not net retained bytes or native allocator overhead","stack":entry.stack.value()})).collect::<Vec<_>>()})
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
    fn VirtualQuery(
        address: *const std::ffi::c_void,
        information: *mut MemoryInfo,
        length: usize,
    ) -> usize;
}
// x64 MEMORY_BASIC_INFORMATION layout from the pinned windows-sys0.61.2
// source. The root dependency does not enable its Memory namespace; no feature
// or dependency change is needed for this read-only test FFI.
#[repr(C)]
struct MemoryInfo {
    base: *mut std::ffi::c_void,
    allocation_base: *mut std::ffi::c_void,
    allocation_protect: u32,
    partition: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}
fn query(address: usize) -> MemoryInfo {
    let mut information = std::mem::MaybeUninit::<MemoryInfo>::zeroed();
    // SAFETY: Query does not dereference the specified address; its output is a
    // correctly sized x64 Windows record containing only integer/pointer fields.
    let bytes = unsafe {
        VirtualQuery(
            address as *const _,
            information.as_mut_ptr(),
            std::mem::size_of::<MemoryInfo>(),
        )
    };
    assert_eq!(bytes, std::mem::size_of::<MemoryInfo>());
    unsafe { information.assume_init() }
}
#[derive(Clone, Copy)]
struct StackSample {
    reserved: usize,
    committed: usize,
    guard: usize,
    regions: usize,
    reported: usize,
}
fn stack_raw() -> StackSample {
    let (mut low, mut high) = (0, 0);
    // SAFETY: Windows writes the calling thread's stack bounds into two locals.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    let marker = 0usize;
    let region = query(&marker as *const _ as usize);
    let base = region.allocation_base as usize;
    let mut at = base;
    let (mut committed, mut guard, mut regions) = (0, 0, 0);
    while at < high {
        let region = query(at);
        assert_eq!(region.allocation_base as usize, base);
        let end = (region.base as usize + region.region_size).min(high);
        assert!(end > at);
        if region.state == 0x1000 {
            committed += end - at;
            if region.protect & 0x100 != 0 {
                guard += end - at;
            }
        }
        regions += 1;
        at = end;
    }
    StackSample {
        reserved: high - base,
        committed,
        guard,
        regions,
        reported: high - low,
    }
}
impl StackSample {
    fn value(self) -> Value {
        json!({"reserved_bytes":self.reserved,"committed_bytes":self.committed,"guard_bytes":self.guard,"regions":self.regions,"api_reported_extent_bytes":self.reported,
        "meaning":"Read-only VirtualQuery of this original thread's own stack allocation after work; committed pages are a conservative page-granular high-water observation including probe/closure frames, not exact deepest written byte"})
    }
}
