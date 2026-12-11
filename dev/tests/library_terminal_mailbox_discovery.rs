// GPL-3.0-only. Snapshot-only actual-owner fault before taking an admitted request.
use super::*;
static FAIL_NEXT:AtomicBool=AtomicBool::new(false);
pub(crate) fn arm_failure(){FAIL_NEXT.store(true,Ordering::Release);}
pub(super) fn before_take(mailbox:&DetailsMailbox){
    let pending=mailbox.state.lock().unwrap().request.is_some();
    if pending&&FAIL_NEXT.swap(false,Ordering::AcqRel){panic!("Generated unanswered metadata request owner failure");}
}
pub(crate) fn ready(worker:&LibraryWorker)->bool{worker.control.details.state.lock().unwrap().result.is_some()}
pub(crate) fn reserved(worker:&LibraryWorker)->bool{worker.control.details.state.lock().unwrap().reserved}
