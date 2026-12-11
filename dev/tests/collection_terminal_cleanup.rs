//! GPL-3.0-only. Unchanged feature terminal controls, canonical library identity.
use super::*;
#[test]
fn recovery_has_two_edge_admissions_and_never_waits_after_terminal_failure() {
    let mut gate = TerminalRecovery::default();
    // A close before terminal failure does not consume its recovery edge.
    assert!(!gate.admit(TerminalWake::Closing, false));
    gate.failed();
    assert_eq!(gate.disposition(), TerminalDisposition::PreservedFailure);
    assert!(gate.admit(TerminalWake::Closing, true));
    gate.failed();
    for _ in 0..20 {
        assert!(!gate.admit(TerminalWake::Closing, true));
    }
    assert!(gate.admit(TerminalWake::OwnerProgress(1), true));
    gate.failed();
    assert!(!gate.admit(TerminalWake::OwnerProgress(2), true));
    assert!(gate.admit(TerminalWake::Retry(1), true));
    gate.failed();
    assert!(!gate.admit(TerminalWake::Retry(1), true));
    assert!(!gate.admit(TerminalWake::OwnerProgress(1), true));
}
#[test]
fn unavailable_sql_never_reopens_from_close_progress_or_explicit_retry() {
    let mut gate = TerminalRecovery::default();
    assert!(!gate.admit(TerminalWake::SqlUnavailable, false));
    for wake in [
        TerminalWake::Closing,
        TerminalWake::OwnerProgress(1),
        TerminalWake::Retry(1),
    ] {
        assert!(!gate.admit(wake, true));
        assert_eq!(gate.disposition(), TerminalDisposition::PreservedFailure);
    }
}
#[test]
fn f4_terminal_failure_requires_frontend_retirement_before_original_owner_join() {
    let error = std::sync::Arc::<str>::from("Retained preparation cleanup failure");
    for (frontend, stop) in [(false, false), (false, true), (true, false)] {
        assert_eq!(
            close_gate(Err(error.clone()), false, frontend, stop),
            CloseGate::Failed {
                error: error.clone(),
                join: false
            }
        );
    }
    assert_eq!(
        close_gate(Err(error.clone()), false, true, true),
        CloseGate::Failed { error, join: true }
    );
    // Err never becomes ordinary successful readiness.
    assert_eq!(close_gate(Ok(false), true, true, true), CloseGate::Draining);
    assert_eq!(close_gate(Ok(true), true, false, true), CloseGate::Ready);
}
#[test]
fn final_ack_guard_preserves_frontend_before_offering_failed_shutdown_exit() {
    let view = super::super::tests::isolated_component();
    view.set_closing(true);
    assert!(!present_composed_close_outcome(
        &view,
        false,
        true,
        Some("Retained cleanup failure")
    ));
    assert!(!view.get_shutdown_failed());
    assert!(!failed_close_exit_allowed(&view, false, true));
    assert!(!present_composed_close_outcome(
        &view,
        true,
        false,
        Some("Retained cleanup failure")
    ));
    assert!(!view.get_shutdown_failed());
    assert!(view.get_status().contains("ownership preserved"));
    assert!(!failed_close_exit_allowed(&view, true, false));
    assert!(!present_composed_close_outcome(
        &view,
        true,
        true,
        Some("Retained cleanup failure")
    ));
    assert!(view.get_shutdown_failed());
    assert!(view.get_error_message().contains("Acknowledge and exit"));
    assert!(!failed_close_exit_allowed(&view, false, true));
    assert!(!failed_close_exit_allowed(&view, true, false));
    assert!(failed_close_exit_allowed(&view, true, true));
}
