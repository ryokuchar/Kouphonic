//! GPL-3.0-only. Minimal seek-publication authority delta.
use super::*;

struct EntryRevocation {
    allowed: Arc<AtomicBool>,
    armed: Arc<AtomicBool>,
}
impl bridge::Authority for EntryRevocation {
    fn validate(&mut self, _: &transport::worker::Segment) -> bridge::Result<()> {
        if !self.allowed.load(Ordering::Acquire) {
            return Err(bridge::Error {
                fault: transport::SourceFault::SourceChanged,
                diagnostic: bridge::Diagnostic {
                    cause: bridge::Cause::Stale,
                    os_code: None,
                    detail: "Revoked after successful entry observation".into(),
                },
            });
        }
        if self.armed.swap(false, Ordering::AcqRel) {
            self.allowed.store(false, Ordering::Release);
        }
        Ok(())
    }
}

#[test]
fn seek_repair_native_seek_error_precedes_late_revocation_and_remains_sticky() {
    let f = Fixture::new();
    let (data, _) = wav(1, 32, 1027);
    let allowed = Arc::new(AtomicBool::new(true));
    let armed = Arc::new(AtomicBool::new(false));
    let mut p = bridge::DecoderProvider::new(EntryRevocation {
        allowed: allowed.clone(),
        armed: armed.clone(),
    });
    let i = bridge::inspect(f.put("invalid-anchor", &data), Default::default()).unwrap();
    let d = decision(i.spec().unwrap());
    let s = p.register(i, stamp(), d).unwrap();
    let (cancel, _) = cancellation(&s);
    let mut source = p.open(&s, cancel).unwrap();
    armed.store(true, Ordering::Release);
    assert_eq!(
        source.seek(fence(&s), 1028),
        Err(transport::SourceFault::SeekLimit)
    );
    assert!(!allowed.load(Ordering::Acquire));
    assert_eq!(p.diagnostic(s.identity).unwrap().cause, bridge::Cause::Seek);
    allowed.store(true, Ordering::Release);
    let mut sink = Sink::new(&s);
    assert!(source.consume(fence(&s), &mut sink).is_err());
    assert!(sink.starts.is_empty());
    assert!(p.completion(s.identity).is_none());
    source.retire().unwrap();
}

#[test]
fn seek_repair_cancel_at_final_authority_observation_prevents_success() {
    struct CancelAtCompletion {
        armed: Arc<AtomicBool>,
        calls: Arc<AtomicU64>,
        control: std::rc::Rc<std::cell::RefCell<Option<Arc<transport::Control>>>>,
    }
    impl bridge::Authority for CancelAtCompletion {
        fn validate(&mut self, _: &transport::worker::Segment) -> bridge::Result<()> {
            if self.armed.load(Ordering::Acquire) && self.calls.fetch_add(1, Ordering::AcqRel) == 1
            {
                self.control.borrow().as_ref().unwrap().request(6).unwrap();
            }
            Ok(())
        }
    }
    let f = Fixture::new();
    let (data, _) = wav(1, 32, 1027);
    let armed = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicU64::new(0));
    let control = std::rc::Rc::new(std::cell::RefCell::new(None));
    let mut p = bridge::DecoderProvider::new(CancelAtCompletion {
        armed: armed.clone(),
        calls: calls.clone(),
        control: control.clone(),
    });
    let i = bridge::inspect(f.put("completion-cancel", &data), Default::default()).unwrap();
    let d = decision(i.spec().unwrap());
    let s = p.register(i, stamp(), d).unwrap();
    let (cancel, c) = cancellation(&s);
    *control.borrow_mut() = Some(c);
    let mut source = p.open(&s, cancel).unwrap();
    armed.store(true, Ordering::Release);
    assert_eq!(
        source.seek(fence(&s), 511),
        Err(transport::SourceFault::Canceled)
    );
    assert_eq!(calls.load(Ordering::Acquire), 2);
    assert_eq!(
        p.diagnostic(s.identity).unwrap().cause,
        bridge::Cause::Canceled
    );
    let mut sink = Sink::new(&s);
    assert!(source.consume(fence(&s), &mut sink).is_err());
    assert!(sink.starts.is_empty());
    assert!(p.completion(s.identity).is_none());
    source.retire().unwrap();
}

