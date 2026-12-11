use super::*;
use crate::{
    application::library_maintenance::*,
    library_fields::*,
    ownership::InstallationGuard,
    settings::{MetadataSettings, Settings},
    test_support::Sandbox,
    worker::{LibraryWorker, SourceKind},
};
fn wait(mut p: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !p() {
        assert!(start.elapsed() < Duration::from_secs(20));
        thread::yield_now();
    }
}
#[test]
fn settings_library_integration_old_terminal_cannot_contaminate_queued_successor() {
    let sb = Sandbox::new("maintenance-terminal-binding");
    let (w, _g) = worker(&sb);
    let registry = FieldRegistry::default();
    let missing = sb.paths.root().join("offline-root");
    finish(
        &w,
        w.try_import_source_with_fields(SourceKind::Folder, &missing, registry.clone())
            .unwrap(),
    );
    let (_, control) = w.import_test_owners();
    let before = control.terminal_before_gate.arm();
    let after = control.terminal_after_gate.arm();
    let first = w
        .try_library_read(
            LibraryReadIntent::ForceAll(w.library_read_view().saved_token),
            registry.clone(),
            None,
        )
        .unwrap();
    wait(|| control.terminal_before_gate.reached.load(Ordering::Acquire));
    let second = w
        .try_library_read(
            LibraryReadIntent::ForceAll(w.library_read_view().saved_token),
            registry.clone(),
            None,
        )
        .unwrap();
    let queued = w.library_read_view();
    assert_eq!(queued.active_id, Some(second));
    assert_eq!(queued.phase, LibraryReadPhase::Capturing);
    assert!(!queued.retired);
    assert!(queued.error.is_none());
    assert_ne!(first, second);
    drop(before);
    wait(|| control.terminal_after_gate.reached.load(Ordering::Acquire));
    let current = w.library_read_view();
    assert_eq!(current.active_id, queued.active_id);
    assert_eq!(current.phase, queued.phase);
    assert_eq!(current.retired, queued.retired);
    assert!(current.error.is_none());
    assert_eq!(
        current.terminal_failure.as_ref().map(|(id, _)| *id),
        Some(first)
    );
    assert!(matches!(
        w.try_library_read(LibraryReadIntent::Cancel(first), registry.clone(), None),
        Err(crate::worker::Admission::StaleQuery)
    ));
    w.try_library_read(LibraryReadIntent::Cancel(second), registry, None)
        .unwrap();
    drop(after);
    finish(&w, second);
    w.shutdown().unwrap();
}
#[test]
fn settings_library_integration_queued_cancel_identity_survives_sql_capture() {
    let sb = Sandbox::new("maintenance-action-identity");
    let (w, _g) = worker(&sb);
    let root = crate::import::tests::music(&sb);
    for name in ["owned.wav", "owned2.wav"] {
        crate::import::tests::tagged_wav(&root.join(name), "Generated");
    }
    let registry = FieldRegistry::default();
    let (_, control) = w.import_test_owners();
    let before = control.terminal_after_gate.arm();
    finish(
        &w,
        w.try_import_source_with_fields(SourceKind::Folder, &root, registry.clone())
            .unwrap(),
    );
    wait(|| control.terminal_after_gate.reached.load(Ordering::Acquire));
    let id = w
        .try_library_read(
            LibraryReadIntent::ForceAll(w.library_read_view().saved_token),
            registry.clone(),
            None,
        )
        .unwrap();
    let queued = w.library_read_view().active_id.unwrap();
    assert_eq!(queued, id);
    let gate = control.hold_refresh_for_test(1);
    let held = gate.arm();
    drop(before);
    wait(|| gate.reached.load(Ordering::Acquire));
    assert_eq!(w.library_read_view().active_id, Some(queued));
    w.try_library_read(LibraryReadIntent::Cancel(queued), registry.clone(), None)
        .unwrap();
    drop(held);
    finish(&w, id);
    let next = w
        .try_library_read(
            LibraryReadIntent::ForceAll(w.library_read_view().saved_token),
            registry.clone(),
            None,
        )
        .unwrap();
    assert_ne!(next, queued);
    assert!(matches!(
        w.try_library_read(LibraryReadIntent::Cancel(queued), registry, None),
        Err(crate::worker::Admission::StaleQuery)
    ));
    finish(&w, next);
    w.shutdown().unwrap();
}
fn finish(w: &LibraryWorker, id: u64) -> ImportProgress {
    let mut result = ImportProgress::default();
    wait(|| {
        result = w.import_progress();
        result.request_id == id && result.retired
    });
    result
}
fn worker(s: &Sandbox) -> (LibraryWorker, Arc<InstallationGuard>) {
    let guard = Arc::new(InstallationGuard::acquire(&s.paths).unwrap());
    let worker = LibraryWorker::start_owned(s.paths.clone(), guard.clone()).unwrap();
    struct Probe;
    impl crate::metadata::technical::Probe for Probe {
        fn probe(
            &self,
            source: &crate::import_source::IdentifiedSource,
            cancel: &AtomicBool,
        ) -> Result<crate::metadata::technical::Facts, crate::metadata::technical::ProbeError>
        {
            if cancel.load(Ordering::Acquire) {
                return Err(crate::metadata::technical::ProbeError::Canceled);
            }
            let i = crate::decoder_provider::inspect(
                source.clone(),
                crate::decoder_core::Cancellation::default(),
            )
            .map_err(|_| crate::metadata::technical::ProbeError::Backend)?;
            crate::metadata::technical::Facts::from_symphonia(
                source,
                i.technical()
                    .ok_or(crate::metadata::technical::ProbeError::Backend)?,
            )
        }
    }
    worker.install_technical_probe(Arc::new(Probe)).unwrap();
    (worker, guard)
}
fn install(w: &LibraryWorker, s: &Sandbox, g: &InstallationGuard, settings: &Settings) {
    crate::settings::save_settings_owned(&s.paths, settings, g).unwrap();
    let mut ticket = w.try_install_fields(settings).unwrap();
    wait(|| {
        ticket
            .try_complete()
            .map(|r| {
                r.unwrap();
                true
            })
            .unwrap_or(false)
    });
}

