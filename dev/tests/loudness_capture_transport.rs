use super::*;
use crate::{
    import_source,
    metadata::technical::{self, Probe},
    test_support::Sandbox,
};
use std::{
    thread,
    time::{Duration, Instant},
};

fn wait(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
}
fn facts(s: &Sandbox) -> Facts {
    let path = s.paths.root().join("fixture.wav");
    crate::import::tests::tagged_wav(&path, "Capture transport fixture");
    let source = import_source::identify(&path).unwrap();
    let inspection = crate::decoder_provider::inspect(
        source.clone(),
        crate::decoder_core::Cancellation::default(),
    )
    .unwrap();
    Facts::from_symphonia(&source, inspection.technical().unwrap()).unwrap()
}
#[test]
fn capture_transport_close_drains_both_typed_pending_replies() {
    let sandbox = Sandbox::new("capture-transport-close");
    let f = facts(&sandbox);
    let track = TrackId::new(1).unwrap();
    let m = Mailbox::default();
    let (reply, rx) = mpsc::sync_channel(1);
    m.work.lock().unwrap().1 = Some(Work {
        track,
        facts: f.clone(),
        reply: ProofReply::Check(reply),
    });
    m.close();
    assert!(matches!(rx.recv().unwrap(), Err(LibraryError::Closed)));
    assert!(m.take().is_none());
    assert!(m.work.lock().unwrap().0);
    let m = Mailbox::default();
    let (reply, rx) = mpsc::sync_channel(1);
    m.work.lock().unwrap().1 = Some(Work {
        track,
        facts: f,
        reply: ProofReply::Capture(reply),
    });
    m.close();
    assert!(matches!(rx.recv().unwrap(), Err(LibraryError::Closed)));
    assert!(m.take().is_none());
    assert!(m.work.lock().unwrap().0);
}
#[test]
fn capture_transport_shared_reservation_owner_error_and_channel_close() {
    for capture in [false, true] {
        for disconnect in [false, true] {
            let sandbox = Sandbox::new("capture-transport-reservation");
            let f = facts(&sandbox);
            let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
            let client = worker.playback_authority();
            // Hold the SQL wake gate, then inspect/service the real typed transport
            // as a controlled owner. No invented successful SQL proof is returned.
            let gate = client.control.gate.lock().unwrap();
            let caller = client.clone();
            let owned = f.clone();
            let job = thread::spawn(move || {
                if capture {
                    caller.capture(TrackId::new(1).unwrap(), &owned).map(|_| ())
                } else {
                    caller.check(TrackId::new(1).unwrap(), &owned).map(|_| ())
                }
            });
            wait(|| client.control.proof.work.lock().unwrap().1.is_some());
            assert!(client.control.proof.busy.load(Ordering::Acquire));
            assert!(matches!(
                client.check(TrackId::new(1).unwrap(), &f),
                Err(LibraryError::InvalidSource)
            ));
            assert!(matches!(
                client.capture(TrackId::new(1).unwrap(), &f),
                Err(LibraryError::InvalidSource)
            ));
            let work = client.control.proof.take().unwrap();
            assert_eq!(work.track, TrackId::new(1).unwrap());
            assert_eq!(work.facts, f);
            match work.reply {
                ProofReply::Register(_, _) => {
                    panic!("Unexpected registration in check/capture fixture")
                }
                ProofReply::Check(reply) => {
                    assert!(!capture);
                    if disconnect {
                        drop(reply);
                    } else {
                        reply.send(Err(LibraryError::Closed)).unwrap();
                    }
                }
                ProofReply::Capture(reply) => {
                    assert!(capture);
                    if disconnect {
                        drop(reply);
                    } else {
                        reply.send(Err(LibraryError::Closed)).unwrap();
                    }
                }
            }
            assert!(client.control.proof.busy.load(Ordering::Acquire));
            drop(gate);
            let result = job.join().unwrap();
            assert!(if disconnect {
                matches!(result, Err(LibraryError::WorkerPanicked))
            } else {
                matches!(result, Err(LibraryError::Closed))
            });
            assert!(!client.control.proof.busy.load(Ordering::Acquire));
            worker.shutdown().unwrap();
        }
    }
}
struct RealProbe;
impl Probe for RealProbe {
    fn probe(
        &self,
        source: &import_source::IdentifiedSource,
        cancel: &AtomicBool,
    ) -> Result<Facts, technical::ProbeError> {
        if cancel.load(Ordering::Acquire) {
            return Err(technical::ProbeError::Canceled);
        }
        let inspection = crate::decoder_provider::inspect(
            source.clone(),
            crate::decoder_core::Cancellation::default(),
        )
        .map_err(|_| technical::ProbeError::Backend)?;
        Facts::from_symphonia(
            source,
            inspection
                .technical()
                .ok_or(technical::ProbeError::Backend)?,
        )
    }
}
#[test]
fn capture_transport_actual_sql_capture_and_original_check() {
    let sandbox = Sandbox::new("capture-transport-sql");
    let f = facts(&sandbox);
    let path = sandbox.paths.root().join("fixture.wav");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(RealProbe)).unwrap();
    let id = worker
        .try_import_source_with_mapping(
            crate::worker::SourceKind::File,
            &path,
            crate::metadata::text::Mapping::defaults(1).unwrap(),
        )
        .unwrap();
    wait(|| {
        let p = worker.import_progress();
        p.request_id == id && p.retired
    });
    assert_eq!(worker.import_progress().errors, 0);
    let client = worker.playback_authority();
    let before = client.proof_queries();
    let capture = client.capture(TrackId::new(1).unwrap(), &f).unwrap();
    assert_eq!(client.proof_queries(), before + 1);
    assert_eq!(capture.database_revision, client.generation());
    assert_eq!(
        capture.loudness.availability,
        crate::eq_contract::LoudnessAvailability::Available
    );
    assert!(capture.loudness.current_snapshot().is_some());
    let revision: u64 = client.check(TrackId::new(1).unwrap(), &f).unwrap();
    assert_eq!(revision, capture.database_revision);
    assert_eq!(client.proof_queries(), before + 2);
    let mut changed = f;
    changed.modified_ns += 1;
    assert!(matches!(
        client.capture(TrackId::new(1).unwrap(), &changed),
        Err(LibraryError::InvalidSource)
    ));
    assert!(matches!(
        client.check(TrackId::new(1).unwrap(), &changed),
        Err(LibraryError::InvalidSource)
    ));
    worker.shutdown().unwrap();
    assert!(!client.control.proof.busy.load(Ordering::Acquire));
    assert!(matches!(
        client.capture(TrackId::new(1).unwrap(), &changed),
        Err(LibraryError::InvalidSource)
    ));
    assert!(matches!(
        client.check(TrackId::new(1).unwrap(), &changed),
        Err(LibraryError::InvalidSource)
    ));
}
