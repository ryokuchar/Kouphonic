//! GPL-3.0-only. Opt-in sole-consumer test counters; no DB fixture or second poller.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct ReclaimProbe {
    pub(super) physical_sets: usize,
    pub(super) peak_sets: usize,
    pub(super) captures: usize,
    pub(super) reclaimed_sets: usize,
    pub(super) cleanup_replies: usize,
    pub(super) removed_rows: usize,
    pub(super) max_chunk: usize,
}
impl Coordinator {
    pub(super) fn observe_reclamation(&self, payload: &Payload) {
        let Some(mut probe) = self.reclaim_probe.get() else {
            return;
        };
        match payload {
            Payload::Selection(s::Response::Scope { .. }) => probe.physical_sets += 1,
            Payload::Selection(s::Response::Capture(_)) => {
                probe.physical_sets += 1;
                probe.captures += 1;
            }
            Payload::Selection(s::Response::Reclaimed(progress)) => {
                probe.cleanup_replies += 1;
                probe.removed_rows += progress.removed_rows;
                probe.max_chunk = probe.max_chunk.max(progress.removed_rows);
                if progress.removed_set {
                    probe.physical_sets = probe.physical_sets.checked_sub(1).unwrap();
                    probe.reclaimed_sets += 1;
                }
                assert!(progress.removed_rows <= 128);
            }
            _ => (),
        }
        probe.peak_sets = probe.peak_sets.max(probe.physical_sets);
        assert!(
            probe.physical_sets <= 4,
            "physical selection bound: {probe:?}"
        );
        self.reclaim_probe.set(Some(probe));
    }
}
