//! Generated SQL registrations only; no media or active metadata jobs.
use super::*;
use crate::{test_support::Sandbox, worker::SourceKind};
use std::sync::atomic::AtomicBool;

#[test]
fn library_retry_presentation_separates_later_pending_roots_and_keeps_registrations() {
    let sandbox = Sandbox::new("library-retry-presentation");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.install_field_registry(&crate::settings::Settings::default()).unwrap();
    let mut scans = Vec::new();
    for index in 0..128 {
        let path: Vec<u8> = format!("D:\\generated\\successful-{index}")
            .encode_utf16().flat_map(u16::to_le_bytes).collect();
        let scan = db.begin_source(SourceKind::Folder, &[], &path).unwrap();
        db.complete_root(scan).unwrap();
        db.finalize_source(scan, &AtomicBool::new(false)).unwrap();
        scans.push(scan);
    }
    let first = db.maintenance_capture(LibraryReadIntent::ForceAll(
        db.maintenance_view().unwrap().saved_token,
    )).unwrap();
    db.runtime_transaction(|tx| {
        for scan in &scans[..127] {
            root_outcome(tx, scan.id, scan.generation, true)?;
        }
        Ok(())
    }).unwrap();
    db.maintenance_finish(first.operation_id, true).unwrap();
    for index in 0..3 {
        let path: Vec<u8> = format!("D:\\generated\\later-offline-{index}")
            .encode_utf16().flat_map(u16::to_le_bytes).collect();
        let scan = db.begin_source(SourceKind::Folder, &[], &path).unwrap();
        db.finish_source_status(scan, 5).unwrap();
    }
    let view = db.maintenance_view().unwrap();
    assert_eq!(view.remaining_roots, 1, "Retry excludes later pending registrations");
    assert_eq!(view.pending_roots, 3);
    let registrations = || db.c().prepare(
        "SELECT id,original_path,status,active_generation FROM sources ORDER BY id",
    ).unwrap().query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?,
        row.get::<_, i64>(2)?, row.get::<_, i64>(3)?)))
        .unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    let before = registrations();
    assert_eq!(before.iter().filter(|row| row.2 == 1).count(), 128);
    assert_eq!(before.iter().filter(|row| row.2 == 5).count(), 3);
    let retry = db.maintenance_capture(LibraryReadIntent::RetryRemaining(
        view.retained_work_token.unwrap(), view.saved_token,
    )).unwrap();
    let root = db.maintenance_root(retry.operation_id, 0).unwrap().unwrap();
    assert_eq!(root.0, scans[127].id);
    assert!(db.maintenance_root(retry.operation_id, root.0).unwrap().is_none());
    db.maintenance_finish(retry.operation_id, true).unwrap();
    assert_eq!(registrations(), before, "Retry presentation preserves every registration");
    db.close().unwrap();
}
