//! Generated WAVs through actual provider inspection, import worker and SQL.
use super::*;
use crate::metadata::technical::Probe;
use crate::{
    metadata::loudness,
    test_support::Sandbox,
    worker::{LibraryWorker, SourceKind},
};
use std::sync::Arc;
struct RealProbe;
impl metadata::technical::Probe for RealProbe {
    fn probe(
        &self,
        source: &IdentifiedSource,
        cancel: &AtomicBool,
    ) -> Result<metadata::technical::Facts, metadata::technical::ProbeError> {
        if cancel.load(Ordering::Acquire) {
            return Err(metadata::technical::ProbeError::Canceled);
        }
        let inspected = crate::decoder_provider::inspect(
            source.clone(),
            crate::decoder_core::Cancellation::default(),
        )
        .map_err(|_| metadata::technical::ProbeError::Backend)?;
        metadata::technical::Facts::from_symphonia(
            source,
            inspected
                .technical()
                .ok_or(metadata::technical::ProbeError::Backend)?,
        )
    }
}
fn wait(worker: &LibraryWorker, id: u64) -> ImportProgress {
    let start = std::time::Instant::now();
    loop {
        let p = worker.import_progress();
        if p.request_id == id && p.retired {
            return p;
        }
        assert!(start.elapsed() < Duration::from_secs(20));
        thread::yield_now();
    }
}
fn tagged(path: &std::path::Path, gain: &str) {
    crate::import::tests::tagged_wav(path, "Generated loudness fixture");
    let mut bytes = std::fs::read(path).unwrap();
    let tag = crate::metadata::loudness::tests::id3(4, 3, &[("REPLAYGAIN_TRACK_GAIN", gain)]);
    bytes.extend(b"id3 ");
    bytes.extend((tag.len() as u32).to_le_bytes());
    bytes.extend(&tag);
    if tag.len() % 2 != 0 {
        bytes.push(0);
    }
    let n = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&n.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
}
#[test]
fn loudness_import_shared_alias_unchanged_then_refresh_uses_pinned_live_object() {
    let sandbox = Sandbox::new("loudness-import-alias");
    let first = sandbox.paths.root().join("first.wav");
    let alias = sandbox.paths.root().join("alias.wav");
    tagged(&first, "-7");
    std::fs::hard_link(&first, &alias).unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(RealProbe)).unwrap();
    let p = wait(
        &worker,
        worker
            .try_import_source_with_mapping(
                SourceKind::File,
                &first,
                metadata::text::Mapping::defaults(1).unwrap(),
            )
            .unwrap(),
    );
    assert_eq!(p.errors, 0);
    let p = wait(
        &worker,
        worker
            .try_import_source_with_mapping(
                SourceKind::File,
                &alias,
                metadata::text::Mapping::defaults(1).unwrap(),
            )
            .unwrap(),
    );
    assert_eq!(p.unchanged, 1);
    assert_eq!(p.parsed, 0);
    std::fs::remove_file(&first).unwrap();
    let p = wait(
        &worker,
        worker
            .try_refresh_metadata(metadata::text::Mapping::defaults(2).unwrap())
            .unwrap(),
    );
    assert_eq!(p.processed, 1);
    assert_eq!(p.committed, 1);
    worker.shutdown().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let source = import_source::identify(&alias).unwrap();
    let facts = RealProbe.probe(&source, &AtomicBool::new(false)).unwrap();
    let id = crate::query::TrackId::new(1).unwrap();
    let captured = db.capture_loudness(id, &facts).unwrap();
    assert_eq!(
        captured.availability,
        crate::eq_contract::LoudnessAvailability::Available
    );
    let snapshot = captured.current_snapshot().unwrap();
    assert!(
        matches!(snapshot.track.gain,crate::eq_contract::LoudnessKey::Valid{value,..}if value.get()==-7.0)
    );
    let encoded = loudness::encode(snapshot).unwrap();
    assert!(encoded.as_bytes().len() <= 1024);
    db.close().unwrap();
}