#[test]
fn settings_library_stage1_apply_one_registration_force_discovers_other_root_and_deduplicates() {
    let sb = Sandbox::new("stage1-registration-scope");
    let (w, _g) = worker(&sb);
    let registry = FieldRegistry::default();
    let a = sb.paths.root().join("offline-a");
    let b = sb.paths.root().join("root-b");
    std::fs::create_dir(&b).unwrap();
    crate::import::tests::tagged_wav(&b.join("b1.wav"), "Generated B1");
    let p = finish(
        &w,
        w.try_import_source_with_fields(SourceKind::Folder, &a, registry.clone())
            .unwrap(),
    );
    assert_ne!(p.status, ImportStatus::Completed);
    assert_eq!(
        finish(
            &w,
            w.try_import_source_with_fields(SourceKind::Folder, &b, registry.clone())
                .unwrap()
        )
        .committed,
        1
    );
    std::fs::create_dir(&a).unwrap();
    crate::import::tests::tagged_wav(&a.join("a.wav"), "Generated A");
    crate::import::tests::tagged_wav(&b.join("b2.wav"), "Generated B2");
    let view = w.library_read_view();
    let p = finish(
        &w,
        w.try_library_read(
            LibraryReadIntent::ApplyPending(view.pending_token),
            registry.clone(),
            None,
        )
        .unwrap(),
    );
    assert_eq!(p.status, ImportStatus::Completed);
    assert_eq!(p.target, 2);
    assert_eq!(p.committed, 1);
    // An overlapping explicit file registration must not duplicate object reads.
    finish(
        &w,
        w.try_import_source_with_fields(SourceKind::File, &b.join("b1.wav"), registry.clone())
            .unwrap(),
    );
    let view = w.library_read_view();
    let p = finish(
        &w,
        w.try_library_read(
            LibraryReadIntent::ForceAll(view.saved_token),
            registry,
            None,
        )
        .unwrap(),
    );
    assert_eq!(p.status, ImportStatus::Completed);
    assert_eq!(p.target, 3);
    assert_eq!(p.committed, 3);
    assert!(w.library_read_view().retained_work_token.is_none());
    w.shutdown().unwrap();
}
#[test]
fn settings_library_stage1_force_cancel_restart_retry_skips_matching_success_and_keeps_new_field_pending()
 {
    force_cancel_restart_retry_keeps_new_field_pending(None);
}
#[test]
fn state_semantics_l1_retry_new_artist_role_keeps_complete_registry() {
    force_cancel_restart_retry_keeps_new_field_pending(Some(false));
}
#[test]
fn state_semantics_l1_retry_new_lyrics_role_keeps_complete_registry() {
    force_cancel_restart_retry_keeps_new_field_pending(Some(true));
}
fn force_cancel_restart_retry_keeps_new_field_pending(lyrics_role: Option<bool>) {
    let sb = Sandbox::new("stage1-force-residual");
    let (w, g) = worker(&sb);
    let root = crate::import::tests::music(&sb);
    for n in ["a.wav", "b.wav"] {
        crate::import::tests::tagged_wav(&root.join(n), "Generated title");
    }
    let mut settings = Settings::default();
    finish(
        &w,
        w.try_import_source_with_fields(
            SourceKind::Folder,
            &root,
            settings.metadata.registry().unwrap(),
        )
        .unwrap(),
    );
    let (_, control) = w.import_test_owners();
    let gate = control.hold_refresh_for_test(1);
    let hold = gate.arm();
    let view = w.library_read_view();
    let id = w
        .try_library_read(
            LibraryReadIntent::ForceAll(view.saved_token),
            settings.metadata.registry().unwrap(),
            None,
        )
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    let old = settings.metadata.registry().unwrap();
    let mut draft = old.clone();
    let custom = draft.add_custom("Later field".into()).unwrap();
    draft.fields.last_mut().unwrap().selectors[0] = vec![NativeSelector::Text {
        key: "LATER".into(),
    }];
    match lyrics_role {
        Some(true) => draft.roles.lyrics = Some(custom),
        Some(false) => draft.roles.artist = Some(custom),
        None => {},
    }
    settings.metadata = MetadataSettings::from_registry(draft.saved_after(&old).unwrap()).unwrap();
    install(&w, &sb, &g, &settings);
    let active = w.library_read_view().active_id.unwrap();
    w.try_library_read(
        LibraryReadIntent::Cancel(active),
        settings.metadata.registry().unwrap(),
        None,
    )
    .unwrap();
    assert!(matches!(
        w.try_library_read(
            LibraryReadIntent::ForceAll(w.library_read_view().saved_token),
            settings.metadata.registry().unwrap(),
            None
        ),
        Err(crate::worker::Admission::ImportBusy)
    ));
    drop(hold);
    let p = finish(&w, id);
    assert_eq!(p.status, ImportStatus::Cancelled);
    assert_eq!(p.committed, 1);
    assert!(w.library_read_view().retained_work_token.is_some());
    w.shutdown().unwrap();
    drop(g);
    let db = Database::open(sb.paths.clone()).unwrap();
    let retained = db.maintenance_view().unwrap();
    assert!(db.maintenance_capture(LibraryReadIntent::RetryRemaining(
        RetainedWorkToken(retained.retained_work_token.unwrap().0 + 1),
        retained.saved_token,
    )).is_err());
    assert_eq!(db.maintenance_view().unwrap().retained_work_token, retained.retained_work_token);
    assert_eq!(db.active_field_registry().unwrap(), settings.metadata.registry().unwrap());
    db.close().unwrap();
    let (w, _g) = worker(&sb);
    assert_eq!(w.import_progress().request_id, 0);
    let view = w.library_read_view();
    let p = finish(
        &w,
        w.try_library_read(
            LibraryReadIntent::RetryRemaining(view.retained_work_token.unwrap(), view.saved_token),
            settings.metadata.registry().unwrap(),
            None,
        )
        .unwrap(),
    );
    assert_eq!(p.status, ImportStatus::Completed);
    assert_eq!(p.committed, 1);
    assert!(w.library_read_view().pending_fields.unwrap() > 0);
    w.shutdown().unwrap();
    drop(_g);
    let db = Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.active_field_registry().unwrap(), settings.metadata.registry().unwrap());
    let durable: Settings = serde_json::from_slice(&std::fs::read(sb.paths.settings_path()).unwrap()).unwrap();
    assert_eq!(durable.metadata, settings.metadata);
    let page = db
        .metadata_details(crate::query::TrackId::new(1).unwrap(), 0, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        page.field_states
            .iter()
            .find(|f| f.field == custom)
            .unwrap()
            .state,
        crate::library_fields::snapshot::FieldState::Unread
    );
    db.close().unwrap();
}

