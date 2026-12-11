use super::*;
use crate::{
    test_support::Sandbox,
    worker::{
        LibraryWorker,
        metadata::{DetailsResponse, MetadataDetails},
    },
};
use std::time::Instant;

// LibraryWorker intentionally starts without the Application's technical
// service. These generated-WAV fixtures need real bounded Symphonia facts.
pub(super) fn install_generated_probe(worker: &LibraryWorker) {
    struct GeneratedWaveProbe;
    impl crate::metadata::technical::Probe for GeneratedWaveProbe {
        fn probe(
            &self,
            source: &crate::import_source::IdentifiedSource,
            cancelled: &AtomicBool,
        ) -> Result<crate::metadata::technical::Facts, crate::metadata::technical::ProbeError>
        {
            use crate::metadata::technical::{Facts, ProbeError};
            if cancelled.load(Ordering::Acquire) {
                return Err(ProbeError::Canceled);
            }
            let inspection = crate::decoder_provider::inspect(
                source.clone(),
                crate::decoder_core::Cancellation::default(),
            )
            .map_err(|_| ProbeError::Backend)?;
            if cancelled.load(Ordering::Acquire) {
                return Err(ProbeError::Canceled);
            }
            Facts::from_symphonia(source, inspection.technical().ok_or(ProbeError::Backend)?)
        }
    }
    worker
        .install_technical_probe(Arc::new(GeneratedWaveProbe))
        .unwrap();
}
pub(super) fn hold(client: &Client, processed: u64) {
    if client.control.refresh_hold_at.load(Ordering::Acquire) == processed {
        client.control.refresh_gate.pass();
    }
}
pub(super) fn before_commit(client: &Client) {
    client.control.refresh_commit_gate.pass();
}

