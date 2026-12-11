//! Generated WAVs only; no endpoint or personal-media operations.
use super::*;
use crate::worker::{SourceId, SourceKind, SourcePage, SourceResponse, SourceResult, SourceStatus};
fn source_result(worker: &LibraryWorker) -> SourceResult {
    let start = Instant::now();
    loop {
        if let Some(result) = worker.poll_source_result() {
            return result;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
}
fn sources(worker: &LibraryWorker) -> SourcePage {
    worker.try_list_sources(0, 40).unwrap();
    let result = source_result(worker);
    assert_eq!(result.request_id, 40);
    match result.result.unwrap() {
        SourceResponse::Page(page) => page,
        _ => panic!("source page expected"),
    }
}
fn remove(worker: &LibraryWorker, id: SourceId) -> crate::worker::SourceRemoval {
    worker.try_remove_source(id, None, 41).unwrap();
    match source_result(worker).result.unwrap() {
        SourceResponse::Removed(impact) => impact,
        _ => panic!("removal expected"),
    }
}
#[test]
fn library_sources_real_folder_child_file_seen_reimport_and_source_removal() {
    let sb = Sandbox::new("sources-real-import");
    let root = music(&sb);
    let child = root.join("child");
    fs::create_dir(&child).unwrap();
    let file = child.join("generated.wav");
    tagged_wav(&file, "Generated source membership");
    let before = fs::read(&file).unwrap();
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    let child_progress = add(&worker, &child);
    assert_eq!(child_progress.unchanged, 1);
    assert_eq!(child_progress.status, ImportStatus::Completed);
    let file_progress = add(&worker, &file);
    assert_eq!(file_progress.unchanged, 1);
    assert_eq!(file_progress.status, ImportStatus::Completed);
    assert_eq!(add(&worker, &file).unchanged, 1);
    let page = sources(&worker);
    assert_eq!(page.sources.len(), 3);
    assert!(page.sources.iter().all(|s| s.track_count == 1));
    assert_eq!(page.sources[2].kind, SourceKind::File);
    assert_eq!(remove(&worker, page.sources[0].id).deleted_tracks, 0);
    assert_eq!(remove(&worker, page.sources[1].id).deleted_tracks, 0);
    assert_eq!(count(&worker), 1);
    assert_eq!(remove(&worker, page.sources[2].id).deleted_tracks, 1);
    assert_eq!(count(&worker), 0);
    worker.shutdown().unwrap();
    assert_eq!(before, fs::read(&file).unwrap());
}
#[test]
fn library_sources_offline_and_empty_are_persisted_with_explicit_kind() {
    let sb = Sandbox::new("sources-real-offline");
    let root = music(&sb);
    let missing = root.join("missing-folder");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    let id = worker
        .try_import_source(SourceKind::Folder, &missing)
        .unwrap();
    assert_eq!(finish(&worker, id).status, ImportStatus::Incomplete);
    let page = sources(&worker);
    assert_eq!(page.sources.len(), 2);
    assert_eq!(page.sources[1].status, SourceStatus::Offline);
    worker.shutdown().unwrap();
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let page = sources(&worker);
    assert_eq!(page.sources[1].status, SourceStatus::Offline);
    assert!(remove(&worker, page.sources[1].id).existed);
    worker.shutdown().unwrap();
    assert!(!missing.exists());
}
#[test]
fn library_sources_remove_busy_until_cancelled_scanner_client_has_retired() {
    let sb = Sandbox::new("sources-retirement");
    let root = music(&sb);
    tagged_wav(&root.join("generated.wav"), "Generated");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    let source = sources(&worker).sources[0].id;
    let (_, control) = worker.import_test_owners();
    let result_hold = control.result_gate.arm();
    let before = ReconciliationHold::new(&root, ReconciliationBoundary::BeforeCompletion);
    let id = worker.try_import(&root).unwrap();
    before.reached();
    assert_eq!(
        worker.try_remove_source(source, None, 90),
        Err(Admission::ImportBusy)
    );
    worker.cancel_import();
    let deadline = Instant::now();
    while !control.result_gate.reached.load(Ordering::Acquire) {
        assert!(deadline.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    assert_eq!(
        worker.try_remove_source(source, None, 91),
        Err(Admission::ImportBusy)
    );
    assert!(control.busy_for_test());
    drop(before);
    drop(result_hold);
    assert_eq!(finish(&worker, id).status, ImportStatus::Cancelled);
    assert!(remove(&worker, source).existed);
    worker.shutdown().unwrap();
}
#[test]
fn library_sources_failed_metadata_scan_preserves_existing_membership() {
    let sb = Sandbox::new("sources-failed-scan");
    let root = music(&sb);
    let file = root.join("generated.wav");
    tagged_wav(&file, "Generated");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    // Task-owned fixture only: simulate a failed re-import and retain old membership.
    fs::write(&file, b"invalid generated WAV").unwrap();
    let progress = add(&worker, &root);
    assert_eq!(progress.status, ImportStatus::Incomplete);
    assert_eq!(count(&worker), 1);
    assert_eq!(sources(&worker).sources[0].track_count, 1);
    worker.shutdown().unwrap();
}
#[test]
fn library_sources_mailbox_backpressure_is_one_slot() {
    let sb = Sandbox::new("sources-mailbox");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker.try_list_sources(0, 10).unwrap();
    assert_eq!(worker.try_list_sources(0, 11), Err(Admission::QueueFull));
    let (_, admission) = worker.import_test_owners();
    admission.begin().unwrap();
    assert_eq!(
        worker.try_remove_source(SourceId::new(100).unwrap(), None, 13),
        Err(Admission::ImportBusy)
    );
    admission.abandon();
    assert_eq!(
        worker.try_remove_source(SourceId::new(100).unwrap(), None, 12),
        Err(Admission::QueueFull)
    );
    assert_eq!(source_result(&worker).request_id, 10);
    assert_eq!(sources(&worker).sources.len(), 0);
    worker.shutdown().unwrap();
}
#[test]
fn library_sources_gate_excludes_queued_scan_and_maintenance_in_both_directions() {
    let control = ImportControl::new();
    let id = control.begin().unwrap();
    assert_eq!(id, 1);
    assert_eq!(control.maintenance_begin(), Err(Admission::ImportBusy));
    control.cancel();
    assert_eq!(control.maintenance_begin(), Err(Admission::ImportBusy));
    control.abandon();
    control.maintenance_begin().unwrap();
    assert_eq!(control.begin(), Err(Admission::ImportBusy));
    control.abandon();
    assert!(control.begin().unwrap() > id);
}

#[test]
fn library_sources_completed_lookup_retires_and_removed_identity_cannot_be_resolved() {
    let sb = Sandbox::new("sources-stale-lookup");
    let root = music(&sb);
    let path = root.join("generated.wav");
    tagged_wav(&path, "Generated");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &path).status, ImportStatus::Completed);
    let id = crate::query::TrackId::new(visible_ids(&worker)[0]).unwrap();
    let source = sources(&worker).sources[0].id;
    let completed = worker.metrics().completed_requests;
    worker.try_source(id, 101).unwrap();
    await_completions(&worker, completed + 1, false);
    worker.try_remove_source(source, Some(id), 102).unwrap();
    let result = source_result(&worker);
    let SourceResponse::Removed(impact) = result.result.unwrap() else {
        panic!("removal")
    };
    assert!(!impact.watched_track_available);
    assert_eq!(impact.db_generation, worker.database_generation());
    assert!(matches!(
        receive(&worker),
        LibraryResult::NavigationRetired {
            request_id: 101,
            ..
        }
    ));
    worker.try_source(id, 103).unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Source {
            request_id: 103,
            source: None,
            ..
        }
    ));
    worker.shutdown().unwrap();
    assert!(path.is_file());
}
#[test]
fn library_sources_real_hardlink_paths_survive_independent_registration_removal() {
    let sb = Sandbox::new("sources-real-hardlink");
    let root = music(&sb);
    let one = root.join("one");
    let two = root.join("two");
    fs::create_dir(&one).unwrap();
    fs::create_dir(&two).unwrap();
    let original = one.join("generated.wav");
    let alias = two.join("alias.wav");
    tagged_wav(&original, "Generated hardlink");
    fs::hard_link(&original, &alias).unwrap();
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &one).status, ImportStatus::Completed);
    assert_eq!(add(&worker, &two).status, ImportStatus::Completed);
    let ids = visible_ids(&worker);
    assert_eq!(ids.len(), 1);
    let page = sources(&worker);
    remove(&worker, page.sources[1].id);
    worker
        .try_source(crate::query::TrackId::new(ids[0]).unwrap(), 202)
        .unwrap();
    let LibraryResult::Source {
        source: Some(source),
        ..
    } = receive(&worker)
    else {
        panic!("retained path")
    };
    assert_eq!(
        source.path,
        import_source::identify(&original).unwrap().path
    );
    worker.shutdown().unwrap();
    assert!(alias.is_file() && original.is_file());
}
#[test]
fn library_sources_disappearing_folder_readd_preserves_registration_id_and_prior_membership() {
    let sb = Sandbox::new("sources-disappearing");
    let root = music(&sb);
    tagged_wav(&root.join("generated.wav"), "Generated");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    let original = sources(&worker).sources[0].id;
    fs::rename(&root, sb.paths.root().join("task-owned-offline-root")).unwrap();
    let id = worker.try_import_source(SourceKind::Folder, &root).unwrap();
    assert_eq!(finish(&worker, id).status, ImportStatus::Incomplete);
    let page = sources(&worker);
    assert_eq!(page.sources.len(), 1);
    assert_eq!(page.sources[0].id, original);
    assert_eq!(page.sources[0].status, SourceStatus::Offline);
    assert_eq!(count(&worker), 1);
    assert_eq!(remove(&worker, original).deleted_tracks, 1);
    worker.shutdown().unwrap();
}

