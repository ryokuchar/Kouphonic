// GPL-3.0-only. Focused repair controls compiled in a frozen source copy.
use super::*;
use crate::metadata::technical::Probe;
use crate::{
    metadata::text,
    test_support::Sandbox,
    worker::{SourceId, SourceKind},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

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
fn id3_custom(payload: &[u8]) -> Vec<u8> {
    let mut frame = b"TXXX".to_vec();
    assert!(payload.len() < 128);
    frame.extend([0, 0, 0, payload.len() as u8, 0, 0]);
    frame.extend(payload);
    let mut tag = b"ID3\x04\0\0".to_vec();
    tag.extend([0, 0, 0, frame.len() as u8]);
    tag.extend(frame);
    chunk(b"id3 ", &tag)
}

#[test]
fn repair_md01_original_boundaries() {
    let s = Sandbox::new("discovery-custom-boundary");
    let mapping = text::Mapping::new(
        1,
        vec![text::Selector::new(text::Family::Id3v2, "TXXX", Some("A")).unwrap()],
    )
    .unwrap();
    // Encoding 1 needs a BOM. No terminator is present, and the final odd byte
    // follows a complete description. Check the original byte-consumption fence.
    for (label, payload) in [
        ("valid", vec![1, 255, 254, 65, 0, 0, 0, 255, 254, 66, 0]),
        ("odd-description", vec![1, 255, 254, 65, 0, 255]),
        (
            "odd-content",
            vec![1, 255, 254, 65, 0, 0, 0, 255, 254, 66, 0, 255],
        ),
    ] {
        let bytes = wav(&id3_custom(&payload));
        let path = s.paths.root().join(format!("{label}.wav"));
        std::fs::write(&path, &bytes).unwrap();
        let source = crate::import_source::identify(&path).unwrap();
        let outcome = text::read_source(&source, &mapping, &AtomicBool::new(false));
        println!("CUSTOM {label}: {outcome:?}");
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        if label == "valid" {
            assert!(matches!(outcome, text::ReadOutcome::Complete { .. }));
        } else {
            assert!(matches!(
                outcome,
                text::ReadOutcome::Failed {
                    failure: text::ReadFailure::Malformed(_),
                    ..
                }
            ));
        }
    }
}

struct CountedProbe {
    calls: AtomicU64,
    busy: AtomicBool,
}
impl crate::metadata::technical::Probe for CountedProbe {
    fn probe(
        &self,
        source: &crate::import_source::IdentifiedSource,
        _: &AtomicBool,
    ) -> Result<crate::metadata::technical::Facts, crate::metadata::technical::ProbeError> {
        use crate::metadata::technical::*;
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.busy.load(Ordering::Acquire) {
            return Err(ProbeError::Busy);
        }
        Facts::new(
            source,
            Stream {
                backend: Backend::Symphonia,
                container: Container::Wave,
                codec: Codec::Pcm,
                profile: 0,
                stream_id: 0,
                stream_index: 0,
                stream_count: 1,
                default_audio_count: 0,
                sample_rate: 44100,
                channel_mask: 4,
                native: Native::Integer {
                    signed: true,
                    container_bits: 16,
                    valid_bits: 16,
                },
                total_kind: TotalKind::Declared,
                total_frames: Some(16),
                trim: Trim::None,
                timebase_num: 1,
                timebase_den: 44100,
                capability_revision: 5,
                spec_revision: 1,
            },
        )
    }
}
fn wait(mut p: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !p() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
}
fn retired(w: &crate::worker::LibraryWorker, id: u64) -> crate::import::ImportProgress {
    wait(|| {
        let p = w.import_progress();
        p.request_id == id && p.retired
    });
    w.import_progress()
}
fn artist(w: &crate::worker::LibraryWorker) -> Option<String> {
    w.try_metadata_details(crate::query::TrackId::new(1).unwrap(), 0, None, 7)
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = w.poll_metadata_details();
        reply.is_some()
    });
    let crate::worker::DetailsResponse::Page(p) = reply.unwrap().result.unwrap() else {
        panic!("No current details")
    };
    p.values
        .into_iter()
        .find(|v| v.field == text::FieldId::Artist)
        .map(|v| v.value.text)
}
fn custom_mapping(revision: u64) -> text::Mapping {
    text::Mapping::new(
        revision,
        vec![text::Selector::new(text::Family::Id3v2, "TXXX", Some("A")).unwrap()],
    )
    .unwrap()
}
fn close(mut w: crate::worker::LibraryWorker) {
    w.request_shutdown();
    w.finish_shutdown().unwrap();
    assert_eq!(w.metrics().open_files, 0);
}
fn details(w: &crate::worker::LibraryWorker) -> crate::worker::metadata::MetadataDetails {
    w.try_metadata_details(crate::query::TrackId::new(1).unwrap(), 0, None, 8)
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = w.poll_metadata_details();
        reply.is_some()
    });
    let crate::worker::DetailsResponse::Page(p) = reply.unwrap().result.unwrap() else {
        panic!("No current details")
    };
    p
}

