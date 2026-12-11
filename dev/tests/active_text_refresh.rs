//! Generated current-schema reread regression; the Busy technical port is a fake.
//! Actual active/paused application ownership is covered by its separate controls.
use super::*;
use crate::{
    metadata::technical as tech,
    query::TrackId,
    test_support::Sandbox,
    worker::{
        LibraryWorker,
        metadata::{DetailsResponse, MetadataDetails},
    },
};
use std::{sync::atomic::AtomicUsize, time::Instant};

struct BusyProbe {
    busy: AtomicBool,
    calls: AtomicUsize,
}
impl tech::Probe for BusyProbe {
    fn probe(
        &self,
        source: &IdentifiedSource,
        cancel: &AtomicBool,
    ) -> Result<tech::Facts, tech::ProbeError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        if cancel.load(Ordering::Acquire) {
            return Err(tech::ProbeError::Canceled);
        }
        if self.busy.load(Ordering::Acquire) {
            return Err(tech::ProbeError::Busy);
        }
        // Synthetic header-only service, not an actual decoder or text parser.
        let mut reader = metadata::reader::Reader::open_source(source, cancel)
            .map_err(|_| tech::ProbeError::Io)?;
        let header = metadata::admission::admit_playback(&mut reader, cancel)
            .map_err(|_| tech::ProbeError::Backend)?;
        tech::Facts::new(
            source,
            tech::Stream {
                backend: tech::Backend::Symphonia,
                container: tech::Container::Wave,
                codec: tech::Codec::Pcm,
                profile: 0,
                stream_id: 0,
                stream_index: 0,
                stream_count: 1,
                default_audio_count: 0,
                sample_rate: header.rate,
                channel_mask: match header.channels {
                    1 => 4,
                    2 => 3,
                    _ => panic!("Generated mono/stereo only"),
                },
                native: tech::Native::Integer {
                    signed: true,
                    container_bits: header.bits as u8,
                    valid_bits: header.bits as u8,
                },
                total_kind: tech::TotalKind::Declared,
                total_frames: Some(header.duration_frames),
                trim: tech::Trim::None,
                timebase_num: 1,
                timebase_den: u64::from(header.rate),
                capability_revision: 5,
                spec_revision: 1,
            },
        )
    }
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !predicate() {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
}
fn finished(worker: &LibraryWorker, id: u64) -> ImportProgress {
    let mut progress = ImportProgress::default();
    wait(|| {
        progress = worker.import_progress();
        progress.request_id == id && progress.retired
    });
    progress
}
fn details(worker: &LibraryWorker) -> MetadataDetails {
    worker
        .try_metadata_details(TrackId::new(1).unwrap(), 0, None, 17)
        .unwrap();
    let mut result = None;
    wait(|| {
        result = worker.poll_metadata_details();
        result.is_some()
    });
    let DetailsResponse::Page(page) = result.unwrap().result.unwrap() else {
        panic!("Current membership/details disappeared")
    };
    page
}
fn artist(page: &MetadataDetails) -> Option<&str> {
    page.field_values.as_ref().expect("Current Details field bridge")
        .iter()
        .find(|v| v.field == crate::library_fields::FieldId::ARTIST)
        .map(|v| v.value.text.as_str())
}