#[test]
fn ir_recovery_reread_real_contention_defers_before_target_commit_and_preserves_last_good() {
    use crate::import::tests::{
        recovery_engine, recovery_long_wave, recovery_output, recovery_play, recovery_until,
        tagged_wav,
    };
    let sb = Sandbox::new("recovery-reread");
    let root = crate::import::tests::music(&sb);
    let a = root.join("a.wav");
    let b = root.join("b.wav");
    recovery_long_wave(&a);
    tagged_wav(&b, "Original B");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut engine = recovery_engine(&worker);
    assert_eq!(finish(&worker, worker.try_import(&a).unwrap()).committed, 1);
    assert_eq!(finish(&worker, worker.try_import(&b).unwrap()).committed, 1);
    let before = details(&worker, 2);
    assert_bridge_values(&before, &[(crate::library_fields::FieldId::TITLE, "Original B", "INAM")]);
    let trace = Arc::new(recovery_output::Trace::default());
    trace.hold.store(true, Ordering::Release);
    let release = recovery_output::Release(trace.clone());
    let mut port = recovery_play(&worker, &engine, trace.clone());
    recovery_until(|| port.applied());
    tagged_wav(&b, "Changed generated B with different size");
    let id = worker
        .try_refresh_metadata(metadata::text::Mapping::defaults(2).unwrap())
        .unwrap();
    recovery_until(|| {
        worker.metadata_refresh_progress().status == ImportStatus::WaitingForPlayback
    });
    let p = finish(&worker, id);
    assert_eq!(
        (p.status, p.processed, p.committed, p.errors, p.target),
        (ImportStatus::Deferred, 1, 1, 0, 2)
    );
    assert_eq!(
        p.probe_stop_reason,
        metadata::technical::ProbeStopReason::AvailabilityExpired
    );
    let after = details(&worker, 2);
    assert_eq!(
        after.applied_mapping_revision,
        before.applied_mapping_revision
    );
    assert_eq!(after.snapshot_revision, before.snapshot_revision);
    assert_eq!(bridge_values(&after), bridge_values(&before));
    worker.try_metadata_refresh_summary(998).unwrap();
    let mut summary = None;
    recovery_until(|| {
        if let Some(reply) = worker.poll_metadata_details() {
            if let DetailsResponse::Summary(value) = reply.result.unwrap() {
                summary = value;
            }
        }
        summary.is_some()
    });
    let summary = summary.unwrap();
    assert_eq!(
        (
            summary.status,
            summary.processed,
            summary.committed,
            summary.errors
        ),
        (3, 1, 1, 0)
    );
    assert!(port.applied() && !port.ended());
    port.request_stop().unwrap();
    drop(release);
    recovery_until(|| port.take_retirement().is_some());
    assert!(port.output_owner_joined());
    worker.request_shutdown();
    engine.request_close();
    worker.shutdown().unwrap();
    assert!(engine.join());
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let now = Instant::now();
    while !predicate() {
        assert!(now.elapsed() < Duration::from_secs(20));
        thread::yield_now();
    }
}
fn finish(w: &LibraryWorker, id: u64) -> ImportProgress {
    let mut p = ImportProgress::default();
    wait(|| {
        p = w.import_progress();
        p.request_id == id && p.retired
    });
    p
}
fn details(w: &LibraryWorker, id: i64) -> MetadataDetails {
    w.try_metadata_details(crate::query::TrackId::new(id).unwrap(), 0, None, 100)
        .unwrap();
    let mut r = None;
    wait(|| {
        r = w.poll_metadata_details();
        r.is_some()
    });
    match r.unwrap().result.unwrap() {
        DetailsResponse::Page(p) => p,
        other => panic!("{other:?}"),
    }
}
// Current startup admits a field registry even for these explicit legacy-reader
// jobs. Details projects their stored rows through the stable-ID field bridge.
pub(super) fn bridge_values(
    page: &MetadataDetails,
) -> Vec<(u32, crate::library_fields::FieldId, u32, crate::library_fields::FieldValue)> {
    assert!(page.values.is_empty(), "Current Details must use its field bridge");
    page.field_values.as_ref().expect("Current field-registry Details projection")
        .iter().map(|v| (v.index, v.field, v.ordinal, v.value.clone())).collect()
}
pub(super) fn assert_bridge_values(
    page: &MetadataDetails,
    expected: &[(crate::library_fields::FieldId, &str, &str)],
) {
    use crate::library_fields::{FieldValue, NativeFamily, NativeSelector, ValueOrigin};
    let expected: Vec<_> = expected.iter().enumerate().map(|(index, (field, text, key))| {
        (index as u32, *field, 0, FieldValue {
            text: (*text).into(),
            origin: ValueOrigin {
                family: NativeFamily::RiffInfo,
                selector: NativeSelector::Text { key: (*key).into() },
                id3_version: None, occurrence: 0, data_type: None, original_text: None, value_position: None, original_code: None,
            },
            typed: None, warnings: Vec::new(),
        })
    }).collect();
    assert_eq!(bridge_values(page), expected);
}

