use super::*;
use crate::{database::import::ImportRow, test_support::Sandbox, worker::SourceKind};
use std::sync::atomic::{AtomicBool, Ordering};

fn path(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn row(index: usize) -> ImportRow {
    ImportRow {
        path_key: format!("generated-object-{index}").into_bytes(),
        original_path: path(&format!(r"D:\Generated\{index}.wav")),
        title: format!("Generated {index}"),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: format!("generated {index}"),
        search_key: format!("generated {index}"),
        duration_frames: Some(10),
        sample_rate: Some(48_000),
        channels: Some(2),
        file_bytes: Some(100),
        modified_ns: Some(7),
    }
}

#[test]
fn registration_tracking_repeat_scan_keeps_display_stamp_until_counts_or_status_change() {
    let sandbox = Sandbox::new("registration-tracking-repeat");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let cancel = AtomicBool::new(false);
    let root_path = path(r"D:\Generated");
    let first = db.begin_source(SourceKind::Folder, b"root", &root_path).unwrap();
    let rows: Vec<_> = (0..65).map(row).collect();
    for chunk in rows.chunks(super::super::import::MAX_IMPORT_ROWS) {
        db.apply_batch(chunk, Some(first), &cancel).unwrap();
    }
    db.complete_root(first).unwrap();
    db.finalize_source(first, &cancel).unwrap();
    let catalog = db.source_catalog().unwrap();
    let next = db.begin_source(SourceKind::Folder, b"root", &root_path).unwrap();
    let data = db.source_data_counter();
    let before = data.load(Ordering::Acquire);
    let revision = db.revision().unwrap();
    // Updated aliases and generations change private membership bookkeeping,
    // while the source display still shows the same path/status/track count.
    let paths: Vec<_> = rows.iter().enumerate().map(|(i, r)| {
        (r.path_key.clone(), path(&format!(r"D:\Generated\alias-{i}.wav")))
    }).collect();
    for chunk in paths.chunks(super::super::import::MAX_IMPORT_ROWS) {
        assert_eq!(db.touch_seen_paths(chunk, Some(next), &cancel).unwrap(), chunk.len());
    }
    assert_eq!(data.load(Ordering::Acquire), before);
    assert_eq!(db.source_catalog().unwrap(), catalog);
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(db.list_sources(0).unwrap().sources[0].track_count, 65);
    assert!(db.touch_seen_paths(&paths[..1], Some(next), &AtomicBool::new(true)).is_err());
    assert_eq!(data.load(Ordering::Acquire), before);
    db.complete_root(next).unwrap();
    assert!(data.load(Ordering::Acquire) > before);
    db.finalize_source(next, &cancel).unwrap();

    let last = db.begin_source(SourceKind::Folder, b"root", &root_path).unwrap();
    for chunk in paths[..64].chunks(super::super::import::MAX_IMPORT_ROWS) {
        db.touch_seen_paths(chunk, Some(last), &cancel).unwrap();
    }
    db.complete_root(last).unwrap();
    let before_mark = data.load(Ordering::Acquire);
    let candidates = db.missing_candidates(last).unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(db.mark_missing_ids(last, &[candidates[0].id], &cancel).unwrap(), 1);
    assert_eq!(data.load(Ordering::Acquire), before_mark);
    assert_eq!(db.list_sources(0).unwrap().sources[0].track_count, 65);
    assert_eq!(db.finalize_source(last, &cancel).unwrap(), 1);
    assert!(data.load(Ordering::Acquire) > before_mark);
    assert_eq!(db.list_sources(0).unwrap().sources[0].track_count, 64);
    assert_eq!(db.source_catalog().unwrap(), catalog);
    db.close().unwrap();
}

#[test]
fn registration_tracking_status_noop_keeps_revision_and_stale_scan_is_still_rejected() {
    let sandbox = Sandbox::new("registration-tracking-status");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let root_path = path(r"D:\Generated");
    let scan = db.begin_source(SourceKind::Folder, b"root", &root_path).unwrap();
    let data = db.source_data_counter();
    let before = data.load(Ordering::Acquire);
    let revision = db.revision().unwrap();
    db.finish_source_status(scan, 0).unwrap();
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(data.load(Ordering::Acquire), before);
    db.finish_source_status(scan, 2).unwrap();
    assert_eq!(db.revision().unwrap(), revision + 1);
    assert_eq!(data.load(Ordering::Acquire), before + 1);
    db.finish_source_status(scan, 2).unwrap();
    assert_eq!(db.revision().unwrap(), revision + 1);
    assert_eq!(data.load(Ordering::Acquire), before + 1);
    db.complete_root(scan).unwrap();
    db.finalize_source(scan, &AtomicBool::new(false)).unwrap();
    let finalized = db.revision().unwrap();
    let finalized_data = data.load(Ordering::Acquire);
    db.finish_source_status(scan, 1).unwrap();
    assert_eq!(db.revision().unwrap(), finalized);
    assert_eq!(data.load(Ordering::Acquire), finalized_data);
    let successor = db.begin_source(SourceKind::Folder, b"root", &root_path).unwrap();
    assert_eq!(scan.id, successor.id);
    let revision = db.revision().unwrap();
    let data_revision = data.load(Ordering::Acquire);
    assert!(matches!(db.finish_source_status(scan, 0), Err(LibraryError::InvalidImport)));
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(data.load(Ordering::Acquire), data_revision);
    db.close().unwrap();
}