#[test]
fn settings_library_retry_leaves_later_same_id_basis_pending_and_keeps_receipts() {
    let sb = Sandbox::new("maintenance-retry-later-title-basis");
    let (w, guard) = worker(&sb);
    let root = crate::import::tests::music(&sb);
    for name in ["a.wav", "b.wav"] {
        crate::import::tests::tagged_wav(&root.join(name), "Generated title");
    }
    let mut settings = Settings::default();
    let original = settings.metadata.registry().unwrap();
    finish(
        &w,
        w.try_import_source_with_fields(SourceKind::Folder, &root, original.clone())
            .unwrap(),
    );
    let (_, control) = w.import_test_owners();
    let gate = control.hold_refresh_for_test(1);
    let hold = gate.arm();
    let first = w
        .try_library_read(
            LibraryReadIntent::ForceAll(w.library_read_view().saved_token),
            original.clone(),
            None,
        )
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));

    let mut draft = original.clone();
    draft.fields[0].selectors[NativeFamily::RiffInfo.index()] = vec![NativeSelector::Text {
        key: "IART".into(),
    }];
    let desired = draft.saved_after(&original).unwrap();
    settings.metadata = MetadataSettings::from_registry(desired.clone()).unwrap();
    install(&w, &sb, &guard, &settings);
    w.try_library_read(LibraryReadIntent::Cancel(first), desired.clone(), None)
        .unwrap();
    drop(hold);
    let cancelled = finish(&w, first);
    assert_eq!(cancelled.status, ImportStatus::Cancelled);
    assert_eq!(cancelled.committed, 1);
    w.shutdown().unwrap();
    drop(guard);

    let receipts = || {
        let db = Database::open(sb.paths.clone()).unwrap();
        let rows = [1, 2].map(|id| {
            let page = db.metadata_details(crate::query::TrackId::new(id).unwrap(), 0, None).unwrap().unwrap();
            let state = page.field_states.iter().find(|f| f.field == FieldId::TITLE).unwrap();
            let value = page.field_values.as_ref().unwrap().iter().find(|v| v.field == FieldId::TITLE).unwrap();
            (value.value.clone(), state.basis.clone(), state.receipt.clone().unwrap())
        });
        db.close().unwrap();
        rows
    };
    let before = receipts();
    assert_eq!(before.len(), 2);
    assert!(before.iter().all(|receipt| receipt.0.text == "Generated title"));
    let mut epochs = before.each_ref().map(|receipt| receipt.2.work_epoch);
    epochs.sort();
    assert_eq!(epochs[0], 0);
    assert!(epochs[1] > 0);

    let (w, guard) = worker(&sb);
    let view = w.library_read_view();
    assert_eq!(view.remaining_objects, 1);
    let retry = w
        .try_library_read(
            LibraryReadIntent::RetryRemaining(view.retained_work_token.unwrap(), view.saved_token),
            desired,
            None,
        )
        .unwrap();
    let resumed = finish(&w, retry);
    assert_eq!(resumed.status, ImportStatus::Completed);
    assert_eq!(resumed.committed, 1);
    let view = w.library_read_view();
    assert_eq!(view.pending_fields, Some(2));
    assert!(view.retained_work_token.is_none());
    w.shutdown().unwrap();
    drop(guard);
    assert_eq!(receipts(), before);
}

