//! GPL-3.0-only. Finite atomic protocol and explicit receipt fixtures; no hardware.
use super::*;

#[test]
fn invalidation_and_commit_have_one_ordered_winner_without_aba() {
    let fence = Arc::new(LiveFence::default());
    for commit_first in [false, true] {
        let ticket = fence.request().unwrap();
        assert!(ticket.transition(LivePhase::Requested, LivePhase::Granted));
        let grant = ticket.grant().unwrap();
        if commit_first {
            assert!(grant.commit().is_some());
            fence.invalidate();
            assert_eq!(ticket.phase(), LivePhase::CommittedInvalidated);
            assert!(ticket.transition(LivePhase::CommittedInvalidated, LivePhase::Consumed));
        } else {
            fence.invalidate();
            assert!(grant.commit().is_none());
            assert_eq!(ticket.phase(), LivePhase::Revoked);
        }
        assert!(fence.request().is_err(), "return/consumption owns the slot");
        ticket.release();
        let heir = fence.request().unwrap();
        ticket.invalidate();
        ticket.release();
        assert_eq!(
            heir.phase(),
            LivePhase::Requested,
            "old ticket cannot revoke/release heir"
        );
        heir.invalidate();
        heir.release();
    }
}

#[test]
fn concurrent_grant_commit_and_invalidation_keep_commit_truth() {
    use std::sync::Barrier;
    // One finite race per state, no timing threshold or favorable retries.
    for grant_race in [true, false] {
        let fence = Arc::new(LiveFence::default());
        let ticket = fence.request().unwrap();
        if !grant_race {
            assert!(ticket.transition(LivePhase::Requested, LivePhase::Granted));
        }
        let barrier = Arc::new(Barrier::new(2));
        let other = fence.clone();
        let start = barrier.clone();
        let join = std::thread::spawn(move || {
            start.wait();
            other.invalidate();
        });
        barrier.wait();
        let won = if grant_race {
            ticket.transition(LivePhase::Requested, LivePhase::Granted)
        } else {
            ticket.grant().and_then(LiveGrant::commit).is_some()
        };
        join.join().unwrap();
        if grant_race || !won {
            assert_eq!(ticket.phase(), LivePhase::Revoked);
        } else {
            assert_eq!(ticket.phase(), LivePhase::CommittedInvalidated);
            ticket.transition(LivePhase::CommittedInvalidated, LivePhase::Consumed);
        }
        ticket.release();
    }
}

#[test]
fn sequence_exhaustion_refuses_without_reusing_a_ticket() {
    let fence = Arc::new(LiveFence(AtomicU64::new(u64::MAX & !7)));
    assert!(matches!(fence.request(), Err(Error::Capacity)));
}

impl Facade {
    /// Synthetic Ready receipts only. They never represent native Applied.
    pub(crate) fn live_fixture_keep_reply_slots(&mut self, free: usize) {
        assert!(self.replies.slots() >= free);
        while self.replies.slots() > free {
            let receipt = self
                .active
                .as_ref()
                .unwrap()
                .receipt(contract::DspState::Ready, None);
            assert!(
                self.replies
                    .push(Reply {
                        receipt,
                        retired: None
                    })
                    .is_ok()
            );
        }
    }
}

impl Renderer {
    pub(crate) fn live_fixture_keep_reply_slots(&mut self, free: usize) {
        self.dsp.as_mut().unwrap().live_fixture_keep_reply_slots(free);
    }
}

impl Renderer {
    pub(crate) fn live_fixture_owner_keys(
        &self,
    ) -> (Option<contract::DspKey>, Option<contract::DspKey>) {
        let f = self.dsp.as_ref().unwrap();
        (
            f.active.as_ref().map(|p| p.key.clone()),
            f.waiting.as_ref().map(|p| p.key.clone()),
        )
    }
}
impl Port {
    pub(crate) fn live_fixture_pending_intent(&mut self, intent: contract::IntentStamp) {
        assert!(
            self.intent_send
                .push(transition::IntentControl::Desire(intent))
                .is_ok()
        );
    }
}