#[test]
fn metadata_storage_refresh_captured_mapping_partial_cancel_busy_retirement() {
    let sandbox = Sandbox::new("metadata-refresh-cancel");
    let root = crate::import::tests::music(&sandbox);
    for i in 0..3 {
        crate::import::tests::tagged_wav(&root.join(format!("{i}.wav")), "Original");
    }
    let w = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    install_generated_probe(&w);
    let p = finish(
        &w,
        w.try_import_with_mapping(&root, metadata::text::Mapping::defaults(1).unwrap())
            .unwrap(),
    );
    assert_eq!(p.committed, 3);
    let (_, c) = w.import_test_owners();
    let gate = c.hold_refresh_for_test(1);
    let held = gate.arm();
    let id = w
        .try_refresh_metadata(metadata::text::Mapping::new(2, vec![]).unwrap())
        .unwrap();
    wait(|| c.refresh_gate.reached.load(Ordering::Acquire));
    assert_eq!(w.metadata_refresh_progress().committed, 1);
    // A newer saved mapping is an immutable value, and performs no work.
    let saved = metadata::text::Mapping::defaults(3).unwrap();
    assert_eq!(saved.revision(), 3);
    assert_eq!(
        w.try_import_with_mapping(&root, saved.clone()),
        Err(Admission::ImportBusy)
    );
    assert_eq!(
        w.try_refresh_metadata(saved.clone()),
        Err(Admission::ImportBusy)
    );
    assert!(w.cancel_metadata_refresh(id));
    assert!(!w.cancel_metadata_refresh(id + 1));
    assert_eq!(
        w.try_remove_source(crate::worker::SourceId::new(1).unwrap(), None, 77),
        Err(Admission::ImportBusy)
    );
    assert!(!w.metadata_refresh_progress().retired);
    drop(held);
    let p = finish(&w, id);
    assert_eq!(
        (p.status, p.mapping_revision, p.processed, p.committed),
        (ImportStatus::Cancelled, 2, 1, 1)
    );
    assert_eq!(details(&w, 1).applied_mapping_revision, Some(2));
    assert_eq!(details(&w, 2).applied_mapping_revision, Some(1));
    for _ in 0..3 {
        let id = w.try_refresh_metadata(saved.clone()).unwrap();
        let p = finish(&w, id);
        assert_eq!(p.status, ImportStatus::Completed);
    }
    assert_eq!(details(&w, 2).applied_mapping_revision, Some(3));
    let ordinary = finish(&w, w.try_import_with_mapping(&root, saved).unwrap());
    assert!(!ordinary.metadata_refresh);
    let last = w.metadata_refresh_progress();
    assert!(last.retired && last.metadata_refresh);
    assert_eq!(last.mapping_revision, 3);
    w.shutdown().unwrap();
}
#[test]
fn metadata_storage_ordinary_add_independent_and_details_stale() {
    let sandbox = Sandbox::new("metadata-add-independent");
    let root = crate::import::tests::music(&sandbox);
    let file = root.join("a.wav");
    crate::import::tests::tagged_wav(&file, "Original");
    let w = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    install_generated_probe(&w);
    finish(
        &w,
        w.try_import_source_with_mapping(
            crate::worker::SourceKind::File,
            &file,
            metadata::text::Mapping::defaults(4).unwrap(),
        )
        .unwrap(),
    );
    let first = details(&w, 1);
    assert_eq!(first.applied_mapping_revision, Some(4));
    let p = finish(
        &w,
        w.try_import_with_mapping(&root, metadata::text::Mapping::defaults(5).unwrap())
            .unwrap(),
    );
    assert_eq!(p.unchanged, 1);
    assert_eq!(details(&w, 1).applied_mapping_revision, Some(4));
    w.try_metadata_details(crate::query::TrackId::new(1).unwrap(), 0, None, 200)
        .unwrap();
    let (_, c) = w.import_test_owners();
    c.refresh_hold_at.store(0, Ordering::Release);
    let held = c.refresh_gate.arm();
    let id = w
        .try_refresh_metadata(metadata::text::Mapping::defaults(6).unwrap())
        .unwrap();
    wait(|| c.refresh_gate.reached.load(Ordering::Acquire));
    drop(held);
    finish(&w, id);
    let r = w.poll_metadata_details().unwrap();
    assert_eq!(r.request_id, 200);
    assert!(matches!(r.result, Ok(DetailsResponse::Retired)));
    w.try_metadata_details(
        crate::query::TrackId::new(1).unwrap(),
        0,
        Some(first.metadata_revision),
        201,
    )
    .unwrap();
    let mut r = None;
    wait(|| {
        r = w.poll_metadata_details();
        r.is_some()
    });
    assert!(matches!(r.unwrap().result, Ok(DetailsResponse::Retired)));
    w.shutdown().unwrap();
}

