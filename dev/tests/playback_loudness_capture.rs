//! Actual SQL authority capture on generated executable-root WAVs. No endpoint.
use super::*;
use crate::{eq_contract as c, metadata::technical, test_support::Sandbox};
use std::time::{Duration, Instant};

struct Probe(Arc<AtomicU64>);
impl technical::Probe for Probe {
    fn probe(
        &self,
        source: &crate::import_source::IdentifiedSource,
        cancel: &AtomicBool,
    ) -> Result<technical::Facts, technical::ProbeError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        if cancel.load(Ordering::Acquire) {
            return Err(technical::ProbeError::Canceled);
        }
        let inspected = crate::decoder_provider::inspect(source.clone(), Default::default())
            .map_err(|_| technical::ProbeError::Backend)?;
        technical::Facts::from_symphonia(
            source,
            inspected
                .technical()
                .ok_or(technical::ProbeError::Backend)?,
        )
    }
}
fn wait<T>(mut read: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    }
}
fn syncsafe(value: usize) -> [u8; 4] {
    [
        (value >> 21) as u8 & 127,
        (value >> 14) as u8 & 127,
        (value >> 7) as u8 & 127,
        value as u8 & 127,
    ]
}
fn wave(path: &std::path::Path, gain: &str) {
    let mut value = vec![3];
    value.extend(b"REPLAYGAIN_TRACK_GAIN\0");
    value.extend(gain.as_bytes());
    let mut frame = b"TXXX".to_vec();
    frame.extend(syncsafe(value.len()));
    frame.extend([0, 0]);
    frame.extend(value);
    let mut tag = b"ID3\x04\0\0".to_vec();
    tag.extend(syncsafe(frame.len()));
    tag.extend(frame);
    let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(48000u32.to_le_bytes());
    bytes.extend(192000u32.to_le_bytes());
    bytes.extend(4u16.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(128u32.to_le_bytes());
    for sample in 0..64i16 {
        bytes.extend((sample * 17 - 500).to_le_bytes());
    }
    bytes.extend(b"id3 ");
    bytes.extend((tag.len() as u32).to_le_bytes());
    bytes.extend(&tag);
    if tag.len() % 2 != 0 {
        bytes.push(0);
    }
    let extent = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&extent.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
}
fn imported(worker: &LibraryWorker, path: &std::path::Path, request: u64) -> LibrarySource {
    let id = worker.try_import_source(SourceKind::File, path).unwrap();
    let progress = wait(|| {
        let p = worker.import_progress();
        (p.request_id == id && p.retired).then_some(p)
    });
    assert_eq!(progress.errors, 0, "{progress:?}");
    let track = TrackId::new(request as i64).unwrap();
    worker.try_source(track, request).unwrap();
    wait(|| match worker.try_result() {
        Some(LibraryResult::Source {
            request_id, source, ..
        }) if request_id == request => Some(source.unwrap()),
        Some(LibraryResult::Terminated(error)) => panic!("{error}"),
        _ => None,
    })
}

#[test]
fn setup_capture_returns_proved_revision_and_cached_tags_without_file_read() {
    let sandbox = Sandbox::new("sql-setup-capture");
    let path = sandbox.paths.root().join("generated.wav");
    wave(&path, "-7 dB");
    let calls = Arc::new(AtomicU64::new(0));
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(Probe(calls.clone())))
        .unwrap();
    let source = imported(&worker, &path, 1);
    let proof = worker.playback_authority();
    let before_queries = proof.proof_queries();
    let before_calls = calls.load(Ordering::Relaxed);
    // The SQL tier must not reopen this path. Actual decoder/source admission
    // remains separately responsible for proving physical availability.
    std::fs::rename(&path, path.with_extension("held")).unwrap();
    let captured = proof
        .capture(source.anchor.id(), &source.technical)
        .unwrap();
    assert_eq!(captured.database_revision, worker.database_generation());
    assert_eq!(captured.loudness.track, source.anchor.id());
    assert!(captured.loudness.source.matches_facts(&source.technical));
    let tags = captured.loudness.current_snapshot().unwrap();
    assert!(matches!(tags.track.gain, c::LoudnessKey::Valid { value, .. } if value.get() == -7.0));
    assert_eq!(proof.proof_queries(), before_queries + 1);
    assert_eq!(
        proof.check(source.anchor.id(), &source.technical).unwrap(),
        captured.database_revision
    );
    assert_eq!(proof.proof_queries(), before_queries + 2);
    assert_eq!(calls.load(Ordering::Relaxed), before_calls);
    worker.finish_shutdown().unwrap();
}

#[test]
fn setup_capture_rejects_mismatched_facts_removed_membership_and_closed_owner() {
    let sandbox = Sandbox::new("sql-setup-capture-fences");
    let path = sandbox.paths.root().join("generated.wav");
    wave(&path, "0");
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(Probe(Arc::new(AtomicU64::new(0)))))
        .unwrap();
    let source = imported(&worker, &path, 1);
    let proof = worker.playback_authority();
    let mut wrong = source.technical.as_ref().clone();
    wrong.stream.stream_id += 1;
    assert!(proof.capture(source.anchor.id(), &wrong).is_err());
    assert!(proof.check(source.anchor.id(), &wrong).is_err());
    worker
        .try_remove_source(SourceId::new(1).unwrap(), Some(source.anchor.id()), 70)
        .unwrap();
    wait(|| worker.poll_source_result()).result.unwrap();
    assert!(
        proof
            .capture(source.anchor.id(), &source.technical)
            .is_err()
    );
    assert!(proof.check(source.anchor.id(), &source.technical).is_err());
    worker.request_shutdown();
    assert!(
        proof
            .capture(source.anchor.id(), &source.technical)
            .is_err()
    );
    worker.finish_shutdown().unwrap();
}

#[test]
fn two_source_captures_keep_independent_tags_and_real_database_revision() {
    let sandbox = Sandbox::new("sql-setup-capture-pair");
    let first = sandbox.paths.root().join("a.wav");
    let second = sandbox.paths.root().join("b.wav");
    wave(&first, "-7");
    wave(&second, "+2");
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(Probe(Arc::new(AtomicU64::new(0)))))
        .unwrap();
    let a = imported(&worker, &first, 1);
    let b = imported(&worker, &second, 2);
    let proof = worker.playback_authority();
    let a = proof.capture(a.anchor.id(), &a.technical).unwrap();
    let b = proof.capture(b.anchor.id(), &b.technical).unwrap();
    assert_eq!(a.database_revision, b.database_revision);
    assert_eq!(a.database_revision, worker.database_generation());
    assert_ne!(a.loudness.source, b.loudness.source);
    assert!(
        matches!(a.loudness.current_snapshot().unwrap().track.gain, c::LoudnessKey::Valid { value, .. } if value.get() == -7.0)
    );
    assert!(
        matches!(b.loudness.current_snapshot().unwrap().track.gain, c::LoudnessKey::Valid { value, .. } if value.get() == 2.0)
    );
    worker.finish_shutdown().unwrap();
}
