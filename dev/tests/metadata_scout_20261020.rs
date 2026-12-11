// GPL-3.0-only. Discovery controls included only in a fresh frozen source copy.
use crate::{import::ImportProgress, metadata::text, test_support::Sandbox, worker::{LibraryWorker, SourceId, SourceKind}};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

struct RealProbe;
impl crate::metadata::technical::Probe for RealProbe {
    fn probe(&self, source: &crate::import_source::IdentifiedSource, cancel: &AtomicBool) -> Result<crate::metadata::technical::Facts, crate::metadata::technical::ProbeError> {
        use crate::metadata::technical::{Facts, ProbeError};
        if cancel.load(Ordering::Acquire) { return Err(ProbeError::Canceled); }
        let inspection = crate::decoder_provider::inspect(source.clone(), crate::decoder_core::Cancellation::default()).map_err(|_| ProbeError::Backend)?;
        Facts::from_symphonia(source, inspection.technical().ok_or(ProbeError::Backend)?)
    }
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !predicate() { assert!(start.elapsed().as_secs() < 15); std::thread::yield_now(); }
}
fn retired(worker: &LibraryWorker, id: u64) -> ImportProgress {
    wait(|| { let p = worker.import_progress(); p.request_id == id && p.retired });
    worker.import_progress()
}
fn details(worker: &LibraryWorker) -> crate::worker::MetadataDetails {
    worker.try_metadata_details(crate::query::TrackId::new(1).unwrap(), 0, None, 70).unwrap();
    let mut result = None;
    wait(|| { result = worker.poll_metadata_details(); result.is_some() });
    let crate::worker::DetailsResponse::Page(page) = result.unwrap().result.unwrap() else { panic!("Expected current page") };
    page
}

#[test]
fn scout_live_hardlink_cannot_rescue_refresh_from_first_membership() {
    for replaced in [false, true] {
        let sandbox = Sandbox::new("metadata-scout-live-alias");
        let first = sandbox.paths.root().join("first.wav");
        let alias = sandbox.paths.root().join("alias.wav");
        crate::import::tests::tagged_wav(&first, "Shared original");
        std::fs::hard_link(&first, &alias).unwrap();
        let bytes = std::fs::read(&alias).unwrap();
        let original = crate::import_source::identify(&alias).unwrap();
        assert_eq!(original.path_key, crate::import_source::identify(&first).unwrap().path_key);
        let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        worker.install_technical_probe(Arc::new(RealProbe)).unwrap();
        for path in [&first, &alias] {
            let p = retired(&worker, worker.try_import_source_with_mapping(SourceKind::File, path, text::Mapping::defaults(1).unwrap()).unwrap());
            assert_eq!(p.errors, 0);
        }
        std::fs::remove_file(&first).unwrap();
        if replaced { crate::import::tests::tagged_wav(&first, "Different object"); }
        assert_eq!(original.path_key, crate::import_source::identify(&alias).unwrap().path_key);
        let p = retired(&worker, worker.try_refresh_metadata(text::Mapping::defaults(2).unwrap()).unwrap());
        let page = details(&worker);
        println!("LIVE_ALIAS replaced={replaced} status={:?} processed={} target={} committed={} errors={} offline={} stale={} applied={:?} attempt={:?}", p.status,p.processed,p.target,p.committed,p.errors,p.offline,p.stale,page.applied_mapping_revision,page.attempt_status);
        // Red-case confirmation: this green control records the current defect.
        assert_eq!((p.processed,p.target,p.committed,p.errors), (1,1,0,1));
        assert_eq!((p.offline,p.stale), if replaced { (0,1) } else { (1,0) });
        assert_eq!(page.applied_mapping_revision, Some(1));
        worker.try_remove_source(SourceId::new(1).unwrap(), Some(crate::query::TrackId::new(1).unwrap()), 71).unwrap();
        let mut removal = None;
        wait(|| { removal = worker.poll_source_result(); removal.is_some() });
        let crate::worker::SourceResponse::Removed(removed) = removal.unwrap().result.unwrap() else { panic!("Expected removal") };
        assert_eq!(removed.deleted_tracks, 0);
        assert!(removed.watched_track_available);
        let recovered = retired(&worker, worker.try_refresh_metadata(text::Mapping::defaults(3).unwrap()).unwrap());
        assert_eq!((recovered.committed,recovered.errors,recovered.target), (1,0,1));
        assert_eq!(details(&worker).applied_mapping_revision, Some(3));
        println!("LIVE_ALIAS_CONTROL replaced={replaced}: removing only obsolete registration permits same object to refresh; target=1 committed=1 errors=0");
        worker.shutdown().unwrap();
        assert_eq!(std::fs::read(alias).unwrap(), bytes);
    }
}