#[test]
fn metadata_storage_refresh_offline_replaced_same_hint_and_source_retirement() {
    let sandbox = Sandbox::new("metadata-refresh-hints");
    let root = crate::import::tests::music(&sandbox);
    let file = root.join("a.wav");
    crate::import::tests::tagged_wav(&file, "Original");
    let w = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    install_generated_probe(&w);
    finish(&w, w.try_import(&root).unwrap());
    let original = std::fs::metadata(&file).unwrap();
    let old = details(&w, 1);
    assert_bridge_values(&old, &[(crate::library_fields::FieldId::TITLE, "Original", "INAM")]);
    let old_revision = old.metadata_revision;
    drop(old);
    crate::import::tests::tagged_wav(&file, "Revised!");
    let handle = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    handle
        .set_times(std::fs::FileTimes::new().set_modified(original.modified().unwrap()))
        .unwrap();
    drop(handle);
    assert_eq!(std::fs::metadata(&file).unwrap().len(), original.len());
    let p = finish(&w, w.try_import(&root).unwrap());
    assert_eq!(p.unchanged, 1);
    let title = |p: &MetadataDetails| {
        p.field_values.as_ref().expect("Current Details field bridge")
            .iter()
            .find(|v| v.field == crate::library_fields::FieldId::TITLE)
            .unwrap()
            .value
            .text
            .clone()
    };
    assert_eq!(title(&details(&w, 1)), "Original");
    // Hold a completed playback-preparation response across the metadata commit.
    let before = w.metrics().completed_requests;
    w.try_source(crate::query::TrackId::new(1).unwrap(), 901)
        .unwrap();
    wait(|| w.metrics().completed_requests > before);
    finish(
        &w,
        w.try_refresh_metadata(metadata::text::Mapping::defaults(2).unwrap())
            .unwrap(),
    );
    let revised = details(&w, 1);
    assert_eq!(title(&revised), "Revised!");
    assert_bridge_values(&revised, &[(crate::library_fields::FieldId::TITLE, "Revised!", "INAM")]);
    drop(revised);
    assert!(matches!(
        w.try_result(),
        Some(crate::worker::LibraryResult::NavigationRetired {
            request_id: 901,
            ..
        })
    ));
    let away = root.join("away.wav");
    std::fs::rename(&file, &away).unwrap();
    let p = finish(
        &w,
        w.try_refresh_metadata(metadata::text::Mapping::defaults(3).unwrap())
            .unwrap(),
    );
    assert_eq!(
        (p.status, p.offline, p.errors, p.committed),
        (ImportStatus::Incomplete, 1, 1, 0)
    );
    let offline = details(&w, 1);
    assert_eq!(offline.applied_mapping_revision, Some(2));
    assert_eq!(offline.attempt_status, Some(AttemptStatus::Offline));
    assert_eq!(title(&offline), "Revised!");
    std::fs::rename(&away, &file).unwrap();
    finish(
        &w,
        w.try_refresh_metadata(metadata::text::Mapping::defaults(4).unwrap())
            .unwrap(),
    );
    assert_eq!(details(&w, 1).applied_mapping_revision, Some(4));
    std::fs::rename(&file, &away).unwrap();
    crate::import::tests::tagged_wav(&file, "Replacement");
    let p = finish(
        &w,
        w.try_refresh_metadata(metadata::text::Mapping::defaults(5).unwrap())
            .unwrap(),
    );
    assert_eq!(p.stale, 1);
    assert_eq!(details(&w, 1).applied_mapping_revision, Some(4));
    assert_ne!(old_revision, offline.metadata_revision);
    w.shutdown().unwrap();
}

#[test]
fn metadata_storage_failed_changed_import_preserves_last_good_and_new_technical_track() {
    let sandbox = Sandbox::new("metadata-import-partial");
    let root = crate::import::tests::music(&sandbox);
    let file = root.join("old.wav");
    crate::import::tests::tagged_wav(&file, "Good");
    let w = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    install_generated_probe(&w);
    finish(&w, w.try_import(&root).unwrap());
    let old = details(&w, 1);
    assert_bridge_values(&old, &[(crate::library_fields::FieldId::TITLE, "Good", "INAM")]);
    for (name, title) in [("old.wav", "Changed"), ("new.wav", "Unselected")] {
        let path = root.join(name);
        crate::import::tests::tagged_wav(&path, title);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend(b"id3 \x0a\0\0\0ID3\x04\0\x40\0\0\0\0");
        let n = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&n.to_le_bytes());
        std::fs::write(path, bytes).unwrap();
    }
    let p = finish(
        &w,
        w.try_import_with_mapping(&root, metadata::text::Mapping::defaults(2).unwrap())
            .unwrap(),
    );
    assert_eq!(p.status, ImportStatus::Incomplete);
    assert_eq!(p.committed, 2);
    assert_eq!(p.errors, 2);
    let changed = details(&w, 1);
    assert_eq!(changed.applied_mapping_revision, Some(1));
    assert_eq!(changed.snapshot_revision, old.snapshot_revision);
    assert_eq!(changed.applied_file_bytes, old.applied_file_bytes);
    assert_eq!(bridge_values(&changed), bridge_values(&old));
    // The comparison is complete: release both actual reply owners before
    // requesting the new track, without bypassing or enlarging Details admission.
    drop(changed);
    drop(old);
    let new = details(&w, 2);
    assert_eq!(new.applied_mapping_revision, None);
    assert!(bridge_values(&new).is_empty());
    assert_eq!(new.field_states.iter().map(|field| field.field).collect::<Vec<_>>(), crate::library_fields::FieldId::INITIAL_FIELDS);
    assert!(new.field_states.iter().all(|field| {
        field.state == crate::library_fields::snapshot::FieldState::Unread
            && field.basis.is_none() && field.receipt.is_none() && field.pending
    }));
    assert_eq!(new.attempted_mapping_revision, Some(2));
    assert_eq!(new.attempt_status, Some(AttemptStatus::Partial));
    w.shutdown().unwrap();
}