#[test]
fn settings_library_stage1_offline_root_retains_error_identity_across_saved_preferences() {
    let sb = Sandbox::new("stage1-offline-error");
    let (w, g) = worker(&sb);
    let root = sb.paths.root().join("offline-root");
    let mut settings = Settings::default();
    finish(
        &w,
        w.try_import_source_with_fields(
            SourceKind::Folder,
            &root,
            settings.metadata.registry().unwrap(),
        )
        .unwrap(),
    );
    let p = finish(
        &w,
        w.try_library_read(
            LibraryReadIntent::ForceAll(w.library_read_view().saved_token),
            settings.metadata.registry().unwrap(),
            None,
        )
        .unwrap(),
    );
    assert_eq!(p.status, ImportStatus::Incomplete);
    let a = w.library_read_view();
    let b = w.library_read_view();
    assert!(a.retained_work_token.is_some());
    assert_eq!(a.remaining_roots, 1);
    assert!(Arc::ptr_eq(
        a.error.as_ref().unwrap(),
        b.error.as_ref().unwrap()
    ));
    settings.volume_percent = 34;
    install(&w, &sb, &g, &settings);
    assert!(Arc::ptr_eq(
        a.error.as_ref().unwrap(),
        w.library_read_view().error.as_ref().unwrap()
    ));
    w.shutdown().unwrap();
}

