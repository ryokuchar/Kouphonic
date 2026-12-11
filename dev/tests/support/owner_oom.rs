//! Test-only exact Renderer request refusal and bounded original-thread ledger.
//! No native/OS-memory failure, source grant, production owner or heap registry.
use std::{alloc::Layout, cell::{Cell, RefCell}, sync::{Arc, Mutex}, thread::ThreadId};
const SLOTS: usize = 64;
#[derive(Clone, Copy, Default)]
struct Row { pointer: usize, bytes: usize }
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Report {
    pub requested_bytes: usize,
    pub requested_align: usize,
    pub refused: usize,
    pub successful_allocations: usize,
    pub original_frees: usize,
    pub allocated_bytes: usize,
    pub freed_bytes: usize,
    pub live_allocations: usize,
    pub live_bytes: usize,
    pub foreign_frees: usize,
    pub overflow: bool,
    pub unexpected_null: bool,
}
struct State {
    armed: bool,
    tracking: bool,
    in_owner: bool,
    report: Report,
    rows: [Row; SLOTS],
    job: Option<Arc<JobProbe>>,
}
impl State {
    const fn empty() -> Self { Self { armed: false, tracking: false, in_owner: false,
        report: Report { requested_bytes:0, requested_align:0, refused:0,
            successful_allocations:0, original_frees:0, allocated_bytes:0, freed_bytes:0,
            live_allocations:0, live_bytes:0, foreign_frees:0, overflow:false, unexpected_null:false },
        rows:[Row { pointer:0, bytes:0 };SLOTS], job: None } }
}
thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State::empty()) };
    static FINISHED: Cell<Option<Report>> = const { Cell::new(None) };
    static NEXT_ENGINE: Cell<Option<Arc<JobProbe>>> = const { Cell::new(None) };
}

pub(crate) struct JobProbe {
    target: Mutex<Option<(u64, u64)>>,
    report: Mutex<Option<(ThreadId, Report)>>,
    last_job: Mutex<Option<(u64, u64, ThreadId)>>,
}

impl JobProbe {
    pub(crate) fn attach_to_next_engine(epoch: u64, source: u64) -> Arc<Self> {
        let probe = Arc::new(Self {
            target: Mutex::new(Some((epoch, source))),
            report: Mutex::new(None),
            last_job: Mutex::new(None),
        });
        assert!(NEXT_ENGINE.with(|next| next.replace(Some(probe.clone()))).is_none());
        probe
    }

    pub(crate) fn admit(self: &Arc<Self>, epoch: u64, source: u64) {
        *self.last_job.lock().unwrap() = Some((epoch, source, std::thread::current().id()));
        let mut target = self.target.lock().unwrap();
        if *target == Some((epoch, source)) {
            target.take();
            arm_current();
            STATE.with(|state| state.borrow_mut().job = Some(self.clone()));
        }
    }

    pub(crate) fn take_report(&self) -> (ThreadId, Report) {
        assert!(self.target.lock().unwrap().is_none());
        self.report.lock().unwrap().take().expect("original engine allocator report")
    }

    pub(crate) fn last_job(&self) -> (u64, u64, ThreadId) {
        self.last_job.lock().unwrap().expect("original engine job admission")
    }
}

pub(crate) fn take_engine_probe() -> Option<Arc<JobProbe>> {
    NEXT_ENGINE.with(Cell::take)
}