#[test]
fn unchanged_text_reread_avoids_busy_probe_changed_object_reprobes_and_keeps_last_good() {
    let sandbox = Sandbox::new("active-text-reread");
    let path = sandbox.paths.root().join("generated.wav");
    crate::import::tests::tagged_wav(&path, "Original");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let probe = Arc::new(BusyProbe {
        busy: AtomicBool::new(false),
        calls: AtomicUsize::new(0),
    });
    worker.install_technical_probe(probe.clone()).unwrap();
    let imported = finished(&worker, worker.try_import(&path).unwrap());
    assert_eq!(
        (imported.status, imported.committed, imported.errors),
        (ImportStatus::Completed, 1, 0)
    );
    assert_eq!(probe.calls.load(Ordering::Acquire), 1);
    let original = std::fs::read(&path).unwrap();
    let original_details = details(&worker);
    super::tests::assert_bridge_values(&original_details, &[(crate::library_fields::FieldId::TITLE, "Original", "INAM")]);
    let mapping = metadata::text::Mapping::new(
        2,
        vec![
            metadata::text::Selector::new(metadata::text::Family::RiffInfo, "INAM", None).unwrap(),
        ],
    )
    .unwrap();
    probe.busy.store(true, Ordering::Release);
    let refreshed = finished(&worker, worker.try_refresh_metadata(mapping).unwrap());
    assert_eq!(
        (refreshed.status, refreshed.parsed, refreshed.errors),
        (ImportStatus::Completed, 1, 0)
    );
    assert_eq!(
        probe.calls.load(Ordering::Acquire),
        1,
        "Unchanged text reread called technical decoder port"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let good = details(&worker);
    assert_eq!(good.applied_mapping_revision, Some(2));
    assert_eq!(good.applied_file_bytes, original_details.applied_file_bytes);
    assert_eq!(
        good.applied_modified_ns,
        original_details.applied_modified_ns
    );
    assert_eq!(artist(&good), Some("Original"));
    super::tests::assert_bridge_values(&good, &[
        (crate::library_fields::FieldId::TITLE, "Original", "INAM"),
        (crate::library_fields::FieldId::ARTIST, "Original", "INAM"),
    ]);
    // Both original observations have now been compared; retire that reply
    // before asking for another of the two bounded Details slots.
    drop(original_details);

    crate::import::tests::tagged_wav(&path, "Changed longer title");
    let changed = std::fs::read(&path).unwrap();
    assert_ne!(original.len(), changed.len());
    let failed = finished(
        &worker,
        worker
            .try_refresh_metadata(metadata::text::Mapping::defaults(3).unwrap())
            .unwrap(),
    );
    assert_eq!(
        (
            failed.status,
            failed.parsed,
            failed.errors,
            failed.last_issue
        ),
        (ImportStatus::Incomplete, 0, 1, ImportIssue::TechnicalBusy)
    );
    assert_eq!(
        probe.calls.load(Ordering::Acquire),
        2,
        "Changed observation reused stale technical facts"
    );
    let retained = details(&worker);
    assert_eq!(retained.applied_mapping_revision, Some(2));
    assert_eq!(retained.snapshot_revision, good.snapshot_revision);
    assert_eq!(artist(&retained), Some("Original"));
    assert_eq!(super::tests::bridge_values(&retained), super::tests::bridge_values(&good));
    assert_eq!(retained.applied_file_bytes, good.applied_file_bytes);
    assert_eq!(retained.attempt_status, Some(AttemptStatus::Failed));
    assert_eq!(std::fs::read(&path).unwrap(), changed);

    drop(retained);
    drop(good);
    probe.busy.store(false, Ordering::Release);
    let recovered = finished(
        &worker,
        worker
            .try_refresh_metadata(metadata::text::Mapping::defaults(4).unwrap())
            .unwrap(),
    );
    assert_eq!(
        (recovered.status, recovered.committed, recovered.errors),
        (ImportStatus::Completed, 1, 0)
    );
    assert_eq!(probe.calls.load(Ordering::Acquire), 3);
    let current = details(&worker);
    assert_eq!(current.applied_mapping_revision, Some(4));
    super::tests::assert_bridge_values(&current, &[(crate::library_fields::FieldId::TITLE, "Changed longer title", "INAM")]);
    assert_eq!(current.applied_file_bytes, Some(changed.len() as u64));
    assert_eq!(std::fs::read(&path).unwrap(), changed);
    worker.shutdown().unwrap();
}

fn cached_fixture(label: &str) -> (Sandbox, std::path::PathBuf, LibraryWorker, Arc<BusyProbe>) {
    let sandbox = Sandbox::new(label);
    let path = sandbox.paths.root().join("generated.wav");
    crate::import::tests::tagged_wav(&path, "Original");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let probe = Arc::new(BusyProbe {
        busy: AtomicBool::new(false),
        calls: AtomicUsize::new(0),
    });
    worker.install_technical_probe(probe.clone()).unwrap();
    assert_eq!(
        finished(&worker, worker.try_import(&path).unwrap()).committed,
        1
    );
    super::tests::assert_bridge_values(&details(&worker), &[(crate::library_fields::FieldId::TITLE, "Original", "INAM")]);
    probe.busy.store(true, Ordering::Release);
    (sandbox, path, worker, probe)
}
fn assert_last_good(actual: &MetadataDetails, expected: &MetadataDetails) {
    assert_eq!(
        actual.applied_mapping_revision,
        expected.applied_mapping_revision
    );
    assert_eq!(actual.snapshot_revision, expected.snapshot_revision);
    assert_eq!(actual.applied_file_bytes, expected.applied_file_bytes);
    assert_eq!(actual.applied_modified_ns, expected.applied_modified_ns);
    assert_eq!(artist(actual), artist(expected));
    assert_eq!(super::tests::bridge_values(actual), super::tests::bridge_values(expected));
}

#[test]
fn cached_text_reread_cancel_before_sql_keeps_last_good_and_busy_until_retirement() {
    let (_sandbox, path, worker, probe) = cached_fixture("cached-reread-cancel");
    let original = std::fs::read(&path).unwrap();
    let old = details(&worker);
    let (_, control) = worker.import_test_owners();
    let held = control.refresh_commit_gate.arm();
    let request = worker
        .try_refresh_metadata(metadata::text::Mapping::new(2, vec![]).unwrap())
        .unwrap();
    wait(|| control.refresh_commit_gate.reached.load(Ordering::Acquire));
    assert_eq!(
        probe.calls.load(Ordering::Acquire),
        1,
        "Cached reread constructed a decoder"
    );
    assert!(worker.cancel_metadata_refresh(request));
    assert!(!worker.import_progress().retired);
    assert_eq!(
        worker.try_refresh_metadata(metadata::text::Mapping::defaults(3).unwrap()),
        Err(Admission::ImportBusy)
    );
    assert_eq!(
        worker.try_remove_source(crate::worker::SourceId::new(1).unwrap(), None, 23),
        Err(Admission::ImportBusy)
    );
    drop(held);
    let canceled = finished(&worker, request);
    assert_eq!(
        (canceled.status, canceled.processed, canceled.committed),
        (ImportStatus::Cancelled, 0, 0)
    );
    let retained = details(&worker);
    assert_last_good(&retained, &old);
    assert_eq!(
        retained.attempted_mapping_revision,
        old.attempted_mapping_revision
    );
    assert_eq!(probe.calls.load(Ordering::Acquire), 1);
    assert_eq!(std::fs::read(&path).unwrap(), original);
    worker.shutdown().unwrap();
}

#[test]
fn cached_target_changed_or_replaced_before_pin_cannot_publish_selected_text() {
    for replacement in [false, true] {
        let (_sandbox, path, worker, probe) = cached_fixture("cached-reread-stale");
        let old = details(&worker);
        let (_, control) = worker.import_test_owners();
        let gate = control.hold_refresh_for_test(0);
        let held = gate.arm();
        let request = worker
            .try_refresh_metadata(metadata::text::Mapping::new(2, vec![]).unwrap())
            .unwrap();
        wait(|| control.refresh_gate.reached.load(Ordering::Acquire));
        // This boundary follows the SQL target/cache capture but precedes the
        // verified source pin. Only these owned generated fixtures are changed.
        if replacement {
            std::fs::rename(&path, path.with_extension("retained-fixture")).unwrap();
            crate::import::tests::tagged_wav(&path, "Original");
        } else {
            crate::import::tests::tagged_wav(&path, "Changed longer title");
        }
        drop(held);
        let stale = finished(&worker, request);
        assert_eq!(
            (stale.status, stale.committed),
            (ImportStatus::Incomplete, 0)
        );
        let retained = details(&worker);
        assert_last_good(&retained, &old);
        if replacement {
            assert_eq!(
                probe.calls.load(Ordering::Acquire),
                1,
                "Replacement key must require ordinary ingestion"
            );
            assert_eq!(retained.attempt_status, Some(AttemptStatus::SourceChanged));
            assert_eq!(stale.stale, 1);
        } else {
            assert_eq!(
                probe.calls.load(Ordering::Acquire),
                2,
                "Changed observation must call the real probe port"
            );
            assert_eq!(stale.last_issue, ImportIssue::TechnicalBusy);
            assert_eq!(retained.attempt_status, Some(AttemptStatus::Failed));
        }
        worker.shutdown().unwrap();
    }
}
