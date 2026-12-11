use super::*;
use crate::{
    import_source,
    metadata::text::{Family, Mapping, Selector},
    test_support::Sandbox,
    worker::{SourceId, SourceKind},
};
use std::path::Path;

fn flac_fixture(path: &Path, items: &[String]) {
    let mut bytes = b"fLaC\0\0\0\x22".to_vec();
    let mut stream = [0; 34];
    stream[..4].copy_from_slice(&[0, 16, 0, 16]);
    stream[10..18].copy_from_slice(&((44100u64 << 44) | (15 << 36) | 16).to_be_bytes());
    bytes.extend(stream);
    let mut comments = vec![0, 0, 0, 0];
    comments.extend((items.len() as u32).to_le_bytes());
    for item in items {
        comments.extend((item.len() as u32).to_le_bytes());
        comments.extend(item.as_bytes());
    }
    bytes.push(132);
    bytes.extend(&(comments.len() as u32).to_be_bytes()[1..]);
    bytes.extend(comments);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn metadata_storage_warning_sequence_and_commit_failure_are_lossless() {
    let sandbox = Sandbox::new("metadata-warning-transaction");
    let path = sandbox.paths.root().join("fixture.flac");
    flac_fixture(
        &path,
        &[
            "TITLE=Good".into(),
            "DATE=invalid".into(),
            "DATE=conflict".into(),
            "TRACKNUMBER=bad".into(),
            "TRACKTOTAL=bad".into(),
        ],
    );
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let a = attempt(&path, 1);
    let snapshot = a.snapshot().unwrap();
    assert_eq!(
        snapshot.field(FieldId::TrackTotal).values[0].warnings,
        [ValueWarning::InvalidNumber, ValueWarning::InvalidNumber]
    );
    let id = insert(&db, &path, &a);
    let original = db.metadata_details(id, 0, None).unwrap().unwrap();
    for v in &original.values {
        assert_eq!(v.value, snapshot.field(v.field).values[v.ordinal as usize]);
    }
    flac_fixture(&path, &["TITLE=Replacement".into()]);
    db.c().commit_hook(Some(|| true));
    assert!(
        db.apply_text_batch(
            &[source_row(&path)],
            &[attempt(&path, 2)],
            None,
            &AtomicBool::new(false)
        )
        .is_err()
    );
    assert!(db.c().is_autocommit());
    db.c().commit_hook(None::<fn() -> bool>);
    let preserved = db.metadata_details(id, 0, None).unwrap().unwrap();
    assert_eq!(preserved.metadata_revision, original.metadata_revision);
    assert_eq!(preserved.snapshot_revision, original.snapshot_revision);
    for (before, after) in original.values.iter().zip(&preserved.values) {
        assert_eq!(before.value, after.value);
    }
    db.close().unwrap();
}

fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut b = id.to_vec();
    b.extend((payload.len() as u32).to_le_bytes());
    b.extend(payload);
    if payload.len() % 2 == 1 {
        b.push(0);
    }
    b
}
fn sync(n: usize) -> [u8; 4] {
    [
        ((n >> 21) & 127) as u8,
        ((n >> 14) & 127) as u8,
        ((n >> 7) & 127) as u8,
        (n & 127) as u8,
    ]
}
fn fixture(path: &Path, fields: &[(&str, &str)]) {
    let mut frames = Vec::new();
    for (id, value) in fields {
        frames.extend(id.as_bytes());
        frames.extend(sync(value.len() + 1));
        frames.extend([0, 0, 3]);
        frames.extend(value.as_bytes());
    }
    let mut body = b"WAVE".to_vec();
    body.extend(chunk(
        b"fmt ",
        &[1, 0, 1, 0, 0x44, 0xac, 0, 0, 0x88, 0x58, 1, 0, 2, 0, 16, 0],
    ));
    if !fields.is_empty() {
        let mut tag = b"ID3\x04\0\0".to_vec();
        tag.extend(sync(frames.len()));
        tag.extend(frames);
        body.extend(chunk(b"id3 ", &tag));
    }
    body.extend(chunk(b"data", &[0; 32]));
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((body.len() as u32).to_le_bytes());
    bytes.extend(body);
    std::fs::write(path, bytes).unwrap();
}
fn source_row(path: &Path) -> ImportRow {
    let s = import_source::identify(path).unwrap();
    ImportRow {
        path_key: s.path_key,
        original_path: s.path_bytes,
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: Some(16),
        sample_rate: Some(44100),
        channels: Some(1),
        file_bytes: Some(s.size as i64),
        modified_ns: Some(s.mtime_ns),
    }
}
fn attempt(path: &Path, mapping: u64) -> TextAttempt {
    TextAttempt::read(
        text::read_source(
            &import_source::identify(path).unwrap(),
            &Mapping::defaults(mapping).unwrap(),
            &AtomicBool::new(false),
        ),
        mapping,
    )
}
fn insert(db: &Database, path: &Path, a: &TextAttempt) -> TrackId {
    let r = source_row(path);
    let scan = db
        .begin_source(SourceKind::File, &r.path_key, &r.original_path)
        .unwrap();
    db.apply_text_batch(
        &[r],
        std::slice::from_ref(a),
        Some(scan),
        &AtomicBool::new(false),
    )
    .unwrap();
    db.complete_root(scan).unwrap();
    db.finalize_source(scan, &AtomicBool::new(false)).unwrap();
    TrackId::new(
        db.c()
            .query_row("SELECT id FROM tracks ORDER BY id DESC LIMIT 1", [], |r| {
                r.get(0)
            })
            .unwrap(),
    )
    .unwrap()
}
#[test]
fn metadata_storage_selected_twelve_fields_roundtrip_empty_failure_and_projection() {
    let sandbox = Sandbox::new("metadata-selected-roundtrip");
    let path = sandbox.paths.root().join("fixture.wav");
    fixture(
        &path,
        &[
            ("TIT2", "Title"),
            ("TPE1", "AC/DC\0Second\0Second"),
            ("TALB", "Album"),
            ("TDRC", "2026-10"),
            ("TPE2", "Group\0Other"),
            ("TRCK", "03/12"),
            ("TPOS", "2/4"),
            ("TCON", "Rock; literal"),
            ("TCOM", "Composer"),
            ("TOPE", "Original"),
        ],
    );
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let a = attempt(&path, 7);
    assert!(a.snapshot().is_some());
    let id = insert(&db, &path, &a);
    let page = db.metadata_details(id, 0, None).unwrap().unwrap();
    assert_eq!(page.applied_mapping_revision, Some(7));
    assert_eq!(page.values.len(), 15);
    let artists: Vec<_> = page
        .values
        .iter()
        .filter(|v| v.field == FieldId::Artist)
        .map(|v| v.value.text.as_str())
        .collect();
    assert_eq!(artists, ["AC/DC", "Second", "Second"]);
    let n = page
        .values
        .iter()
        .find(|v| v.field == FieldId::TrackNumber)
        .unwrap();
    assert_eq!(n.value.typed, Some(TypedValue::Number(3)));
    assert_eq!(n.value.selector.key(), "TRCK");
    assert_eq!(n.value.id3_version, Some(4));
    let before: Vec<(String, String, String, String, String)> = db
        .c()
        .prepare("SELECT title,artist,album,sort_key,search_key FROM tracks")
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for status in [
        AttemptStatus::Partial,
        AttemptStatus::Failed,
        AttemptStatus::Offline,
        AttemptStatus::SourceChanged,
        AttemptStatus::Limit,
    ] {
        let failure = match status {
            AttemptStatus::Partial => TextFailure::Partial,
            AttemptStatus::Failed => TextFailure::Failed,
            AttemptStatus::Offline => TextFailure::Offline,
            AttemptStatus::SourceChanged => TextFailure::SourceChanged,
            AttemptStatus::Limit => TextFailure::Limit,
            AttemptStatus::Complete => unreachable!(),
        };
        let bad = TextAttempt::unavailable(8, failure);
        db.apply_text_batch(&[source_row(&path)], &[bad], None, &AtomicBool::new(false))
            .unwrap();
        let p = db.metadata_details(id, 0, None).unwrap().unwrap();
        assert_eq!(p.applied_mapping_revision, Some(7));
        assert_eq!(p.attempted_mapping_revision, Some(8));
        assert_eq!(p.attempt_status, Some(status));
        assert_eq!(p.values.len(), 15);
        let after: Vec<(String, String, String, String, String)> = db
            .c()
            .prepare("SELECT title,artist,album,sort_key,search_key FROM tracks")
            .unwrap()
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(before, after);
    }
    fixture(&path, &[]);
    let empty = attempt(&path, 9);
    assert!(
        empty
            .snapshot()
            .unwrap()
            .fields()
            .iter()
            .all(|f| f.values.is_empty())
    );
    db.apply_text_batch(
        &[source_row(&path)],
        &[empty],
        None,
        &AtomicBool::new(false),
    )
    .unwrap();
    let p = db.metadata_details(id, 0, None).unwrap().unwrap();
    assert_eq!(p.applied_mapping_revision, Some(9));
    assert!(p.values.is_empty());
    let values: (String, String, String, String) = db
        .c()
        .query_row(
            "SELECT title,artist,sort_key,date FROM tracks JOIN track_dates ON track_id=id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        values,
        (String::new(), String::new(), String::new(), String::new())
    );
    db.close().unwrap();
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
}
#[test]
fn metadata_storage_scope_final_member_cascade_readd_and_stale_result() {
    let sandbox = Sandbox::new("metadata-cascade");
    let path = sandbox.paths.root().join("fixture.wav");
    fixture(&path, &[("TIT2", "Good")]);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let a = attempt(&path, 1);
    let id = insert(&db, &path, &a);
    let r = source_row(&path);
    let folder = db
        .begin_source(SourceKind::Folder, b"folder", &r.original_path)
        .unwrap();
    db.touch_seen_paths(
        &[(r.path_key, r.original_path)],
        Some(folder),
        &AtomicBool::new(false),
    )
    .unwrap();
    db.begin_metadata_refresh(11, 2).unwrap();
    let target = db.metadata_target(0, id.get()).unwrap().unwrap();
    assert_eq!(
        db.remove_source(SourceId::new(1).unwrap(), Some(id))
            .unwrap()
            .deleted_tracks,
        0
    );
    assert!(db.metadata_details(id, 0, None).unwrap().is_some());
    assert_eq!(
        db.remove_source(SourceId::new(folder.id).unwrap(), Some(id))
            .unwrap()
            .deleted_tracks,
        1
    );
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM selected_values", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let new = insert(&db, &path, &a);
    assert!(new.get() > id.get());
    assert!(
        !db.commit_metadata_refresh(
            &target,
            11,
            None,
            &attempt(&path, 2),
            &AtomicBool::new(false)
        )
        .unwrap()
    );
    assert_eq!(
        db.metadata_details(new, 0, None)
            .unwrap()
            .unwrap()
            .applied_mapping_revision,
        Some(1)
    );
    db.close().unwrap();
}
#[test]
fn metadata_storage_revision_content_job_and_cancel_fences() {
    let sandbox = Sandbox::new("metadata-commit-fences");
    let path = sandbox.paths.root().join("fixture.wav");
    fixture(&path, &[("TIT2", "Good")]);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let id = insert(&db, &path, &attempt(&path, 1));
    db.begin_metadata_refresh(20, 2).unwrap();
    let t = db.metadata_target(0, id.get()).unwrap().unwrap();
    let newer = TextAttempt::unavailable(3, TextFailure::Failed);
    db.apply_text_batch(
        &[source_row(&path)],
        &[newer],
        None,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(
        !db.commit_metadata_refresh(&t, 20, None, &attempt(&path, 2), &AtomicBool::new(false))
            .unwrap()
    );
    let t = db.metadata_target(0, id.get()).unwrap().unwrap();
    assert!(matches!(
        db.commit_metadata_refresh(&t, 20, None, &attempt(&path, 2), &AtomicBool::new(true)),
        Err(LibraryError::ImportCancelled)
    ));
    assert!(
        !db.commit_metadata_refresh(&t, 21, None, &attempt(&path, 2), &AtomicBool::new(false))
            .unwrap()
    );
    assert!(
        !db.commit_metadata_refresh(&t, 20, None, &attempt(&path, 4), &AtomicBool::new(false))
            .unwrap()
    );
    db.begin_metadata_refresh(22, 2).unwrap();
    let t = db.metadata_target(0, id.get()).unwrap().unwrap();
    db.c()
        .execute(
            "UPDATE tracks SET modified_ns=modified_ns+1 WHERE id=?1",
            [id.get()],
        )
        .unwrap();
    assert!(
        !db.commit_metadata_refresh(&t, 22, None, &attempt(&path, 2), &AtomicBool::new(false))
            .unwrap()
    );
    assert_eq!(
        db.metadata_details(id, 0, None)
            .unwrap()
            .unwrap()
            .applied_mapping_revision,
        Some(1)
    );
    db.close().unwrap();
}
#[test]
fn metadata_storage_current_only_refusal_and_interrupted_summary() {
    let sandbox = Sandbox::new("metadata-current-only");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.c().pragma_update(None, "user_version", 5).unwrap();
    db.close().unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    assert!(matches!(
        Database::open(sandbox.paths.clone()),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(
        before,
        std::fs::read(sandbox.paths.database_path()).unwrap()
    );
    let fresh = Sandbox::new("metadata-interrupted");
    let path = fresh.paths.root().join("fixture.wav");
    fixture(&path, &[("TIT2", "Good")]);
    let db = Database::open(fresh.paths.clone()).unwrap();
    let id = insert(&db, &path, &attempt(&path, 1));
    db.begin_metadata_refresh(1, 2).unwrap();
    let t = db.metadata_target(0, id.get()).unwrap().unwrap();
    assert!(
        db.commit_metadata_refresh(&t, 1, None, &attempt(&path, 2), &AtomicBool::new(false))
            .unwrap()
    );
    db.close().unwrap();
    let db = Database::open(fresh.paths.clone()).unwrap();
    let summary = db.metadata_summary().unwrap().unwrap();
    assert_eq!(
        (summary.status, summary.processed, summary.committed),
        (4, 1, 1)
    );
    assert_eq!(
        db.metadata_details(id, 0, None)
            .unwrap()
            .unwrap()
            .applied_mapping_revision,
        Some(2)
    );
    db.close().unwrap();
}
#[test]
fn metadata_storage_details_bounded_ordered_and_continuation_revision() {
    let sandbox = Sandbox::new("metadata-details-bounds");
    let path = sandbox.paths.root().join("fixture.flac");
    let artists = (0..24)
        .map(|i| format!("Artist {i:02} {}", "x".repeat(1300)))
        .collect::<Vec<_>>();
    let mut bytes = b"fLaC\0\0\0\x22".to_vec();
    let mut stream = [0; 34];
    stream[..4].copy_from_slice(&[0, 16, 0, 16]);
    stream[10..18].copy_from_slice(&((44100u64 << 44) | (15 << 36) | 16).to_be_bytes());
    bytes.extend(stream);
    let mut comments = vec![0, 0, 0, 0];
    comments.extend((artists.len() as u32).to_le_bytes());
    for artist in &artists {
        let item = format!("ARTIST={artist}");
        comments.extend((item.len() as u32).to_le_bytes());
        comments.extend(item.as_bytes());
    }
    bytes.push(132);
    bytes.extend(&(comments.len() as u32).to_be_bytes()[1..]);
    bytes.extend(comments);
    std::fs::write(&path, bytes).unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let id = insert(&db, &path, &attempt(&path, 1));
    let p = db.metadata_details(id, 0, None).unwrap().unwrap();
    assert!(p.values.len() <= 16);
    assert!(
        p.values
            .iter()
            .map(|v| v.value.text.capacity())
            .sum::<usize>()
            < 32768
    );
    let next = p.next_after_value.unwrap();
    let p2 = db
        .metadata_details(id, next, Some(p.metadata_revision))
        .unwrap()
        .unwrap();
    assert_eq!(p2.values.first().unwrap().index, next);
    assert_eq!(p.values.len() + p2.values.len(), 24);
    db.apply_text_batch(
        &[source_row(&path)],
        &[attempt(&path, 2)],
        None,
        &AtomicBool::new(false),
    )
    .unwrap();
    let retired = db.metadata_details(id, next, Some(p.metadata_revision))
        .unwrap().unwrap();
    assert!(retired.retired);
    assert_eq!(retired.values.capacity(), 0, "Retired Details retains no value array");
    let projected: String = db
        .c()
        .query_row("SELECT artist FROM tracks", [], |r| r.get(0))
        .unwrap();
    assert!(projected.len() <= 16384);
    assert!(projected.ends_with('…'));
    db.close().unwrap();
    assert!(
        Mapping::new(
            2,
            vec![Selector::new(Family::Id3v2, "TXXX", Some("literal:artist")).unwrap()]
        )
        .is_ok()
    );
}