#[test]
fn metadata_storage_cancel_before_commit_repeatedly_retires_original_owner() {
    let sandbox = Sandbox::new("metadata-precommit-cancel");
    let root = crate::import::tests::music(&sandbox);
    crate::import::tests::tagged_wav(&root.join("a.wav"), "Good");
    let w = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    install_generated_probe(&w);
    finish(&w, w.try_import(&root).unwrap());
    let (_, c) = w.import_test_owners();
    let old = details(&w, 1);
    for revision in 2..5 {
        let held = c.refresh_commit_gate.arm();
        let id = w
            .try_refresh_metadata(metadata::text::Mapping::defaults(revision).unwrap())
            .unwrap();
        wait(|| c.refresh_commit_gate.reached.load(Ordering::Acquire));
        assert!(w.cancel_metadata_refresh(id));
        assert_eq!(
            w.try_refresh_metadata(metadata::text::Mapping::defaults(9).unwrap()),
            Err(Admission::ImportBusy)
        );
        drop(held);
        let p = finish(&w, id);
        assert_eq!(
            (p.status, p.committed, p.processed),
            (ImportStatus::Cancelled, 0, 0)
        );
        assert_eq!(details(&w, 1).snapshot_revision, old.snapshot_revision);
    }
    w.shutdown().unwrap();
}

