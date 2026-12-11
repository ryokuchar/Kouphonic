//! Generated playlist catalogs only; no media, UI or device access.
use super::*;
use crate::test_support::Sandbox;

fn fixture(label: &str) -> (Sandbox, Database, Vec<PlaylistId>) {
    let sandbox = Sandbox::new(label);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let mut ids = Vec::new();
    for i in 0..270 {
        if i % 90 == 0 {
            db.create_user_queue(CollectionName::new("Independent queue").unwrap()).unwrap();
        }
        let stamp = db.create_playlist(CollectionName::new(&format!("播放列表 {i:03}")).unwrap()).unwrap();
        let CollectionId::Playlist(id) = stamp.id else { panic!() };
        ids.push(id);
    }
    (sandbox, db, ids)
}

fn scope(db: &Database) -> i64 {
    db.playlist_open_scope(db.collection_state().unwrap().catalog_revision, false).unwrap()
}

fn all(db: &Database, scope: i64, checked: bool) {
    let (mut after, mut visited, mut applied) = (0, 0, 0);
    loop {
        let (next, inspected, changed, _) = db.playlist_all_step(scope, after, checked).unwrap();
        assert!(inspected <= 128);
        visited += inspected;
        applied += changed;
        after = next;
        if inspected < 128 { break; }
    }
    assert_eq!((visited, applied), (273, 270));
}

fn capture_ids(db: &Database, scope: i64, capture: i64) -> Vec<i64> {
    loop {
        let (inspected, complete, _) = db.playlist_build_capture(scope, capture).unwrap();
        assert!(inspected <= 128);
        if complete { break; }
    }
    let mut stmt = db.c().prepare("SELECT playlist_id FROM playlist_rows WHERE set_id=?1 ORDER BY ordinal").unwrap();
    stmt.query_map([capture], |r| r.get(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap()
}

#[test]
fn unchanged_values_do_not_create_or_update_durable_checkbox_rows() {
    let (_sandbox, db, ids) = fixture("playlist-persistence-sparse-clear");
    let scope = scope(&db);
    db.c().execute_batch("CREATE TEMP TRIGGER forbid_checkbox_insert BEFORE INSERT ON playlist_rows BEGIN SELECT RAISE(ABORT,'unexpected checkbox insert'); END; CREATE TEMP TRIGGER forbid_checkbox_update BEFORE UPDATE ON playlist_rows BEGIN SELECT RAISE(ABORT,'unexpected checkbox update'); END").unwrap();
    db.playlist_click(scope, ids[269], false).unwrap();
    all(&db, scope, false);
    assert_eq!(db.playlist_checked_count(scope).unwrap(), 0);
    db.c().execute_batch("DROP TRIGGER forbid_checkbox_insert; DROP TRIGGER forbid_checkbox_update").unwrap();
    db.playlist_click(scope, ids[135], true).unwrap();
    let before = db.c().total_changes();
    db.playlist_click(scope, ids[135], true).unwrap();
    assert_eq!(db.c().total_changes(), before);
    let rows: u64 = db.c().query_row("SELECT row_count FROM playlist_sets WHERE id=?1", [scope], |r| r.get(0)).unwrap();
    assert_eq!(rows, 1);
    db.validate_playlist_scratch().unwrap();
    db.close().unwrap();
}

#[test]
fn sparse_clear_preserves_captured_values_and_reopens_with_bounded_cleanup() {
    let (sandbox, db, ids) = fixture("playlist-persistence-capture-reopen");
    let scope = scope(&db);
    let chosen = [ids[0], ids[135], ids[269]];
    for id in chosen { db.playlist_click(scope, id, true).unwrap(); }
    let capture = db.playlist_open_capture(scope, None).unwrap();
    for id in chosen { db.playlist_click(scope, id, true).unwrap(); }
    all(&db, scope, false);
    // Repeated clears must not replace the true frozen observation.
    all(&db, scope, false);
    assert_eq!(capture_ids(&db, scope, capture), chosen.map(PlaylistId::get));
    assert_eq!(db.playlist_checked_count(scope).unwrap(), 0);
    db.validate_playlist_scratch().unwrap();
    db.close().unwrap();

    let db = Database::open(sandbox.paths.clone()).unwrap();
    let mut after = None;
    let mut reloaded = Vec::new();
    loop {
        let page = db.playlist_catalog(after).unwrap();
        assert!(page.rows.len() <= 128);
        for row in page.rows {
            assert_eq!(row.name.as_str(), format!("播放列表 {:03}", reloaded.len()));
            assert_eq!(row.count, Some(0));
            let CollectionId::Playlist(id) = row.stamp.id else { panic!() };
            reloaded.push(id);
        }
        after = page.next_after;
        if after.is_none() { break; }
    }
    assert_eq!(reloaded, ids);
    assert_eq!(db.queue_catalog().unwrap().len(), 3);
    db.abandon_playlist_scratch().unwrap();
    let (removed, pending) = db.cleanup_playlist_chunk(None).unwrap();
    assert_eq!((removed, pending), (3, true));
    assert_eq!(db.cleanup_playlist_chunk(None).unwrap(), (3, false));
    db.validate_playlist_scratch().unwrap();
    db.close().unwrap();
}

#[test]
fn capture_started_empty_stays_empty_after_noops_and_later_selection() {
    let (_sandbox, db, ids) = fixture("playlist-persistence-empty-capture");
    let scope = scope(&db);
    let capture = db.playlist_open_capture(scope, None).unwrap();
    all(&db, scope, false);
    db.playlist_click(scope, ids[135], false).unwrap();
    all(&db, scope, true);
    // A no-op true must retain the false value frozen by the previous edit.
    all(&db, scope, true);
    assert!(capture_ids(&db, scope, capture).is_empty());
    assert_eq!(db.playlist_checked_count(scope).unwrap(), 270);
    db.validate_playlist_scratch().unwrap();
    db.close().unwrap();
}
