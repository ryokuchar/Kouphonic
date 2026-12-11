//! GPL-3.0-only. IN-01 correctness controls using the unchanged discovery boundaries.
use super::*;

fn wait_for(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "supplement owner boundary timed out"
        );
        thread::yield_now();
    }
}

#[test]
fn closing_observation_preserves_empty_refresh_and_admitted_save_without_scheduling() {
    let sandbox = Sandbox::new("in01-observe-empty");
    let mut owner = super::super::tests::owner(&sandbox);
    let frontend = Application {
        shared: owner.shared.clone(),
        owner: None,
    };
    let mut draft = crate::settings::MetadataSettings::default();
    draft.artist.swap(0, 1);
    frontend.try_save_metadata(draft, 1, 88).unwrap();
    owner.view.selected = Some(TrackId::new(1).unwrap());
    owner.metadata_visible(true);
    owner.view.metadata.refresh_message = "Previous reread retained; no automatic resume.".into();
    owner.view.metadata.cancel_requested = Some(9);
    let request = owner.request;
    let details_request = owner.view.metadata.details_request;
    for state in [ApplicationState::Closing, ApplicationState::Closed] {
        owner.view.state = state;
        owner.observe_closing_progress();
        owner.publish();
        let snapshot = frontend.snapshot().unwrap();
        assert_eq!(snapshot.metadata.refresh.request_id, 0);
        assert_eq!(
            &*snapshot.metadata.refresh_message,
            "Previous reread retained; no automatic resume."
        );
        assert_eq!(snapshot.metadata.cancel_requested, Some(9));
        assert_eq!(
            owner.request, request,
            "Observation must not request details or summary"
        );
        assert_eq!(snapshot.metadata.details_request, details_request);
        assert!(!snapshot.metadata.details_pending && !snapshot.metadata.save_pending);
        assert_eq!(snapshot.metadata.saved.revision, 1);
        assert_eq!(snapshot.metadata.save_request, 0);
        assert!(owner.shared.metadata_save.lock().unwrap().reserved);
    }
    frontend.request_close();
    owner.run(); // The original close path still consumes and joins the admitted Save.
    let final_app = frontend.snapshot().unwrap();
    assert_eq!(final_app.metadata.save_request, 88);
    assert_eq!(final_app.metadata.saved.revision, 2);
    assert_eq!(final_app.state, ApplicationState::Closed);
    assert!(final_app.shutdown_error.is_none());
    frontend.join().unwrap();
}

#[test]
fn closing_observation_keeps_completed_refresh_and_clears_only_matching_cancel() {
    use crate::import::{ImportIssue, ImportStatus};
    let sandbox = Sandbox::new("in01-completed");
    let music = sandbox.paths.root().join("music");
    fs::create_dir(&music).unwrap();
    wave(&music.join("a.wav"), "Original", 48000, 2, 64);
    let mut owner = super::super::tests::owner(&sandbox);
    let frontend = Application {
        shared: owner.shared.clone(),
        owner: None,
    };
    owner.command(Command::Import(music));
    wait_for(|| {
        owner.library.import_progress().request_id != 0 && owner.library.import_progress().retired
    });
    owner.refresh_metadata(1);
    wait_for(|| owner.library.metadata_refresh_progress().retired);
    let worker = owner.library.metadata_refresh_progress();
    assert_eq!(
        (worker.status, worker.last_issue, worker.errors),
        (ImportStatus::Completed, ImportIssue::None, 0)
    );
    assert_eq!(
        (worker.processed, worker.committed, worker.mapping_revision),
        (1, 1, 1)
    );
    owner.view.state = ApplicationState::Closing;
    owner.view.metadata.cancel_requested = Some(worker.request_id + 1);
    owner.view.metadata.refresh_message = "Keep this other request's message.".into();
    let request = owner.request;
    owner.observe_closing_progress();
    assert_eq!(
        owner.view.metadata.cancel_requested,
        Some(worker.request_id + 1)
    );
    assert_eq!(
        &*owner.view.metadata.refresh_message,
        "Keep this other request's message."
    );
    owner.view.metadata.cancel_requested = Some(worker.request_id);
    owner.observe_closing_progress();
    owner.publish();
    let closing = frontend.snapshot().unwrap();
    assert_eq!(closing.state, ApplicationState::Closing);
    assert_eq!(
        format!("{:?}", closing.metadata.refresh),
        format!("{worker:?}")
    );
    assert_eq!(format!("{:?}", closing.import), format!("{worker:?}"));
    assert!(closing.metadata.cancel_requested.is_none());
    assert!(
        closing
            .metadata
            .refresh_message
            .contains("retired: Completed")
    );
    assert!(!closing.metadata.refresh_message.contains("Waiting"));
    assert_eq!(owner.request, request);
    frontend.request_close();
    owner.run();
    let final_app = frontend.snapshot().unwrap();
    assert_eq!(final_app.state, ApplicationState::Closed);
    assert_eq!(
        format!("{:?}", final_app.metadata.refresh),
        format!("{worker:?}")
    );
    assert_eq!(format!("{:?}", final_app.import), format!("{worker:?}"));
    assert!(final_app.error.is_none() && final_app.shutdown_error.is_none());
    assert_eq!(owner.library.metrics().open_files, 0);
    assert_eq!(owner.library.metrics().factory_filenames, 0);
    frontend.join().unwrap();
}