#[test]
fn numeric_failure_survives_restart_and_retry_replaces_latest_attempt() {
    use crate::{
        application::library_maintenance::LibraryReadIntent,
        library_fields::{FieldId, FieldRegistry},
        metadata::text::TypedValue,
        worker::metadata::AttemptStatus,
    };
    let sandbox = Sandbox::new("number-diagnostic-retry");
    let root = crate::import::tests::music(&sandbox);
    let file = root.join("numeric.wav");
    let write = |component: &str| {
        generated_info_wav(&file, "Generated number", &[(b"ITRK", component)]);
    };
    write("5.5.5/8");
    let registry = FieldRegistry::default();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    install_generated_probe(&worker);
    let progress = finish(&worker, worker.try_import_with_fields(&file, registry.clone()).unwrap());
    assert_eq!(progress.status, ImportStatus::Incomplete);
    assert_eq!(progress.errors, 1);
    let failed = details(&worker, 1);
    assert_eq!(failed.attempt_status, Some(AttemptStatus::Failed));
    assert_eq!(failed.snapshot_revision, None);
    let diagnostic = failed.diagnostic.unwrap();
    assert_eq!(diagnostic.field, FieldId::TRACK_NUMBER);
    assert_eq!(diagnostic.mapping, registry.extraction_revision);
    assert!(diagnostic.to_string().contains(r#"0:"ITRK""#));
    worker.shutdown().unwrap();

    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    install_generated_probe(&worker);
    assert_eq!(details(&worker, 1).diagnostic, Some(diagnostic.clone()));
    let view = worker.library_read_view();
    let progress = finish(&worker, worker.try_library_read(
        LibraryReadIntent::ForceAll(view.saved_token), registry.clone(), None,
    ).unwrap());
    assert_eq!(progress.errors, 1);
    assert_eq!(details(&worker, 1).diagnostic, Some(diagnostic));
    write("-0005.125 / 008.50");
    let view = worker.library_read_view();
    let progress = finish(&worker, worker.try_library_read(
        LibraryReadIntent::RetryRemaining(view.retained_work_token.unwrap(), view.saved_token),
        registry, None,
    ).unwrap());
    assert_eq!(progress.status, ImportStatus::Completed);
    let fresh = details(&worker, 1);
    assert!(fresh.diagnostic.is_none());
    let values = fresh.field_values.unwrap();
    for (id, expected) in [(FieldId::TRACK_NUMBER, "-5.125"), (FieldId::TRACK_TOTAL, "8.5")] {
        let value = &values.iter().find(|v| v.field == id).unwrap().value;
        assert_eq!(value.text, expected);
        assert_eq!(value.typed, Some(TypedValue::Decimal(expected.into())));
        assert_eq!(value.origin.original_text.as_deref(), Some("-0005.125 / 008.50"));
    }
    worker.shutdown().unwrap();
}

#[test]
fn deep_review_disabled_mapping_applies_without_source_io() {
    use crate::{
        application::library_maintenance::LibraryReadIntent,
        library_fields::{FieldId, FieldRegistry, snapshot::FieldState},
        ownership::InstallationGuard,
    };
    use std::os::windows::fs::OpenOptionsExt;
    let sandbox = Sandbox::new("disabled-mapping-source-io");
    let root = crate::import::tests::music(&sandbox);
    let file = root.join("unchanged.wav");
    generated_info_wav(&file, "Retained title", &[(b"IART", "Retained artist")]);
    let original = std::fs::read(&file).unwrap();
    let installation = Arc::new(InstallationGuard::acquire(&sandbox.paths).unwrap());
    let worker = LibraryWorker::start_owned(sandbox.paths.clone(), installation.clone()).unwrap();
    install_generated_probe(&worker);
    let registry = FieldRegistry::default();
    assert_eq!(finish(&worker, worker.try_import_with_fields(&file, registry.clone()).unwrap()).status, ImportStatus::Completed);
    let before = details(&worker, 1);
    let title = before.field_values.as_ref().unwrap().iter().find(|v| v.field == FieldId::TITLE).unwrap().value.clone();
    let title_receipt = before.field_states.iter().find(|f| f.field == FieldId::TITLE).unwrap().receipt.clone();
    drop(before);
    let mut changed = registry.clone();
    changed.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().selectors = Default::default();
    let changed = changed.saved_after(&registry).unwrap();
    let settings = crate::settings::Settings { metadata: crate::settings::MetadataSettings::from_registry(changed.clone()).unwrap(), ..Default::default() };
    crate::settings::save_settings_owned(&sandbox.paths, &settings, &installation).unwrap();
    let mut ticket = worker.try_install_fields(&settings).unwrap();
    wait(|| ticket.try_complete().is_some_and(|outcome| { outcome.unwrap(); true }));
    drop(ticket);
    let saved = details(&worker, 1);
    assert!(saved.field_values.as_ref().unwrap().iter().any(|v| v.field == FieldId::ARTIST && v.value.text == "Retained artist"));
    drop(saved);
    // Any attempt to open the source for parsing/probing now fails sharing.
    // The captured disabled field must complete through the SQL-only route.
    let guard = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
    let view = worker.library_read_view();
    let watched = crate::query::TrackId::new(1).unwrap();
    let progress = finish(&worker, worker.try_library_read(LibraryReadIntent::ApplyPending(view.pending_token), changed, Some(watched)).unwrap());
    assert_eq!(progress.status, ImportStatus::Completed);
    assert_eq!(progress.errors, 0);
    assert_eq!(progress.refreshed_track, Some(watched));
    assert_eq!(progress.refreshed_lyrics_field, None);
    let after = details(&worker, 1);
    assert!(!after.field_values.as_ref().unwrap().iter().any(|v| v.field == FieldId::ARTIST));
    assert_eq!(after.field_states.iter().find(|f| f.field == FieldId::ARTIST).unwrap().state, FieldState::ConfiguredEmpty);
    assert_eq!(after.field_values.as_ref().unwrap().iter().find(|v| v.field == FieldId::TITLE).unwrap().value, title);
    assert_eq!(after.field_states.iter().find(|f| f.field == FieldId::TITLE).unwrap().receipt, title_receipt);
    drop(after);
    drop(guard);
    assert_eq!(std::fs::read(&file).unwrap(), original);
    worker.shutdown().unwrap();
}

#[test]
fn deep_review_numeric_failure_identity_survives_rename_delete_and_restart() {
    use crate::{
        application::library_maintenance::LibraryReadIntent,
        library_fields::{FieldId, FieldRegistry},
        ownership::InstallationGuard,
    };
    let sandbox = Sandbox::new("numeric-diagnostic-retired-field");
    let root = crate::import::tests::music(&sandbox);
    let file = root.join("retired-field.wav");
    generated_info_wav(&file, "Retained source", &[(b"ITRK", "5.5.5/8")]);
    let original = std::fs::read(&file).unwrap();
    let installation = Arc::new(InstallationGuard::acquire(&sandbox.paths).unwrap());
    let worker = LibraryWorker::start_owned(sandbox.paths.clone(), installation.clone()).unwrap();
    install_generated_probe(&worker);
    let mut registry = FieldRegistry::default();
    assert_eq!(finish(&worker, worker.try_import_with_fields(&file, registry.clone()).unwrap()).errors, 1);
    let diagnostic = details(&worker, 1).diagnostic.unwrap();
    for delete in [false, true] {
        let mut changed = registry.clone();
        if delete { changed.delete(FieldId::TRACK_NUMBER).unwrap(); }
        else { changed.fields.iter_mut().find(|f| f.id == FieldId::TRACK_NUMBER).unwrap().name = "Renamed counter".into(); }
        changed = changed.saved_after(&registry).unwrap();
        let settings = crate::settings::Settings { metadata: crate::settings::MetadataSettings::from_registry(changed.clone()).unwrap(), ..Default::default() };
        crate::settings::save_settings_owned(&sandbox.paths, &settings, &installation).unwrap();
        let mut ticket = worker.try_install_fields(&settings).unwrap();
        wait(|| ticket.try_complete().is_some_and(|outcome| { outcome.unwrap(); true }));
        drop(ticket);
        assert_eq!(details(&worker, 1).diagnostic, Some(diagnostic.clone()));
        registry = changed;
    }
    worker.shutdown().unwrap();
    drop(installation);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    install_generated_probe(&worker);
    let after_restart = details(&worker, 1);
    assert_eq!(after_restart.diagnostic, Some(diagnostic));
    assert!(!after_restart.field_states.iter().any(|f| f.field == FieldId::TRACK_NUMBER));
    drop(after_restart);
    let view = worker.library_read_view();
    let progress = finish(&worker, worker.try_library_read(LibraryReadIntent::ApplyPending(view.pending_token), registry, None).unwrap());
    assert_eq!(progress.status, ImportStatus::Completed);
    assert_eq!(progress.errors, 0);
    let admitted = details(&worker, 1);
    assert!(admitted.diagnostic.is_none());
    assert_eq!(admitted.field_values.as_ref().unwrap().iter().find(|v| v.field == FieldId::TRACK_TOTAL).unwrap().value.text, "8");
    drop(admitted);
    assert_eq!(std::fs::read(&file).unwrap(), original);
    worker.shutdown().unwrap();
}

fn generated_info_wav(path: &Path, title: &str, tags: &[(&[u8; 4], &str)]) {
    crate::import::tests::tagged_wav(path, title);
    let mut bytes = std::fs::read(path).unwrap();
    let mut list = b"INFO".to_vec();
    for (key, text) in tags {
        let size = text.len() + 1;
        list.extend_from_slice(*key);
        list.extend_from_slice(&(size as u32).to_le_bytes());
        list.extend_from_slice(text.as_bytes());
        list.resize(list.len() + 1 + size % 2, 0);
    }
    bytes.extend_from_slice(b"LIST");
    bytes.extend_from_slice(&(list.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&list);
    let riff_size = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn scoped_merge_limit_keeps_last_good_and_processes_later_tracks() {
    use crate::{
        application::library_maintenance::LibraryReadIntent,
        library_fields::{FieldId, FieldRegistry, MAX_VALUES, NativeFamily, NativeSelector},
        ownership::InstallationGuard,
        settings::{MetadataSettings, Settings},
    };

    let sandbox = Sandbox::new("scoped-merge-limit");
    let root = crate::import::tests::music(&sandbox);
    let installation = Arc::new(InstallationGuard::acquire(&sandbox.paths).unwrap());
    let worker = LibraryWorker::start_owned(sandbox.paths.clone(), installation.clone()).unwrap();
    install_generated_probe(&worker);
    let defaults = FieldRegistry::default();
    let large = vec!["new"; MAX_VALUES].join(";");
    for (file, updated) in [("first.wav", large.as_str()), ("second.wav", "Small replacement")] {
        let path = root.join(file);
        generated_info_wav(&path, "Title", &[(b"IART", "Last good artist"), (b"ISBJ", updated)]);
        let id = worker.try_import_with_fields(&path, defaults.clone()).unwrap();
        assert_eq!(finish(&worker, id).status, ImportStatus::Completed);
    }
    let first_revision = details(&worker, 1).snapshot_revision;

    let mut edited = defaults.clone();
    edited.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().selectors
        [NativeFamily::RiffInfo.index()] = vec![NativeSelector::Text { key: "ISBJ".into() }];
    let registry = edited.saved_after(&defaults).unwrap();
    let settings = Settings {
        metadata: MetadataSettings::from_registry(registry.clone()).unwrap(),
        ..Settings::default()
    };
    crate::settings::save_settings_owned(&sandbox.paths, &settings, &installation).unwrap();
    let mut ticket = worker.try_install_fields(&settings).unwrap();
    wait(|| {
        let Some(result) = ticket.try_complete() else { return false };
        result.unwrap();
        true
    });
    drop(ticket);
    let view = worker.library_read_view();
    let request = worker.try_library_read(
        LibraryReadIntent::ApplyPending(view.pending_token), registry.clone(), None,
    ).unwrap();
    let progress = finish(&worker, request);
    assert_eq!(progress.status, ImportStatus::Incomplete);
    assert_eq!((progress.processed, progress.committed, progress.errors), (2, 1, 1));
    assert_eq!(progress.last_issue, ImportIssue::DataLimit);
    let first = details(&worker, 1);
    assert_eq!(first.attempt_status, Some(AttemptStatus::Limit));
    assert_eq!(first.snapshot_revision, first_revision);
    assert!(first.field_states.iter().any(|f| f.field == FieldId::ARTIST && f.pending));
    assert!(first.field_values.as_ref().unwrap().iter().any(|v|
        v.field == FieldId::ARTIST && v.value.text == "Last good artist"));
    let second = details(&worker, 2);
    assert_eq!(second.attempt_status, Some(AttemptStatus::Complete));
    assert!(second.field_values.as_ref().unwrap().iter().any(|v|
        v.field == FieldId::ARTIST && v.value.text == "Small replacement"));
    let second_revision = second.metadata_revision;
    drop(first);
    drop(second);
    let view = worker.library_read_view();
    assert_eq!(view.remaining_objects, 1);
    generated_info_wav(&root.join("first.wav"), "Title", &[(b"ISBJ", "Repaired first")]);
    let retry = worker.try_library_read(
        LibraryReadIntent::RetryRemaining(view.retained_work_token.unwrap(), view.saved_token),
        registry, None,
    ).unwrap();
    let progress = finish(&worker, retry);
    assert_eq!(progress.status, ImportStatus::Completed);
    assert_eq!(progress.processed, progress.target);
    assert_eq!((progress.committed, progress.errors), (1, 0));
    let recovered = details(&worker, 1);
    assert_eq!(recovered.attempt_status, Some(AttemptStatus::Complete));
    assert!(recovered.field_values.as_ref().unwrap().iter().any(|v|
        v.field == FieldId::ARTIST && v.value.text == "Repaired first"));
    assert_eq!(details(&worker, 2).metadata_revision, second_revision);
    worker.shutdown().unwrap();
}
