//! GPL-3.0-only. Save observation controls using the real Application mailbox/writer.
//! No codec, native output, GUI or injected terminal success.
use super::witness::{poll_using, save_result_pending, saved_ack};
use crate::{application::*, eq_contract as c, test_support::Sandbox};
use std::{
    cell::Cell,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

struct Case {
    app: Option<Application>,
    sandbox: Sandbox,
}
impl Case {
    fn new(label: &str) -> Self {
        let sandbox = Sandbox::new(label);
        let app = Application::spawn_with_factory(sandbox.paths.clone(), |_, _| {
            panic!("Save-only regression must not open audio")
        })
        .unwrap();
        let c = Self {
            app: Some(app),
            sandbox,
        };
        let began = Instant::now();
        while c
            .app()
            .snapshot()
            .is_none_or(|s| s.state != ApplicationState::Ready)
        {
            assert!(began.elapsed() < Duration::from_secs(20));
            std::thread::yield_now();
        }
        c
    }
    fn app(&self) -> &Application {
        self.app.as_ref().unwrap()
    }
    fn snapshot(&self) -> ApplicationSnapshot {
        let began = Instant::now();
        poll_using(
            "application snapshot",
            || Ok(self.app().snapshot()),
            || false,
            || began.elapsed(),
            std::thread::yield_now,
        )
        .unwrap()
    }
    fn finish(mut self) {
        let app = self.app.take().unwrap();
        app.request_close();
        let began = Instant::now();
        while !app.is_finished() {
            assert!(began.elapsed() < Duration::from_secs(20));
            std::thread::yield_now();
        }
        app.join().unwrap();
        // Original join releases the real installation owner, not just a counter.
        drop(crate::ownership::InstallationGuard::acquire(&self.sandbox.paths).unwrap());
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        if let Some(app) = self.app.take() {
            app.request_close();
            let _ = app.join();
        }
    }
}
#[test]
fn save_poll_busy_pending_then_actual_durable_saved_same_token() {
    let case = Case::new("save-poll-delayed");
    let app = case.app();
    let initial = case.snapshot().eq.saved;
    let gate = app.shared.metadata_write_gate.clone();
    let mut hold = Some(gate.arm());
    let began = Instant::now();
    let token = poll_using(
        "admission",
        || match app.try_eq_action(c::ProfileAction::New, initial.revision) {
            Ok(t) => Ok(Some(t)),
            Err(CommandAdmission::Busy) => Ok(None),
            Err(e) => panic!("{e:?}"),
        },
        || false,
        || began.elapsed(),
        std::thread::yield_now,
    )
    .unwrap();
    while !gate.reached.load(Ordering::Acquire) {
        assert!(began.elapsed() < Duration::from_secs(20));
        std::thread::yield_now();
    }
    let polls = Cell::new(0);
    let result = poll_using(
        "save result",
        || {
            let n = polls.get();
            polls.set(n + 1);
            if n == 0 {
                let lock = app.shared.eq.lock().unwrap();
                let r = app.try_take_eq_result(token);
                assert_eq!(r, Err(CommandAdmission::Busy));
                drop(lock);
                save_result_pending(r)
            } else {
                let r = app.try_take_eq_result(token);
                if hold.is_some() {
                    assert!(matches!(r, Ok(None) | Err(CommandAdmission::Busy)), "{r:?}");
                    if r == Ok(None) {
                        assert_eq!(case.snapshot().eq.saved, initial);
                        drop(hold.take());
                    }
                }
                save_result_pending(r)
            }
        },
        || false,
        || began.elapsed(),
        std::thread::yield_now,
    )
    .unwrap();
    saved_ack(&result, token, initial.revision).unwrap();
    assert_eq!(result.phase, EqOperationPhase::Saved);
    let persisted: crate::settings::Settings =
        serde_json::from_slice(&std::fs::read(case.sandbox.paths.settings_path()).unwrap())
            .unwrap();
    assert_eq!(Some(persisted.eq.revision), result.document_revision);
    assert_eq!(persisted.eq.profiles.as_slice().len(), initial.profiles.as_slice().len() + 1);
    assert!(case.snapshot().eq.applied.is_none());
    // No resubmission: the next accepted operation has exactly the next token.
    let next = poll_using(
        "next admission",
        || match app.try_eq_action(c::ProfileAction::New, persisted.eq.revision) {
            Ok(t) => Ok(Some(t)),
            Err(CommandAdmission::Busy) => Ok(None),
            Err(e) => panic!("{e:?}"),
        },
        || false,
        || began.elapsed(),
        std::thread::yield_now,
    )
    .unwrap();
    assert_eq!(next.get(), token.get() + 1);
    case.finish();
}
#[test]
fn save_poll_terminal_invalid_is_not_pending_and_original_join_completes() {
    let case = Case::new("save-poll-invalid");
    let calls = Cell::new(0);
    let began = Instant::now();
    let err = poll_using(
        "save result",
        || {
            calls.set(calls.get() + 1);
            save_result_pending(
                case.app()
                    .try_take_eq_result(c::OperationToken::new(987654).unwrap()),
            )
        },
        || false,
        || began.elapsed(),
        std::thread::yield_now,
    )
    .unwrap_err();
    assert_eq!(err, "Save result: Invalid");
    assert!(calls.get() >= 1);
    assert!(case.snapshot().eq.applied.is_none());
    case.finish();
}
#[test]
fn save_poll_persistent_busy_times_out_and_original_join_completes() {
    let case = Case::new("save-poll-timeout");
    let lock = case.app().shared.eq.lock().unwrap();
    let tick = Cell::new(0u64);
    let calls = Cell::new(0);
    let err = poll_using(
        "save result",
        || {
            calls.set(calls.get() + 1);
            let r = case
                .app()
                .try_take_eq_result(c::OperationToken::new(1).unwrap());
            assert_eq!(r, Err(CommandAdmission::Busy));
            save_result_pending(r)
        },
        || false,
        || Duration::from_millis(tick.get()),
        || tick.set(tick.get() + 5),
    )
    .unwrap_err();
    assert!(err.contains("Observation timeout"));
    assert_eq!(tick.get(), 20005);
    assert_eq!(calls.get(), 4002);
    drop(lock);
    case.finish();
}
#[test]
fn save_poll_cancel_precedes_result_take_and_original_join_completes() {
    let case = Case::new("save-poll-cancel");
    let err = poll_using::<()>(
        "save result",
        || panic!("Cancellation must not consume a result"),
        || true,
        || Duration::ZERO,
        || panic!("Cancellation must be terminal"),
    )
    .unwrap_err();
    assert_eq!(err, "Cancellation requested during save result");
    case.finish();
}
#[test]
fn save_poll_actual_rejection_never_claims_saved_or_applied() {
    let case = Case::new("save-poll-rejected");
    let app = case.app();
    let initial = case.snapshot().eq.saved;
    let began = Instant::now();
    let token = poll_using(
        "admission",
        || match app.try_eq_action(
            c::ProfileAction::Delete {
                profile: c::ProfileId::new(u64::MAX).unwrap(),
            },
            initial.revision,
        ) {
            Ok(t) => Ok(Some(t)),
            Err(CommandAdmission::Busy) => Ok(None),
            Err(e) => panic!("{e:?}"),
        },
        || false,
        || began.elapsed(),
        std::thread::yield_now,
    )
    .unwrap();
    let result = poll_using(
        "save result",
        || save_result_pending(app.try_take_eq_result(token)),
        || false,
        || began.elapsed(),
        std::thread::yield_now,
    )
    .unwrap();
    assert_eq!(result.phase, EqOperationPhase::Rejected);
    assert!(saved_ack(&result, token, initial.revision).is_err());
    let observed = case.snapshot().eq;
    assert_eq!(observed.saved, initial);
    assert!(observed.applied.is_none());
    case.finish();
}
