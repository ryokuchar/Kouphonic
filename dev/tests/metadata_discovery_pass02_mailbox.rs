// GPL-3.0-only. Snapshot-only read-only readiness observer for deterministic delivery.
use super::*;
pub(crate) fn ready(worker:&LibraryWorker)->bool {
    worker.control.details.state.lock().unwrap().result.is_some()
}
