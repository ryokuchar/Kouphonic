// GPL-3.0-only. Focused SQL-work controls included only in a frozen source copy.
use super::*;
use crate::{
    metadata::text,
    test_support::Sandbox,
    worker::{SourceId, SourceKind},
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

fn baseline() -> bool {
    std::env::var_os("KOUPHONIC_SQL_WORK_BASELINE").is_some()
}

// Small fixture only: compare every persisted cell, not just visible projections.
fn db_state(db: &Database) -> Vec<Vec<String>> {
    [
        "sources",
        "source_memberships",
        "tracks",
        "track_dates",
        "track_metadata",
        "selected_values",
        "track_technical",
        "library_state",
        "metadata_job",
    ]
    .into_iter()
    .map(|table| {
        let mut statement = db
            .c()
            .prepare(&format!("SELECT * FROM {table} ORDER BY 1,2"))
            .unwrap();
        let columns = statement.column_count();
        statement
            .query_map([], |r| {
                Ok((0..columns)
                    .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    })
    .collect()
}

fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = id.to_vec();
    v.extend((payload.len() as u32).to_le_bytes());
    v.extend(payload);
    if payload.len() % 2 != 0 {
        v.push(0);
    }
    v
}
fn wav(tags: &[u8]) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    body.extend(chunk(
        b"fmt ",
        &[1, 0, 1, 0, 0x44, 0xac, 0, 0, 0x88, 0x58, 1, 0, 2, 0, 16, 0],
    ));
    body.extend(tags);
    body.extend(chunk(b"data", &[0; 32]));
    chunk(b"RIFF", &body)
}
#[test]
fn sql_work_measure_empty_source() {
    let mut observed = Vec::new();
    for count in [32u64, 8192] {
        let s = Sandbox::new("discovery-prune-cost");
        let db = Database::open(s.paths.clone()).unwrap();
        db.c().execute("INSERT INTO sources(id,path_key,original_path,kind) VALUES(1,x'01',x'4100',0),(2,x'02',x'4200',0)", []).unwrap();
        db.runtime_transaction(|tx| {
            for id in 1..=count {
                let key = id.to_le_bytes().to_vec();
                tx.execute("INSERT INTO tracks(id,path_key,original_path,title,artist,album,sort_key,search_key) VALUES(?1,?2,x'4100','','','','','')", rusqlite::params![id,key])?;
                tx.execute("INSERT INTO source_memberships VALUES(1,?1,x'4100',1,0)", [id])?;
            }
            Ok(())
        }).unwrap();
        let before = db.revision().unwrap();
        let calls = Arc::new(AtomicU64::new(0));
        let counter = calls.clone();
        db.c().progress_handler(
            1,
            Some(move || {
                counter.fetch_add(1, Ordering::Relaxed);
                false
            }),
        );
        let result = db.remove_source(SourceId::new(2).unwrap(), None).unwrap();
        db.c().progress_handler(0, None::<fn() -> bool>);
        let work = calls.load(Ordering::Relaxed);
        assert_eq!(result.deleted_tracks, 0);
        assert_eq!(
            db.c()
                .query_row("SELECT count(*) FROM tracks", [], |r| r.get::<_, u64>(0))
                .unwrap(),
            count
        );
        println!(
            "PRUNE tracks={count} removed_memberships=0 deleted_tracks=0 sqlite_progress_every_1={work}"
        );
        assert!(result.existed);
        assert_eq!(result.db_generation, before + 1);
        assert!(!result.watched_track_available);
        let malformed: u64 = db.c().query_row("SELECT count(*) FROM tracks WHERE original_path IS NOT x'4100' OR title<>'' OR artist<>'' OR album<>'' OR sort_key<>'' OR search_key<>''", [], |r|r.get(0)).unwrap();
        assert_eq!(malformed, 0);
        let memberships: u64 = db.c().query_row("SELECT count(*) FROM source_memberships WHERE source_id=1 AND original_path=x'4100'", [], |r|r.get(0)).unwrap();
        assert_eq!(memberships, count);
        assert!(
            !db.remove_source(SourceId::new(2).unwrap(), None)
                .unwrap()
                .existed
        );
        assert_eq!(db.revision().unwrap(), before + 1);
        observed.push(work);
        db.close().unwrap();
    }
    if baseline() {
        assert_eq!(observed, [1075, 237715]);
    } else {
        assert_eq!(observed[0], observed[1]);
        assert!(observed[1] < 1075);
    }
}

#[test]
fn sql_work_measure_identical_date() {
    let s = Sandbox::new("discovery-date-write");
    let path = s.paths.root().join("generated.wav");
    let mut info = b"INFO".to_vec();
    info.extend(chunk(b"IART", b"Artist\0"));
    info.extend(chunk(b"ICRD", b"2024\0"));
    let bytes = wav(&chunk(b"LIST", &info));
    std::fs::write(&path, &bytes).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    let db = Database::open(s.paths.clone()).unwrap();
    let scan = db
        .begin_source(SourceKind::File, &source.path_key, &source.path_bytes)
        .unwrap();
    let mapping = text::Mapping::defaults(1).unwrap();
    let attempt = || {
        metadata::TextAttempt::read(
            text::read_source(&source, &mapping, &AtomicBool::new(false)),
            1,
        )
    };
    let row = import::ImportRow {
        path_key: source.path_key.clone(),
        original_path: source.path_bytes.clone(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: Some(16),
        sample_rate: Some(44100),
        channels: Some(1),
        file_bytes: Some(source.size as i64),
        modified_ns: Some(source.mtime_ns),
    };
    db.apply_text_batch(&[row], &[attempt()], Some(scan), &AtomicBool::new(false))
        .unwrap();
    let (ceiling, _) = db.begin_metadata_refresh(99, 1).unwrap();
    let target = db.metadata_target(0, ceiling).unwrap().unwrap();
    let before = db.revision().unwrap();
    let calls = Arc::new(AtomicU64::new(0));
    let counter = calls.clone();
    db.c().progress_handler(
        1,
        Some(move || {
            counter.fetch_add(1, Ordering::Relaxed);
            false
        }),
    );
    let updates = Arc::new(Mutex::new(Vec::<String>::new()));
    let hook = updates.clone();
    db.c().update_hook(Some(
        move |action: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
            hook.lock().unwrap().push(format!("{action:?}:{table}"));
        },
    ));
    assert!(
        db.commit_metadata_refresh(&target, 99, None, &attempt(), &AtomicBool::new(false))
            .unwrap()
    );
    db.c().progress_handler(0, None::<fn() -> bool>);
    println!(
        "DATE sqlite_progress_every_1={}",
        calls.load(Ordering::Relaxed)
    );
    assert_eq!(db.revision().unwrap(), before + 1);
    let summary = db.metadata_summary().unwrap().unwrap();
    assert_eq!((summary.processed, summary.committed), (1, 1));
    let details = db.metadata_details(target.id, 0, None).unwrap().unwrap();
    assert_eq!(details.applied_mapping_revision, Some(1));
    assert_eq!(details.attempted_mapping_revision, Some(1));
    assert_eq!(details.snapshot_revision, Some(before + 1));
    db.c()
        .update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>);
    let events = updates.lock().unwrap();
    println!("IDENTICAL_REFRESH events={events:?}");
    assert_eq!(
        events
            .iter()
            .filter(|s| *s == "SQLITE_UPDATE:track_dates")
            .count(),
        usize::from(baseline())
    );
    assert_eq!(
        events
            .iter()
            .filter(|s| *s == "SQLITE_UPDATE:tracks")
            .count(),
        if baseline() { 2 } else { 1 }
    );
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    drop(events);
    db.close().unwrap();
}

fn generated(
    s: &Sandbox,
    name: &str,
    artist: &str,
    date: &str,
    mapping: u64,
) -> (import::ImportRow, metadata::TextAttempt) {
    let path = s.paths.root().join(format!("{name}.wav"));
    let mut info = b"INFO".to_vec();
    for (id, value) in [(b"IART", artist), (b"ICRD", date)] {
        if !value.is_empty() {
            info.extend(chunk(id, &[value.as_bytes(), &[0]].concat()));
        }
    }
    std::fs::write(&path, wav(&chunk(b"LIST", &info))).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    let attempt = metadata::TextAttempt::read(
        text::read_source(
            &source,
            &text::Mapping::defaults(mapping).unwrap(),
            &AtomicBool::new(false),
        ),
        mapping,
    );
    assert!(attempt.snapshot().is_some());
    let row = import::ImportRow {
        path_key: source.path_key,
        original_path: source.path_bytes,
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: Some(16),
        sample_rate: Some(44100),
        channels: Some(1),
        file_bytes: Some(source.size as i64),
        modified_ns: Some(source.mtime_ns),
    };
    (row, attempt)
}

#[test]
fn sql_work_date_changed_empty_artist_mapping_and_failure_controls() {
    let s = Sandbox::new("sql-work-date-controls");
    let db = Database::open(s.paths.clone()).unwrap();
    let (row, initial) = generated(&s, "initial", "Artist", "2024", 1);
    let scan = db
        .begin_source(SourceKind::File, &row.path_key, &row.original_path)
        .unwrap();
    db.apply_text_batch(&[row], &[initial], Some(scan), &AtomicBool::new(false))
        .unwrap();
    // These are SQL publication controls. Snapshots are parsed from separate
    // generated files; scanner/source-pin correctness is covered separately.
    for (job, artist, date, mapping, changed) in [
        (101, "Artist", "2025", 1, true),
        (102, "Artist", "", 1, true),
        (103, "Artist", "", 1, false),
        (104, "Changed artist", "", 1, false),
        (105, "Changed artist", "", 2, false),
        (106, "", "", 2, false),
    ] {
        let (_, attempt) = generated(&s, &format!("snapshot-{job}"), artist, date, mapping);
        let (ceiling, _) = db.begin_metadata_refresh(job, mapping).unwrap();
        let target = db.metadata_target(0, ceiling).unwrap().unwrap();
        let before = db.revision().unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let hook = events.clone();
        db.c().update_hook(Some(
            move |action: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
                hook.lock().unwrap().push(format!("{action:?}:{table}"));
            },
        ));
        assert!(
            db.commit_metadata_refresh(&target, job, None, &attempt, &AtomicBool::new(false))
                .unwrap()
        );
        db.c()
            .update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>);
        let events = events.lock().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|e| *e == "SQLITE_UPDATE:track_dates")
                .count(),
            usize::from(changed)
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| *e == "SQLITE_UPDATE:tracks")
                .count(),
            1 + usize::from(changed)
        );
        println!("DATE_CONTROL job={job} changed={changed} events={events:?}");
        let actual:(String,String,bool) = db.c().query_row("SELECT artist,date,date_sort_key=kouphonic_key(date) FROM tracks JOIN track_dates ON track_id=id",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(actual, (artist.into(), date.into(), true));
        let details = db.metadata_details(target.id, 0, None).unwrap().unwrap();
        assert_eq!(details.metadata_revision, before + 1);
        assert_eq!(details.snapshot_revision, Some(before + 1));
        assert_eq!(details.applied_mapping_revision, Some(mapping));
        assert_eq!(details.attempted_mapping_revision, Some(mapping));
        assert_eq!(
            details.attempt_status,
            Some(crate::worker::AttemptStatus::Complete)
        );
        assert_eq!(
            details
                .values
                .iter()
                .filter(|v| v.field == text::FieldId::Artist)
                .count(),
            usize::from(!artist.is_empty())
        );
        assert_eq!(
            details
                .values
                .iter()
                .filter(|v| v.field == text::FieldId::Date)
                .count(),
            usize::from(!date.is_empty())
        );
        let summary = db.metadata_summary().unwrap().unwrap();
        assert_eq!(
            (
                summary.job_id,
                summary.mapping_revision,
                summary.processed,
                summary.committed,
                summary.errors
            ),
            (job, mapping, 1, 1, 0)
        );
        assert_eq!(db.revision().unwrap(), before + 1);
    }
    // Actual commit rejection must restore all snapshot/attempt/job/date/revision
    // state, including the unchanged branch. Do not mistake hook events for commits.
    for (index, date) in ["", "2030"].into_iter().enumerate() {
        let (_, attempt) = generated(&s, &format!("rollback-{index}"), "Uncommitted", date, 3);
        let job = 200 + index as u64;
        let (ceiling, _) = db.begin_metadata_refresh(job, 3).unwrap();
        let target = db.metadata_target(0, ceiling).unwrap().unwrap();
        let before = db_state(&db);
        db.c().commit_hook(Some(|| true));
        assert!(
            db.commit_metadata_refresh(&target, job, None, &attempt, &AtomicBool::new(false))
                .is_err()
        );
        db.c().commit_hook(None::<fn() -> bool>);
        assert!(db.c().is_autocommit());
        assert_eq!(db_state(&db), before);
    }
    db.close().unwrap();
}