fn prefix_fixture(configuration_only: bool) -> (Sandbox, Arc<InstallationGuard>, Database, CapturedRead, crate::query::TrackId) {
    let sb = Sandbox::new("maintenance-durable-prefix");
    let (w, guard) = worker(&sb);
    let root = crate::import::tests::music(&sb);
    for name in ["a.wav", "b.wav"] {
        crate::import::tests::tagged_wav(&root.join(name), "Retained generated title");
    }
    let mut settings = Settings::default();
    let imported = finish(&w, w.try_import_source_with_fields(
        SourceKind::Folder, &root, settings.metadata.registry().unwrap(),
    ).unwrap());
    assert_eq!(imported.status, ImportStatus::Completed);
    w.shutdown().unwrap();
    let db = Database::open_owned(sb.paths.clone(), guard.clone()).unwrap();
    if configuration_only {
        let baseline = settings.metadata.registry().unwrap();
        let mut draft = baseline.clone();
        draft.fields[0].selectors = Default::default();
        settings.metadata = MetadataSettings::from_registry(draft.saved_after(&baseline).unwrap()).unwrap();
        crate::settings::save_settings_owned(&sb.paths, &settings, &guard).unwrap();
        db.install_field_registry(&settings).unwrap();
    }
    let capture = db.maintenance_capture(LibraryReadIntent::ApplyPending(
        db.maintenance_view().unwrap().pending_token,
    )).unwrap();
    let (ceiling, count) = db.begin_metadata_refresh_adapter(
        29, capture.registry.extraction_revision, FIELD_ADAPTER_ID,
    ).unwrap();
    assert_eq!(count, 2);
    let track = db.metadata_target(0, ceiling).unwrap().unwrap().id;
    (sb, guard, db, capture, track)
}

fn assert_prefix_survives_interrupted_reopen(configuration_only: bool) {
    let (sb, guard, db, capture, track) = prefix_fixture(configuration_only);
    if configuration_only {
        db.maintenance_configure(capture.operation_id, track, &[FieldId::TITLE], 29, capture.registry.extraction_revision).unwrap();
    } else {
        assert!(db.maintenance_fields(capture.operation_id, track).unwrap().is_empty());
        db.maintenance_skip(capture.operation_id, track, 29, capture.registry.extraction_revision).unwrap();
    }
    let before = db.metadata_summary().unwrap().unwrap();
    db.close().unwrap();
    drop(guard);
    // Preserve the running durable state, then exercise normal startup's
    // Interrupted admission. No process is killed and no media is rewritten.
    let db = Database::open(sb.paths.clone()).unwrap();
    let after = db.metadata_summary().unwrap().unwrap();
    assert_eq!(after.status, 4);
    assert!(db.maintenance_view().unwrap().active_id.is_none());
    let details = db.metadata_details(track, 0, None).unwrap().unwrap();
    let title = details.field_states.iter().find(|f| f.field == FieldId::TITLE).unwrap();
    if configuration_only {
        assert_eq!(title.state, snapshot::FieldState::ConfiguredEmpty);
        assert!(title.receipt.is_none());
    }
    db.close().unwrap();
    assert_eq!((before.target, after.target), (2, 2));
    assert_eq!((before.committed, after.committed), (0, 0));
    assert_eq!((before.processed, after.processed), (1, 1));
}

#[test]
fn state_semantics_l3_skipped_target_persists_acknowledged_prefix_on_restart() {
    assert_prefix_survives_interrupted_reopen(false);
}
#[test]
fn state_semantics_l3_configuration_target_persists_acknowledged_prefix_on_restart() {
    assert_prefix_survives_interrupted_reopen(true);
}