#[test]
fn seek_repair_pinned_metadata_success_rechecks_current_authority() {
    let f = Fixture::new();
    let (data, _) = wav(1, 32, 7);
    let allowed = Arc::new(AtomicBool::new(true));
    let armed = Arc::new(AtomicBool::new(false));
    let mut p = bridge::DecoderProvider::new(EntryRevocation {
        allowed: allowed.clone(),
        armed: armed.clone(),
    });
    let i = bridge::inspect(f.put("pinned-success", &data), Default::default()).unwrap();
    let d = decision(i.spec().unwrap());
    let s = p.register(i, stamp(), d).unwrap();
    let mut lease = p.pin(&s).unwrap();
    armed.store(true, Ordering::Release);
    assert_eq!(p.validate(&s), Err(transport::SourceFault::SourceChanged));
    allowed.store(true, Ordering::Release);
    armed.store(true, Ordering::Release);
    assert_eq!(lease.validate(), Err(transport::SourceFault::SourceChanged));
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(f.0.join("pinned-success"))
            .is_err()
    );
}

// GPL-3.0-only. Focused independent authority/initial-seek counterexamples.

#[test]
fn rereview_revoked_before_seek_is_sticky_and_does_not_reach_consumer() {
    let f = Fixture::new();
    let (data, _) = wav(1, 32, 1027);
    let allowed = Arc::new(AtomicBool::new(true));
    let mut p = bridge::DecoderProvider::new(Authority(allowed.clone()));
    let s = register(&mut p, f.put("pre-seek-revoked", &data));
    let (cancel, _) = cancellation(&s);
    let mut source = p.open(&s, cancel).unwrap();
    allowed.store(false, Ordering::Release);
    assert_eq!(
        source.seek(fence(&s), 511),
        Err(transport::SourceFault::SourceChanged)
    );
    allowed.store(true, Ordering::Release);
    let mut sink = Sink::new(&s);
    assert!(source.consume(fence(&s), &mut sink).is_err());
    assert!(sink.starts.is_empty());
    assert!(p.completion(s.identity).is_none());
    source.retire().unwrap();
}

#[test]
fn rereview_initial_seek_revalidates_before_committing_success() {
    struct RevokeAfterEntry {
        allowed: Arc<AtomicBool>,
        armed: Arc<AtomicBool>,
        calls: Arc<AtomicU64>,
    }
    impl bridge::Authority for RevokeAfterEntry {
        fn validate(&mut self, _: &transport::worker::Segment) -> bridge::Result<()> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if !self.allowed.load(Ordering::Acquire) {
                return Err(bridge::Error {
                    fault: transport::SourceFault::SourceChanged,
                    diagnostic: bridge::Diagnostic {
                        cause: bridge::Cause::Stale,
                        os_code: None,
                        detail: "Authority revoked after seek entry validation".into(),
                    },
                });
            }
            // Deterministic equivalent of revocation just after a successful
            // entry observation. It remains revoked through decoder open/seek.
            if self.armed.swap(false, Ordering::AcqRel) {
                self.allowed.store(false, Ordering::Release);
            }
            Ok(())
        }
    }
    let f = Fixture::new();
    let (data, _) = wav(1, 32, 1027);
    let allowed = Arc::new(AtomicBool::new(true));
    let armed = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicU64::new(0));
    let mut p = bridge::DecoderProvider::new(RevokeAfterEntry {
        allowed: allowed.clone(),
        armed: armed.clone(),
        calls: calls.clone(),
    });
    let i = bridge::inspect(f.put("late-seek-revoked", &data), Default::default()).unwrap();
    let d = decision(i.spec().unwrap());
    let s = p.register(i, stamp(), d).unwrap();
    let (cancel, _) = cancellation(&s);
    let mut source = p.open(&s, cancel).unwrap();
    let before = calls.load(Ordering::Relaxed);
    armed.store(true, Ordering::Release);
    let actual = source.seek(fence(&s), 511);
    let during = calls.load(Ordering::Relaxed) - before;
    assert!(!allowed.load(Ordering::Acquire));
    assert_eq!(p.validate(&s), Err(transport::SourceFault::SourceChanged));
    let mut sink = Sink::new(&s);
    let subsequent = source.consume(fence(&s), &mut sink);
    println!(
        "LATE_SEEK actual={actual:?} authority_checks_during_seek={during} later_consume={subsequent:?} callbacks={}",
        sink.starts.len()
    );
    assert!(sink.starts.is_empty());
    assert!(p.completion(s.identity).is_none());
    source.retire().unwrap();
    assert_eq!(actual, Err(transport::SourceFault::SourceChanged));
}
