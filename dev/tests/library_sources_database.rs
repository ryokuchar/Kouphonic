use super::*;
use crate::{
    database::import::{ImportRow, RootScan},
    query::{Anchor, Direction, Navigation, Query},
    test_support::Sandbox,
    worker::*,
};
use std::sync::atomic::AtomicBool;
#[test]
fn settings_library_integration_source_catalog_bidirectional_windows_and_stale_removal_authority() {
    use crate::source_viewport::*;
    let sb = Sandbox::new("source-window-integration");
    let db = Database::open(sb.paths.clone()).unwrap();
    for i in 0..97 {
        begin(&db, SourceKind::Folder, &format!("D:\\Generated\\{i:03}"));
    }
    let catalog = db.source_catalog().unwrap();
    assert_eq!(catalog.count, 97);
    let mut viewport = SourceViewport::new(catalog);
    for rank in [0, 96, 48, 1, 95, 32, 0] {
        let range = viewport.demand(rank, 12);
        let mut turns = 0;
        while range.clone().any(|r| !viewport.loaded(r)) {
            let request = viewport.next_request().unwrap();
            let window = db.source_window(request.clone()).unwrap();
            assert!(viewport.complete(request, window.first, window.rows));
            turns += 1;
            assert!(turns < 12);
        }
        assert!(viewport.reserved_bytes() <= 2 * PAGE_RESERVATION);
    }
    let page = viewport.pages().next().unwrap();
    let action = Action {
        id: page.rows[0].id,
        catalog,
        request: page.request.serial,
    };
    assert!(viewport.accepts(action));
    db.c().execute("UPDATE sources SET status=1", []).unwrap();
    assert_eq!(db.source_catalog().unwrap(), catalog);
    db.remove_source(SourceId::new(action.id).unwrap(), None)
        .unwrap();
    let changed = db.source_catalog().unwrap();
    assert_ne!(changed.membership, catalog.membership);
    assert_eq!(changed.count, 96);
    viewport.replace_catalog(changed);
    assert!(!viewport.accepts(action));
    db.close().unwrap();
}
fn path(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}
fn row(key: &[u8], p: &str) -> ImportRow {
    ImportRow {
        path_key: key.to_vec(),
        original_path: path(p),
        title: "Title".into(),
        artist: "Artist".into(),
        album: "Album".into(),
        date: "2026".into(),
        sort_key: "title".into(),
        search_key: "title artist album".into(),
        duration_frames: Some(10),
        sample_rate: Some(48000),
        channels: Some(2),
        file_bytes: Some(100),
        modified_ns: Some(7),
    }
}
fn begin(db: &Database, kind: SourceKind, p: &str) -> RootScan {
    db.begin_source(kind, p.as_bytes(), &path(p)).unwrap()
}
fn attach_row(db: &Database, scan: RootScan, key: &[u8], p: &str) {
    db.apply_batch(&[row(key, p)], Some(scan), &AtomicBool::new(false))
        .unwrap();
}
// Explicit synthetic facts for tests that assert source/cache admission. Keep
// attach_row projection-only so the hardlink missing-facts regression remains real.
fn seed_technical_facts(db: &Database, key: &[u8], p: &str) {
    use crate::metadata::technical::{
        Backend, Codec, Container, FORMAT_REVISION, Facts, Native, Stream, TotalKind, Trim,
    };
    let projection = row(key, p);
    let facts = Facts {
        format_revision: FORMAT_REVISION,
        object_key: key.to_vec(),
        file_bytes: 100,
        modified_ns: 7,
        stream: Stream {
            backend: Backend::Symphonia,
            container: Container::Wave,
            codec: Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: 48_000,
            channel_mask: 3,
            native: Native::Integer {
                signed: true,
                container_bits: 16,
                valid_bits: 16,
            },
            total_kind: TotalKind::Declared,
            total_frames: Some(10),
            trim: Trim::None,
            timebase_num: 1,
            timebase_den: 48_000,
            capability_revision: 5,
            spec_revision: 1,
        },
    };
    crate::database::technical::validate_row(&facts, &projection).unwrap();
    let id = track(db, key);
    db.runtime_transaction(|tx| crate::database::technical::replace(tx, id.get(), &facts))
        .unwrap();
}
fn finish(db: &Database, scan: RootScan) {
    db.complete_root(scan).unwrap();
    db.finalize_source(scan, &AtomicBool::new(false)).unwrap();
}
fn track(db: &Database, key: &[u8]) -> TrackId {
    TrackId::new(
        db.c()
            .query_row("SELECT id FROM tracks WHERE path_key=?1", [key], |r| {
                r.get(0)
            })
            .unwrap(),
    )
    .unwrap()
}
fn count(db: &Database) -> u64 {
    db.count(&Query::new("", Direction::Ascending).unwrap())
        .unwrap()
}
fn remove(db: &Database, scan: RootScan, watch: Option<TrackId>) -> SourceRemoval {
    db.remove_source(SourceId::new(scan.id).unwrap(), watch)
        .unwrap()
}