#[test]
fn state_semantics_l3_stale_cancel_and_failed_commit_preserve_prefix_and_snapshot() {
    for configuration_only in [false, true] {
        let (sb, guard, db, capture, track) = prefix_fixture(configuration_only);
        let mapping = capture.registry.extraction_revision;
        let apply = |job, revision| {
            if configuration_only {
                db.maintenance_configure(capture.operation_id, track, &[FieldId::TITLE], job, revision)
            } else {
                db.maintenance_skip(capture.operation_id, track, job, revision)
            }
        };
        let before = db.metadata_details(track, 0, None).unwrap().unwrap();
        assert!(apply(30, mapping).is_err(), "A different job must not own this prefix");
        assert!(apply(29, mapping + 1).is_err(), "A different mapping must not own this prefix");
        let cancelled = ImportControl::new();
        cancelled.cancel();
        let action = if configuration_only {
            protocol::Action::MaintenanceConfigure {
                operation: capture.operation_id, track, scope: vec![FieldId::TITLE], job: 29, mapping,
            }
        } else {
            protocol::Action::MaintenanceSkip { operation: capture.operation_id, track, job: 29, mapping }
        };
        let (reply, _receive) = mpsc::sync_channel(1);
        let rejected = protocol::execute(&db, protocol::ImportCommand { action, reply }, &cancelled);
        assert!(matches!(rejected.result, Err(LibraryError::ImportCancelled)));
        db.maintenance_refuse_commit_for_test(true);
        let failed = apply(29, mapping);
        db.maintenance_refuse_commit_for_test(false);
        assert!(failed.is_err(), "Injected COMMIT refusal must roll back both writes");
        assert_eq!(db.metadata_summary().unwrap().unwrap().processed, 0);
        let unchanged = db.metadata_details(track, 0, None).unwrap().unwrap();
        assert_eq!(unchanged.metadata_revision, before.metadata_revision);
        let old_title = before.field_states.iter().find(|f| f.field == FieldId::TITLE).unwrap();
        let same_title = unchanged.field_states.iter().find(|f| f.field == FieldId::TITLE).unwrap();
        assert_eq!(same_title.state, old_title.state);
        assert_eq!(same_title.basis, old_title.basis);
        assert_eq!(same_title.receipt, old_title.receipt);
        apply(29, mapping).unwrap();
        assert_eq!(db.metadata_summary().unwrap().unwrap().processed, 1);
        db.finish_metadata_refresh(&ImportProgress {
            request_id: 29, mapping_revision: mapping, status: ImportStatus::Cancelled,
            target: 2, processed: 1, ..Default::default()
        }).unwrap();
        db.maintenance_finish(capture.operation_id, true).unwrap();
        db.close().unwrap();
        drop(guard);
        let db = Database::open(sb.paths.clone()).unwrap();
        let summary = db.metadata_summary().unwrap().unwrap();
        assert_eq!((summary.status, summary.processed, summary.committed), (2, 1, 0));
        db.close().unwrap();
    }
}

#[test]
fn state_semantics_l3_retry_remaining_keeps_epoch_and_new_job_prefix() {
    let (sb, guard, db, first, track) = prefix_fixture(true);
    let mapping = first.registry.extraction_revision;
    db.maintenance_configure(first.operation_id, track, &[FieldId::TITLE], 29, mapping).unwrap();
    db.maintenance_finish(first.operation_id, true).unwrap();
    db.close().unwrap();
    drop(guard);
    let db = Database::open(sb.paths.clone()).unwrap();
    let view = db.maintenance_view().unwrap();
    let retry = db.maintenance_capture(LibraryReadIntent::RetryRemaining(
        view.retained_work_token.unwrap(), view.saved_token,
    )).unwrap();
    assert_eq!(retry.work_epoch, first.work_epoch);
    assert_ne!(retry.operation_id, first.operation_id);
    let (ceiling, count) = db.begin_metadata_refresh_adapter(31, mapping, FIELD_ADAPTER_ID).unwrap();
    assert_eq!(count, 2);
    assert!(db.maintenance_fields_scoped(retry.operation_id, track, &retry.fields).unwrap().is_empty());
    db.maintenance_skip(retry.operation_id, track, 31, mapping).unwrap();
    let next = db.metadata_target(track.get(), ceiling).unwrap().unwrap().id;
    assert!(db.maintenance_configure(retry.operation_id, next, &[FieldId::TITLE], 29, mapping).is_err());
    assert_eq!(db.metadata_summary().unwrap().unwrap().processed, 1);
    db.maintenance_configure(retry.operation_id, next, &[FieldId::TITLE], 31, mapping).unwrap();
    assert_eq!(db.metadata_summary().unwrap().unwrap().processed, 2);
    db.finish_metadata_refresh(&ImportProgress {
        request_id: 31, mapping_revision: mapping, status: ImportStatus::Completed,
        target: 2, processed: 2, ..Default::default()
    }).unwrap();
    db.maintenance_finish(retry.operation_id, false).unwrap();
    assert_eq!(db.maintenance_view().unwrap().phase, LibraryReadPhase::Complete);
    assert!(db.maintenance_view().unwrap().retained_work_token.is_none());
    db.close().unwrap();
    let db = Database::open(sb.paths.clone()).unwrap();
    let summary = db.metadata_summary().unwrap().unwrap();
    assert_eq!((summary.status, summary.processed, summary.committed), (1, 2, 0));
    db.close().unwrap();
}

#[path = "library_orchestration.rs"]
mod orchestration_tests;
