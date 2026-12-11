// GPL-3.0-only. Original frontend admission order, no renderer lock or SQL owner.
use super::*;
use crate::playback::typed_transport::boundary::{
    Policy, PolicyWord, Revocation, Session, Snapshot, State,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RegistrationToken(u64);
static NEXT_REGISTRATION: AtomicU64 = AtomicU64::new(1);
pub(super) struct Registration {
    token: RegistrationToken,
    generation: u64,
    action: u64,
    session: std::sync::Weak<Session>,
}
#[cfg(test)]
impl Application {
    /// Read only: observe the original frontend registration installed by the
    /// production Queue path, without enabling it or manufacturing authority.
    pub fn test_active_boundary_generation(&self) -> Option<u64> {
        self.shared.active_boundary.lock().unwrap_or_else(|e| e.into_inner())
            .as_ref().map(|registration| registration.generation)
    }
}
impl Shared {
    /// Original SQL completion and facade/source captures precede this short
    /// frontend cut. No SQL, facade lock, source access or join may run here.
    pub(super) fn register_and_activate_boundary(
        &self,
        generation: u64,
        action: u64,
        session: &Arc<Session>,
        expected: Snapshot,
        policy: Arc<Policy>,
        policy_word: PolicyWord,
    ) -> Result<RegistrationToken, CommandAdmission> {
        if generation == 0 {
            return Err(CommandAdmission::Invalid);
        }
        let _commands = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        let mut active = self
            .active_boundary
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if self.latest_action.load(Ordering::Acquire) != action
            || session.gate.snapshot() != expected
            || !matches!(expected.state(), State::Ineligible | State::Eligible)
            || policy.load() != policy_word
            || session
                .policy()
                .is_some_and(|original| !std::ptr::eq(original, policy.as_ref()))
        {
            return Err(CommandAdmission::Superseded);
        }
        // Issue the nonreusable identity before the fallible exact activation.
        // A refused activation may consume an ID, never an old registration.
        let token = RegistrationToken(
            NEXT_REGISTRATION
                .try_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_add(1))
                .map_err(|_| CommandAdmission::Closed)?,
        );
        #[cfg(test)]
        self.boundary_activation_test_gate.pass();
        session
            .activate_captured(expected, policy, policy_word)
            .map_err(|_| CommandAdmission::Superseded)?;
        // Nothing fallible remains. Explicit actions and Close cannot pass the
        // guards between activation and installation of this exact weak task.
        if let Some(old) = active.as_ref().and_then(|r| r.session.upgrade())
            && !Arc::ptr_eq(&old, session)
        {
            old.gate.cancel();
        }
        *active = Some(Registration {
            token,
            generation,
            action,
            session: Arc::downgrade(session),
        });
        Ok(token)
    }
    /// Caller retains the original task/action and captured gate version. This
    /// records cancellation authority only; it never activates/authorizes output.
    #[cfg(test)]
    pub(super) fn register_active_boundary(
        &self,
        generation: u64,
        action: u64,
        session: &Arc<Session>,
        expected: Snapshot,
    ) -> Result<RegistrationToken, CommandAdmission> {
        if generation == 0 {
            return Err(CommandAdmission::Invalid);
        }
        let _commands = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        let mut active = self
            .active_boundary
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if self.latest_action.load(Ordering::Acquire) != action
            || session.gate.snapshot() != expected
            || !matches!(expected.state(), State::Ineligible | State::Eligible)
        {
            return Err(CommandAdmission::Superseded);
        }
        let token = RegistrationToken(
            NEXT_REGISTRATION
                .try_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_add(1))
                .map_err(|_| CommandAdmission::Closed)?,
        );
        if let Some(old) = active.as_ref().and_then(|old| old.session.upgrade()) {
            if !Arc::ptr_eq(&old, session) {
                old.gate.cancel();
            }
        }
        *active = Some(Registration {
            token,
            generation,
            action,
            session: Arc::downgrade(session),
        });
        Ok(token)
    }
    pub(super) fn retire_active_boundary(
        &self,
        token: RegistrationToken,
        generation: u64,
        action: u64,
        session: &Arc<Session>,
    ) -> bool {
        let _commands = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        let mut active = self
            .active_boundary
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let matches = active.as_ref().is_some_and(|old| {
            old.token == token
                && old.action == action
                && old.generation == generation
                && old
                    .session
                    .upgrade()
                    .is_some_and(|old| Arc::ptr_eq(&old, session))
        });
        if matches {
            session.gate.cancel();
            *active = None;
        }
        matches
    }
    /// Same command guard as admission/registration. A fresh original rebind
    /// may use the newly revoked serial; committed/draining physical facts stay
    /// sticky and old terminal attempts lose their exact expected version.
    pub(super) fn fence_active_boundary_locked(
        &self,
        _commands: &std::sync::MutexGuard<'_, VecDeque<(u64, Command)>>,
    ) {
        self.fence_active_boundary(false);
    }
    pub(super) fn fence_settings_restart_boundary_locked(
        &self,
        _commands: &std::sync::MutexGuard<'_, VecDeque<(u64, Command)>>,
    ) {
        self.fence_active_boundary(true);
    }
    fn fence_active_boundary(&self, preserve_terminal_drain: bool) {
        let active = self
            .active_boundary
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(session) = active.as_ref().and_then(|r| r.session.upgrade()) {
            match session.gate.invalidate() {
                Ok(Revocation::Revoked) => {}
                // Apply now can reach the verified End on the halt clock.
                // Invalidate prospective Next while preserving the physical drain.
                Ok(Revocation::Irrevocable(gate))
                    if preserve_terminal_drain && gate.policy_draining() => {}
                _ => {
                    session.gate.cancel();
                }
            }
        }
    }
    pub(super) fn close_active_boundary(&self) {
        let active = self
            .active_boundary
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(session) = active.as_ref().and_then(|r| r.session.upgrade()) {
            session.gate.cancel();
        }
        // Registration checks closing under this same lock before installing.
        self.closing.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod activation_tests {
    use super::*;
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    fn fixture() -> (Arc<Shared>, Arc<Session>, Arc<Policy>) {
        (
            crate::application::tests::shared(),
            Arc::new(Session::new().unwrap()),
            Arc::new(Policy::new(41, 1).unwrap()),
        )
    }
    fn slot(shared: &Shared) -> Option<RegistrationToken> {
        shared
            .active_boundary
            .lock()
            .unwrap()
            .as_ref()
            .map(|r| r.token)
    }
    fn reached(shared: &Shared) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !shared
            .boundary_activation_test_gate
            .reached
            .load(Ordering::Acquire)
        {
            assert!(
                Instant::now() < deadline,
                "Original activation cut did not arrive"
            );
            thread::yield_now();
        }
    }
    fn activate_held(
        shared: Arc<Shared>,
        session: Arc<Session>,
        policy: Arc<Policy>,
    ) -> thread::JoinHandle<Result<RegistrationToken, CommandAdmission>> {
        let expected = session.gate.snapshot();
        let word = policy.load();
        thread::spawn(move || {
            shared.register_and_activate_boundary(1, 0, &session, expected, policy, word)
        })
    }

    #[test]
    fn interaction_activation_original_policy_renewal_and_exact_retirement() {
        let (shared, session, policy) = fixture();
        let expected = session.gate.snapshot();
        let word = policy.load();
        assert!(!session.enabled());
        let original = shared
            .register_and_activate_boundary(1, 0, &session, expected, policy.clone(), word)
            .unwrap();
        assert!(session.enabled());
        assert!(std::ptr::eq(session.policy().unwrap(), policy.as_ref()));
        assert_eq!(session.gate.snapshot(), expected);
        assert!(
            session.gate.try_commit(expected.authorization()).is_err(),
            "Activation alone cannot authorize B"
        );
        let impostor = Arc::new(Policy::new(41, 1).unwrap());
        assert_eq!(impostor.load(), word);
        assert_eq!(
            shared.register_and_activate_boundary(1, 0, &session, expected, impostor, word),
            Err(CommandAdmission::Superseded)
        );
        assert_eq!(slot(&shared), Some(original));
        let renewed = shared
            .register_and_activate_boundary(1, 0, &session, expected, policy.clone(), word)
            .unwrap();
        assert_ne!(original, renewed);
        assert!(!shared.retire_active_boundary(original, 1, 0, &session));
        assert_eq!(slot(&shared), Some(renewed));

        let replacement = Arc::new(Session::new().unwrap());
        let replacement_expected = replacement.gate.snapshot();
        let current = shared
            .register_and_activate_boundary(2, 0, &replacement, replacement_expected, policy, word)
            .unwrap();
        assert_eq!(session.gate.snapshot().state(), State::Canceled);
        assert!(replacement.enabled());
        assert!(!shared.retire_active_boundary(renewed, 1, 0, &session));
        assert!(!shared.retire_active_boundary(current, 1, 0, &replacement));
        assert_eq!(slot(&shared), Some(current));
        assert!(shared.retire_active_boundary(current, 2, 0, &replacement));
        assert!(slot(&shared).is_none());
    }

    #[test]
    fn interaction_activation_refusal_preserves_old_registration_and_candidate_hold() {
        let (shared, original, _) = fixture();
        let before = original.gate.snapshot();
        let retained = shared
            .register_active_boundary(1, 0, &original, before)
            .unwrap();
        for case in 0..7 {
            let session = Arc::new(Session::new().unwrap());
            let policy = Arc::new(Policy::new(41, 1).unwrap());
            let mut expected = session.gate.snapshot();
            let word = policy.load();
            let (generation, action) = match case {
                0 => (0, 0),
                1 => (1, 1),
                _ => (1, 0),
            };
            match case {
                2 => {
                    session.gate.invalidate().unwrap();
                }
                3 => {
                    policy.publish(policy.prepare(42, 2).unwrap()).unwrap();
                }
                4 => {
                    session.gate.try_policy_drain(expected).unwrap();
                    expected = session.gate.snapshot();
                }
                5 => session.publish_physical_finish(),
                6 => {
                    session.gate.authorize(expected.authorization()).unwrap();
                    session.gate.try_commit(expected.authorization()).unwrap();
                    expected = session.gate.snapshot();
                }
                _ => (),
            }
            let reason = if case == 0 {
                CommandAdmission::Invalid
            } else {
                CommandAdmission::Superseded
            };
            assert_eq!(
                shared.register_and_activate_boundary(
                    generation, action, &session, expected, policy, word
                ),
                Err(reason)
            );
            assert!(!session.enabled());
            assert_eq!(slot(&shared), Some(retained));
            assert_eq!(original.gate.snapshot(), before);
        }
        let app = Application {
            shared: shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        };
        app.request_close();
        let fresh = Arc::new(Session::new().unwrap());
        let policy = Arc::new(Policy::new(41, 1).unwrap());
        assert_eq!(
            shared.register_and_activate_boundary(
                2,
                0,
                &fresh,
                fresh.gate.snapshot(),
                policy.clone(),
                policy.load()
            ),
            Err(CommandAdmission::Closed)
        );
        assert!(!fresh.enabled());
        assert_eq!(slot(&shared), Some(retained));
        assert!(shared.retire_active_boundary(retained, 1, 0, &original));
    }

    #[test]
    fn interaction_activation_original_gate_revoke_at_cut_installs_no_registration() {
        let (shared, session, policy) = fixture();
        let old = Arc::new(Session::new().unwrap());
        let old_expected = old.gate.snapshot();
        let retained = shared
            .register_active_boundary(1, 0, &old, old_expected)
            .unwrap();
        let expected = session.gate.snapshot();
        let hold = shared.boundary_activation_test_gate.arm();
        let worker = activate_held(shared.clone(), session.clone(), policy);
        reached(&shared);
        session.gate.invalidate().unwrap();
        drop(hold);
        assert_eq!(worker.join().unwrap(), Err(CommandAdmission::Superseded));
        assert!(!session.enabled());
        assert_ne!(session.gate.snapshot(), expected);
        assert_eq!(slot(&shared), Some(retained));
        assert_eq!(old.gate.snapshot(), old_expected);
        assert!(shared.retire_active_boundary(retained, 1, 0, &old));
    }

    #[test]
    fn interaction_activation_original_policy_publication_at_cut_cannot_refresh_capture() {
        let (shared, session, policy) = fixture();
        let expected = session.gate.snapshot();
        let captured = policy.load();
        let hold = shared.boundary_activation_test_gate.arm();
        let worker = activate_held(shared.clone(), session.clone(), policy.clone());
        reached(&shared);
        let publication = session.gate.begin_policy_publication().unwrap();
        policy.publish(policy.prepare(42, 2).unwrap()).unwrap();
        publication.finish().unwrap();
        drop(hold);
        assert_eq!(worker.join().unwrap(), Err(CommandAdmission::Superseded));
        assert!(!session.enabled());
        assert_ne!(policy.load(), captured);
        assert_ne!(session.gate.snapshot(), expected);
        assert!(slot(&shared).is_none());
    }

    #[test]
    fn interaction_activation_explicit_action_serializes_with_held_cut_and_stale_proof() {
        let (shared, session, policy) = fixture();
        let expected = session.gate.snapshot();
        let hold = shared.boundary_activation_test_gate.arm();
        let worker = activate_held(shared.clone(), session.clone(), policy);
        reached(&shared);
        let control_shared = shared.clone();
        let (attempted, receive) = mpsc::channel();
        let control = thread::spawn(move || {
            let app = Application {
                shared: control_shared,
                owner: std::sync::Mutex::new((None, false)),
            };
            assert_eq!(app.try_command(Command::Pause), Err(CommandAdmission::Busy));
            attempted.send(()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match app.try_command(Command::Pause) {
                    Ok(()) => break,
                    Err(CommandAdmission::Busy) => {
                        assert!(Instant::now() < deadline);
                        thread::yield_now();
                    }
                    other => panic!("Unexpected original control admission: {other:?}"),
                }
            }
        });
        receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!session.enabled());
        drop(hold);
        let token = worker.join().unwrap().unwrap();
        control.join().unwrap();
        assert!(session.enabled());
        assert_eq!(shared.latest_action.load(Ordering::Acquire), 1);
        assert!(session.gate.try_commit(expected.authorization()).is_err());
        assert!(shared.retire_active_boundary(token, 1, 0, &session));

        // Opposite order: the actual explicit action wins before registration.
        let (shared, session, policy) = fixture();
        let expected = session.gate.snapshot();
        let app = Application {
            shared: shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        };
        app.try_command(Command::Pause).unwrap();
        assert_eq!(
            shared.register_and_activate_boundary(
                1,
                0,
                &session,
                expected,
                policy.clone(),
                policy.load()
            ),
            Err(CommandAdmission::Superseded)
        );
        assert!(!session.enabled());
        assert!(slot(&shared).is_none());
    }

    #[test]
    fn interaction_activation_close_serializes_with_installation_and_cannot_revive() {
        let (shared, session, policy) = fixture();
        let hold = shared.boundary_activation_test_gate.arm();
        let worker = activate_held(shared.clone(), session.clone(), policy.clone());
        reached(&shared);
        let closing_shared = shared.clone();
        let (started, receive) = mpsc::channel();
        let (completed, completion) = mpsc::channel();
        let closer = thread::spawn(move || {
            let app = Application {
                shared: closing_shared,
                owner: std::sync::Mutex::new((None, false)),
            };
            started.send(()).unwrap();
            app.request_close();
            completed.send(()).unwrap();
        });
        receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            completion.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert!(
            matches!(
                shared.active_boundary.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            ),
            "The registration guard must still cover the held activation cut"
        );
        assert!(!session.enabled());
        drop(hold);
        let token = worker.join().unwrap().unwrap();
        completion.recv_timeout(Duration::from_secs(5)).unwrap();
        closer.join().unwrap();
        assert!(shared.closing.load(Ordering::Acquire));
        assert_eq!(session.gate.snapshot().state(), State::Canceled);
        assert_eq!(
            shared.register_and_activate_boundary(
                1,
                0,
                &session,
                session.gate.snapshot(),
                policy.clone(),
                policy.load()
            ),
            Err(CommandAdmission::Closed)
        );
        assert_eq!(slot(&shared), Some(token));
        assert!(shared.retire_active_boundary(token, 1, 0, &session));
    }
}
