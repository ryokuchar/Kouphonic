// GPL-3.0-only. Snapshot-only post-COMMIT/pre-reply barrier; no production edits.
use super::*;
use crate::{metadata::technical as tech,test_support::Sandbox,worker::{LibraryWorker,DetailsResponse}};
use std::sync::OnceLock;
static ARMED:AtomicBool=AtomicBool::new(false);
static GATE:OnceLock<Arc<crate::playback::device::DeviceTestGate>>=OnceLock::new();
fn gate()->Arc<crate::playback::device::DeviceTestGate>{GATE.get_or_init(Arc::default).clone()}
pub(super) fn before_reply(reply:&ImportReply) {
    if matches!(reply.result,Ok(Reply::Done(1)))&&ARMED.swap(false,Ordering::AcqRel){gate().pass();}
}
fn wait(mut p:impl FnMut()->bool){let deadline=std::time::Instant::now()+Duration::from_secs(10);while !p(){assert!(std::time::Instant::now()<deadline);thread::yield_now();}}
struct Probe;
impl tech::Probe for Probe {
    fn probe(&self,s:&IdentifiedSource,c:&AtomicBool)->Result<tech::Facts,tech::ProbeError>{
        if c.load(Ordering::Acquire){return Err(tech::ProbeError::Canceled)}
        let inspected=crate::decoder_provider::inspect(s.clone(),Default::default()).map_err(|_|tech::ProbeError::Backend)?;
        tech::Facts::from_symphonia(s,inspected.technical().ok_or(tech::ProbeError::Backend)?)
    }
}
#[test]
fn pass02_committed_prefix_cancel_and_shutdown_before_scanner_reply() {
    for shutdown in [false,true] {
        let s=Sandbox::new("pass02-commit-prefix");let music=s.paths.root().join("music");std::fs::create_dir(&music).unwrap();
        for n in 0..2 {crate::import::tests::tagged_wav(&music.join(format!("{n}.wav")),"Original");}
        let mut w=LibraryWorker::start(s.paths.clone()).unwrap();w.install_technical_probe(Arc::new(Probe)).unwrap();
        let id=w.try_import(&music).unwrap();wait(||{let p=w.import_progress();p.request_id==id&&p.retired});assert_eq!(w.import_progress().committed,2);
        let g=gate();let held=g.arm();ARMED.store(true,Ordering::Release);
        let id=w.try_refresh_metadata(metadata::text::Mapping::new(2,vec![]).unwrap()).unwrap();wait(||g.reached.load(Ordering::Acquire));
        // The transaction committed its snapshot and metadata_job prefix, but
        // the scanner's owning reply has not been delivered.
        assert_eq!(w.metadata_refresh_progress().processed,0);
        if shutdown {
            w.request_shutdown();wait(||w.metadata_refresh_progress().retired);
        }else{
            assert!(w.cancel_metadata_refresh(id));assert!(!w.metadata_refresh_progress().retired);
        }
        drop(held);
        if !shutdown {wait(||w.metadata_refresh_progress().retired);}
        let final_progress=w.metadata_refresh_progress();
        if !shutdown {assert_eq!((final_progress.status,final_progress.processed,final_progress.committed),(ImportStatus::Cancelled,1,1));
            w.try_metadata_refresh_summary(123).unwrap();let mut r=None;wait(||{r=w.poll_metadata_details();r.is_some()});let DetailsResponse::Summary(Some(summary))=r.unwrap().result.unwrap() else {panic!("Missing summary")};assert_eq!((summary.status,summary.processed,summary.committed),(2,1,1));
        }
        w.request_shutdown();w.finish_shutdown().unwrap();assert_eq!(w.metrics().open_files,0);drop(w);
        let db=Database::open(s.paths.clone()).unwrap();let summary=db.metadata_summary().unwrap().unwrap();
        assert_eq!((summary.target,summary.processed,summary.committed),(2,1,1));assert_eq!(summary.status,if shutdown {4}else{2});
        let first=db.metadata_details(crate::query::TrackId::new(1).unwrap(),0,None).unwrap().unwrap();
        let second=db.metadata_details(crate::query::TrackId::new(2).unwrap(),0,None).unwrap().unwrap();
        assert_eq!(first.applied_mapping_revision,Some(2));assert_eq!(second.applied_mapping_revision,Some(1));
        println!("PREFIX shutdown={shutdown} live_status={:?} live_processed={} live_committed={} live_errors={} restart_status={} restart_processed={} restart_committed={} applied_mappings=2,1",final_progress.status,final_progress.processed,final_progress.committed,final_progress.errors,summary.status,summary.processed,summary.committed);
        db.close().unwrap();
    }
}
