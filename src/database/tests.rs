use super::*;
use crate::{page::PageBudget, query::Direction, test_support::Sandbox};
use std::{fs, sync::atomic::Ordering};

// Real SQLite rollback proof for controlled root/router delivery tests. This
// fixture never changes the application's worker or its admission protocol.
pub(crate) fn playlist_reclaim_rollback_error() -> LibraryError {
    use crate::collections::{CollectionId, CollectionName};
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let sandbox = Sandbox::new("feedback-reclaim-sql-proof");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let playlist = db
        .create_playlist(CollectionName::new("Generated survivor").unwrap())
        .unwrap();
    let CollectionId::Playlist(id) = playlist.id else {
        panic!()
    };
    let catalog = db.collection_state().unwrap().catalog_revision;
    let retired = db.playlist_open_scope(catalog, false).unwrap();
    db.playlist_click(retired, id, true).unwrap();
    db.playlist_retire(retired).unwrap();
    let protected = db.playlist_open_scope(catalog, false).unwrap();
    db.playlist_retire(protected).unwrap();
    let live = db.playlist_open_scope(catalog, false).unwrap();
    db.playlist_click(live, id, true).unwrap();
    let capture = db.playlist_open_capture(live, None).unwrap();
    let before: (u64, u64) = db
        .c()
        .query_row(
            "SELECT (SELECT count(*) FROM playlist_sets),(SELECT count(*) FROM playlist_rows)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    db.c()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Delete {
                table_name: "playlist_rows",
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    let error = db.cleanup_playlist_chunk(Some(protected)).unwrap_err();
    assert!(matches!(error, LibraryError::Sql(_)));
    assert!(db.c().is_autocommit());
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    let after: (u64, u64) = db
        .c()
        .query_row(
            "SELECT (SELECT count(*) FROM playlist_sets),(SELECT count(*) FROM playlist_rows)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(before, after);
    db.cleanup_playlist_chunk(Some(protected)).unwrap();
    let remaining: Vec<i64> = db
        .c()
        .prepare("SELECT id FROM playlist_sets ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(remaining, [protected, live, capture]);
    assert!(db.playlist_point(live, id).unwrap());
    assert_eq!(db.playlist_checked_count(live).unwrap(), 1);
    assert_eq!(db.playlist_count().unwrap(), 1);
    db.close().unwrap();
    let reopened = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(
        reopened.collection_summary(playlist.id).unwrap().stamp.id,
        playlist.id
    );
    reopened.close().unwrap();
    error
}

#[test]
fn feedback_reclaim_sql_rollback_preserves_live_protected_and_persisted_data() {
    assert!(matches!(
        playlist_reclaim_rollback_error(),
        LibraryError::Sql(_)
    ));
}

#[test]
fn feedback_reclaim_refused_rollback_remains_runtime_cleanup() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
    let sandbox = Sandbox::new("feedback-reclaim-uncertain");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let scope = db
        .playlist_open_scope(db.collection_state().unwrap().catalog_revision, false)
        .unwrap();
    db.playlist_retire(scope).unwrap();
    db.c()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Delete {
                table_name: "playlist_order",
            } => Authorization::Deny,
            AuthAction::Transaction {
                operation: TransactionOperation::Rollback,
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    assert!(matches!(
        db.cleanup_playlist_chunk(None),
        Err(LibraryError::RuntimeCleanup { .. })
    ));
    assert!(!db.c().is_autocommit());
    // End the fixture fault and explicitly close its own transaction; this is
    // test teardown, never an application recovery or a fabricated commit ACK.
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    db.c().execute_batch("ROLLBACK").unwrap();
    db.close().unwrap();
}

#[test]
fn tagless_display_uses_bounded_unicode_filename_without_mutating_tags_or_order() {
    let sandbox = Sandbox::new("filename-projection");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let original = r"D:\generated\音楽 😀.wav";
    let path: Vec<u8> = original.encode_utf16().flat_map(u16::to_le_bytes).collect();
    db.c().execute("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(?1,?1,'','','','','')", [&path]).unwrap();
    let budget = PageBudget::new();
    let page = db.page(&all(), 0, budget.reserve().unwrap(), 1).unwrap();
    assert_eq!(page.rows()[0].title(), "音楽 😀");
    let title: String = db
        .c()
        .query_row("SELECT title FROM tracks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(title, "");
    assert_eq!(page.rows()[0].artist(), "");
    assert_eq!(page.rows()[0].album(), "");
    assert!(page.string_bytes() <= crate::page::PAGE_RESERVED_BYTES);
    assert_eq!(filename_projection(&[1]), "");
    let long: Vec<u8> = format!("D:/{}.flac", "😀".repeat(300))
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let projection = filename_projection(&long);
    assert_eq!(projection.chars().count(), crate::page::MAX_TITLE_SCALARS);
    assert!(projection.ends_with('…'));
    assert!(projection.len() <= 1024);
}

pub(crate) fn seed(db: &Database, count: usize) -> rusqlite::Result<()> {
    let tx = db.c().unchecked_transaction()?;
    {
        let mut s=tx.prepare("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(?1,?1,?2,'Artist','Album',?2,lower(?2)||' artist album')")?;
        for i in 0..count {
            s.execute(params![
                format!("synthetic-{i}").as_bytes(),
                format!("曲{:08}", i / 10)
            ])?;
        }
    }
    // Fake rows also need independent registered membership so a real scan
    // cannot prune the test fixture as unreferenced application metadata.
    tx.execute("INSERT INTO sources(path_key,original_path,kind,status) VALUES(x'73656564',x'44003a005c00530079006e00740068006500740069006300',0,1) ON CONFLICT(kind,original_path) DO NOTHING",[])?;
    tx.execute("INSERT OR IGNORE INTO source_memberships(source_id,track_id,original_path,scan_generation) SELECT s.id,t.id,t.original_path,1 FROM tracks t,sources s WHERE s.path_key=x'73656564'",[])?;
    tx.execute("UPDATE library_state SET revision=revision+1", [])?;
    tx.commit()
}
fn all() -> Query {
    Query::new("", Direction::Ascending).unwrap()
}
fn anchor(key: &str, id: i64) -> Anchor {
    Anchor::new(key, TrackId::new(id).unwrap()).unwrap()
}

#[test]
fn schema_reopen_and_unknown_version_preserves_bytes() {
    let sandbox = Sandbox::new("schema");
    {
        let db = Database::open(sandbox.paths.clone()).unwrap();
        seed(&db, 3).unwrap();
        assert_eq!(db.revision().unwrap(), 1);
    }
    {
        let db = Database::open(sandbox.paths.clone()).unwrap();
        assert_eq!(db.count(&all()).unwrap(), 3);
        db.c().pragma_update(None, "user_version", 99).unwrap();
    }
    let before = fs::read(sandbox.paths.database_path()).unwrap();
    assert!(matches!(
        Database::open(sandbox.paths.clone()),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
}

#[test]
fn foreign_and_corrupt_database_are_not_replaced() {
    for foreign in [true, false] {
        let sandbox = Sandbox::new("foreign");
        if foreign {
            let c = Connection::open(sandbox.paths.database_path()).unwrap();
            super::sort_keys::register(&c).unwrap();
            c.execute_batch("CREATE TABLE private(value); INSERT INTO private VALUES(42)")
                .unwrap();
        } else {
            fs::write(sandbox.paths.database_path(), b"invalid library contents").unwrap();
        }
        let before = fs::read(sandbox.paths.database_path()).unwrap();
        assert!(Database::open(sandbox.paths.clone()).is_err());
        assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
    }
}

#[test]
fn transaction_failure_rolls_back_prior_writes_and_revision() {
    let sandbox = Sandbox::new("transaction");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 1).unwrap();
    {
        let tx = db.c().unchecked_transaction().unwrap();
        tx.execute("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(x'ff',x'ff','new','','','new','new')",[]).unwrap();
        assert!(tx.execute("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(x'fe',x'fe',?1,'','','','')",["x".repeat(65537)]).is_err());
        // Dropping an uncommitted transaction is the owner failure path.
    }
    assert_eq!(db.count(&all()).unwrap(), 1);
    assert_eq!(db.revision().unwrap(), 1);
}

#[test]
fn pending_companion_files_are_preserved_before_any_writable_open() {
    for suffix in ["-journal", "-wal", "-shm"] {
        let sandbox = Sandbox::new("recovery");
        Database::open(sandbox.paths.clone())
            .unwrap()
            .close()
            .unwrap();
        let before = fs::read(sandbox.paths.database_path()).unwrap();
        let companion = sandbox.paths.data_dir().join(format!("library.db{suffix}"));
        let bytes = b"preserved pending-recovery fixture";
        fs::write(&companion, bytes).unwrap();
        assert!(matches!(
            Database::open(sandbox.paths.clone()),
            Err(LibraryError::RecoveryRequired)
        ));
        assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
        assert_eq!(fs::read(companion).unwrap(), bytes);
    }
}

#[test]
fn projections_unicode_literal_search_duplicates_and_corrupt_text() {
    let sandbox = Sandbox::new("projection");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 300).unwrap();
    db.c()
        .execute(
            "UPDATE tracks SET title=?1,artist=?2,album=?2 WHERE id=1",
            params!["🎵".repeat(16000), "曲".repeat(5000)],
        )
        .unwrap();
    db.c()
        .execute_batch("UPDATE tracks SET title=CAST(x'fffe' AS TEXT) WHERE id=2;")
        .unwrap();
    let budget = PageBudget::new();
    let page = db.page(&all(), 0, budget.reserve().unwrap(), 7).unwrap();
    assert_eq!(page.rows().len(), 128);
    assert_eq!(page.rows()[0].title().len(), 895);
    assert!(page.rows()[0].title().ends_with('…'));
    assert_eq!(
        db.c()
            .query_row("SELECT length(title) FROM tracks WHERE id=1", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        16000
    );
    assert_eq!(page.rows()[0].artist().chars().count(), 128);
    assert_eq!(page.rows()[1].title(), "[Invalid text]");
    assert_eq!(
        page.stamp(),
        PageStamp {
            query_generation: 7,
            db_generation: 1
        }
    );
    let short = Query::new("曲", Direction::Ascending).unwrap();
    assert_eq!(db.count(&short).unwrap(), 300);
    for literal in ["%", "_", "' OR 1=1 --", "nonexistent"] {
        assert_eq!(
            db.count(&Query::new(literal, Direction::Ascending).unwrap())
                .unwrap(),
            0
        );
    }
    let case = Query::new("ARTIST", Direction::Ascending).unwrap();
    assert_eq!(db.count(&case).unwrap(), 300);
    assert!(
        db.page(&all(), u64::MAX, budget.reserve().unwrap(), 7)
            .is_err()
    );
    assert_eq!(budget.metrics().used_slots, 1);
    drop(page);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn navigation_live_membership_excludes_current_both_directions() {
    let sandbox = Sandbox::new("navigation");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 1).unwrap();
    db.c()
        .execute(
            "UPDATE tracks SET sort_key='a',search_key='match' WHERE id=1",
            [],
        )
        .unwrap();
    let captured = anchor("a", 1);
    for key in ["z", "0"] {
        db.c()
            .execute("UPDATE tracks SET sort_key=?1 WHERE id=1", [key])
            .unwrap();
        for nav in [Navigation::Next, Navigation::Previous] {
            assert!(db.neighbor(&all(), &captured, nav).unwrap().is_none());
        }
    }
    db.c().execute_batch("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(x'ff',x'ff','duplicate','','','a','match'); INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(x'fe',x'fe','duplicate','','','a','match');").unwrap();
    assert_eq!(
        db.neighbor(&all(), &captured, Navigation::Next)
            .unwrap()
            .unwrap()
            .id()
            .get(),
        2
    );
    assert_eq!(
        db.neighbor(&all(), &anchor("a", 3), Navigation::Previous)
            .unwrap()
            .unwrap()
            .id()
            .get(),
        2
    );
    let descending = Query::new("match", Direction::Descending).unwrap();
    assert_eq!(
        db.neighbor(&descending, &anchor("a", 3), Navigation::Next)
            .unwrap()
            .unwrap()
            .id()
            .get(),
        2
    );
    db.c()
        .execute_batch("UPDATE tracks SET missing=1 WHERE id<>1")
        .unwrap();
    assert!(
        db.neighbor(&all(), &captured, Navigation::Next)
            .unwrap()
            .is_none()
    );
    db.c().execute_batch("DELETE FROM tracks WHERE id=3; INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(x'fd',x'fd','','','','a','match')").unwrap();
    assert_eq!(
        db.neighbor(&all(), &captured, Navigation::Next)
            .unwrap()
            .unwrap()
            .id()
            .get(),
        4
    );
}

#[test]
fn forced_spill_per_file_cleanup_and_unavailable_temp_failure() {
    for unavailable in [false, true] {
        let sandbox = Sandbox::new("spill");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let metrics = db.vfs.as_ref().unwrap().metrics();
        let c = db.c();
        c.execute_batch("PRAGMA cache_size=8;PRAGMA temp.cache_size=8;CREATE TABLE spill_input(id INTEGER,key TEXT,payload TEXT)").unwrap();
        let tx = c.unchecked_transaction().unwrap();
        {
            let mut s = tx
                .prepare("INSERT INTO spill_input VALUES(?1,?2,?3)")
                .unwrap();
            for i in 0..4096 {
                s.execute(params![i, format!("{:08}", 4096 - i), "u".repeat(8192)])
                    .unwrap();
            }
        }
        tx.commit().unwrap();
        if unavailable {
            fs::remove_dir(sandbox.paths.sqlite_temp_dir()).unwrap();
            fs::write(
                sandbox.paths.sqlite_temp_dir(),
                b"unavailable directory fixture",
            )
            .unwrap();
        }
        let result = c.execute_batch(
            "CREATE TEMP TABLE spill_result AS SELECT * FROM spill_input ORDER BY key",
        );
        if unavailable {
            assert!(result.is_err());
        } else {
            result.unwrap();
            assert_eq!(
                c.query_row("SELECT count(*) FROM spill_result", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                4096
            );
            assert!(metrics.factory_names.load(Ordering::Relaxed) > 0);
            c.execute_batch("DROP TABLE spill_result").unwrap();
        }
        assert!(metrics.temp_attempts.load(Ordering::Relaxed) > 0);
        drop(db);
        assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
        assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
        if !unavailable {
            assert_eq!(
                fs::read_dir(sandbox.paths.sqlite_temp_dir())
                    .unwrap()
                    .count(),
                0
            );
        }
    }
}

#[test]
fn named_paths_attach_and_vacuum_cannot_escape() {
    let sandbox = Sandbox::new("paths");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let outside = sandbox.paths.root().join("outside.db");
    let text = outside.to_str().unwrap();
    assert!(
        db.c()
            .execute("ATTACH DATABASE ?1 AS other", [text])
            .is_err()
    );
    assert!(db.c().execute("VACUUM INTO ?1", [text]).is_err());
    assert!(!outside.exists());
    let vfs = db.vfs.as_ref().unwrap();
    assert!(
        Connection::open_with_flags_and_vfs(
            &outside,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
            vfs.name()
        )
        .is_err()
    );
    assert!(!outside.exists());
    assert!(vfs.metrics().denied_paths.load(Ordering::Relaxed) > 0);
}

#[test]
fn concurrent_roots_are_isolated_and_sql_cancel_releases_page() {
    let threads: Vec<_> = (0..3)
        .map(|_| {
            std::thread::spawn(|| {
                let sandbox = Sandbox::new("parallel");
                let db = Database::open(sandbox.paths.clone()).unwrap();
                seed(&db, 1000).unwrap();
                let budget = PageBudget::new();
                db.set_cancellation(|| true);
                assert!(db.page(&all(), 0, budget.reserve().unwrap(), 1).is_err());
                assert_eq!(budget.metrics().used_slots, 0);
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
}

#[test]
#[ignore = "Release-only synthetic resource diagnostic, explicitly run by dev/scripts/verify-m1a.ps1"]
fn synthetic_scale_baseline() {
    use std::{collections::VecDeque, time::Instant};
    fn distribution(mut values: Vec<f64>) -> serde_json::Value {
        values.sort_by(f64::total_cmp);
        serde_json::json!({"samples":values.len(),"median_ms":values[values.len()/2],"p95_ms":values[47],"max_ms":values[49]})
    }
    #[cfg(windows)]
    fn memory() -> serde_json::Value {
        use windows_sys::Win32::System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::GetCurrentProcess,
        };
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        counters.cb = std::mem::size_of_val(&counters) as u32;
        assert_ne!(
            unsafe {
                K32GetProcessMemoryInfo(
                    GetCurrentProcess(),
                    (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                    counters.cb,
                )
            },
            0
        );
        serde_json::json!({"private_bytes":counters.PrivateUsage,"working_set_bytes":counters.WorkingSetSize})
    }
    #[cfg(not(windows))]
    fn memory() -> serde_json::Value {
        serde_json::json!({"unavailable":"Windows collector required"})
    }
    for count in [1000, 10000, 100000] {
        let sandbox = Sandbox::new("baseline");
        let before = memory();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let started = Instant::now();
        seed(&db, count).unwrap();
        let insertion_ms = started.elapsed().as_secs_f64() * 1000.;
        db.c()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        let db_bytes = fs::metadata(sandbox.paths.database_path()).unwrap().len();
        let query = all();
        let miss = Query::new("no-match-xyz", Direction::Ascending).unwrap();
        let budget = PageBudget::new();
        let mut head = Vec::new();
        let mut deep = Vec::new();
        let mut negative = Vec::new();
        let mut original_negative = Vec::new();
        let mut neighbor = Vec::new();
        let capture = anchor(
            &format!("曲{:08}", (count - 129) / 10),
            (count - 128) as i64,
        );
        for _ in 0..50 {
            let time = Instant::now();
            drop(db.page(&query, 0, budget.reserve().unwrap(), 1).unwrap());
            head.push(time.elapsed().as_secs_f64() * 1000.);
            let time = Instant::now();
            drop(
                db.page(&query, (count - 128) as u64, budget.reserve().unwrap(), 1)
                    .unwrap(),
            );
            deep.push(time.elapsed().as_secs_f64() * 1000.);
            let time = Instant::now();
            assert_eq!(db.count(&miss).unwrap(), 0);
            negative.push(time.elapsed().as_secs_f64() * 1000.);
            let time = Instant::now();
            assert_eq!(db.c().query_row(
                "SELECT count(*) FROM tracks WHERE missing=0 AND (?1='' OR instr(search_key,?1)>0)",
                [miss.search()], |r|r.get::<_,u64>(0)
            ).unwrap(),0);
            original_negative.push(time.elapsed().as_secs_f64() * 1000.);
            let time = Instant::now();
            assert!(
                db.neighbor(&query, &capture, Navigation::Next)
                    .unwrap()
                    .is_some()
            );
            neighbor.push(time.elapsed().as_secs_f64() * 1000.);
        }
        let after_queries = memory();
        let mut retained = VecDeque::new();
        let mut checkpoints = Vec::new();
        for cycle in 0..100 {
            for request in 0..8 {
                // Evict BEFORE admission and SQL; no transient fifth page.
                if retained.len() == 4 {
                    retained.pop_front();
                }
                let offset = ((cycle * 8 + request) * 128 % count) as u64;
                retained.push_back(
                    db.page(&query, offset, budget.reserve().unwrap(), 1)
                        .unwrap(),
                );
            }
            if [0, 24, 49, 74, 99].contains(&cycle) {
                checkpoints.push(serde_json::json!({"cycle":cycle,"memory":memory()}));
            }
        }
        let high = budget.metrics();
        assert_eq!(high.used_slots, 4);
        assert!(high.high_actual_string_bytes <= 1024 * 1024);
        drop(retained);
        assert_eq!(budget.metrics().used_slots, 0);
        println!(
            "M1A_BASELINE {}",
            serde_json::json!({"tracks":count,"synthetic_insert_ms":insertion_ms,"db_bytes":db_bytes,"before":before,"after_queries":after_queries,"head":distribution(head),"deep_offset":distribution(deep),"negative_count":distribution(negative),"original_index_scan_negative_count":distribution(original_negative),"single_successor":distribution(neighbor),"retention_checkpoints":checkpoints,"high_slots":high.high_used_slots,"high_reserved_bytes":high.high_reserved_bytes,"high_string_bytes":high.high_actual_string_bytes,"high_row_capacity_bytes":high.high_row_capacity_bytes,"final_slots":budget.metrics().used_slots,"fixture":"ten duplicate keys per title; short Unicode titles, ASCII artist/album and synthetic path blobs; no scanner/parser/audio/UI"})
        );
    }
}

// Disposable test database only; no production fault knob or second connection.
pub(crate) fn r6_remove_revision_table(db: &Database) {
    db.c().execute("DROP TABLE library_state", []).unwrap();
}

pub(crate) fn r1_seed_playable_source(db: &Database) {
    use crate::metadata::technical as t;
    let path = r"D:\Synthetic\fixture.wav"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let key: Vec<u8> = db.c().query_row("SELECT path_key FROM tracks WHERE id=1", [], |r| r.get(0)).unwrap();
    let facts = t::Facts {
        format_revision: t::FORMAT_REVISION,
        object_key: key,
        file_bytes: 44,
        modified_ns: 0,
        stream: t::Stream {
            backend: t::Backend::Symphonia,
            container: t::Container::Wave,
            codec: t::Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: 48000,
            channel_mask: 3,
            native: t::Native::Integer { signed: true, container_bits: 16, valid_bits: 16 },
            total_kind: t::TotalKind::Declared,
            total_frames: Some(0),
            trim: t::Trim::None,
            timebase_num: 1,
            timebase_den: 48000,
            capability_revision: 1,
            spec_revision: 1,
        },
    };
    // These are generated descriptor bytes, not a backend/decode qualification.
    // The current source gate requires the canonical fact and fingerprint in
    // addition to the row scalars; never weaken it for a legacy fixture.
    let tx = db.c().unchecked_transaction().unwrap();
    tx.execute("UPDATE tracks SET original_path=?1,file_bytes=44,modified_ns=0,sample_rate=48000,channels=2,duration_frames=0 WHERE id=1",[path]).unwrap();
    super::technical::replace(&tx, 1, &facts).unwrap();
    tx.commit().unwrap();
}

/// Prepare a saved, fully populated registry before query-specific observation.
/// A fresh registry legitimately authorizes asynchronous group SQL; it must not
/// be mistaken for the query held by a generic progress callback or for a scan
/// mutation after a panic. Exercise the real population path, not a forged flag.
pub(crate) fn r1_settle_registry_fixture(db: &Database) {
    db.install_field_registry(&crate::settings::Settings::default()).unwrap();
    let mut steps = 0;
    while db.group_population_pending().unwrap() {
        assert!(steps < 64, "generated registry population exceeded fixture bound");
        db.group_population_step(&std::sync::atomic::AtomicBool::new(false)).unwrap();
        steps += 1;
    }
    db.validate_group_population().unwrap();
}

#[test]
fn worker_fixture_followup_playable_source_preserves_strict_technical_gate() {
    let sandbox = Sandbox::new("playable-fixture-facts");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 1).unwrap();
    r1_seed_playable_source(&db);
    let id = TrackId::new(1).unwrap();
    let source = db.source(id).unwrap().unwrap();
    assert_eq!(source.path_key, source.technical.object_key);
    assert_eq!(source.sample_rate, 48000);
    assert_eq!(source.channels, 2);
    assert_eq!(source.duration_frames, Some(0));
    db.c().execute("DELETE FROM track_technical WHERE track_id=1", []).unwrap();
    assert!(matches!(db.source(id), Err(LibraryError::InvalidSource)));
    db.close().unwrap();
}

#[test]
fn worker_fixture_followup_settled_registry_remains_complete_across_reopen() {
    let sandbox = Sandbox::new("settled-registry-fixture");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 10).unwrap();
    db.seed_group_metadata_fixture();
    // ConfiguredEmpty fields still capture finite source observation scalars.
    db.c().execute("UPDATE tracks SET file_bytes=0,modified_ns=0", []).unwrap();
    db.install_field_registry(&crate::settings::Settings::default()).unwrap();
    assert!(db.group_population_pending().unwrap());
    r1_settle_registry_fixture(&db);
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.install_field_registry(&crate::settings::Settings::default()).unwrap();
    assert!(!db.group_population_pending().unwrap());
    db.close().unwrap();
}