#[test]
fn nested_and_explicit_sources_are_independent_union_memberships() {
    let sb = Sandbox::new("sources-union");
    let db = Database::open(sb.paths.clone()).unwrap();
    let a = begin(&db, SourceKind::Folder, r"D:\fixtures");
    attach_row(&db, a, b"object", r"D:\fixtures\child\a.wav");
    finish(&db, a);
    let id = track(&db, b"object");
    let b = begin(&db, SourceKind::Folder, r"D:\fixtures\child");
    attach_row(&db, b, b"object", r"D:\fixtures\child\a.wav");
    finish(&db, b);
    let c = begin(&db, SourceKind::File, r"D:\fixtures\child\a.wav");
    attach_row(&db, c, b"object", r"D:\fixtures\child\a.wav");
    finish(&db, c);
    for source in [a, b] {
        let impact = remove(&db, source, Some(id));
        assert_eq!(impact.deleted_tracks, 0);
        assert!(impact.watched_track_available);
        assert_eq!(track(&db, b"object"), id);
    }
    let impact = remove(&db, c, Some(id));
    assert_eq!(impact.deleted_tracks, 1);
    assert!(!impact.watched_track_available);
    assert_eq!(count(&db), 0);
    assert!(db.source(id).unwrap().is_none());
    let anchor = Anchor::new("title", id).unwrap();
    assert!(
        db.neighbor(
            &Query::new("", Direction::Ascending).unwrap(),
            &anchor,
            Navigation::Next
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM track_dates", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let readd = begin(&db, SourceKind::File, r"D:\fixtures\child\a.wav");
    attach_row(&db, readd, b"object", r"D:\fixtures\child\a.wav");
    assert_ne!(track(&db, b"object"), id);
    assert!(readd.id > c.id);
}
#[test]
fn duplicate_registration_reimports_with_stable_source_and_track_ids() {
    let sb = Sandbox::new("sources-repeat");
    let db = Database::open(sb.paths.clone()).unwrap();
    let a = begin(&db, SourceKind::Folder, r"D:\fixtures");
    attach_row(&db, a, b"object", r"D:\fixtures\a.wav");
    finish(&db, a);
    let id = track(&db, b"object");
    seed_technical_facts(&db, b"object", r"D:\fixtures\a.wav");
    let b = begin(&db, SourceKind::Folder, r"D:\fixtures");
    assert_eq!(a.id, b.id);
    assert!(b.generation > a.generation);
    let input = row(b"object", r"D:\fixtures\a.wav");
    assert!(
        db.unchanged(&input.path_key, 100, 7, &input.original_path)
            .unwrap()
    );
    db.touch_seen_paths(
        &[(input.path_key, input.original_path)],
        Some(b),
        &AtomicBool::new(false),
    )
    .unwrap();
    finish(&db, b);
    assert_eq!(id, track(&db, b"object"));
    assert_eq!(db.list_sources(0).unwrap().sources.len(), 1);
}
#[test]
fn seen_hit_adds_membership_without_parsing_metadata() {
    let sb = Sandbox::new("sources-seen");
    let db = Database::open(sb.paths.clone()).unwrap();
    let a = begin(&db, SourceKind::Folder, r"D:\fixtures");
    attach_row(&db, a, b"object", r"D:\fixtures\a.wav");
    finish(&db, a);
    let id = track(&db, b"object");
    let b = begin(&db, SourceKind::File, r"D:\fixtures\a.wav");
    db.touch_seen_paths(
        &[(b"object".to_vec(), path(r"D:\fixtures\a.wav"))],
        Some(b),
        &AtomicBool::new(false),
    )
    .unwrap();
    finish(&db, b);
    assert!(remove(&db, a, Some(id)).watched_track_available);
    assert_eq!(count(&db), 1);
}
#[test]
fn hardlink_alias_membership_retains_its_own_path_after_other_source_removal() {
    use crate::metadata::technical::{
        Backend, Codec, Container, FORMAT_REVISION, Facts, Native, Stream, TotalKind, Trim,
    };

    let sb = Sandbox::new("sources-alias");
    let db = Database::open(sb.paths.clone()).unwrap();
    let a = begin(&db, SourceKind::Folder, r"D:\one");
    attach_row(&db, a, b"same-file-id", r"D:\one\original.wav");
    finish(&db, a);
    let id = track(&db, b"same-file-id");
    // apply_batch seeds SQL projections only. Source admission also requires
    // current cached Facts; this fixture does not qualify filesystem/codec I/O.
    assert!(db.technical_facts(id).unwrap().is_none());
    assert!(matches!(db.source(id), Err(LibraryError::InvalidSource)));
    let facts = Facts {
        format_revision: FORMAT_REVISION,
        object_key: b"same-file-id".to_vec(),
        file_bytes: 100,
        modified_ns: 7,
        stream: Stream {
            backend: Backend::Symphonia,
            container: Container::Wave,
            codec: Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: 48_000,
            channel_mask: 3,
            native: Native::Integer {
                signed: true,
                container_bits: 16,
                valid_bits: 16,
            },
            total_kind: TotalKind::Declared,
            total_frames: Some(10),
            trim: Trim::None,
            timebase_num: 1,
            timebase_den: 48_000,
            capability_revision: 5,
            spec_revision: 1,
        },
    };
    crate::database::technical::validate_row(&facts, &row(b"same-file-id", r"D:\one\original.wav"))
        .unwrap();
    db.runtime_transaction(|tx| crate::database::technical::replace(tx, id.get(), &facts))
        .unwrap();
    assert_eq!(db.technical_facts(id).unwrap(), Some(facts));
    assert!(db.source(id).unwrap().is_some());
    let b = begin(&db, SourceKind::Folder, r"D:\two");
    attach_row(&db, b, b"same-file-id", r"D:\two\link.wav");
    finish(&db, b);
    remove(&db, b, Some(id));
    assert_eq!(
        db.source(id).unwrap().unwrap().path.to_string_lossy(),
        r"D:\one\original.wav"
    );
}
#[test]
fn reconciliation_changes_only_scanned_source_and_deletes_unreferenced_metadata() {
    let sb = Sandbox::new("sources-reconcile");
    let db = Database::open(sb.paths.clone()).unwrap();
    let a = begin(&db, SourceKind::Folder, r"D:\one");
    for key in [b"same".as_slice(), b"gone"] {
        attach_row(&db, a, key, r"D:\one\a.wav");
    }
    finish(&db, a);
    let b = begin(&db, SourceKind::Folder, r"D:\two");
    attach_row(&db, b, b"same", r"D:\two\b.wav");
    finish(&db, b);
    let id = track(&db, b"same");
    seed_technical_facts(&db, b"same", r"D:\two\b.wav");
    let next = begin(&db, SourceKind::Folder, r"D:\one");
    db.complete_root(next).unwrap();
    let ids: Vec<_> = db
        .missing_candidates(next)
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    db.mark_missing_ids(next, &ids, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(count(&db), 2);
    db.finalize_source(next, &AtomicBool::new(false)).unwrap();
    assert_eq!(count(&db), 1);
    assert_eq!(track(&db, b"same"), id);
    assert_eq!(
        db.source(id).unwrap().unwrap().path.to_string_lossy(),
        r"D:\two\b.wav"
    );
}
#[test]
fn cancelled_or_failed_scan_preserves_prior_membership_even_after_staged_absence() {
    let sb = Sandbox::new("sources-cancel");
    let db = Database::open(sb.paths.clone()).unwrap();
    let a = begin(&db, SourceKind::Folder, r"D:\one");
    attach_row(&db, a, b"object", r"D:\one\a.wav");
    finish(&db, a);
    seed_technical_facts(&db, b"object", r"D:\one\a.wav");
    for status in [3, 4] {
        let next = begin(&db, SourceKind::Folder, r"D:\one");
        db.complete_root(next).unwrap();
        let id = track(&db, b"object");
        db.mark_missing_ids(next, &[id.get()], &AtomicBool::new(false))
            .unwrap();
        assert!(matches!(
            db.finalize_source(next, &AtomicBool::new(true)),
            Err(LibraryError::ImportCancelled)
        ));
        db.finish_source_status(next, status).unwrap();
        assert_eq!(count(&db), 1);
        assert!(db.source(id).unwrap().is_some());
    }
    db.close().unwrap();
    let db = Database::open(sb.paths.clone()).unwrap();
    assert_eq!(count(&db), 1);
    let next = begin(&db, SourceKind::Folder, r"D:\one");
    db.touch_seen_paths(
        &[(b"object".to_vec(), path(r"D:\one\a.wav"))],
        Some(next),
        &AtomicBool::new(false),
    )
    .unwrap();
    finish(&db, next);
    assert_eq!(count(&db), 1);
}
#[test]
fn superseded_scan_tokens_cannot_complete_or_attach() {
    let sb = Sandbox::new("sources-stale-token");
    let db = Database::open(sb.paths.clone()).unwrap();
    let old = begin(&db, SourceKind::Folder, r"D:\one");
    let new = begin(&db, SourceKind::Folder, r"D:\one");
    assert!(db.complete_root(old).is_err());
    assert!(
        db.apply_batch(
            &[row(b"object", r"D:\one\a.wav")],
            Some(old),
            &AtomicBool::new(false)
        )
        .is_err()
    );
    finish(&db, new);
}
#[test]
fn empty_offline_registration_persists_and_removes_without_filesystem_access() {
    let sb = Sandbox::new("sources-offline");
    let db = Database::open(sb.paths.clone()).unwrap();
    let offline = begin(&db, SourceKind::Folder, r"Z:\nonexistent\music");
    db.finish_source_status(offline, 5).unwrap();
    db.close().unwrap();
    let db = Database::open(sb.paths.clone()).unwrap();
    let page = db.list_sources(0).unwrap();
    assert_eq!(page.sources[0].status, SourceStatus::Offline);
    assert_eq!(page.sources[0].track_count, 0);
    assert!(remove(&db, offline, None).existed);
    assert!(!remove(&db, offline, None).existed);
}
#[test]
fn source_paging_and_unicode_projection_are_bounded_and_ids_survive_removal() {
    let sb = Sandbox::new("sources-pages");
    let db = Database::open(sb.paths.clone()).unwrap();
    for n in 0..70 {
        begin(
            &db,
            SourceKind::Folder,
            &format!("Z:\\{}-{n}", "曲😀".repeat(400)),
        );
    }
    let first = db.list_sources(0).unwrap();
    assert_eq!(first.sources.len(), MAX_SOURCE_ROWS);
    assert!(
        first
            .sources
            .iter()
            .all(|s| s.path_truncated && s.path.chars().count() == MAX_SOURCE_PATH_SCALARS + 1)
    );
    let cursor = first.next_after_id.unwrap();
    let second = db.list_sources(cursor).unwrap();
    assert_eq!(second.sources.len(), 32);
    assert!(second.sources[0].id.get() > cursor);
    let third = db.list_sources(second.next_after_id.unwrap()).unwrap();
    assert_eq!(third.sources.len(), 6);
    assert!(third.next_after_id.is_none());
}
#[test]
fn current_schema_reopens_exactly_and_old_or_future_headers_are_refused_without_mutation() {
    for version in [1, 2, 3, 4, 5, 7, 99] {
        let sb = Sandbox::new("sources-old-schema");
        let db = Database::open(sb.paths.clone()).unwrap();
        assert_eq!(
            db.c()
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            super::super::SCHEMA_VERSION
        );
        db.c().pragma_update(None, "user_version", version).unwrap();
        db.close().unwrap();
        let before = std::fs::read(sb.paths.database_path()).unwrap();
        assert!(matches!(
            Database::open(sb.paths.clone()),
            Err(LibraryError::InvalidSchema)
        ));
        assert_eq!(before, std::fs::read(sb.paths.database_path()).unwrap());
    }
}
#[test]
fn matching_current_version_with_altered_membership_contract_is_refused_unchanged() {
    let sb = Sandbox::new("sources-schema-layout");
    let db = Database::open(sb.paths.clone()).unwrap();
    db.c().execute_batch("DROP INDEX memberships_scan").unwrap();
    db.close().unwrap();
    let before = std::fs::read(sb.paths.database_path()).unwrap();
    assert!(matches!(
        Database::open(sb.paths.clone()),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(before, std::fs::read(sb.paths.database_path()).unwrap());
}

#[test]
fn offline_registration_never_invents_or_erases_observed_object_identity() {
    let sb = Sandbox::new("sources-offline-identity");
    let db = Database::open(sb.paths.clone()).unwrap();
    let p = path(r"Z:\offline");
    let first = db.begin_source(SourceKind::Folder, &[], &p).unwrap();
    db.finish_source_status(first, 5).unwrap();
    let key: Option<Vec<u8>> = db
        .c()
        .query_row(
            "SELECT path_key FROM sources WHERE id=?1",
            [first.id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(key.is_none());
    let observed = db
        .begin_source(SourceKind::Folder, b"observed-object", &p)
        .unwrap();
    assert_eq!(observed.id, first.id);
    let offline = db.begin_source(SourceKind::Folder, &[], &p).unwrap();
    assert_eq!(offline.id, first.id);
    let key: Vec<u8> = db
        .c()
        .query_row(
            "SELECT path_key FROM sources WHERE id=?1",
            [first.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(key, b"observed-object");
}

#[test]
fn successful_explicit_file_replacement_retires_only_its_previous_object() {
    let sb = Sandbox::new("sources-file-replacement");
    let db = Database::open(sb.paths.clone()).unwrap();
    let file = begin(&db, SourceKind::File, r"D:\one\a.wav");
    attach_row(&db, file, b"old-object", r"D:\one\a.wav");
    finish(&db, file);
    let old = track(&db, b"old-object");
    let next = begin(&db, SourceKind::File, r"D:\one\a.wav");
    assert_eq!(next.id, file.id);
    attach_row(&db, next, b"replacement-object", r"D:\one\a.wav");
    finish(&db, next);
    assert_eq!(count(&db), 1);
    assert!(db.source(old).unwrap().is_none());
    assert_ne!(old, track(&db, b"replacement-object"));
}