#[test]
fn in01_closed_retains_worker_failure_retirement_and_acknowledged_prefix() {
    use crate::import::{ImportIssue, ImportStatus, integration_closing_hooks as hooks};
    use crate::settings::{
        MetadataSettings,
        metadata::{ArtistSelector, NativeFamily},
    };
    for mode in [1, 2, 3, 4] {
        let sandbox = Sandbox::new("in01-actual-closing");
        let music = sandbox.paths.root().join("music");
        fs::create_dir(&music).unwrap();
        for name in ["a.wav", "b.wav"] {
            wave(&music.join(name), "Original", 48000, 2, 64);
        }
        let originals = [
            fs::read(music.join("a.wav")).unwrap(),
            fs::read(music.join("b.wav")).unwrap(),
        ];
        let mut owner = super::super::tests::owner(&sandbox);
        let frontend = Application {
            shared: owner.shared.clone(),
            owner: None,
        };
        owner.command(Command::Import(music.clone()));
        wait_for(|| {
            owner.library.import_progress().request_id != 0
                && owner.library.import_progress().retired
        });
        assert_eq!(
            (
                owner.library.import_progress().committed,
                owner.library.import_progress().errors
            ),
            (2, 0)
        );
        let draft = MetadataSettings {
            revision: 1,
            artist: vec![ArtistSelector {
                family: NativeFamily::RiffInfo,
                key: "INAM".into(),
                description: None,
            }],
            ..MetadataSettings::default()
        };
        frontend.try_save_metadata(draft, 1, 77).unwrap();
        wait_for(|| {
            owner.metadata_save_tick();
            owner.view.metadata.saved.revision == 2 && !owner.view.metadata.save_pending
        });
        let gate = hooks::gate();
        let hold = gate.arm();
        hooks::configure(mode.min(3));
        owner.command(Command::RefreshMetadata { saved_revision: 2 });
        wait_for(|| gate.reached.load(Ordering::Acquire));
        owner.metadata_tick();
        owner.publish();
        let before = frontend.snapshot().unwrap();
        let request = before.metadata.refresh.request_id;
        assert!(request != 0 && !before.metadata.refresh.retired);
        assert!(!hooks::error_seen());
        if mode == 4 {
            owner.cancel_metadata(request);
            assert_eq!(owner.view.metadata.cancel_requested, Some(request));
        }
        let (_, control) = owner.library.import_test_owners();
        let shared = owner.shared.clone();
        let observer = thread::spawn(move || {
            wait_for(|| {
                let snapshot = shared.snapshot.lock().unwrap();
                snapshot.state == ApplicationState::Closing
                    && snapshot.metadata.refresh.retired
                    && control.refresh_progress().retired
            });
            let closing = shared.snapshot.lock().unwrap().clone();
            let before_result = control.refresh_progress();
            assert_eq!(
                format!("{:?}", closing.metadata.refresh),
                format!("{before_result:?}")
            );
            assert_eq!(
                format!("{:?}", closing.import),
                format!("{before_result:?}")
            );
            assert!(!hooks::error_seen());
            drop(hold); // The real SQL result or successful reply is withheld until Closing + scanner retirement.
            (closing, before_result)
        });
        frontend.request_close();
        owner.run(); // Actual production Closing loop, joins and final publication.
        let (closing, before_result) = observer.join().unwrap();
        let final_worker = owner.library.metadata_refresh_progress();
        let final_app = frontend.snapshot().unwrap();
        assert_eq!(final_app.state, ApplicationState::Closed);
        assert!(final_app.shutdown_error.is_none() && final_app.library_failure.is_none());
        assert_eq!(
            (final_worker.request_id, final_worker.retired),
            (request, true)
        );
        let acknowledged = if mode == 2 { 2 } else { 0 };
        assert_eq!(
            (final_worker.processed, final_worker.committed),
            (acknowledged, acknowledged)
        );
        if mode < 3 {
            assert!(hooks::error_seen());
            assert_eq!(
                (
                    final_worker.status,
                    final_worker.last_issue,
                    final_worker.errors
                ),
                (ImportStatus::Failed, ImportIssue::Database, 1)
            );
        } else {
            assert!(!hooks::error_seen());
            assert_eq!(
                (
                    final_worker.status,
                    final_worker.last_issue,
                    final_worker.errors
                ),
                (ImportStatus::Cancelled, ImportIssue::None, 0)
            );
        }
        assert_eq!(closing.metadata.refresh.request_id, request);
        assert_eq!(final_app.metadata.refresh.request_id, request);
        // Every final worker field must reach both frontend progress surfaces.
        assert_eq!(
            format!("{:?}", final_app.metadata.refresh),
            format!("{final_worker:?}")
        );
        assert_eq!(
            format!("{:?}", final_app.import),
            format!("{:?}", owner.library.import_progress())
        );
        assert_eq!(final_app.metadata.refresh.mapping_revision, 2);
        assert!(final_app.metadata.cancel_requested.is_none());
        assert!(final_app.error.is_none()); // Nonfatal SQL failure stays in refresh progress.
        if mode == 4 {
            assert!(final_app.metadata.refresh_message.contains("retired"));
            assert!(!final_app.metadata.refresh_message.contains("Waiting"));
        }
        assert_eq!(owner.library.metrics().open_files, 0);
        assert_eq!(owner.library.metrics().factory_filenames, 0);
        println!(
            "IN01 mode={mode} request={request}: before={:?}; closing={:?}; scanner_before_result={before_result:?}; final_worker={final_worker:?}; final_metadata={:?}; final_import={:?}; error={:?}; shutdown_error={:?}",
            before.metadata.refresh,
            closing.metadata.refresh,
            final_app.metadata.refresh,
            final_app.import,
            final_app.error,
            final_app.shutdown_error
        );
        frontend.join().unwrap();
        drop(owner);
        let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
        let summary = db.metadata_summary().unwrap().unwrap();
        let durable = if mode == 1 {
            0
        } else if mode == 2 {
            2
        } else {
            1
        };
        assert_eq!(
            (summary.status, summary.processed, summary.committed),
            (4, durable, durable)
        );
        for (index, expected_mapping) in (if mode == 1 {
            [1, 1]
        } else if mode == 2 {
            [2, 2]
        } else {
            [2, 1]
        })
        .into_iter()
        .enumerate()
        {
            let details = db
                .metadata_details(TrackId::new(index as i64 + 1).unwrap(), 0, None)
                .unwrap()
                .unwrap();
            assert_eq!(details.applied_mapping_revision, Some(expected_mapping));
        }
        db.close().unwrap();
        assert_eq!(fs::read(music.join("a.wav")).unwrap(), originals[0]);
        assert_eq!(fs::read(music.join("b.wav")).unwrap(), originals[1]);
        println!(
            "IN01 mode={mode}: original owners joined; durable Interrupted prefix={durable}/{durable}, acknowledged={acknowledged}/{acknowledged}, source bytes retained"
        );
    }
}
