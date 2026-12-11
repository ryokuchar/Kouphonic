//! GPL-3.0-only. CMR-F1 message ownership and callback feedback controls.
use super::*;

#[test]
fn retirement_message_ownership_yields_to_feedback_before_late_sql_failure() {
    use crate::import::{ImportIssue, ImportStatus, integration_closing_hooks as hooks};
    for mode in [1, 2] {
        let sandbox = Sandbox::new("closing-r2-feedback-late-error");
        let path = sandbox.paths.root().join("one.wav");
        wave(&path, "Original", 48000, 2, 64);
        let mut owner = super::super::super::tests::owner(&sandbox);
        let frontend = Application {
            shared: owner.shared.clone(),
            owner: None,
        };
        owner.command(Command::Import(path));
        wait_for(|| {
            owner.library.import_progress().request_id != 0
                && owner.library.import_progress().retired
        });
        let gate = hooks::gate();
        let hold = gate.arm();
        hooks::configure(mode);
        owner.refresh_metadata(1);
        wait_for(|| gate.reached.load(Ordering::Acquire));
        owner.observe_closing_progress();
        let request = owner.view.metadata.refresh.request_id;
        owner.cancel_metadata(request);
        owner.library.request_shutdown();
        wait_for(|| owner.library.metadata_refresh_progress().retired);
        owner.observe_closing_progress();
        assert!(owner.view.metadata.cancel_requested.is_none());
        let retirement = owner.view.metadata.refresh_message.clone();
        let sequence = owner.request;
        owner.observe_closing_progress();
        assert!(
            Arc::ptr_eq(&retirement, &owner.view.metadata.refresh_message),
            "Unchanged observations must not rebuild the retirement string"
        );
        owner.refresh_metadata(1); // Actual closed-admission feedback replaces this helper's message.
        let feedback = owner.view.metadata.refresh_message.clone();
        assert!(feedback.contains("not accepted: Closed"));
        assert!(!Arc::ptr_eq(&retirement, &feedback));
        drop(hold);
        frontend.request_close();
        owner.run();
        let final_app = frontend.snapshot().unwrap();
        let worker = owner.library.metadata_refresh_progress();
        assert_eq!(
            (
                worker.status,
                worker.last_issue,
                worker.errors,
                worker.retired
            ),
            (ImportStatus::Failed, ImportIssue::Database, 1, true)
        );
        assert_eq!(
            (worker.processed, worker.committed),
            if mode == 1 { (0, 0) } else { (1, 1) }
        );
        assert_eq!(
            format!("{:?}", final_app.metadata.refresh),
            format!("{worker:?}")
        );
        assert!(Arc::ptr_eq(&feedback, &final_app.metadata.refresh_message));
        assert_eq!(owner.request, sequence);
        assert!(final_app.shutdown_error.is_none());
        assert_eq!(final_app.state, ApplicationState::Closed);
        frontend.join().unwrap();
    }
}