#[test]
fn library_sources_queued_maintenance_blocks_new_scan_through_sql_completion() {
    struct Release(crate::worker::CountTestControl);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.hold_source_removal_sql(false);
        }
    }
    let sb = Sandbox::new("sources-maintenance-admission");
    let root = music(&sb);
    for n in 0..65 {
        tagged_wav(&root.join(format!("generated-{n}.wav")), "Generated");
    }
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    let source = sources(&worker).sources[0].id;
    let control = worker.count_test_control();
    control.hold_source_removal_sql(true);
    let release = Release(control.clone());
    worker.try_remove_source(source, None, 201).unwrap();
    let start = Instant::now();
    while !control.sql_held() {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    assert_eq!(worker.try_import(&root), Err(Admission::ImportBusy));
    drop(release);
    assert!(matches!(
        source_result(&worker).result.unwrap(),
        SourceResponse::Removed(_)
    ));
    assert_eq!(count(&worker), 0);
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    worker.shutdown().unwrap();
}

#[test]
fn library_sources_real_explicit_file_replacement_has_one_current_membership() {
    let sb = Sandbox::new("sources-file-replacement-real");
    let root = music(&sb);
    let file = root.join("generated.wav");
    let replacement = root.join("replacement.wav");
    tagged_wav(&file, "Original generated");
    tagged_wav(&replacement, "Replacement generated");
    assert_ne!(
        import_source::identify(&file).unwrap().path_key,
        import_source::identify(&replacement).unwrap().path_key
    );
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &file).status, ImportStatus::Completed);
    let old = visible_ids(&worker);
    let source = sources(&worker).sources[0].id;
    fs::remove_file(&file).unwrap();
    fs::rename(&replacement, &file).unwrap();
    assert_eq!(add(&worker, &file).status, ImportStatus::Completed);
    assert_eq!(count(&worker), 1);
    assert_ne!(old, visible_ids(&worker));
    let page = sources(&worker);
    assert_eq!(page.sources.len(), 1);
    assert_eq!(page.sources[0].id, source);
    assert_eq!(page.sources[0].track_count, 1);
    worker.shutdown().unwrap();
    assert!(file.is_file());
}