pub(crate) fn arm_current() {
    STATE.with(|s| { let mut s=s.borrow_mut(); assert!(!s.armed && !s.tracking);
        *s=State::empty(); s.armed=true; });
}
pub(crate) fn take_report() -> (std::thread::ThreadId,Report) {
    let report = FINISHED.with(Cell::take).expect("original scoped allocator report");
    (std::thread::current().id(), report)
}
pub(crate) struct Audit(bool);
pub(crate) fn transport_scope() -> Audit {
    let active=STATE.with(|s| { let mut s=s.borrow_mut();
        if s.armed { assert!(!s.tracking);s.tracking=true;true } else {false} });
    Audit(active)
}
impl Drop for Audit {
    fn drop(&mut self) {
        if !self.0 { return; }
        let (report, job)=STATE.with(|s|{let mut s=s.borrow_mut();s.tracking=false;s.armed=false;
            s.report.live_allocations=s.rows.iter().filter(|r|r.pointer!=0).count();
            s.report.live_bytes=s.rows.iter().map(|r|r.bytes).sum();(s.report,s.job.take())});
        if let Some(job) = job {
            let mut done = job.report.lock().unwrap();
            assert!(done.replace((std::thread::current().id(), report)).is_none());
        } else {
            assert!(FINISHED.with(|done| done.replace(Some(report))).is_none());
        }
    }
}
pub(crate) struct OwnerScope(bool);
pub(crate) fn owner_scope(layout:Layout) -> OwnerScope {
    let active=STATE.with(|s|{let mut s=s.borrow_mut();
        if s.tracking {assert!(!s.in_owner);s.in_owner=true;
            s.report.requested_bytes=layout.size();s.report.requested_align=layout.align();true}
        else {false}});
    OwnerScope(active)
}
impl Drop for OwnerScope {
    fn drop(&mut self){if self.0 {STATE.with(|s|s.borrow_mut().in_owner=false);}}
}
/// Called only by the test GlobalAlloc::alloc path. No allocator callback panics,
/// allocates, formats, locks a process mutex or changes unrelated requests.
pub(crate) fn refuse_alloc(layout:Layout)->bool {
    STATE.try_with(|s|{let Ok(mut s)=s.try_borrow_mut() else{return false};
        if s.armed && s.tracking && s.in_owner && s.report.refused==0
            && layout.size()==s.report.requested_bytes && layout.align()==s.report.requested_align {
            s.report.refused+=1;s.armed=false;true
        } else {false}}).unwrap_or(false)
}
pub(crate) fn allocated(pointer:*mut u8, bytes:usize) {
    let _=STATE.try_with(|s|{let Ok(mut s)=s.try_borrow_mut() else{return};if !s.tracking{return;}
        if pointer.is_null(){s.report.unexpected_null=true;return;}
        if let Some(row)=s.rows.iter_mut().find(|r|r.pointer==0) {*row=Row{pointer:pointer as usize,bytes};}
        else{s.report.overflow=true;}
        s.report.successful_allocations+=1;s.report.allocated_bytes+=bytes;
    });
}
/// Invoked after System dealloc/realloc returned; pointer values are never read.
pub(crate) fn freed(pointer:*mut u8) {
    let _=STATE.try_with(|s|{let Ok(mut s)=s.try_borrow_mut() else{return};if !s.tracking{return;}
        if let Some(index)=s.rows.iter().position(|r|r.pointer==pointer as usize) {
            let bytes=s.rows[index].bytes;s.rows[index]=Row::default();
            s.report.original_frees+=1;s.report.freed_bytes+=bytes;
        } else {s.report.foreign_frees+=1;}
    });
}
pub(crate) fn assert_clean(report:Report) {
    assert_eq!(report.refused,1,"{report:?}");
    assert!(report.successful_allocations>0,"real transport allocations preceded NULL");
    assert_eq!(report.successful_allocations,report.original_frees,"{report:?}");
    assert_eq!(report.allocated_bytes,report.freed_bytes,"{report:?}");
    assert_eq!((report.live_allocations,report.live_bytes,report.foreign_frees),(0,0,0),"{report:?}");
    assert!(!report.overflow && !report.unexpected_null,"{report:?}");
}

#[cfg(test)]
mod controls {
    use super::*;
    #[test]
    fn exact_owner_refusal_does_not_reject_equal_requests_outside_scope_or_on_foreign_thread() {
        arm_current();let audit=transport_scope();let layout=Layout::new::<crate::playback::typed_transport::Renderer>();
        { let _owner=owner_scope(layout);
          assert!(!refuse_alloc(Layout::from_size_align(layout.size(),layout.align()*2).unwrap()));
          assert!(!std::thread::spawn(move||refuse_alloc(layout)).join().unwrap()); }
        // Only exercise the nonallocating predicate: no real allocation is refused here.
        assert!(!refuse_alloc(layout));drop(audit);
        let (_,r)=take_report();assert_eq!(r.refused,0);
    }
}