fn id3_version(version: u8, key: &str, payload: &[u8]) -> Vec<u8> {
    let mut frame = key.as_bytes().to_vec();
    assert!(payload.len() < 128);
    if version == 2 {
        frame.extend([0, 0, payload.len() as u8]);
    } else {
        frame.extend([0, 0, 0, payload.len() as u8, 0, 0]);
    }
    frame.extend(payload);
    let mut tag = vec![b'I', b'D', b'3', version, 0, 0, 0, 0, 0, frame.len() as u8];
    tag.extend(frame);
    chunk(b"id3 ", &tag)
}
fn encoded(encoding: u8, value: &str, bom: bool) -> Vec<u8> {
    match encoding {
        0 | 3 => value.as_bytes().to_vec(),
        1 | 2 => {
            let mut bytes = Vec::new();
            if bom {
                bytes.extend([255, 254]);
            }
            for unit in value.encode_utf16() {
                bytes.extend(if encoding == 1 {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            bytes
        }
        _ => unreachable!(),
    }
}
#[test]
fn repair_md01_versions_encodings_empty_unicode_and_multivalue() {
    let s = Sandbox::new("repair-text-matrix");
    let cancel = AtomicBool::new(false);
    for version in 2..=4 {
        for encoding in 0..=if version == 4 { 3 } else { 1 } {
            let description = if matches!(encoding, 1 | 2 | 3) {
                "名"
            } else {
                "A"
            };
            let mapping = text::Mapping::new(
                1,
                vec![text::Selector::new(text::Family::Id3v2, "TXXX", Some(description)).unwrap()],
            )
            .unwrap();
            for (label, value, repeated_bom) in [
                ("empty", "", false),
                ("valid", "B", false),
                ("bom", "B", true),
                ("unicode", "曲😀", false),
                ("multiple", "B\0C", false),
            ] {
                if encoding == 0 && label == "unicode" || version != 4 && label == "multiple" {
                    continue;
                }
                let mut payload = vec![encoding];
                payload.extend(encoded(encoding, description, encoding == 1));
                payload.extend(if matches!(encoding, 1 | 2) {
                    vec![0, 0]
                } else {
                    vec![0]
                });
                payload.extend(encoded(encoding, value, encoding == 1 && repeated_bom));
                let bytes = wav(&id3_version(
                    version,
                    if version == 2 { "TXX" } else { "TXXX" },
                    &payload,
                ));
                let path = s.paths.root().join("matrix.wav");
                std::fs::write(&path, &bytes).unwrap();
                let source = crate::import_source::identify(&path).unwrap();
                let result = text::read_source(&source, &mapping, &cancel);
                let text::ReadOutcome::Complete { snapshot, .. } = result else {
                    panic!("v{version} enc{encoding} {label}: {result:?}")
                };
                let actual: Vec<_> = snapshot
                    .field(text::FieldId::Artist)
                    .values
                    .iter()
                    .map(|v| v.text.as_str())
                    .collect();
                let expected: Vec<_> = value.split('\0').filter(|v| !v.is_empty()).collect();
                assert_eq!(actual, expected, "v{version} enc{encoding} {label}");
                assert_eq!(std::fs::read(&path).unwrap(), bytes);
                println!("TEXT_MATRIX v{version} encoding={encoding} {label} values={actual:?}");
            }
            // Missing separators, even-length missing separators, and odd
            // UTF-16 tails must never be classified as Complete-empty/text.
            let mut missing = vec![encoding];
            missing.extend(encoded(encoding, description, encoding == 1));
            let mut cases = vec![missing];
            if matches!(encoding, 1 | 2) {
                let mut base = vec![encoding];
                base.extend(encoded(encoding, description, encoding == 1));
                base.extend([0, 0]);
                base.extend(encoded(encoding, "B\0C", false));
                base.push(255);
                cases.push(base);
            }
            for payload in cases {
                let bytes = wav(&id3_version(
                    version,
                    if version == 2 { "TXX" } else { "TXXX" },
                    &payload,
                ));
                let path = s.paths.root().join("invalid.wav");
                std::fs::write(&path, &bytes).unwrap();
                let result = text::read_source(
                    &crate::import_source::identify(&path).unwrap(),
                    &mapping,
                    &cancel,
                );
                assert!(
                    matches!(
                        result,
                        text::ReadOutcome::Failed {
                            failure: text::ReadFailure::Malformed(_),
                            ..
                        }
                    ),
                    "{result:?}"
                );
            }
        }
    }
    for payload in [
        vec![1, 255, 254, 65, 0, 0, 0, 254, 255, 0, 66],
        vec![1, 255, 254, 65, 0, 0, 0, 66, 0, 255, 254, 67, 0],
        vec![2, 0, 65, 0, 0, 254, 255, 0, 66],
    ] {
        let path = s.paths.root().join("ambiguous.wav");
        std::fs::write(&path, wav(&id3_custom(&payload))).unwrap();
        assert!(matches!(
            text::read_source(
                &crate::import_source::identify(&path).unwrap(),
                &custom_mapping(1),
                &cancel
            ),
            text::ReadOutcome::Partial { .. }
        ));
    }
    // Ordinary and separately routed timestamp UTF-16 width are fenced too.
    for key in ["TIT2", "TDRC"] {
        for encoding in [1, 2] {
            let path = s.paths.root().join("ordinary.wav");
            let mut payload = vec![encoding];
            payload.extend(encoded(encoding, "B", encoding == 1));
            payload.push(255);
            std::fs::write(&path, wav(&id3_version(4, key, &payload))).unwrap();
            assert!(matches!(
                text::read_source(
                    &crate::import_source::identify(&path).unwrap(),
                    &text::Mapping::defaults(1).unwrap(),
                    &cancel
                ),
                text::ReadOutcome::Failed { .. }
            ));
        }
    }
}

fn row(source: &crate::import_source::IdentifiedSource) -> import::ImportRow {
    import::ImportRow {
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
    }
}
fn attempt(source: &crate::import_source::IdentifiedSource, mapping: u64) -> metadata::TextAttempt {
    let mut a = metadata::TextAttempt::read(
        text::read_source(source, &custom_mapping(mapping), &AtomicBool::new(false)),
        mapping,
    );
    a.technical = Some(
        CountedProbe {
            calls: AtomicU64::new(0),
            busy: AtomicBool::new(false),
        }
        .probe(source, &AtomicBool::new(false))
        .unwrap(),
    );
    a
}
fn table_state(db: &Database, tables: &[&str]) -> Vec<String> {
    tables
        .iter()
        .map(|table| {
            let mut stmt = db
                .c()
                .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
                .unwrap();
            let n = stmt.column_count();
            let values = stmt
                .query_map([], |r| {
                    Ok((0..n)
                        .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                        .collect::<Vec<_>>())
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            format!("{table}:{values:?}")
        })
        .collect()
}
#[test]
fn repair_md01_last_good_attempt_and_atomic_publication() {
    let s = Sandbox::new("repair-atomic");
    let cancel = AtomicBool::new(false);
    let path = s.paths.root().join("atomic.wav");
    std::fs::write(&path, wav(&id3_custom(&[1, 255, 254, 65, 0, 0, 0, 66, 0]))).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    let db = Database::open(s.paths.clone()).unwrap();
    let scan = db
        .begin_source(SourceKind::File, &source.path_key, &source.path_bytes)
        .unwrap();
    db.apply_text_batch(&[row(&source)], &[attempt(&source, 1)], Some(scan), &cancel)
        .unwrap();
    let good = table_state(
        &db,
        &["selected_values", "track_dates", "source_memberships"],
    );
    let details = db
        .metadata_details(crate::query::TrackId::new(1).unwrap(), 0, None)
        .unwrap()
        .unwrap();
    let projections: Vec<String> = db
        .c()
        .query_row(
            "SELECT title,artist,album,sort_key,search_key FROM tracks",
            [],
            |r| Ok((0..5).map(|i| r.get(i).unwrap()).collect()),
        )
        .unwrap();
    std::fs::write(&path, wav(&id3_custom(&[1, 255, 254, 65, 0, 255]))).unwrap();
    let changed = crate::import_source::identify(&path).unwrap();
    db.begin_metadata_refresh(2, 2).unwrap();
    let target = db.metadata_target(0, 1).unwrap().unwrap();
    assert!(
        db.commit_metadata_refresh(
            &target,
            2,
            Some(&row(&changed)),
            &attempt(&changed, 2),
            &cancel
        )
        .unwrap()
    );
    assert_eq!(
        table_state(
            &db,
            &["selected_values", "track_dates", "source_memberships"]
        ),
        good
    );
    let after = db.metadata_details(target.id, 0, None).unwrap().unwrap();
    assert_eq!(
        (
            after.applied_mapping_revision,
            after.snapshot_revision,
            after.applied_file_bytes,
            after.applied_modified_ns
        ),
        (
            details.applied_mapping_revision,
            details.snapshot_revision,
            details.applied_file_bytes,
            details.applied_modified_ns
        )
    );
    assert_eq!(
        after.attempt_status,
        Some(crate::worker::metadata::AttemptStatus::Failed)
    );
    assert_eq!(after.attempted_mapping_revision, Some(2));
    let actual: Vec<String> = db
        .c()
        .query_row(
            "SELECT title,artist,album,sort_key,search_key FROM tracks",
            [],
            |r| Ok((0..5).map(|i| r.get(i).unwrap()).collect()),
        )
        .unwrap();
    assert_eq!(actual, projections);
    assert_eq!(db.metadata_summary().unwrap().unwrap().committed, 0);
    // Abort after the replacement and technical writes have executed. The
    // transaction must roll back every published component and job counter.
    std::fs::write(&path, wav(&id3_custom(&[1, 255, 254, 65, 0, 0, 0]))).unwrap();
    let empty = crate::import_source::identify(&path).unwrap();
    db.begin_metadata_refresh(3, 3).unwrap();
    let target = db.metadata_target(0, 1).unwrap().unwrap();
    let tables = [
        "tracks",
        "track_dates",
        "track_metadata",
        "selected_values",
        "source_memberships",
        "track_technical",
        "library_state",
        "metadata_job",
    ];
    let before = table_state(&db, &tables);
    db.c().execute_batch("CREATE TEMP TRIGGER repair_abort BEFORE UPDATE ON metadata_job BEGIN SELECT RAISE(ABORT,'repair injected publication failure'); END").unwrap();
    assert!(
        db.commit_metadata_refresh(&target, 3, Some(&row(&empty)), &attempt(&empty, 3), &cancel)
            .is_err()
    );
    assert_eq!(table_state(&db, &tables), before);
    db.c().execute_batch("DROP TRIGGER repair_abort").unwrap();
    assert!(matches!(
        db.commit_metadata_refresh(
            &target,
            3,
            Some(&row(&empty)),
            &attempt(&empty, 3),
            &AtomicBool::new(true)
        ),
        Err(LibraryError::ImportCancelled)
    ));
    assert_eq!(table_state(&db, &tables), before);
    assert!(
        db.commit_metadata_refresh(&target, 3, Some(&row(&empty)), &attempt(&empty, 3), &cancel)
            .unwrap()
    );
    let end = db.metadata_details(target.id, 0, None).unwrap().unwrap();
    assert!(end.values.is_empty());
    assert_eq!(end.applied_mapping_revision, Some(3));
    assert_eq!(
        end.attempt_status,
        Some(crate::worker::metadata::AttemptStatus::Complete)
    );
    println!(
        "ATOMIC malformed preserves selected/projection/applied/membership; late abort and cancel roll back all 8 tables; valid empty clears"
    );
    db.close().unwrap();
}

#[test]
fn repair_md01_refresh_preserves_last_good() {
    let s = Sandbox::new("discovery-malformed-clear");
    let path = s.paths.root().join("source.wav");
    let original = wav(&id3_custom(&[1, 255, 254, 65, 0, 0, 0, 255, 254, 66, 0]));
    std::fs::write(&path, &original).unwrap();
    let w = crate::worker::LibraryWorker::start(s.paths.clone()).unwrap();
    let probe = Arc::new(CountedProbe {
        calls: AtomicU64::new(0),
        busy: AtomicBool::new(false),
    });
    w.install_technical_probe(probe.clone()).unwrap();
    let imported = retired(
        &w,
        w.try_import_with_mapping(&path, custom_mapping(1)).unwrap(),
    );
    assert_eq!(imported.errors, 0);
    assert_eq!(artist(&w), Some("B".into()));
    let malformed = wav(&id3_custom(&[1, 255, 254, 65, 0, 255]));
    // This is a newly generated task-owned media fixture, never user music.
    std::fs::write(&path, &malformed).unwrap();
    let before = details(&w);
    let refreshed = retired(&w, w.try_refresh_metadata(custom_mapping(2)).unwrap());
    let after_details = details(&w);
    assert_eq!(
        after_details.applied_mapping_revision,
        before.applied_mapping_revision
    );
    assert_eq!(after_details.snapshot_revision, before.snapshot_revision);
    assert_eq!(after_details.applied_file_bytes, before.applied_file_bytes);
    assert_eq!(
        after_details.applied_modified_ns,
        before.applied_modified_ns
    );
    assert_eq!(after_details.attempted_mapping_revision, Some(2));
    assert_eq!(
        after_details.attempt_status,
        Some(crate::worker::metadata::AttemptStatus::Failed)
    );
    let after = artist(&w);
    println!(
        "MALFORMED_CLEAR before=Some(B) after={after:?} progress={refreshed:?} probe_calls={}",
        probe.calls.load(Ordering::Relaxed)
    );
    assert_eq!(
        after,
        Some("B".into()),
        "Malformed text preserves last-good artist"
    );
    assert_eq!(refreshed.committed, 0);
    assert_eq!(refreshed.errors, 1);
    assert_eq!(std::fs::read(path).unwrap(), malformed);
    close(w);
}

#[test]
fn repair_md02_alias_skips_probe_and_remapping() {
    let s = Sandbox::new("discovery-alias-reread");
    let path = s.paths.root().join("source.wav");
    let alias = s.paths.root().join("alias.wav");
    let bytes = wav(&id3_custom(&[1, 255, 254, 65, 0, 0, 0, 255, 254, 66, 0]));
    std::fs::write(&path, &bytes).unwrap();
    std::fs::hard_link(&path, &alias).unwrap();
    let a = crate::import_source::identify(&path).unwrap();
    let b = crate::import_source::identify(&alias).unwrap();
    assert_eq!(
        (&a.path_key, a.size, a.mtime_ns),
        (&b.path_key, b.size, b.mtime_ns)
    );
    assert_ne!(a.path_bytes, b.path_bytes);
    let w = crate::worker::LibraryWorker::start(s.paths.clone()).unwrap();
    let probe = Arc::new(CountedProbe {
        calls: AtomicU64::new(0),
        busy: AtomicBool::new(false),
    });
    w.install_technical_probe(probe.clone()).unwrap();
    retired(
        &w,
        w.try_import_with_mapping(&path, custom_mapping(1)).unwrap(),
    );
    assert_eq!(artist(&w), Some("B".into()));
    let alias_run = retired(
        &w,
        w.try_import_with_mapping(&alias, text::Mapping::new(2, vec![]).unwrap())
            .unwrap(),
    );
    let after = artist(&w);
    println!(
        "ALIAS before=Some(B) after={after:?} probe_calls={} progress={alias_run:?}",
        probe.calls.load(Ordering::Relaxed)
    );
    assert_eq!(after, Some("B".into()));
    assert_eq!(probe.calls.load(Ordering::Relaxed), 1);
    assert_eq!(alias_run.unchanged, 1);
    // Both spellings remain unchanged even while the serial probe is Busy.
    probe.busy.store(true, Ordering::Release);
    let same_run = retired(
        &w,
        w.try_import_with_mapping(&path, custom_mapping(3)).unwrap(),
    );
    assert_eq!(same_run.unchanged, 1);
    assert_eq!(probe.calls.load(Ordering::Relaxed), 1);
    let busy_run = retired(
        &w,
        w.try_import_with_mapping(&alias, custom_mapping(3))
            .unwrap(),
    );
    println!(
        "ALIAS_BUSY probe_calls={} progress={busy_run:?}",
        probe.calls.load(Ordering::Relaxed)
    );
    assert_eq!(busy_run.last_issue, crate::import::ImportIssue::None);
    assert_eq!(busy_run.unchanged, 1);
    assert_eq!(probe.calls.load(Ordering::Relaxed), 1);
    assert_eq!(details(&w).applied_mapping_revision, Some(1));
    probe.busy.store(false, Ordering::Release);
    let refreshed = retired(
        &w,
        w.try_refresh_metadata(text::Mapping::new(4, vec![]).unwrap())
            .unwrap(),
    );
    assert_eq!((refreshed.committed, refreshed.errors), (1, 0));
    assert_eq!(artist(&w), None);
    assert_eq!(details(&w).applied_mapping_revision, Some(4));
    assert_eq!(probe.calls.load(Ordering::Relaxed), 1);
    assert_eq!(std::fs::read(&alias).unwrap(), bytes);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    close(w);
}

#[test]
fn repair_md01_real_symphonia_admits_audio_without_good_text() {
    let s = Sandbox::new("discovery-real-technical");
    for (label, payload) in [
        ("valid", vec![1, 255, 254, 65, 0, 0, 0, 255, 254, 66, 0]),
        ("odd-description", vec![1, 255, 254, 65, 0, 255]),
        (
            "odd-content",
            vec![1, 255, 254, 65, 0, 0, 0, 255, 254, 66, 0, 255],
        ),
    ] {
        let path = s.paths.root().join(format!("{label}.wav"));
        let bytes = wav(&id3_custom(&payload));
        std::fs::write(&path, &bytes).unwrap();
        let source = crate::import_source::identify(&path).unwrap();
        let inspection = crate::decoder_provider::inspect(
            source.clone(),
            crate::decoder_core::Cancellation::default(),
        )
        .unwrap();
        let facts = crate::metadata::technical::Facts::from_symphonia(
            &source,
            inspection.technical().unwrap(),
        )
        .unwrap();
        assert_eq!(
            facts.stream.text_coverage(),
            crate::metadata::technical::TextCoverage::Policy3
        );
        println!(
            "REAL_TECH {label}: backend={:?} container={:?} native={:?} frames={:?}",
            facts.stream.backend,
            facts.stream.container,
            facts.stream.native,
            facts.stream.total_frames
        );
        drop(inspection);
        let result = text::read_source(&source, &custom_mapping(1), &AtomicBool::new(false));
        println!("REAL_TECH_TEXT {label}: {result:?}");
        assert_eq!(
            matches!(result, text::ReadOutcome::Complete { .. }),
            label == "valid"
        );
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn repair_md02_alias_removal_both_orders_retains_exact_paths() {
    for remove_first in [1, 2] {
        let s = Sandbox::new("repair-alias-remove");
        let path = s.paths.root().join("original.wav");
        let alias = s.paths.root().join("alias.wav");
        let bytes = wav(&id3_custom(&[1, 255, 254, 65, 0, 0, 0, 66, 0]));
        std::fs::write(&path, &bytes).unwrap();
        std::fs::hard_link(&path, &alias).unwrap();
        let a = crate::import_source::identify(&path).unwrap();
        let b = crate::import_source::identify(&alias).unwrap();
        let w = crate::worker::LibraryWorker::start(s.paths.clone()).unwrap();
        let probe = Arc::new(CountedProbe {
            calls: AtomicU64::new(0),
            busy: AtomicBool::new(false),
        });
        w.install_technical_probe(probe.clone()).unwrap();
        retired(
            &w,
            w.try_import_with_mapping(&path, custom_mapping(1)).unwrap(),
        );
        retired(
            &w,
            w.try_import_with_mapping(&alias, text::Mapping::new(2, vec![]).unwrap())
                .unwrap(),
        );
        assert_eq!(probe.calls.load(Ordering::Relaxed), 1);
        close(w);
        let db = Database::open(s.paths.clone()).unwrap();
        let paths=db.c().prepare("SELECT source_id,track_id,original_path FROM source_memberships ORDER BY source_id").unwrap().query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,Vec<u8>>(2)?))).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
        assert_eq!(
            paths,
            vec![(1, 1, a.path_bytes.clone()), (2, 1, b.path_bytes.clone())]
        );
        let kept = if remove_first == 1 {
            b.path_bytes
        } else {
            a.path_bytes
        };
        assert_eq!(
            db.remove_source(SourceId::new(remove_first).unwrap(), None)
                .unwrap()
                .deleted_tracks,
            0
        );
        assert_eq!(
            db.c()
                .query_row("SELECT original_path FROM tracks", [], |r| r
                    .get::<_, Vec<u8>>(0))
                .unwrap(),
            kept
        );
        assert_eq!(
            db.c()
                .query_row("SELECT artist FROM tracks", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "B"
        );
        assert_eq!(
            db.remove_source(SourceId::new(3 - remove_first).unwrap(), None)
                .unwrap()
                .deleted_tracks,
            1
        );
        assert_eq!(
            db.c()
                .query_row("SELECT count(*) FROM selected_values", [], |r| r
                    .get::<_, u64>(0))
                .unwrap(),
            0
        );
        db.close().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(std::fs::read(&alias).unwrap(), bytes);
        println!(
            "ALIAS_REMOVE first={remove_first}: exact independent paths, one stable TrackId, last membership cascade, media preserved"
        );
    }
}

#[test]
fn repair_md02_same_batch_changed_and_replacement_objects() {
    let s = Sandbox::new("repair-alias-batch");
    let folder = s.paths.root().join("music");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("a.wav");
    let alias = folder.join("b.wav");
    let bytes = wav(&id3_custom(&[1, 255, 254, 65, 0, 0, 0, 66, 0]));
    std::fs::write(&path, &bytes).unwrap();
    std::fs::hard_link(&path, &alias).unwrap();
    let w = crate::worker::LibraryWorker::start(s.paths.clone()).unwrap();
    let probe = Arc::new(CountedProbe {
        calls: AtomicU64::new(0),
        busy: AtomicBool::new(false),
    });
    w.install_technical_probe(probe.clone()).unwrap();
    let first = retired(
        &w,
        w.try_import_with_mapping(&folder, custom_mapping(1))
            .unwrap(),
    );
    assert_eq!((first.committed, first.unchanged, first.errors), (1, 1, 0));
    assert_eq!(probe.calls.load(Ordering::Relaxed), 1);
    let repeat = retired(
        &w,
        w.try_import_with_mapping(&folder, text::Mapping::new(2, vec![]).unwrap())
            .unwrap(),
    );
    assert_eq!((repeat.committed, repeat.unchanged), (0, 2));
    assert_eq!(artist(&w), Some("B".into()));
    // A changed shared object is authorized new/changed ingestion and applies
    // the newly captured mapping once, despite two directory entries.
    let changed = wav(&id3_custom(&[1, 255, 254, 65, 0, 0, 0, 67, 0, 68, 0]));
    std::fs::write(&path, &changed).unwrap();
    let change = retired(
        &w,
        w.try_import_with_mapping(&folder, text::Mapping::new(3, vec![]).unwrap())
            .unwrap(),
    );
    assert_eq!(
        (change.committed, change.unchanged, change.errors),
        (1, 1, 0)
    );
    assert_eq!(probe.calls.load(Ordering::Relaxed), 2);
    assert_eq!(artist(&w), None);
    // Break the task-owned hardlink by replacing one directory entry. Give it
    // identical size and mtime: object identity must still distinguish it.
    let old = crate::import_source::identify(&path).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::remove_file(&alias).unwrap();
    std::fs::write(&alias, &changed).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&alias)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    let replacement = crate::import_source::identify(&alias).unwrap();
    assert_ne!(old.path_key, replacement.path_key);
    assert_eq!(
        (old.size, old.mtime_ns),
        (replacement.size, replacement.mtime_ns)
    );
    let replaced = retired(
        &w,
        w.try_import_with_mapping(&folder, custom_mapping(4))
            .unwrap(),
    );
    assert_eq!(
        (replaced.committed, replaced.unchanged, replaced.errors),
        (1, 1, 0)
    );
    assert_eq!(probe.calls.load(Ordering::Relaxed), 3);
    close(w);
    let db = Database::open(s.paths.clone()).unwrap();
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM tracks", [], |r| r.get::<_, u64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM source_memberships", [], |r| r
                .get::<_, u64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.c()
            .query_row(
                "SELECT artist FROM tracks WHERE path_key=?1",
                [&old.path_key],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        ""
    );
    assert_eq!(
        db.c()
            .query_row(
                "SELECT artist FROM tracks WHERE path_key=?1",
                [&replacement.path_key],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        "CD"
    );
    db.close().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), changed);
    assert_eq!(std::fs::read(&alias).unwrap(), changed);
    println!(
        "ALIAS_BATCH first=one probe; unchanged=no remap; shared change=one probe+remap; distinct same-hint replacement=separate track+probe"
    );
}

#[test]
fn repair_md02_cached_facts_must_match_observation_and_projection() {
    let s = Sandbox::new("repair-alias-cache");
    let cancel = AtomicBool::new(false);
    let path = s.paths.root().join("a.wav");
    let alias = s.paths.root().join("b.wav");
    std::fs::write(&path, wav(&id3_custom(&[1, 255, 254, 65, 0, 0, 0, 66, 0]))).unwrap();
    std::fs::hard_link(&path, &alias).unwrap();
    let a = crate::import_source::identify(&path).unwrap();
    let b = crate::import_source::identify(&alias).unwrap();
    let db = Database::open(s.paths.clone()).unwrap();
    let scan = db
        .begin_source(SourceKind::File, &a.path_key, &a.path_bytes)
        .unwrap();
    db.apply_text_batch(&[row(&a)], &[attempt(&a, 1)], Some(scan), &cancel)
        .unwrap();
    assert!(
        db.unchanged(&b.path_key, b.size as i64, b.mtime_ns, &b.path_bytes)
            .unwrap()
    );
    assert!(
        !db.unchanged(&b.path_key, b.size as i64 + 1, b.mtime_ns, &b.path_bytes)
            .unwrap()
    );
    assert!(
        !db.unchanged(&b.path_key, b.size as i64, b.mtime_ns + 1, &b.path_bytes)
            .unwrap()
    );
    for assignment in ["sample_rate=48000", "channels=2", "duration_frames=17"] {
        db.c()
            .execute(&format!("UPDATE tracks SET {assignment}"), [])
            .unwrap();
        assert!(
            !db.unchanged(&b.path_key, b.size as i64, b.mtime_ns, &b.path_bytes)
                .unwrap()
        );
        db.c()
            .execute(
                "UPDATE tracks SET sample_rate=44100,channels=1,duration_frames=16",
                [],
            )
            .unwrap();
    }
    let facts = db
        .c()
        .query_row(
            "SELECT payload,stream_fingerprint FROM track_technical",
            [],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )
        .unwrap();
    db.c().execute("DELETE FROM track_technical", []).unwrap();
    assert!(
        !db.unchanged(&b.path_key, b.size as i64, b.mtime_ns, &b.path_bytes)
            .unwrap()
    );
    db.c()
        .execute(
            "INSERT INTO track_technical VALUES(1,?1,?2)",
            rusqlite::params![facts.0, vec![0u8]],
        )
        .unwrap();
    assert!(matches!(
        db.unchanged(&b.path_key, b.size as i64, b.mtime_ns, &b.path_bytes),
        Err(LibraryError::InvalidSchema)
    ));
    db.c()
        .execute(
            "UPDATE track_technical SET stream_fingerprint=?1",
            [facts.1],
        )
        .unwrap();
    assert!(
        db.unchanged(&b.path_key, b.size as i64, b.mtime_ns, &b.path_bytes)
            .unwrap()
    );
    db.close().unwrap();
    println!(
        "CACHE missing/mismatched facts => miss; invalid fingerprint => schema error; coherent alias => hit"
    );
}
