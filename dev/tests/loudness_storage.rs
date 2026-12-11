use super::*;
use crate::{
    eq_contract::*,
    metadata::loudness::{
        self as adapter,
        tests::{facts, flac},
    },
    test_support::Sandbox,
    worker::SourceKind,
};
fn attempt(path: &std::path::Path, mapping: u64) -> (ImportRow, TextAttempt, Facts) {
    attempt_for(path, mapping, crate::metadata::technical::Container::Flac)
}
fn attempt_for(
    path: &std::path::Path,
    mapping: u64,
    container: crate::metadata::technical::Container,
) -> (ImportRow, TextAttempt, Facts) {
    let source = crate::import_source::identify(path).unwrap();
    let facts = facts(&source, container);
    let row = ImportRow {
        path_key: source.path_key.clone(),
        original_path: source.path_bytes.clone(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: Some(16),
        sample_rate: Some(48000),
        channels: Some(2),
        file_bytes: Some(source.size as i64),
        modified_ns: Some(source.mtime_ns),
    };
    let mut attempt = TextAttempt::read(
        text::read_source(
            &source,
            &text::Mapping::defaults(mapping).unwrap(),
            &AtomicBool::new(false),
        ),
        mapping,
    );
    attempt.loudness = Some(adapter::read_source(
        &source,
        &facts,
        &AtomicBool::new(false),
    ));
    attempt.technical = Some(facts.clone());
    (row, attempt, facts)
}
fn payload(db: &Database, id: TrackId) -> (i64, Option<Vec<u8>>, Option<i64>) {
    db.c()
        .query_row(
            "SELECT attempt_status,payload,snapshot_revision FROM track_loudness WHERE track_id=?1",
            [id.get()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
}
use crate::metadata::technical::Facts;
#[test]
fn loudness_storage_complete_empty_failed_partial_transaction_and_domain_independence() {
    let sandbox = Sandbox::new("loudness-storage");
    let path = sandbox.paths.root().join("fixture.flac");
    flac(&path, &["TITLE=Good", "REPLAYGAIN_TRACK_GAIN=-7"]);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let (row, a, f) = attempt(&path, 1);
    let scan = db
        .begin_source(SourceKind::File, &row.path_key, &row.original_path)
        .unwrap();
    db.apply_text_batch(&[row], &[a], Some(scan), &AtomicBool::new(false))
        .unwrap();
    let id = db.metadata_target(0, i64::MAX).unwrap().unwrap().id;
    let old = payload(&db, id);
    assert_eq!(
        db.capture_loudness(id, &f).unwrap().availability,
        LoudnessAvailability::Available
    );
    for domain in [
        DomainRead::Partial(LoudnessReason::UnsupportedCarrier),
        DomainRead::Failed(LoudnessReason::Malformed),
    ] {
        let (row, mut a, _) = attempt(&path, 2);
        a.loudness = Some(domain);
        db.apply_text_batch(&[row], &[a], None, &AtomicBool::new(false))
            .unwrap();
        let after = payload(&db, id);
        assert_eq!(after.1, old.1);
        assert_eq!(after.2, old.2);
    }
    // Complete loudness can publish while selected text is Unsupported.
    let (row, mut a, _) = attempt(&path, 3);
    a.refuse(TextFailure::Partial);
    db.apply_text_batch(&[row], &[a], None, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(payload(&db, id).0, 0);
    assert_eq!(
        db.metadata_details(id, 0, None).unwrap().unwrap().values[0]
            .value
            .text,
        "Good"
    );
    flac(&path, &[]);
    let (row, a, f) = attempt(&path, 4);
    db.c().commit_hook(Some(|| true));
    assert!(
        db.apply_text_batch(
            std::slice::from_ref(&row),
            std::slice::from_ref(&a),
            None,
            &AtomicBool::new(false)
        )
        .is_err()
    );
    db.c().commit_hook(None::<fn() -> bool>);
    assert!(matches!(
        adapter::decode(payload(&db, id).1.as_ref().unwrap())
            .unwrap()
            .track
            .gain,
        LoudnessKey::Valid { .. }
    ));
    db.apply_text_batch(&[row], &[a], None, &AtomicBool::new(false))
        .unwrap();
    let captured = db.capture_loudness(id, &f).unwrap();
    assert!(matches!(
        captured.snapshot.unwrap().track.gain,
        LoudnessKey::Missing
    ));
    db.close().unwrap();
}
#[test]
fn loudness_storage_refresh_cancel_membership_stale_revision_and_source_guard() {
    let sandbox = Sandbox::new("loudness-refresh-fences");
    let path = sandbox.paths.root().join("fixture.flac");
    flac(&path, &["REPLAYGAIN_TRACK_GAIN=-7"]);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let (row, a, f) = attempt(&path, 1);
    let scan = db
        .begin_source(SourceKind::File, &row.path_key, &row.original_path)
        .unwrap();
    db.apply_text_batch(
        std::slice::from_ref(&row),
        &[a],
        Some(scan),
        &AtomicBool::new(false),
    )
    .unwrap();
    let id = db.metadata_target(0, i64::MAX).unwrap().unwrap().id;
    let old = payload(&db, id);
    db.begin_metadata_refresh(1, 2).unwrap();
    let target = db.metadata_target(0, i64::MAX).unwrap().unwrap();
    let (_, mut a, _) = attempt(&path, 2);
    a.technical = None;
    assert!(
        db.commit_metadata_refresh(&target, 1, None, &a, &AtomicBool::new(true))
            .is_err()
    );
    assert_eq!(payload(&db, id), old);
    let (_, newer, _) = attempt(&path, 3);
    db.apply_text_batch(
        std::slice::from_ref(&row),
        &[newer],
        None,
        &AtomicBool::new(false),
    )
    .unwrap();
    let after = payload(&db, id);
    assert!(
        !db.commit_metadata_refresh(&target, 1, None, &a, &AtomicBool::new(false))
            .unwrap()
    );
    assert_eq!(payload(&db, id), after);
    db.begin_metadata_refresh(2, 2).unwrap();
    let mut target = db.metadata_target(0, i64::MAX).unwrap().unwrap();
    target.source_id += 1;
    assert!(
        !db.commit_metadata_refresh(&target, 2, None, &a, &AtomicBool::new(false))
            .unwrap()
    );
    assert_eq!(payload(&db, id), after);
    let mut changed = f.clone();
    changed.modified_ns += 1;
    assert_eq!(
        db.capture_loudness(id, &changed).unwrap().availability,
        LoudnessAvailability::Stale
    );
    db.c()
        .execute(
            "DELETE FROM source_memberships WHERE track_id=?1",
            [id.get()],
        )
        .unwrap();
    assert_eq!(
        db.capture_loudness(id, &f).unwrap().availability,
        LoudnessAvailability::Stale
    );
    db.close().unwrap();
}
#[test]
fn loudness_storage_schema7_refused_and_preserved_current_schema_reopens() {
    let sandbox = Sandbox::new("loudness-schema");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(
        db.c()
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        crate::database::SCHEMA_VERSION
    );
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.c().pragma_update(None, "user_version", 7).unwrap();
    db.close().unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    assert!(Database::open(sandbox.paths.clone()).is_err());
    assert_eq!(
        std::fs::read(sandbox.paths.database_path()).unwrap(),
        before
    );
}

#[test]
fn loudness_storage_real_mp3_text_unsupported_loudness_complete() {
    let sandbox = Sandbox::new("loudness-independent-mp3");
    let path = sandbox.paths.root().join("fixture.mp3");
    std::fs::write(
        &path,
        crate::metadata::loudness::tests::id3(4, 3, &[("REPLAYGAIN_TRACK_GAIN", "0")]),
    )
    .unwrap();
    // Technical descriptor is a bounded fixture, not a decoder support claim;
    // both metadata domains execute their actual production parsing paths.
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let (row, a, facts) = attempt_for(&path, 1, crate::metadata::technical::Container::Mp3);
    assert_eq!(a.status(), AttemptStatus::Partial);
    assert!(matches!(a.loudness, Some(DomainRead::Complete(_))));
    let scan = db
        .begin_source(SourceKind::File, &row.path_key, &row.original_path)
        .unwrap();
    db.apply_text_batch(&[row], &[a], Some(scan), &AtomicBool::new(false))
        .unwrap();
    let id = db.metadata_target(0, i64::MAX).unwrap().unwrap().id;
    let page = db.metadata_details(id, 0, None).unwrap().unwrap();
    assert_eq!(page.attempt_status, Some(AttemptStatus::Partial));
    assert!(page.values.is_empty());
    let c = db.capture_loudness(id, &facts).unwrap();
    assert_eq!(c.availability, LoudnessAvailability::Available);
    assert!(
        matches!(c.current_snapshot().unwrap().track.gain,LoudnessKey::Valid{value,..} if value.get()==0.0)
    );
    db.close().unwrap();
}
