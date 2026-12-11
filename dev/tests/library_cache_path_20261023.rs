//! Synthetic SQL-only cache controls; no media, decoder, endpoint or migration.
use super::*;
use crate::{
    database::import::ImportRow,
    metadata::technical::{self as tech, Facts},
    test_support::Sandbox,
};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

fn path(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn fixture(db: &Database) -> (TrackId, ImportRow, Facts) {
    let row = ImportRow {
        path_key: b"cache-path-synthetic-object".to_vec(),
        original_path: path(r"D:\Synthetic\cache.wav"),
        title: "Cache fixture".into(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: "cache fixture".into(),
        search_key: "cache fixture".into(),
        duration_frames: Some(1),
        sample_rate: Some(44100),
        channels: Some(2),
        file_bytes: Some(48),
        modified_ns: Some(7),
    };
    db.apply_batch(std::slice::from_ref(&row), None, &AtomicBool::new(false))
        .unwrap();
    let id = TrackId::new(
        db.c()
            .query_row(
                "SELECT id FROM tracks WHERE path_key=?1",
                [&row.path_key],
                |r| r.get(0),
            )
            .unwrap(),
    )
    .unwrap();
    let facts = Facts {
        format_revision: tech::FORMAT_REVISION,
        object_key: row.path_key.clone(),
        file_bytes: 48,
        modified_ns: 7,
        stream: tech::Stream {
            backend: tech::Backend::Symphonia,
            container: tech::Container::Wave,
            codec: tech::Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: 44100,
            channel_mask: 3,
            native: tech::Native::Integer {
                signed: true,
                container_bits: 16,
                valid_bits: 16,
            },
            total_kind: tech::TotalKind::Declared,
            total_frames: Some(1),
            trim: tech::Trim::None,
            timebase_num: 1,
            timebase_den: 44100,
            capability_revision: 5,
            spec_revision: 1,
        },
    };
    db.runtime_transaction(|tx| replace(tx, id.get(), &facts))
        .unwrap();
    (id, row, facts)
}

#[test]
fn unchanged_cache_reuses_prepared_queries_across_aliases_without_revision_changes() {
    let sandbox = Sandbox::new("library-cache-path-reuse");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let (_, row, _) = fixture(&db);
    let revision = db.revision().unwrap();
    let prepares = Arc::new(AtomicUsize::new(0));
    let observed = prepares.clone();
    db.c().authorizer(Some(move |context: AuthContext<'_>| {
        if matches!(context.action, AuthAction::Select) {
            observed.fetch_add(1, Ordering::Relaxed);
        }
        Authorization::Allow
    }));
    assert!(
        db.unchanged(&row.path_key, 48, 7, &row.original_path)
            .unwrap()
    );
    let warmed = prepares.load(Ordering::Relaxed);
    assert!(
        warmed > 0,
        "The authorization observer must see initial preparation"
    );
    for alias in [r"D:\Aliases\曲.wav", r"D:\Another\cache.wav"] {
        assert!(db.unchanged(&row.path_key, 48, 7, &path(alias)).unwrap());
    }
    assert_eq!(
        prepares.load(Ordering::Relaxed),
        warmed,
        "Serial unchanged hits must reuse the warmed queries"
    );
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert_eq!(db.revision().unwrap(), revision);
    let stored: Vec<u8> = db
        .c()
        .query_row("SELECT original_path FROM tracks", [], |r| r.get(0))
        .unwrap();
    assert_eq!(stored, row.original_path);
    db.close().unwrap();
}

#[test]
fn borrowed_cache_checks_live_projection_and_releases_rows_after_corruption() {
    let sandbox = Sandbox::new("library-cache-path-coherence");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let (id, row, facts) = fixture(&db);
    assert_eq!(db.technical_facts(id).unwrap(), Some(facts.clone()));
    let revision = db.revision().unwrap();
    for update in ["sample_rate=48000", "channels=1", "duration_frames=0"] {
        db.c()
            .execute(
                &format!("UPDATE tracks SET {update} WHERE id=?1"),
                [id.get()],
            )
            .unwrap();
        assert!(
            !db.unchanged(&row.path_key, 48, 7, &row.original_path)
                .unwrap()
        );
        db.c()
            .execute(
                "UPDATE tracks SET sample_rate=44100,channels=2,duration_frames=1 WHERE id=?1",
                [id.get()],
            )
            .unwrap();
    }
    assert!(
        !db.unchanged(&row.path_key, 49, 7, &row.original_path)
            .unwrap()
    );
    assert!(
        !db.unchanged(&row.path_key, 48, 8, &row.original_path)
            .unwrap()
    );
    for update in ["payload=x'01'", "stream_fingerprint=x'01'"] {
        db.c()
            .execute(
                &format!("UPDATE track_technical SET {update} WHERE track_id=?1"),
                [id.get()],
            )
            .unwrap();
        assert!(matches!(
            db.technical_facts(id),
            Err(LibraryError::InvalidSchema)
        ));
        assert!(matches!(
            db.unchanged(&row.path_key, 48, 7, &row.original_path),
            Err(LibraryError::InvalidSchema)
        ));
        db.runtime_transaction(|tx| replace(tx, id.get(), &facts))
            .unwrap();
        assert_eq!(db.technical_facts(id).unwrap(), Some(facts.clone()));
    }
    assert_eq!(db.revision().unwrap(), revision);
    db.c()
        .execute("DELETE FROM track_technical WHERE track_id=?1", [id.get()])
        .unwrap();
    assert!(db.technical_facts(id).unwrap().is_none());
    assert!(
        !db.unchanged(&row.path_key, 48, 7, &row.original_path)
            .unwrap()
    );
    db.close().unwrap();
}

#[test]
fn borrowed_blob_reader_preserves_runtime_payload_and_fingerprint_limits() {
    let sandbox = Sandbox::new("library-cache-path-limits");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let (id, _, facts) = fixture(&db);
    // Test-only fault injection after normal protected startup. Restore each
    // row and re-enable CHECK constraints before closing the disposable DB.
    db.c()
        .pragma_update(None, "ignore_check_constraints", true)
        .unwrap();
    for update in [
        "payload=zeroblob(4097)",
        "stream_fingerprint=zeroblob(2049)",
    ] {
        db.c()
            .execute(
                &format!("UPDATE track_technical SET {update} WHERE track_id=?1"),
                [id.get()],
            )
            .unwrap();
        assert!(matches!(
            db.technical_facts(id),
            Err(LibraryError::Sql(rusqlite::Error::InvalidQuery))
        ));
        db.runtime_transaction(|tx| replace(tx, id.get(), &facts))
            .unwrap();
        assert_eq!(db.technical_facts(id).unwrap(), Some(facts.clone()));
    }
    db.c()
        .pragma_update(None, "ignore_check_constraints", false)
        .unwrap();
    db.close().unwrap();
}
