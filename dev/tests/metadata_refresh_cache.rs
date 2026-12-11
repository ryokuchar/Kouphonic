//! Current-schema cache consistency controls on an isolated owning SQL connection.
use super::*;
use crate::{
    database::{import::ImportRow, metadata::TextAttempt},
    metadata::{technical as tech, text},
    test_support::Sandbox,
    worker::{
        LibraryWorker, SourceKind,
        metadata::{AttemptStatus, DetailsResponse},
    },
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

struct AlwaysBusy(Arc<AtomicUsize>);
impl tech::Probe for AlwaysBusy {
    fn probe(
        &self,
        _: &crate::import_source::IdentifiedSource,
        _: &AtomicBool,
    ) -> Result<tech::Facts, tech::ProbeError> {
        self.0.fetch_add(1, Ordering::AcqRel);
        Err(tech::ProbeError::Busy)
    }
}

#[test]
fn cached_refresh_requires_matching_projection_and_missing_facts_reprobe_honestly() {
    let sandbox = Sandbox::new("refresh-cache-coherence");
    let path = sandbox.paths.root().join("generated.wav");
    crate::import::tests::tagged_wav(&path, "Original");
    let source = crate::import_source::identify(&path).unwrap();
    let facts = tech::Facts::new(
        &source,
        tech::Stream {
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
    )
    .unwrap();
    let row = ImportRow {
        path_key: source.path_key.clone(),
        original_path: source.path_bytes.clone(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: Some(1),
        sample_rate: Some(44100),
        channels: Some(2),
        file_bytes: Some(source.size as i64),
        modified_ns: Some(source.mtime_ns),
    };
    let mut attempt = TextAttempt::read(
        text::read_source(
            &source,
            &text::Mapping::defaults(1).unwrap(),
            &AtomicBool::new(false),
        ),
        1,
    );
    attempt.technical = Some(facts.clone());
    attempt.source_guard = Some(crate::import_source::open_verified(&source).unwrap());
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let scan = db
        .begin_source(SourceKind::File, &source.path_key, &source.path_bytes)
        .unwrap();
    db.apply_text_batch(&[row], &[attempt], Some(scan), &AtomicBool::new(false))
        .unwrap();
    let (ceiling, _) = db.begin_metadata_refresh(1, 2).unwrap();
    let target = db.metadata_target(0, ceiling).unwrap().unwrap();
    let old = db.metadata_details(target.id, 0, None).unwrap().unwrap();
    assert_eq!(
        db.refresh_technical_facts(&target).unwrap(),
        Some(facts.clone())
    );
    let payload = facts.encode().unwrap();
    let fingerprint = facts.stream.fingerprint().unwrap();
    let original_revision = db.revision().unwrap();
    // Inject mismatched but structurally valid observations without restarting
    // the already-admitted connection. The cache reader must not trust them.
    for update in [
        "sample_rate=48000",
        "channels=1",
        "duration_frames=0",
        "file_bytes=file_bytes+1",
        "modified_ns=modified_ns+1",
    ] {
        db.c()
            .execute(
                &format!("UPDATE tracks SET {update} WHERE id=?1"),
                [target.id.get()],
            )
            .unwrap();
        assert!(
            db.refresh_technical_facts(&target).unwrap().is_none(),
            "Mismatched projection reused: {update}"
        );
        db.c().execute("UPDATE tracks SET sample_rate=44100,channels=2,duration_frames=1,file_bytes=?2,modified_ns=?3 WHERE id=?1", params![target.id.get(),source.size as i64,source.mtime_ns]).unwrap();
    }
    let mut mismatched = facts.clone();
    mismatched.modified_ns += 1;
    db.c()
        .execute(
            "UPDATE track_technical SET payload=?1",
            [mismatched.encode().unwrap()],
        )
        .unwrap();
    assert!(db.refresh_technical_facts(&target).unwrap().is_none());
    db.c()
        .execute(
            "UPDATE track_technical SET payload=?1,stream_fingerprint=x'01'",
            [&payload],
        )
        .unwrap();
    assert!(matches!(
        db.refresh_technical_facts(&target),
        Err(LibraryError::InvalidSchema)
    ));
    db.c()
        .execute(
            "UPDATE track_technical SET stream_fingerprint=?1",
            [&fingerprint],
        )
        .unwrap();
    assert_eq!(db.refresh_technical_facts(&target).unwrap(), Some(facts));
    assert_eq!(
        db.revision().unwrap(),
        original_revision,
        "Cache reads must not publish a revision"
    );
    db.c()
        .execute(
            "DELETE FROM track_technical WHERE track_id=?1",
            [target.id.get()],
        )
        .unwrap();
    assert!(db.refresh_technical_facts(&target).unwrap().is_none());
    db.close().unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(AlwaysBusy(calls.clone())))
        .unwrap();
    let request = worker
        .try_refresh_metadata(text::Mapping::defaults(3).unwrap())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !(worker.import_progress().request_id == request && worker.import_progress().retired) {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let progress = worker.import_progress();
    assert_eq!(
        (progress.status, progress.committed, progress.last_issue),
        (
            crate::import::ImportStatus::Incomplete,
            0,
            crate::import::ImportIssue::TechnicalBusy
        )
    );
    assert_eq!(
        calls.load(Ordering::Acquire),
        1,
        "Missing facts must invoke technical admission"
    );
    worker.try_metadata_details(target.id, 0, None, 21).unwrap();
    let current = loop {
        if let Some(reply) = worker.poll_metadata_details() {
            break reply;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    };
    let DetailsResponse::Page(current) = current.result.unwrap() else {
        panic!("Source membership disappeared")
    };
    assert_eq!(
        current.applied_mapping_revision,
        old.applied_mapping_revision
    );
    assert_eq!(current.snapshot_revision, old.snapshot_revision);
    assert_eq!(current.applied_file_bytes, old.applied_file_bytes);
    assert_eq!(current.attempt_status, Some(AttemptStatus::Failed));
    worker.shutdown().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM sources", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM source_memberships", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM track_technical", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    db.close().unwrap();
}
