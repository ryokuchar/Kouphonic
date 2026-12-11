//! GPL-3.0-only. Synthetic snapshots and disposable executable-root app only.
use super::*;
use kouphonic::application::ApplicationState;
use kouphonic::worker::{RegisteredSource, SourceId, SourceKind, SourcePage, SourceStatus};
use slint::Model;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

struct Fixture {
    view: MainWindow,
    editor: Rc<RefCell<Editor>>,
    state: Rc<RefCell<DisplayState>>,
    app: Rc<Application>,
    root: PathBuf,
}
#[track_caller]
fn wait(mut condition: impl FnMut() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(started.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
}
fn actual(app: &Application) -> ApplicationSnapshot {
    let mut value = None;
    wait(|| {
        value = app.snapshot();
        value.is_some()
    });
    value.unwrap()
}
impl Fixture {
    fn new() -> Self {
        let view = super::super::tests::isolated_component();
        let root = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!(
                "s8-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("Kouphonic.exe"), b"disposable headless fixture").unwrap();
        let app = Rc::new(
            Application::start_at(
                kouphonic::storage::AppPaths::from_executable(&root.join("Kouphonic.exe")).unwrap(),
            )
            .unwrap(),
        );
        wait(|| {
            app.snapshot()
                .is_some_and(|s| s.state == ApplicationState::Ready)
        });
        // Match the full UI readiness projection before invoking Save callbacks.
        view.set_ready(true);
        let state = Rc::new(RefCell::new(DisplayState::default()));
        let editor = register(&view, &app, &state);
        Self {
            view,
            editor,
            state,
            app,
            root,
        }
    }
    fn present(&self, snapshot: &ApplicationSnapshot) {
        present(&self.view, snapshot, &self.editor, &self.app);
        super::super::sources::present(&self.view, snapshot);
    }
    fn finish(self) {
        self.finish_with_error(false);
    }
    fn finish_with_error(self, expected_error: bool) {
        self.app.request_close();
        wait(|| {
            self.app
                .snapshot()
                .is_some_and(|s| s.state == ApplicationState::Closed)
        });
        drop(self.view);
        drop(self.editor);
        drop(self.state);
        let result = Rc::try_unwrap(self.app).ok().unwrap().join();
        assert_eq!(result.is_err(), expected_error);
        let root = std::fs::canonicalize(self.root).unwrap();
        assert!(root.starts_with(
            std::fs::canonicalize(std::env::current_exe().unwrap().parent().unwrap()).unwrap()
        ));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn s8_refresh_invalidation_cancellation_failure_and_actual_retirement() {
    use kouphonic::import::ImportStatus;
    let f = Fixture::new();
    let mut s = snapshot();
    f.present(&s);
    let mut previous = f.view.get_metadata_refresh_message();
    macro_rules! change {
        ($body:expr, $expected:expr) => {{
            $body;
            f.present(&s);
            let text = f.view.get_metadata_refresh_message();
            assert_ne!(text, previous);
            assert!(text.contains($expected), "{text}");
            previous = text;
        }};
    }
    change!(s.metadata.refresh.request_id += 1, "Reread 11");
    change!(
        s.metadata.refresh.mapping_revision += 1,
        "captured settings 2"
    );
    change!(
        Arc::make_mut(&mut s.metadata.saved).revision += 1,
        "saved settings 2"
    );
    change!(s.metadata.refresh.processed = 2, "2 / 1000 processed");
    change!(s.metadata.refresh.target = 3, "2 / 3 processed");
    change!(s.metadata.refresh.committed = 1, "1 committed");
    change!(s.metadata.refresh.errors = 1, "1 errors");
    change!(s.metadata.refresh.offline = 1, "1 offline");
    change!(s.metadata.refresh.stale = 1, "1 stale");
    change!(
        s.metadata.refresh.status = ImportStatus::Completed,
        "waiting for actual retirement"
    );
    assert!(f.view.get_metadata_refresh_active());
    change!(
        s.metadata.cancel_requested = Some(11),
        "Cancellation requested"
    );
    assert!(f.view.get_metadata_cancelling());
    change!(s.metadata.refresh.retired = true, "Completed");
    assert!(!f.view.get_metadata_refresh_active());
    assert!(!previous.contains("waiting for actual retirement"));
    change!(s.metadata.cancel_requested = None, "Completed");
    assert!(!f.view.get_metadata_cancelling());
    change!(s.metadata.refresh.status = ImportStatus::Failed, "Failed");
    change!(
        s.metadata.refresh_message = "Read failed; previous values retained.".into(),
        "Read failed"
    );
    change!(
        s.metadata.refresh.status = ImportStatus::Cancelled,
        "Cancelled"
    );
    change!(s.metadata.refresh.request_id = 12, "Reread 12");
    change!(s.metadata.refresh.request_id = 0, "Read failed");
    change!(
        s.metadata.refresh_message = "No reread requested.".into(),
        "No reread"
    );
    assert_eq!(previous, "No reread requested.");
    f.view.set_section(2);
    f.present(&s);
    assert_eq!(f.view.get_metadata_refresh_message(), previous);
    f.finish();
}

#[test]
fn s8_save_request_ownership_and_matching_terminal_preserve_failed_draft() {
    let f = Fixture::new();
    let mut current = None;
    wait(|| {
        current = f.app.snapshot();
        current.is_some()
    });
    let mut s = current.unwrap();
    f.present(&s);
    // Use the real callback and writer, with a corrupt file only in this fresh root.
    let settings_path = f.root.join("data/settings.json");
    let invalid = br#"{"schema_version":0,"preserve":"s8 fixture"}"#;
    std::fs::write(&settings_path, invalid).unwrap();
    f.view.invoke_metadata_reorder(1, -1);
    let draft = f.editor.borrow().draft.clone();
    f.view.invoke_metadata_save();
    let request = f.editor.borrow().submitted.unwrap();
    let feedback = f.view.get_metadata_save_message();
    for _ in 0..4 {
        f.present(&s);
    }
    assert_eq!(f.editor.borrow().submitted, Some(request));
    assert_eq!(f.view.get_metadata_save_message(), feedback);
    // A different terminal request cannot retire this callback's ownership.
    s.metadata.save_request = request + 1;
    s.metadata.save_message = "Different request".into();
    f.present(&s);
    assert_eq!(f.editor.borrow().submitted, Some(request));
    assert_eq!(f.view.get_metadata_save_message(), feedback);
    // Observe the actual failed writer acknowledgment, not a sleep or counters.
    wait(|| {
        if let Some(actual) = f.app.snapshot() {
            f.present(&actual);
            return f.editor.borrow().submitted.is_none();
        }
        false
    });
    assert_eq!(f.editor.borrow().draft.artist, draft.artist);
    assert!(f.view.get_metadata_dirty());
    assert!(f.view.get_metadata_save_message().contains("not saved"));
    assert!(!f.view.get_metadata_saving());
    assert_eq!(std::fs::read(&settings_path).unwrap(), invalid);
    f.view.invoke_metadata_discard();
    assert!(!f.view.get_metadata_dirty());
    assert_eq!(std::fs::read(&settings_path).unwrap(), invalid);
    f.finish_with_error(true);
}

#[test]
fn s8_source_requests_removal_selection_messages_and_hidden_updates() {
    let f = Fixture::new();
    let mut s = snapshot();
    f.present(&s);
    let model = f.view.get_source_rows();
    let row = model.row_data(0).unwrap();
    assert_eq!(row.id, (i64::MAX - 1).to_string());
    assert_eq!(row.request, (u64::MAX - 1).to_string());
    s.sources.pending = true;
    s.sources.message = "Source removal is retiring.".into();
    s.metadata.details_request = 100;
    s.metadata.details_pending = true;
    s.metadata.details_message = "Loading selected track A.".into();
    f.present(&s);
    assert_eq!(f.view.get_source_rows(), model);
    assert!(f.view.get_source_pending());
    assert_eq!(f.view.get_source_message(), "Source removal is retiring.");
    assert!(f.view.get_metadata_details_pending());
    assert_eq!(
        f.view.get_metadata_details_message(),
        "Loading selected track A."
    );
    s.sources.page_request -= 1;
    s.metadata.details_request += 1;
    s.metadata.details_pending = false;
    s.metadata.details_message = "Track B metadata unavailable; last good values retained.".into();
    f.present(&s);
    assert_ne!(f.view.get_source_rows(), model);
    assert_eq!(
        f.view.get_source_rows().row_data(0).unwrap().request,
        (u64::MAX - 2).to_string()
    );
    assert!(!f.view.get_metadata_details_pending());
    assert!(f.view.get_metadata_details_message().contains("Track B"));
    s.sources.page_request = 0;
    s.sources.page = None;
    s.sources.pending = false;
    s.sources.message = "Source removed. Music files were not deleted.".into();
    f.present(&s);
    assert_eq!(f.view.get_source_rows().row_count(), 0);
    assert_eq!(f.view.get_source_page_request(), "0");
    f.view.set_section(1);
    f.present(&s);
    assert!(f.view.get_source_message().contains("Source removed"));
    f.finish();
}

#[test]
fn s8_source_confirmation_cancel_reopen_and_actual_removal_callbacks() {
    use super::super::sources;
    let f = Fixture::new();
    let binding = sources::register(&f.view, &f.app, &f.state);
    f.view.set_section(2);
    f.view.set_settings_category(0);
    f.view.window().set_size(slint::LogicalSize::new(1000., 700.));
    f.view.show().unwrap();
    let present_sources = |snapshot: &ApplicationSnapshot| {
        sources::present_viewport(&f.view, snapshot, &binding, &f.app);
    };
    let folder = f.root.join("generated-empty-source");
    std::fs::create_dir(&folder).unwrap();
    f.app.try_command(Command::Import(folder.clone())).unwrap();
    wait(|| {
        let s = actual(&f.app);
        s.import.request_id != 0 && s.import.retired
    });
    println!("S8 confirmation fixture: import retired");
    wait(|| {
        let s = actual(&f.app);
        present_sources(&s);
        s.sources.catalog.is_some_and(|catalog| catalog.count == 1)
            && f.view.get_source_rows().row_data(0).is_some_and(|r| !r.request.is_empty())
    });
    println!("S8 confirmation fixture: one registered source published");
    let row = f.view.get_source_rows().row_data(0).unwrap();
    f.view
        .invoke_source_remove(row.id.clone(), row.request.clone());
    wait(|| actual(&f.app).sources.confirmation.is_some());
    println!("S8 confirmation fixture: first confirmation acknowledged");
    let first = actual(&f.app);
    let token = first.sources.confirmation.as_ref().unwrap().token;
    present_sources(&first);
    assert!(f.view.get_source_confirm_open());
    assert_eq!(f.view.get_source_confirm_token(), token.to_string());
    assert!(
        f.view
            .get_source_confirm_path()
            .ends_with("generated-empty-source")
    );
    #[cfg(s8_measure)]
    super::super::sources::s8_probe::reset();
    for _ in 0..100 {
        present_sources(&first);
    }
    #[cfg(s8_measure)]
    assert_eq!(
        super::super::sources::s8_probe::counts(),
        super::super::sources::s8_probe::Counts::default()
    );
    f.view
        .invoke_source_cancel(f.view.get_source_confirm_token());
    wait(|| actual(&f.app).sources.confirmation.is_none());
    println!("S8 confirmation fixture: cancel acknowledged");
    present_sources(&actual(&f.app));
    assert!(!f.view.get_source_confirm_open());
    assert!(f.view.get_source_confirm_token().is_empty());
    assert!(folder.is_dir());
    f.view.invoke_source_remove(row.id, row.request);
    wait(|| {
        actual(&f.app)
            .sources
            .confirmation
            .as_ref()
            .is_some_and(|c| c.token != token)
    });
    println!("S8 confirmation fixture: replacement confirmation acknowledged");
    let next = actual(&f.app);
    present_sources(&next);
    assert_eq!(
        f.view.get_source_confirm_token(),
        next.sources
            .confirmation
            .as_ref()
            .unwrap()
            .token
            .to_string()
    );
    f.view
        .invoke_source_confirm(f.view.get_source_confirm_token());
    // The owner's removed message may already be superseded by its automatic
    // catalog refresh. The admitted empty replacement catalog is a durable receipt.
    wait(|| {
        let s = actual(&f.app);
        present_sources(&s);
        s.sources.catalog.is_some_and(|catalog| catalog.count == 0)
            && s.sources.confirmation.is_none()
    });
    assert_eq!(f.view.get_source_rows().row_count(), 0);
    assert!(!f.view.get_source_confirm_open());
    assert!(f.view.get_source_confirm_token().is_empty());
    assert!(folder.is_dir());
    f.view.hide().unwrap();
    f.finish();
}

#[cfg(s8_measure)]
#[test]
fn s8_idle_equal_content_arcs_and_equal_value_new_save_request() {
    let f = Fixture::new();
    let mut s = ApplicationSnapshot {
        presentation_ready: true,
        ..Default::default()
    };
    f.present(&s);
    s8_probe::reset();
    super::super::sources::s8_probe::reset();
    for _ in 0..1000 {
        s.metadata.save_message = Arc::from(s.metadata.save_message.as_ref());
        s.metadata.refresh_message = Arc::from(s.metadata.refresh_message.as_ref());
        s.sources.message = Arc::from(s.sources.message.as_ref());
        s.metadata.saved = Arc::new(s.metadata.saved.as_ref().clone());
        f.present(&s);
    }
    assert_eq!(s8_probe::counts(), s8_probe::Counts::default());
    assert_eq!(
        super::super::sources::s8_probe::counts(),
        super::super::sources::s8_probe::Counts::default()
    );
    s.metadata.save_request = 9;
    s.metadata.save_pending = true;
    f.present(&s);
    assert!(f.view.get_metadata_saving());
    s8_probe::reset();
    s.metadata.save_pending = false;
    f.present(&s);
    assert!(!f.view.get_metadata_saving());
    assert_eq!(s8_probe::counts().setters, 2);
    s8_probe::reset();
    s.metadata.save_request = 10;
    f.present(&s);
    assert_eq!(s8_probe::counts().setters, 1);
    assert_eq!(s8_probe::counts().shared_strings, 1);
    f.finish();
}
fn snapshot() -> ApplicationSnapshot {
    let mut s = ApplicationSnapshot {
        presentation_ready: true,
        ..Default::default()
    };
    s.metadata.refresh.request_id = 10;
    s.metadata.refresh.mapping_revision = 1;
    s.metadata.refresh.target = 1000;
    s.sources.page_request = u64::MAX - 1;
    s.sources.page = Some(Arc::new(SourcePage {
        db_generation: 1,
        after_id: 0,
        next_after_id: None,
        sources: vec![RegisteredSource {
            id: SourceId::new(i64::MAX - 1).unwrap(),
            kind: SourceKind::File,
            path: "D:\\Generated\\音楽.wav".into(),
            path_truncated: false,
            status: SourceStatus::Ready,
            track_count: 1,
        }],
    }));
    s
}

// The instrumentation copier injects this module only into copied source.
// Lifecycle controls below also compile/run against uninstrumented live source.
#[cfg(s8_measure)]
#[test]
fn s8_stationary_and_active_work_counts() {
    let f = Fixture::new();
    f.view.set_ready(true);
    for section in [0, 1, 2] {
        f.view.set_section(section);
        let mut s = snapshot();
        f.present(&s);
        let source_model = f.view.get_source_rows();
        let metadata_model = f.view.get_metadata_rows();
        s8_probe::reset();
        super::super::sources::s8_probe::reset();
        for _ in 0..1000 {
            f.present(&s);
        }
        assert_eq!(source_model, f.view.get_source_rows());
        assert_eq!(metadata_model, f.view.get_metadata_rows());
        println!(
            "S8 stationary section={section} polls=1000 metadata={:?} sources={:?}",
            s8_probe::counts(),
            super::super::sources::s8_probe::counts()
        );
        s8_probe::reset();
        super::super::sources::s8_probe::reset();
        for step in 1..=64 {
            s.metadata.refresh.processed = step;
            if step % 8 == 0 {
                s.sources.page_request -= 1;
            }
            f.present(&s);
        }
        println!(
            "S8 active section={section} polls=64 metadata={:?} sources={:?}",
            s8_probe::counts(),
            super::super::sources::s8_probe::counts()
        );
        assert_eq!(super::super::sources::s8_probe::counts().models, 8);
    }
    f.finish();
}
