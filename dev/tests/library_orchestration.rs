use super::{finish, wait, worker};
use crate::{
    application::library_maintenance::{LibraryReadIntent, LibraryReadPhase},
    import::ImportStatus,
    library_fields::FieldRegistry,
    test_support::Sandbox,
    worker::SourceKind,
};
use std::sync::atomic::Ordering;

#[path = "library_refresh_retirement.rs"]
mod refresh_retirement_tests;

#[test]
fn maintenance_orchestration_cancel_cannot_cross_retirement_into_successor() {
    let sb = Sandbox::new("maintenance-cancel-successor");
    let (w, _guard) = worker(&sb);
    let root = crate::import::tests::music(&sb);
    crate::import::tests::tagged_wav(&root.join("one.wav"), "Synthetic title");
    let registry = FieldRegistry::default();
    let imported = w.try_import_source_with_fields(SourceKind::Folder, &root, registry.clone()).unwrap();
    assert_eq!(finish(&w, imported).status, ImportStatus::Completed);
    let (_, control) = w.import_test_owners();
    let refresh = control.hold_refresh_for_test(0);
    let held_first = refresh.arm();
    let first = w.try_library_read(LibraryReadIntent::ForceAll(w.library_read_view().saved_token), registry.clone(), None).unwrap();
    wait(|| refresh.reached.load(Ordering::Acquire));
    let held_cancel = control.maintenance_cancel_gate.arm();
    std::thread::scope(|scope| {
        let w = &w;
        let cancel_control = control.clone();
        let cancel = scope.spawn(move || cancel_control.cancel_maintenance(first));
        wait(|| control.maintenance_cancel_gate.reached.load(Ordering::Acquire));
        // Admission for the old request retires while its Cancel caller is paused.
        drop(held_first);
        assert_eq!(finish(w, first).status, ImportStatus::Completed);
        let held_second = refresh.arm();
        let second = w.try_library_read(LibraryReadIntent::ForceAll(w.library_read_view().saved_token), registry, None).unwrap();
        wait(|| refresh.reached.load(Ordering::Acquire));
        drop(held_cancel);
        let result = cancel.join().unwrap();
        let cancelled_successor = control.cancelled_for_sql();
        let phase = w.library_read_view().phase;
        drop(held_second);
        let completed = finish(w, second);
        assert!(!result, "Old cancel returned success");
        assert!(!cancelled_successor, "Old cancel reached successor");
        assert_ne!(phase, LibraryReadPhase::WaitingForRetirement);
        assert_eq!(completed.status, ImportStatus::Completed);
    });
    w.shutdown().unwrap();
}

#[test]
fn maintenance_orchestration_retired_cancel_cannot_target_removal_admission() {
    let control = crate::import::ImportControl::new();
    let id = control.begin_metadata(1, true).unwrap();
    control.maintenance_request.store(id, Ordering::Release);
    control.maintenance.lock().unwrap().active_id = Some(id);
    // Original importer retirement releases its shared lane before publishing
    // terminal progress. A source removal may then own the lane without a new
    // import-progress request; these are the real admission/retirement methods.
    control.abandon();
    control.maintenance_begin().unwrap();
    let refresh_cancelled = control.cancel_refresh(id);
    control.cancelled.store(false, Ordering::Release);
    let maintenance_cancelled = control.cancel_maintenance(id);
    let affected_new_owner = control.cancelled_for_sql();
    let still_reserved = control.busy_for_test();
    control.abandon();
    assert!(!refresh_cancelled, "Retired refresh borrowed removal admission");
    assert!(!maintenance_cancelled, "Retired maintenance borrowed removal admission");
    assert!(!affected_new_owner);
    assert!(still_reserved, "Cancellation must not release the next owner");
}

#[test]
fn maintenance_orchestration_composite_final_view_is_published_once() {
    use crate::{import::{protocol::{self, Action, ImportCommand}, ImportControl, ImportProgress}, library_fields::FIELD_ADAPTER_ID};
    let (_sb, _guard, db, captured, _track) = super::prefix_fixture(false);
    let control = ImportControl::new();
    let mapping = captured.registry.extraction_revision;
    let id = control.begin_metadata(mapping, true).unwrap();
    control.maintenance_request.store(id, Ordering::Release);
    control.publish_maintenance(db.maintenance_view().unwrap());
    let (_, target) = db.begin_metadata_refresh_adapter(id, mapping, FIELD_ADAPTER_ID).unwrap();
    let execute = |action| {
        let (reply, _receive) = std::sync::mpsc::sync_channel(1);
        protocol::execute(&db, ImportCommand { action, reply }, &control).result.unwrap();
    };
    execute(Action::RefreshFinish(ImportProgress {
        request_id: id, mapping_revision: mapping, metadata_refresh: true,
        target, status: ImportStatus::Cancelled, ..Default::default()
    }));
    let before_finish = control.maintenance_view_queries.load(Ordering::Relaxed);
    assert_eq!(db.metadata_summary().unwrap().unwrap().status, 2);
    execute(Action::MaintenanceFinish { operation: captured.operation_id, cancelled: true });
    let after_finish = control.maintenance_view_queries.load(Ordering::Relaxed);
    let view = control.maintenance.lock().unwrap().clone();
    assert_eq!(view.active_id, Some(id));
    assert_eq!(view.phase, LibraryReadPhase::WaitingForRetirement);
    control.abandon();
    // Independent refreshes still publish pending coverage at their own finish.
    let independent = control.begin_metadata(mapping, true).unwrap();
    let (_, count) = db.begin_metadata_refresh_adapter(independent, mapping, FIELD_ADAPTER_ID).unwrap();
    execute(Action::RefreshFinish(ImportProgress {
        request_id: independent, mapping_revision: mapping, metadata_refresh: true,
        target: count, status: ImportStatus::Cancelled, ..Default::default()
    }));
    let after_independent = control.maintenance_view_queries.load(Ordering::Relaxed);
    assert!(control.maintenance.lock().unwrap().pending_fields.is_some());
    assert_eq!(db.metadata_summary().unwrap().unwrap().job_id, independent);
    control.abandon();
    db.close().unwrap();
    eprintln!("maintenance view queries: composite refresh={before_finish}, final={after_finish}, independent={after_independent}");
    assert_eq!(before_finish, 0, "Composite refresh must defer its redundant view query");
    assert_eq!(after_finish, 1);
    assert_eq!(after_independent, 2);
}
