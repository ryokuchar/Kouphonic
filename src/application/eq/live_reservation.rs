//! Pre-intent I/R transaction on the original owners. Production gates stay shut.
use super::*;
#[cfg(test)]
use std::time::Instant;

pub(super) struct Pending {
    pub key: c::DspKey,
    pub(super) ticket: render::LiveTicket,
    prior: c::IntentStamp,
    context_revision: NonZeroU64,
    pub(super) deferred: bool,
}
impl Owner {
    fn eq_live_control_current(
        &self,
        key: &c::DspKey,
        mailbox: &Mailbox,
        commands: &VecDeque<(u64, Command)>,
    ) -> bool {
        !self.shared.closing.load(Ordering::Acquire)
            && !mailbox.uncertain
            && !self.settings_work_pending()
            && self.eq_runtime.active.is_none()
            && mailbox
                .slots
                .iter()
                .flatten()
                .any(|s| s.status.token == key.token && s.status.phase == EqOperationPhase::Saved)
            && mailbox.latest_token == key.token.get()
            && mailbox
                .slots
                .iter()
                .flatten()
                .all(|s| s.operation.is_none() && !s.retry_readback)
            && !commands.iter().any(|(_, c)| c.affects_live_eq())
            && self.view.eq.saved.revision == key.document_revision
            && self
                .view
                .eq
                .saved
                .active_profile()
                .is_ok_and(|p| p.id == key.profile_id && p.revision == key.profile_revision)
            && self.eq_preflight_matches(key)
            && !self.eq_runtime.compiler.closed
            && self
                .eq_runtime
                .compiler
                .source
                .live_stable(key, self.eq_runtime.compiler.intent)
            && !self.eq_runtime.compiler.output.has_pending()
    }
    pub(super) fn eq_request_live_reservation(
        &mut self,
    ) -> Result<render::LiveTicket, c::DspReason> {
        let key = self
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .ok_or(c::DspReason::Busy)?
            .key
            .clone();
        if self.eq_runtime.compiler.live_pending.is_some() {
            return Err(c::DspReason::Busy);
        }
        let shared = self.shared.clone();
        let commands = shared.commands.try_lock().map_err(|_| c::DspReason::Busy)?;
        let mailbox = shared.eq.try_lock().map_err(|_| c::DspReason::Busy)?;
        let settings = shared
            .metadata_save
            .try_lock()
            .map_err(|_| c::DspReason::Busy)?;
        if settings.reserved
            || settings.pending.is_some()
            || !self.eq_live_control_current(&key, &mailbox, &commands)
        {
            return Err(c::DspReason::Stale);
        }
        self.eq_live_binding_state(&key)?;
        let runtime = &mut self.eq_runtime.compiler;
        let service = runtime.service.as_ref().ok_or(c::DspReason::Stale)?;
        let q = service
            .shared
            .queue
            .try_lock()
            .map_err(|_| c::DspReason::Busy)?;
        if q.leased.as_ref() != Some(&key)
            || q.active.is_some()
            || q.pending.is_some()
            || q.result.is_some()
        {
            return Err(c::DspReason::Busy);
        }
        let mut owners = runtime.render_records.iter().flatten();
        let predecessor = owners.next().ok_or(c::DspReason::Stale)?;
        let effective = predecessor
            .binding
            .as_ref()
            .map_or(&predecessor.key, |b| &b.key);
        if owners.next().is_some()
            || predecessor
                .binding
                .as_ref()
                .is_some_and(|b| Some(b.serial) != runtime.source.live_binding())
            || self
                .view
                .eq
                .applied
                .as_ref()
                .is_none_or(|a| a.key != *effective)
        {
            return Err(c::DspReason::PrimingUnqualified);
        }
        let prior = runtime.intent.ok_or(c::DspReason::Stale)?;
        let context_revision = runtime.contexts[0]
            .as_ref()
            .ok_or(c::DspReason::Stale)?
            .revision;
        let ticket = runtime
            .ready
            .as_mut()
            .unwrap()
            .prepared
            .reserve_live(
                &shared.eq_live_fence,
                predecessor.preparation.clone(),
                effective,
                runtime.source.live_binding(),
            )
            .map_err(|_| c::DspReason::PrimingUnqualified)?;
        #[cfg(test)]
        if let Some(s) = &runtime.startup_scenario {
            s.record(
                "live_requested",
                key.token.get(),
                Some(key.document_revision.get()),
                Some(&key),
                Instant::now(),
            );
        }
        runtime.live_pending = Some(Pending {
            key,
            ticket: ticket.clone(),
            prior,
            context_revision,
            deferred: false,
        });
        Ok(ticket)
    }
    pub(super) fn eq_live_reservation_tick(&mut self) {
        let Some(pending) = &self.eq_runtime.compiler.live_pending else {
            return;
        };
        let phase = pending.ticket.phase();
        if phase == render::LivePhase::Consumed {
            #[cfg(test)]
            if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
                s.record(
                    "consumed_observed",
                    pending.key.token.get(),
                    Some(pending.key.document_revision.get()),
                    Some(&pending.key),
                    Instant::now(),
                );
            }
            self.eq_runtime
                .compiler
                .live_pending
                .take()
                .unwrap()
                .ticket
                .release();
            return;
        }
        if pending.deferred {
            if let Ok(mut mailbox) = self.shared.eq.try_lock()
                && let Some(slot) = mailbox
                    .slots
                    .iter_mut()
                    .flatten()
                    .find(|s| s.status.token == pending.key.token)
            {
                slot.status.dsp_state = Some(c::DspState::Saved);
            }
            return;
        }
        if phase == render::LivePhase::Requested {
            return;
        }
        if matches!(
            phase,
            render::LivePhase::Committed | render::LivePhase::CommittedInvalidated
        ) {
            return;
        }
        #[cfg(test)]
        if phase == render::LivePhase::Granted
            && let Some(s) = &self.eq_runtime.compiler.startup_scenario
        {
            s.record(
                "grant_observed",
                pending.key.token.get(),
                Some(pending.key.document_revision.get()),
                Some(&pending.key),
                Instant::now(),
            );
        }
        let key = pending.key.clone();
        let ticket = pending.ticket.clone();
        let prior = pending.prior;
        let context_revision = pending.context_revision;
        let shared = self.shared.clone();
        let attempt = (|| -> Result<bool, ()> {
            // Guard contention is transient. It cannot revoke a valid original
            // grant or turn capacity pressure into a durable live refusal.
            let commands = shared.commands.try_lock().map_err(|_| ())?;
            let mailbox = shared.eq.try_lock().map_err(|_| ())?;
            let settings = shared.metadata_save.try_lock().map_err(|_| ())?;
            let Some(grant) = ticket.grant() else {
                return Ok(false);
            };
            if settings.reserved
                || settings.pending.is_some()
                || !self.eq_live_control_current(&key, &mailbox, &commands)
                || self.eq_runtime.compiler.intent != Some(prior)
                || self.eq_runtime.compiler.contexts[0]
                    .as_ref()
                    .is_none_or(|c| c.revision != context_revision)
            {
                return Ok(false);
            }
            match self.eq_live_binding_state(&key) {
                Ok(()) => {}
                Err(c::DspReason::Busy) => return Err(()),
                Err(_) => return Ok(false),
            }
            let Some(service) = self.eq_runtime.compiler.service.as_ref() else {
                return Ok(false);
            };
            let queue = service.shared.queue.try_lock().map_err(|_| ())?;
            if queue.active.is_some()
                || queue.pending.is_some()
                || queue.result.is_some()
                || queue.leased.is_some()
            {
                return Err(());
            }
            // Only this Application owner submits compiler work, and there is
            // no queued job here. Release before callbacks that may retire a
            // source lease; retain all original control guards through commit.
            drop(queue);
            let Some(commit) = grant.commit() else {
                return Ok(false);
            };
            #[cfg(test)]
            if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
                s.record(
                    "commit_cas",
                    key.token.get(),
                    Some(key.document_revision.get()),
                    Some(&key),
                    Instant::now(),
                );
            }
            #[cfg(test)]
            if let Some(gate) = &self.eq_runtime.compiler.commit_gate {
                gate.pass();
            }
            self.eq_accept_live_preflight(&key, &commit);
            Ok(true)
        })();
        let Ok(committed) = attempt else {
            return;
        };
        #[cfg(test)]
        if committed && let Some(trace) = &self.eq_runtime.compiler.timing_qualification {
            trace.note(
                "live_committed",
                key.token,
                Some(key.document_revision),
                Some(&key),
            );
        }
        if !committed {
            ticket.invalidate();
            if let Some(pending) = &mut self.eq_runtime.compiler.live_pending {
                pending.deferred = true;
            }
            self.eq_restore_unpublished_preflight();
            self.eq_defer_saved_retaining_render(key.token);
        }
    }
    pub(super) fn eq_defer_saved_retaining_render(&mut self, token: c::OperationToken) {
        #[cfg(test)]
        if let Some(trace) = &self.eq_runtime.compiler.timing_qualification {
            trace.note(
                "live_deferred",
                token,
                Some(self.view.eq.saved.revision),
                None,
            );
        }
        self.eq_defer_saved_with_owner(token, Some(c::LiveDeferralReason::Unqualified), false);
    }
    /// Release only after an authenticated original descriptor return or join.
    pub(super) fn eq_live_original_return(&mut self, key: &c::DspKey) {
        if self
            .eq_runtime
            .compiler
            .live_pending
            .as_ref()
            .is_some_and(|p| p.key == *key)
        {
            let pending = self.eq_runtime.compiler.live_pending.take().unwrap();
            pending.ticket.invalidate();
            if self.eq_preflight_matches(key) {
                self.eq_restore_unpublished_preflight();
                self.eq_defer_saved_retaining_render(key.token);
            }
            pending.ticket.release_after_original_return();
        }
    }
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct CommitGate {
    state: Mutex<(bool, bool)>,
    wake: Condvar,
}
#[cfg(test)]
impl CommitGate {
    pub(super) fn pass(&self) {
        let mut state = self.state.lock().unwrap();
        state.0 = true;
        self.wake.notify_all();
        drop(self.wake.wait_while(state, |s| !s.1).unwrap());
    }
    pub(super) fn reached(&self) {
        let state = self.state.lock().unwrap();
        let (state, timeout) = self
            .wake
            .wait_timeout_while(state, Duration::from_secs(5), |s| !s.0)
            .unwrap();
        assert!(
            !timeout.timed_out() && state.0,
            "post-CAS barrier did not arrive"
        );
    }
    pub(super) fn release(&self) {
        self.state.lock().unwrap().1 = true;
        self.wake.notify_all();
    }
}
