//! Opt-in ordinary-layout allocator/lifetime diagnostic; no native admission.
use crate::{owner_oom_support as oom, playback::session::source};
use std::{alloc::Layout, sync::atomic::{AtomicBool,AtomicU32,AtomicU64,AtomicUsize,Ordering as O}};
static ACTIVE:AtomicBool=AtomicBool::new(false);
static SEQ:AtomicU64=AtomicU64::new(0);
static EXPECTED_EPOCH:AtomicU64=AtomicU64::new(0);
static FAULT:AtomicBool=AtomicBool::new(false);
struct Row {state:AtomicU32,base:AtomicUsize,bytes:AtomicUsize,align:AtomicUsize,registered:AtomicU64,freed:AtomicU64,thread:AtomicU32}
impl Row {const fn new()->Self{Self{state:AtomicU32::new(0),base:AtomicUsize::new(0),bytes:AtomicUsize::new(0),align:AtomicUsize::new(0),registered:AtomicU64::new(0),freed:AtomicU64::new(0),thread:AtomicU32::new(0)}}}
static ROWS:[Row;7]=[const{Row::new()};7];
static OUTPUT_JOIN:AtomicU64=AtomicU64::new(0);
static BEFORE_RENDERER_DROP:AtomicU64=AtomicU64::new(0);
static AFTER_RENDERER_DROP:AtomicU64=AtomicU64::new(0);
static STRONG_GONE:AtomicU64=AtomicU64::new(0);
static WEAK_DROPPED:AtomicU64=AtomicU64::new(0);
static PAYLOADS_GONE:AtomicBool=AtomicBool::new(false);
static FREED_BEFORE_WEAK:AtomicUsize=AtomicUsize::new(99);
static ADMITTED_THREAD:AtomicU32=AtomicU32::new(0);
fn tick()->u64{SEQ.fetch_add(1,O::SeqCst)+1}
fn tid()->u32{
    // SAFETY: GetCurrentThreadId takes no pointers and retains no resources.
    unsafe{windows_sys::Win32::System::Threading::GetCurrentThreadId()}
}
pub(crate) fn active()->bool{ACTIVE.load(O::Acquire)}
pub(crate) fn admitted(epoch:u64){if active()&&epoch==EXPECTED_EPOCH.load(O::Acquire){ADMITTED_THREAD.store(tid(),O::Release);}}
pub(crate) fn original_worker()->u32{let id=ADMITTED_THREAD.load(O::Acquire);assert_ne!(id,0);id}
pub(crate) fn begin(epoch:u64){assert!(!ACTIVE.swap(true,O::AcqRel));EXPECTED_EPOCH.store(epoch,O::Release);}
fn register(index:usize,base:usize,bytes:usize,align:usize){
    let r=&ROWS[index];if r.state.compare_exchange(0,3,O::AcqRel,O::Acquire).is_err(){FAULT.store(true,O::Release);return;}
    r.base.store(base,O::Relaxed);r.bytes.store(bytes,O::Relaxed);r.align.store(align,O::Relaxed);
    r.registered.store(tick(),O::Relaxed);r.state.store(1,O::Release);
}
/// Allocator hooks: no formatting, allocation, process mutex or pointer reads.
pub fn refuse_alloc(layout:Layout)->bool{oom::refuse_alloc(layout)}
pub fn allocated(pointer:*mut u8,layout:Layout){
    oom::allocated(pointer,layout.size());
    if active() && !pointer.is_null() && oom::observing_owner(layout) {
        register(0,pointer as usize,layout.size(),layout.align());
    }
}
/// Call after System.dealloc, or after a successful System.realloc, returned.
pub fn freed(pointer:*mut u8,layout:Layout){
    oom::freed(pointer);
    if !active(){return;}
    for r in &ROWS {
        if r.state.load(O::Acquire)==1 && r.base.load(O::Relaxed)==pointer as usize
            && r.state.compare_exchange(1,2,O::AcqRel,O::Acquire).is_ok() {
            if r.bytes.load(O::Relaxed)!=layout.size() || r.align.load(O::Relaxed)!=layout.align(){FAULT.store(true,O::Release);}
            r.thread.store(tid(),O::Relaxed);r.freed.store(tick(),O::Release);
        }
    }
}
pub(crate) fn observe_binding<T>(binding:&std::rc::Rc<T>){
    if !active(){return;}
    let (full,offset)=Layout::new::<[usize;2]>().extend(Layout::new::<T>()).unwrap();let full=full.pad_to_align();
    register(6,std::rc::Rc::as_ptr(binding)as usize-offset,full.size(),full.align());
}
pub(crate) fn output_joined(epoch:u64){if active()&&epoch==EXPECTED_EPOCH.load(O::Acquire){OUTPUT_JOIN.store(tick(),O::Release);}}
pub(crate) fn before_renderer_drop(pointer:usize){if active()&&pointer==ROWS[0].base.load(O::Acquire){BEFORE_RENDERER_DROP.store(tick(),O::Release);}}
pub(crate) fn after_renderer_drop(pointer:usize){if active()&&pointer==ROWS[0].base.load(O::Acquire){AFTER_RENDERER_DROP.store(tick(),O::Release);}}
/// Declared before the original provider/admission/server locals. Their natural
/// reverse-order drops run first; only these five added Weak witnesses remain.
pub(crate) struct OriginalProviderWitness(Option<source::backing::PersistentBacking>);
impl OriginalProviderWitness{
    pub(crate) fn new()->Self{Self(None)}
    pub(crate) fn bind<A:crate::decoder_provider::Authority+'static>(&mut self,owner:&source::Owner<A>){
        if !active(){return;}
        let view=owner.observe_persistent_backing(|p|p.persistent_backing_witness()).unwrap();
        for (i,(base,bytes,align))in view.snapshot().diagnostic_original_ranges().into_iter().enumerate(){register(i+1,base,bytes,align);}
        self.0=Some(view);
    }
}
impl Drop for OriginalProviderWitness{
    fn drop(&mut self){if let Some(view)=self.0.take(){
        PAYLOADS_GONE.store(view.snapshot().all_payloads_gone,O::Release);
        FREED_BEFORE_WEAK.store(ROWS[1..6].iter().filter(|r|r.state.load(O::Acquire)==2).count(),O::Release);
        STRONG_GONE.store(tick(),O::Release);drop(view);WEAK_DROPPED.store(tick(),O::Release);
    }}
}
pub(crate) fn finish(worker:u32)->serde_json::Value{
    assert!(active()&&!FAULT.load(O::Acquire));
    let joined=OUTPUT_JOIN.load(O::Acquire);let before=BEFORE_RENDERER_DROP.load(O::Acquire);
    let free=ROWS[0].freed.load(O::Acquire);let after=AFTER_RENDERER_DROP.load(O::Acquire);
    let strong=STRONG_GONE.load(O::Acquire);let weak=WEAK_DROPPED.load(O::Acquire);
    assert!(joined>0&&joined<before&&before<free&&free<after&&after<strong&&strong<weak);
    assert!(PAYLOADS_GONE.load(O::Acquire));assert_eq!(FREED_BEFORE_WEAK.load(O::Acquire),0);
    let names=["Renderer","Shared Rc","Authority Rc","source-active Rc","provider-active Arc","capture-live Arc","authority-binding Rc"];
    let rows:Vec<_>=ROWS.iter().enumerate().map(|(i,r)|{
        assert_eq!(r.state.load(O::Acquire),2,"original allocation not freed: {}",names[i]);
        assert_eq!(r.thread.load(O::Acquire),worker);
        let freed=r.freed.load(O::Acquire);assert!(freed>r.registered.load(O::Acquire));
        if (1..6).contains(&i){assert!(strong<freed&&freed<weak);}
        if i==6{assert!(after<freed&&freed<strong);}
        serde_json::json!({"owner":names[i],"bytes":r.bytes.load(O::Acquire),"align":r.align.load(O::Acquire),
            "registered_seq":r.registered.load(O::Acquire),"freed_seq":freed,"freed_on_original_worker":true,
            "allocator_allocation_observed":i==0,"original_pointer_layout_free_observed":true})
    }).collect();
    assert_eq!(ROWS[0].bytes.load(O::Acquire),108128);
    assert_eq!(ROWS[1..6].iter().map(|r|r.bytes.load(O::Acquire)).sum::<usize>(),5872);
    assert_eq!(ROWS[6].bytes.load(O::Acquire),896);
    ACTIVE.store(false,O::Release);
    serde_json::json!({"rows":rows,"output_join_seq":joined,"before_renderer_drop_seq":before,
        "renderer_System_free_seq":free,"after_renderer_drop_seq":after,"original_provider_payloads_gone_seq":strong,
        "observer_Weak_dropped_seq":weak,"provider_payloads_gone":true,"provider_backings_freed_before_observer_Weak_drop":0,
        "all_seven_original_requests_freed":true,"no_general_native_or_process_memory_bound":true})
}
pub fn run()->serde_json::Value{crate::application::Application::ordinary_owner_lifetime_diagnostic()}
