//! Session work is stored on the original SQL owner's FILE TEMP ledger.
//! This controller retains one active grant and scalar cancellation/replay fences.
use super::CopyReservation;
use crate::worker::artwork_authority::Cancellation;
use std::sync::{Arc, Mutex};

pub const METADATA_BYTES: usize = 16 * 1024;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scope { pub source: i64, pub ceiling: i64, pub after: i64 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub scope: Scope, pub generation: u64, pub revision: u64,
    pub cohort: u64, pub replay: u64, pub turn: i64, pub scope_request: i64,
    pub cleanup_only: bool,
    cleanup_epoch: u64,
    serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub operation: u64,
    pub checked: u64,
    pub stopping: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pass {
    pub cohort: u64,
    pub replay: u64,
}
impl From<Token> for Pass {
    fn from(token: Token) -> Self {
        Self { cohort: token.cohort, replay: token.replay }
    }
}

#[derive(Clone, Copy)]
pub enum Advance {
    Checked(crate::query::TrackId),
    Unavailable(crate::query::TrackId),
    End { removed: bool },
}

struct State {
    reserved: Option<(u64, u64)>,
    enabled: bool, paused: bool, has_work: bool, cleanup: bool, idle: bool,
    cleanup_epoch: u64, cleanup_failed: bool,
    generation: u64, revision: u64, cohort: u64, replay: u64, serial: u64, turn: i64,
    quota: bool, active: Option<(Token, Cancellation)>,
    progress: Option<Progress>,
    // Preemption can clear active before the original worker returns.
    fill_in_flight: Option<u64>,
    error: Option<Arc<str>>, failures: u64,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    lease: Option<CopyReservation>,
    #[cfg(test)]
    record_gate: Arc<crate::playback::device::DeviceTestGate>,
}
pub struct Control(Mutex<State>);
impl Default for Control {
    fn default() -> Self { Self(Mutex::new(State {
        reserved: None, enabled: true, paused: false, has_work: false, cleanup: false, idle: true,
        cleanup_epoch: 0, cleanup_failed: false,
        generation: 0, revision: 0, cohort: 1, replay: 1, serial: 0, turn: 0,
        quota: false, active: None, error: None, failures: 0, wake: None, lease: None,
        progress: None, fill_in_flight: None,
        #[cfg(test)]
        record_gate: Arc::default(),
    })) }
}
impl Control {
    fn cancel(s: &mut State) { if let Some((_, cancel)) = s.active.take() { cancel.cancel(); } }
    fn reset(s: &mut State) {
        Self::cancel(s); s.replay = s.replay.checked_add(1).expect("Thumbnail replay exhausted");
        s.quota = false; s.idle = false; s.cleanup_failed = false;
        if !s.progress.is_some_and(|progress| progress.stopping) {
            s.progress = None;
        }
    }
    fn signal(wake: Option<Arc<dyn Fn() + Send + Sync>>) { if let Some(wake) = wake { wake(); } }
    fn cancel_scopes(s: &mut State) {
        s.cohort = s.cohort.checked_add(1).expect("Thumbnail cohort exhausted");
        s.reserved = None; Self::schedule_cleanup(s); s.has_work = false;
        s.error = None; s.failures = 0; Self::reset(s);
    }
    fn schedule_cleanup(s: &mut State) {
        s.cleanup = true; s.cleanup_failed = false;
        s.cleanup_epoch = s.cleanup_epoch.checked_add(1).expect("Thumbnail cleanup epoch exhausted");
    }
    /// A successfully inserted receipt may already belong to a cancelled
    /// cohort. It must schedule cleanup even after an earlier empty sweep.
    pub(crate) fn recorded(&self, cohort: u64) {
        let wake = { let mut s = self.0.lock().unwrap();
            if cohort >= s.cohort { return; }
            Self::schedule_cleanup(&mut s); s.wake.clone() };
        Self::signal(wake);
    }
    #[cfg(test)]
    pub(crate) fn record_gate_for_test(&self) -> Arc<crate::playback::device::DeviceTestGate> {
        self.0.lock().unwrap().record_gate.clone()
    }
    #[cfg(test)]
    pub(crate) fn record_checkpoint_for_test(&self) { self.record_gate_for_test().pass(); }
    pub fn attach(&self, wake: Arc<dyn Fn() + Send + Sync>, lease: CopyReservation) {
        let mut s = self.0.lock().unwrap(); s.wake = Some(wake); s.lease = Some(lease);
    }
    /// Cache bookkeeping never participates in library admission capacity.
    pub(crate) fn reserve(&self, request: u64) {
        let mut s = self.0.lock().unwrap(); s.reserved = s.enabled.then_some((request, s.cohort));
    }
    pub(crate) fn reservation(&self, request: u64) -> Option<u64> {
        let s = self.0.lock().unwrap();
        s.reserved.filter(|(id, cohort)| *id == request && *cohort == s.cohort).map(|(_, cohort)| cohort)
    }
    pub(crate) fn release(&self, request: u64) {
        let mut s = self.0.lock().unwrap();
        if s.reserved.is_some_and(|(id, _)| id == request) { s.reserved = None; }
    }
    /// SQL has already recorded this obligation before the original import
    /// owner releases admission. Progress snapshots are notification only.
    pub(crate) fn retired_add(&self, request: u64, _: Scope) {
        let wake = {
            let mut s = self.0.lock().unwrap();
            if !s.enabled || s.reserved != Some((request, s.cohort)) { return; }
            s.reserved = None; s.has_work = true; Self::reset(&mut s); s.wake.clone()
        }; Self::signal(wake);
    }
    pub(crate) fn record_failure(&self, request: u64, cohort: u64, source: i64, error: &str) {
        let wake = {
            let mut s = self.0.lock().unwrap();
            if s.reserved != Some((request, cohort)) || s.cohort != cohort {
                return;
            }
            s.failures = s.failures.saturating_add(1);
            s.error = Some(format!("Background thumbnail bookkeeping incomplete ({} failed receipts; source {}): {}. Library admission is unaffected; existing commits are preserved.",
                s.failures, source, error.chars().take(256).collect::<String>()).into());
            s.quota = true; Self::cancel(&mut s); s.wake.clone()
        }; Self::signal(wake);
    }
    pub fn error(&self) -> Option<Arc<str>> { self.0.lock().unwrap().error.clone() }
    pub(crate) fn occupancy(&self, paused: bool) {
        let wake = { let mut s = self.0.lock().unwrap();
            s.paused = paused; Self::cancel(&mut s); s.wake.clone() };
        Self::signal(wake);
    }
    pub fn invalidated(&self) {
        let wake = { let mut s = self.0.lock().unwrap(); Self::reset(&mut s); s.wake.clone() };
        Self::signal(wake);
    }
    pub fn preempt(&self) { Self::cancel(&mut self.0.lock().unwrap()); }
    pub fn preferences(&self, enabled: bool) {
        let wake = { let mut s = self.0.lock().unwrap();
            if !enabled { Self::cancel_scopes(&mut s); } else { Self::reset(&mut s); }
            s.enabled = enabled; s.wake.clone() };
        Self::signal(wake);
    }
    pub fn clear(&self) {
        let wake = { let mut s = self.0.lock().unwrap(); Self::cancel_scopes(&mut s); s.wake.clone() };
        Self::signal(wake);
    }
    pub fn progress(&self) -> Option<Progress> {
        self.0.lock().unwrap().progress
    }
    /// Stop the captured batch, keeping any disk masters already published.
    pub fn cancel_fill(&self, operation: u64) {
        let wake = {
            let mut s = self.0.lock().unwrap();
            let Some(mut progress) = s.progress else { return; };
            if progress.operation != operation || progress.stopping {
                return;
            }
            Self::cancel_scopes(&mut s);
            if s.fill_in_flight.is_some() {
                progress.stopping = true;
                s.progress = Some(progress);
            }
            s.wake.clone()
        };
        Self::signal(wake);
    }
    pub fn next(&self, generation: u64, revision: u64) -> Option<(Token, Cancellation)> {
        self.next_for(generation, revision, true)
    }
    pub fn next_for(&self, generation: u64, revision: u64, pixels_available: bool) -> Option<(Token, Cancellation)> {
        let mut s = self.0.lock().unwrap();
        Self::update_environment(&mut s, generation, revision);
        let cleanup_only = s.cleanup && !s.cleanup_failed;
        let fill = pixels_available && s.enabled && !s.quota && !s.idle && s.has_work;
        if !fill && !s.progress.is_some_and(|progress| progress.stopping) {
            s.progress = None;
        }
        if s.paused || !(cleanup_only || fill) { return None; }
        s.serial = s.serial.checked_add(1).expect("Thumbnail attempt exhausted");
        s.turn = s.turn.checked_add(1).expect("Thumbnail turn exhausted");
        let token = Token { scope: Scope::default(), generation, revision, cohort: s.cohort,
            replay: s.replay, turn: s.turn, scope_request: 0, serial: s.serial,
            cleanup_only, cleanup_epoch: s.cleanup_epoch };
        let cancel = Cancellation::default(); s.active = Some((token, cancel.clone()));
        if !cleanup_only {
            s.fill_in_flight = Some(token.serial);
            s.progress.get_or_insert(Progress {
                operation: token.serial,
                checked: 0,
                stopping: false,
            });
        }
        Some((token, cancel))
    }
    fn update_environment(s: &mut State, generation: u64, revision: u64) {
        if s.generation != generation || s.revision != revision {
            Self::reset(s);
            s.generation = generation;
            s.revision = revision;
        }
    }
    pub fn foreground_pass(&self, generation: u64, revision: u64) -> Option<Pass> {
        let mut s = self.0.lock().unwrap();
        Self::update_environment(&mut s, generation, revision);
        Self::pending_pass(&s)
    }
    fn pending_pass(s: &State) -> Option<Pass> {
        (s.enabled && !s.paused && s.has_work && !s.idle && !s.quota)
            .then_some(Pass { cohort: s.cohort, replay: s.replay })
    }
    pub(crate) fn foreground_current(&self, pass: Pass) -> bool {
        Self::pending_pass(&self.0.lock().unwrap()) == Some(pass)
    }
    pub(crate) fn acknowledged_foreground(&self, pass: Pass) {
        let mut s = self.0.lock().unwrap();
        if (s.cohort, s.replay) != (pass.cohort, pass.replay) {
            return;
        }
        if let Some(progress) = &mut s.progress {
            progress.checked = progress.checked.saturating_add(1);
        } else {
            s.serial = s.serial.checked_add(1).expect("Thumbnail attempt exhausted");
            s.progress = Some(Progress { operation: s.serial, checked: 1, stopping: false });
        }
    }
    pub(crate) fn foreground_error(&self, pass: Pass, error: &str) {
        let mut s = self.0.lock().unwrap();
        if Self::pending_pass(&s) == Some(pass) {
            s.error = Some(format!("Thumbnail progress incomplete: {}", error.chars().take(384).collect::<String>()).into());
            s.quota = true;
            s.progress = None;
        }
    }
    pub fn current(&self, token: Token) -> bool {
        let s = self.0.lock().unwrap();
        (token.cleanup_only || s.enabled) && !s.paused && s.cohort == token.cohort && s.replay == token.replay
            && s.generation == token.generation && s.revision == token.revision
            && s.active.as_ref().is_some_and(|(live, cancel)| *live == token
                && !cancel.flag().load(std::sync::atomic::Ordering::Acquire))
    }
    pub(crate) fn bind(&self, token: Token, scope: Scope, request: i64) -> Option<Token> {
        if token.cleanup_only { return None; }
        let mut s = self.0.lock().unwrap();
        if !s.active.as_ref().is_some_and(|(live, cancel)| *live == token
            && !cancel.flag().load(std::sync::atomic::Ordering::Acquire)) { return None; }
        let bound = Token { scope, scope_request: request, ..token };
        s.active.as_mut().unwrap().0 = bound; Some(bound)
    }
    pub fn finished(&self, token: Token) {
        let mut s = self.0.lock().unwrap();
        if s.active.as_ref().is_some_and(|(live, _)| live.serial == token.serial) { s.active = None; }
        if s.fill_in_flight == Some(token.serial) {
            s.fill_in_flight = None;
            if s.progress.is_some_and(|progress| progress.stopping) {
                s.progress = None;
            }
        }
    }
    /// A successful SQL cursor acknowledgment can arrive while Cancel retires.
    pub fn acknowledged_track(&self, token: Token) {
        let mut s = self.0.lock().unwrap();
        let current_pass = s.cohort == token.cohort && s.replay == token.replay;
        if s.fill_in_flight == Some(token.serial)
            && let Some(progress) = &mut s.progress
            && (current_pass || progress.stopping)
        {
            progress.checked = progress.checked.saturating_add(1);
        }
    }
    pub fn idle(&self, token: Token) {
        let mut s = self.0.lock().unwrap();
        if s.active.as_ref().is_some_and(|(live, _)| *live == token) {
            s.active = None; s.idle = true;
            s.progress = None;
        }
    }
    pub fn cleanup_finished(&self, token: Token, more: bool) {
        let mut s = self.0.lock().unwrap();
        if !token.cleanup_only || !s.active.as_ref().is_some_and(|(live, _)| *live == token) { return; }
        s.active = None;
        if !more && token.cleanup_epoch == s.cleanup_epoch { s.cleanup = false; }
    }
    pub fn cleanup_error(&self, token: Token, error: &str) {
        let mut s = self.0.lock().unwrap();
        if token.cohort != s.cohort {
            return;
        }
        s.error = Some(format!("Background thumbnail cleanup incomplete: {}", error.chars().take(384).collect::<String>()).into());
        if s.active.as_ref().is_some_and(|(live, _)| live.serial == token.serial) {
            s.cleanup_failed = true; Self::cancel(&mut s);
        }
    }
    pub fn quota(&self, token: Token) {
        let mut s = self.0.lock().unwrap();
        if s.active.as_ref().is_some_and(|(live, _)| live.serial == token.serial) {
            if token.cleanup_only {
                s.cleanup_failed = true;
            } else {
                s.quota = true;
                s.progress = None;
            }
            Self::cancel(&mut s);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_keeps_one_identity_until_cancelled_work_retires() {
        let control = Control::default();
        let scope = Scope { source: 1, ceiling: 8, after: 0 };
        control.reserve(1);
        control.retired_add(1, scope);
        let (first, _) = control.next(2, 10).unwrap();
        let first = control.bind(first, scope, 1).unwrap();
        let initial = control.progress().unwrap();
        assert_eq!(initial.checked, 0);
        control.acknowledged_track(first);
        control.finished(first);

        let (second, cancel) = control.next(2, 10).unwrap();
        assert_eq!(control.progress(), Some(Progress { checked: 1, ..initial }));
        control.cancel_fill(initial.operation);
        assert!(cancel.flag().load(std::sync::atomic::Ordering::Acquire));
        control.invalidated();
        assert_eq!(control.progress(), Some(Progress { checked: 1, stopping: true, ..initial }));
        control.acknowledged_track(second);
        assert_eq!(control.progress(), Some(Progress { checked: 2, stopping: true, ..initial }));
        control.finished(second);
        assert_eq!(control.progress(), None);
        let (cleanup, _) = control.next(2, 10).unwrap();
        assert!(cleanup.cleanup_only);
        control.cleanup_finished(cleanup, false);
        assert!(control.next(2, 10).is_none());

        control.reserve(2);
        control.retired_add(2, scope);
        let (later, _) = control.next(2, 10).unwrap();
        control.cancel_fill(initial.operation);
        assert!(control.current(later));
        assert_eq!(control.progress(), Some(Progress { operation: later.serial, checked: 0, stopping: false }));
    }
    #[test]
    fn scalar_controller_has_no_registration_capacity_and_fences_cancelled_receipts() {
        let control = Control::default();
        for request in 1..=1024 {
            control.reserve(request); assert!(control.reservation(request).is_some());
            control.retired_add(request, Scope { source: request as i64, ceiling: 1, after: 0 });
        }
        let (unbound, cancel) = control.next(2, 10).unwrap();
        let token = control.bind(unbound, Scope { source: 1, ceiling: 8, after: 0 }, 1).unwrap();
        assert!(control.current(token)); assert!(!control.current(unbound));
        let mut forged = token; forged.scope.source = 2; assert!(!control.current(forged));
        control.preempt(); assert!(cancel.flag().load(std::sync::atomic::Ordering::Acquire));
        let (retry, _) = control.next(2, 10).unwrap(); assert_ne!(retry.serial, token.serial);
        control.clear(); assert!(!control.current(retry));
        control.reserve(2000); control.clear();
        control.retired_add(2000, Scope { source: 2, ceiling: 9, after: 0 });
        // Cleanup may issue an empty SQL query, but cannot grant any old cohort.
        let cleanup = control.next(2, 10).unwrap().0; assert_ne!(cleanup.cohort, token.cohort);
        control.cleanup_finished(cleanup, false); assert!(control.next(2, 10).is_none());
        assert!(std::mem::size_of::<Control>() + 512 < METADATA_BYTES);
    }
    #[test]
    fn disable_and_quota_preserve_explicit_fences_without_reenabling_old_work() {
        let control = Control::default(); control.reserve(1);
        control.retired_add(1, Scope { source: 1, ceiling: 8, after: 0 });
        let token = control.next(2, 10).unwrap().0;
        control.quota(token); assert!(control.next(2, 10).is_none());
        let revised = control.next(2, 11).unwrap().0; assert_ne!(revised.replay, token.replay);
        control.preferences(false); control.reserve(2); assert!(control.reservation(2).is_none());
        control.preferences(true);
        let cleanup = control.next(2, 11).unwrap().0; assert_ne!(cleanup.cohort, token.cohort);
        control.cleanup_finished(cleanup, false); assert!(control.next(2, 11).is_none());
    }
    #[test]
    fn sql_cleanup_ignores_pixel_disable_and_late_receipts_survive_empty_sweeps() {
        let control = Control::default(); control.reserve(1);
        let captured = control.reservation(1).unwrap();
        control.clear();
        let first = control.next_for(2, 10, false).unwrap().0;
        assert!(first.cleanup_only); assert!(control.current(first));
        control.recorded(captured);
        control.cleanup_finished(first, false);
        let second = control.next_for(2, 10, false).unwrap().0;
        assert!(second.cleanup_only);
        control.cleanup_finished(second, false);
        assert!(control.next_for(2, 10, false).is_none());
        control.recorded(captured);
        let late = control.next_for(2, 10, false).unwrap().0;
        control.cleanup_finished(late, false);
        control.preferences(false);
        let disabled = control.next_for(2, 10, false).unwrap().0;
        assert!(disabled.cleanup_only); assert!(control.current(disabled));
        assert!(control.bind(disabled, Scope { source: 1, ceiling: 8, after: 0 }, 1).is_none());
        control.cleanup_finished(disabled, true);
        let retry = control.next_for(2, 10, false).unwrap().0;
        control.cleanup_error(retry, "synthetic cleanup failure");
        assert!(control.error().unwrap().contains("cleanup incomplete"));
        assert!(control.next_for(2, 10, false).is_none(), "failed cleanup must not poll SQL");
        control.invalidated();
        let resumed = control.next_for(2, 10, false).unwrap().0;
        control.cleanup_finished(resumed, false);
        assert!(control.next_for(2, 10, false).is_none());
    }
}
