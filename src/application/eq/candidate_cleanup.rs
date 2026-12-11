//! Actual B job/return joins for one opaque original Queue/core discard ticket.
use super::*;
use crate::playback::device::{CandidateDiscardStatus as Status, CandidateDiscardTicket as Ticket};

fn matches(ticket: Ticket, identity: crate::pcm::Identity) -> bool {
    identity.output_epoch == ticket.generation()
        && identity.source_generation == ticket.source_session()
}
impl Owner {
    #[cfg(test)]
    pub(in crate::application) fn eq_boundary_wait_diagnostic(&self) -> String {
        let r = &self.eq_runtime.compiler;
        let work = r.service.as_ref().map(|s| {
            let q = s.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            (
                q.pending.as_ref().map(|j| j.key.identity),
                q.active.as_ref().map(|k| k.identity),
                q.result.as_ref().map(|c| c.job.key.identity),
                q.leased.as_ref().map(|k| k.identity),
            )
        });
        format!(
            "contexts={:?} work={work:?} ready={:?} records={:?} source_pending={} lane_epoch={:?}",
            self.eq_candidate_cleanup_test_contexts(),
            r.ready.as_ref().map(|r| r.key.identity),
            r.render_records
                .iter()
                .flatten()
                .map(|r| r.key.identity)
                .collect::<Vec<_>>(),
            self.queue_boundary_cleanup_ticket().is_some_and(
                |t| self.eq_candidate_source_pending(t.generation(), t.source_session())
            ),
            r.lane_epoch
        )
    }
    #[cfg(test)]
    pub(in crate::application) fn eq_candidate_cleanup_test_pending(
        &self,
    ) -> Option<crate::pcm::Identity> {
        self.eq_runtime.compiler.service.as_ref().and_then(|s| {
            s.shared
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pending
                .as_ref()
                .map(|j| j.key.identity)
        })
    }
    #[cfg(test)]
    pub(in crate::application) fn eq_candidate_cleanup_test_contexts(
        &self,
    ) -> [Option<(crate::pcm::Identity, bool, usize)>; 2] {
        std::array::from_fn(|i| {
            self.eq_runtime.compiler.contexts[i].as_ref().map(|c| {
                (
                    c.identity,
                    c.retired.load(Ordering::Acquire),
                    Arc::as_ptr(c) as usize,
                )
            })
        })
    }
    #[cfg(test)]
    pub(in crate::application) fn eq_candidate_cleanup_test_active(
        &self,
    ) -> Option<crate::pcm::Identity> {
        self.eq_runtime.compiler.service.as_ref().and_then(|s| {
            s.shared
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .active
                .as_ref()
                .map(|k| k.identity)
        })
    }
    #[cfg(test)]
    pub(in crate::application) fn eq_candidate_cleanup_test_worker_idle(&self) -> bool {
        self.eq_runtime.compiler.service.as_ref().is_none_or(|s| {
            let q = s.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.pending.is_none() && q.result.is_none() && q.active.is_none()
        })
    }
    pub(super) fn eq_candidate_cleanup_matches(&self, identity: crate::pcm::Identity) -> bool {
        self.queue_boundary_cleanup_ticket()
            .is_some_and(|ticket| matches(ticket, identity))
    }
    pub(super) fn eq_candidate_cleanup_begin(&mut self) {
        let Some(ticket) = self.queue_boundary_cleanup_ticket() else {
            return;
        };
        // A positive B commit can never acquire this ticket. Fail closed on a
        // conflicting actual current context rather than canceling A's work.
        if self.eq_runtime.compiler.contexts[0]
            .as_ref()
            .is_some_and(|c| matches(ticket, c.identity))
        {
            return;
        }
        for context in self.eq_runtime.compiler.contexts.iter().flatten() {
            if matches(ticket, context.identity) {
                context.latest_job.store(0, Ordering::Release);
            }
        }
        self.eq_cancel_candidate_source(ticket.generation(), ticket.source_session());
        if self
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .is_some_and(|r| matches(ticket, r.key.identity))
        {
            self.eq_retire_candidate(c::DspState::Interrupted);
        }
        let mut retired: [Option<c::DspKey>; 2] = Default::default();
        if let Some(service) = self.eq_runtime.compiler.service.as_mut() {
            let mut queue = service
                .shared
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if queue
                .pending
                .as_ref()
                .is_some_and(|job| matches(ticket, job.key.identity))
            {
                let job = queue.pending.take().unwrap();
                retired[0] = Some(job.key.clone());
                drop(job);
            }
            if queue
                .result
                .as_ref()
                .is_some_and(|result| matches(ticket, result.job.key.identity))
            {
                let result = queue.result.take().unwrap();
                retired[1] = Some(result.job.key.clone());
                drop(result);
            }
            // Active stays in its real slot until the original worker publishes
            // completion. Cancellation only changes its existing job predicate.
            drop(queue);
            service.shared.wake.notify_one();
        }
        for key in retired.into_iter().flatten() {
            self.eq_general_source_job_ended(key.token);
            self.eq_token_dsp_state(key.token, c::DspState::Interrupted);
            self.eq_retire_compiler_token(key.token);
        }
    }
    fn eq_candidate_cleanup_joined(&self, ticket: Ticket) -> bool {
        let runtime = &self.eq_runtime.compiler;
        if runtime.contexts[0]
            .as_ref()
            .is_some_and(|c| matches(ticket, c.identity))
        {
            return false;
        }
        if runtime
            .contexts
            .iter()
            .flatten()
            .any(|c| matches(ticket, c.identity) && c.latest_job.load(Ordering::Acquire) != 0)
            || runtime
                .ready
                .as_ref()
                .is_some_and(|r| matches(ticket, r.key.identity))
            || self.eq_candidate_source_pending(ticket.generation(), ticket.source_session())
            || runtime.render_records.iter().flatten().any(|r| {
                matches(ticket, r.key.identity)
                    || r.binding
                        .as_ref()
                        .is_some_and(|b| matches(ticket, b.key.identity))
            })
        {
            return false;
        }
        if let Some(service) = runtime.service.as_ref() {
            let queue = service
                .shared
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if queue
                .pending
                .as_ref()
                .is_some_and(|j| matches(ticket, j.key.identity))
                || queue
                    .result
                    .as_ref()
                    .is_some_and(|r| matches(ticket, r.job.key.identity))
                || queue
                    .active
                    .as_ref()
                    .is_some_and(|k| matches(ticket, k.identity))
                || queue
                    .leased
                    .as_ref()
                    .is_some_and(|k| matches(ticket, k.identity))
            {
                return false;
            }
        }
        true
    }
    pub(super) fn eq_candidate_cleanup_finish(&mut self, retiring: bool) {
        let Some(ticket) = self.queue_boundary_cleanup_ticket() else {
            return;
        };
        if !self.eq_candidate_cleanup_joined(ticket) {
            return;
        }
        let Some(player) = (if retiring {
            self.retiring.as_ref().map(|r| &r.playback)
        } else {
            self.playback.as_ref()
        }) else {
            return;
        };
        match player.successor_discard_status(ticket) {
            Status::Pending {
                native_io_retired: true,
                ..
            }
            | Status::CanceledBeforeOpen { .. } => {
                // Original active job/result/packet/bank owners have actually
                // returned above. The read-only B context remains until Core
                // publishes its subsequent real provider binding release.
                let _ = player.acknowledge_successor_processing_cleanup(ticket);
            }
            Status::Completed => {
                let identity = self
                    .eq_runtime
                    .compiler
                    .contexts
                    .iter()
                    .flatten()
                    .find(|c| matches(ticket, c.identity))
                    .map(|c| c.identity);
                if let Some(identity) = identity {
                    if !self.eq_retire_compile_segment(identity) {
                        return;
                    }
                    self.eq_forget_candidate_ready(identity);
                }
                let _ = self.queue_boundary_finish_cleanup(ticket);
            }
            // Whole-task OutputRetired independently joins/retires its context;
            // Queue consumes that original ACK, never a forged selective one.
            Status::TaskRetired(_) | Status::Pending { .. } | Status::Stale => (),
        }
    }
}