#[test]
fn sql_work_empty_and_shared_source_removal_rollback_cascades_and_paths() {
    let s = Sandbox::new("sql-work-remove-controls");
    let db = Database::open(s.paths.clone()).unwrap();
    let (row, mut initial) = generated(&s, "source", "Artist", "2024", 1);
    let source = crate::import_source::identify(&s.paths.root().join("source.wav")).unwrap();
    let inspection = crate::decoder_provider::inspect(
        source.clone(),
        crate::decoder_core::Cancellation::default(),
    )
    .unwrap();
    initial.technical = Some(
        crate::metadata::technical::Facts::from_symphonia(&source, inspection.technical().unwrap())
            .unwrap(),
    );
    drop(inspection);
    let scan = db
        .begin_source(SourceKind::File, &row.path_key, &row.original_path)
        .unwrap();
    db.apply_text_batch(&[row], &[initial], Some(scan), &AtomicBool::new(false))
        .unwrap();
    let track = TrackId::new(1).unwrap();
    // Three shared sources with different path spellings and one empty source.
    db.c().execute_batch("INSERT INTO sources(id,path_key,original_path,kind) VALUES(2,x'02',x'4200',0),(3,x'03',x'4300',0),(4,x'04',x'4400',0); INSERT INTO source_memberships VALUES(2,1,x'4200',1,0),(3,1,x'4300',1,0)").unwrap();
    for id in [4, 1] {
        let before = db_state(&db);
        db.c().commit_hook(Some(|| true));
        assert!(
            db.remove_source(SourceId::new(id).unwrap(), Some(track))
                .is_err()
        );
        db.c().commit_hook(None::<fn() -> bool>);
        assert!(db.c().is_autocommit());
        assert_eq!(db_state(&db), before);
    }
    let revision = db.revision().unwrap();
    let empty = db
        .remove_source(SourceId::new(4).unwrap(), Some(track))
        .unwrap();
    assert!(empty.existed && empty.watched_track_available);
    assert_eq!(
        (empty.deleted_tracks, empty.db_generation),
        (0, revision + 1)
    );
    for (id, expected_path) in [(1, vec![66u8, 0]), (2, vec![67u8, 0])] {
        let revision = db.revision().unwrap();
        let result = db
            .remove_source(SourceId::new(id).unwrap(), Some(track))
            .unwrap();
        assert!(result.existed && result.watched_track_available);
        assert_eq!(
            (result.deleted_tracks, result.db_generation),
            (0, revision + 1)
        );
        let path: Vec<u8> = db
            .c()
            .query_row("SELECT original_path FROM tracks WHERE id=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(path, expected_path);
        for table in [
            "track_dates",
            "track_metadata",
            "selected_values",
            "track_technical",
        ] {
            let count: u64 = db
                .c()
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert!(count > 0);
        }
    }
    // Exercise rollback after the DELETE cascades all four dependent stores.
    let before = db_state(&db);
    db.c().commit_hook(Some(|| true));
    assert!(
        db.remove_source(SourceId::new(3).unwrap(), Some(track))
            .is_err()
    );
    db.c().commit_hook(None::<fn() -> bool>);
    assert_eq!(db_state(&db), before);
    let revision = db.revision().unwrap();
    let last = db
        .remove_source(SourceId::new(3).unwrap(), Some(track))
        .unwrap();
    assert!(last.existed && !last.watched_track_available);
    assert_eq!((last.deleted_tracks, last.db_generation), (1, revision + 1));
    for index in 0..7 {
        assert!(db_state(&db)[index].is_empty());
    }
    let missing = db
        .remove_source(SourceId::new(3).unwrap(), Some(track))
        .unwrap();
    assert!(!missing.existed && !missing.watched_track_available);
    assert_eq!(
        (missing.deleted_tracks, missing.db_generation),
        (0, last.db_generation)
    );
    db.close().unwrap();
}
