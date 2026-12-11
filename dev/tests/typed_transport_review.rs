// GPL-3.0-only. Independent controls reuse the author's synthetic descriptors;
// only review_* functions are selected, without repeating the author/DSP suite.
include!("typed_transport.rs");

struct RetireGateSource {
    inner: Box<dyn Source>,
    entered: std::sync::mpsc::SyncSender<()>,
    release: std::sync::mpsc::Receiver<()>,
    once: bool,
}
impl Source for RetireGateSource {
    fn decode_generation(&self) -> u64 {
        self.inner.decode_generation()
    }
    fn consume(
        &mut self,
        expected: t::worker::SourceFence,
        sink: &mut dyn t::worker::ChunkConsumer,
    ) -> Result<t::worker::ReadStatus, t::worker::ReadFailure> {
        self.inner.consume(expected, sink)
    }
    fn seek(&mut self, fence: t::worker::SourceFence, anchor: u64) -> Result<(), t::SourceFault> {
        self.inner.seek(fence, anchor)
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        if !self.once {
            self.once = true;
            self.entered.send(()).unwrap();
            self.release.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        self.inner.retire()
    }
}
struct RetireGateFactory {
    inner: Factory,
    entered: std::sync::mpsc::SyncSender<()>,
    release: Option<std::sync::mpsc::Receiver<()>>,
}
impl Provider for RetireGateFactory {
    fn validate(&mut self, s: &Segment) -> Result<(), t::SourceFault> {
        self.inner.validate(s)
    }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        self.inner.pin(s)
    }
    fn open(&mut self, s: &Segment, c: t::Cancellation) -> Result<Box<dyn Source>, t::SourceFault> {
        Ok(Box::new(RetireGateSource {
            inner: self.inner.open(s, c)?,
            entered: self.entered.clone(),
            release: self.release.take().unwrap(),
            once: false,
        }))
    }
}

#[test]
fn review_terminal_eof_during_held_retirement_is_not_starvation() {
    let a = segment(1, 129, pcm::NativeSample::F64, 48000, tuple(pcm::Encoding::Float64));
    let (writer, mut renderer, control) = t::transport(
        &a.decision,
        t::Fence { epoch: 1, device: 1, session: 1, settings: 7 },
        128, 128,
    ).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let worker_log = log.clone();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::sync_channel(1);
    let producer = std::thread::spawn(move || {
        let factory = RetireGateFactory {
            inner: Factory { log: worker_log, error: None, stale: Arc::new(AtomicBool::new(false)) },
            entered: entered_tx, release: Some(release_rx),
        };
        let mut w = Worker::new(factory, writer);
        w.start(a, None).unwrap();
        let time = Time::new();
        loop {
            if matches!(w.pump(&time).unwrap(), Progress::ProducedEnd(_)) {
                break;
            }
        }
        stop_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        w.retire().unwrap();
    });
    entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    // The worker is in real Source::retire after verified EOF and final flush.
    // Render has all 129 content frames, with no successor and no missing PCM.
    let mut d = Fake::default();
    let first = renderer.service(&mut d, 128, unity());
    d.ticks = 128;
    let tail = renderer.service(&mut d, 128, unity());
    d.ticks = 257;
    let terminal = renderer.poll(&mut d);
    let underruns = renderer.underruns;
    // Always release and join original ownership before assertions can unwind.
    release_tx.send(()).unwrap();
    control.request(2).unwrap();
    let paused = renderer.quiesce(&mut d);
    stop_tx.send(()).unwrap();
    producer.join().unwrap();
    assert_eq!(first, Ok(128));
    assert_eq!(tail, Ok(1));
    assert!(paused.is_ok());
    assert!(log.lock().unwrap().contains(&"unpin1".into()));
    println!("verified_eof_held_retirement: poll={terminal:?} underruns={underruns}");
    assert!(terminal.is_ok(), "verified final content must not become fatal starvation");
    assert_eq!(underruns, 0, "normal terminal padding must not count as starvation");
}

#[test]
fn review_complete_short_final_tail_remains_terminal_after_retirement() {
    let a = segment(1, 129, pcm::NativeSample::F64, 48000, tuple(pcm::Encoding::Float64));
    let (mut w, mut r, c, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    assert_eq!(r.service(&mut d, 128, unity()), Ok(128));
    d.ticks = 128;
    assert_eq!(r.service(&mut d, 128, unity()), Ok(1));
    d.ticks = 257;
    let cursor = r.poll(&mut d).unwrap();
    assert!(cursor.ended);
    assert_eq!(cursor.source_frame, 129);
    assert_eq!(r.underruns, 0);
    c.request(2).unwrap();
    r.quiesce(&mut d).unwrap();
    w.retire().unwrap();
}

#[test]
fn review_one_clock_observation_crosses_both_ends_without_early_lease_release() {
    let a = segment(1, 577, pcm::NativeSample::F32, 48000, tuple(pcm::Encoding::Float64));
    let b = segment(2, 100, pcm::NativeSample::F64, 48000, tuple(pcm::Encoding::Float64));
    let (mut w, mut r, c, time, log, _) = setup(&a, 256);
    w.next(b.clone()).unwrap();
    let events = fill(&mut w, &time);
    assert!(events.contains(&Progress::CommittedNext(b.identity)));
    assert!(events.contains(&Progress::ProducedEnd(b.identity)));
    let mut d = Fake::default();
    for n in [256, 256, 165] {
        assert_eq!(r.service(&mut d, n, unity()), Ok(n));
    }
    w.pump(&time).unwrap();
    assert!(!log.lock().unwrap().iter().any(|s| s.starts_with("unpin")));
    d.ticks = 677;
    let cursor = r.poll(&mut d).unwrap();
    assert_eq!(cursor.identity, Some(b.identity));
    assert_eq!(cursor.source_frame, 100);
    assert!(cursor.ended);
    w.pump(&time).unwrap();
    let events = log.lock().unwrap().clone();
    for name in ["unpin1", "unpin2"] {
        assert_eq!(events.iter().filter(|s| s.as_str() == name).count(), 1);
    }
    assert_eq!(r.underruns, 0);
    c.request(2).unwrap();
    r.quiesce(&mut d).unwrap();
    w.retire().unwrap();
}

struct RetireOnceFailure {
    inner: Box<dyn Source>,
    failed: bool,
}
impl Source for RetireOnceFailure {
    fn decode_generation(&self) -> u64 { self.inner.decode_generation() }
    fn consume(&mut self, f: t::worker::SourceFence, sink: &mut dyn t::worker::ChunkConsumer)
        -> Result<t::worker::ReadStatus, t::worker::ReadFailure> {
        self.inner.consume(f, sink)
    }
    fn seek(&mut self, f: t::worker::SourceFence, a: u64) -> Result<(), t::SourceFault> {
        self.inner.seek(f, a)
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        if !self.failed {
            self.failed = true;
            Err(t::SourceFault::ReadIo(1234))
        } else { self.inner.retire() }
    }
}
struct RetireFailureFactory(Factory);
impl Provider for RetireFailureFactory {
    fn validate(&mut self, s: &Segment) -> Result<(), t::SourceFault> { self.0.validate(s) }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> { self.0.pin(s) }
    fn open(&mut self, s: &Segment, c: t::Cancellation) -> Result<Box<dyn Source>, t::SourceFault> {
        Ok(Box::new(RetireOnceFailure { inner: self.0.open(s,c)?, failed: false }))
    }
}

#[test]
fn review_failed_eof_retirement_retains_source_and_lease_until_stop_and_retry() {
    let a = segment(1, 129, pcm::NativeSample::F64, 48000, tuple(pcm::Encoding::Float64));
    let (writer, mut r, c) = t::transport(&a.decision,
        t::Fence { epoch: 1, device: 1, session: 1, settings: 7 }, 128,128).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut w = Worker::new(RetireFailureFactory(Factory {
        log: log.clone(), error: None, stale: Arc::new(AtomicBool::new(false)),
    }), writer);
    w.start(a, None).unwrap();
    let time = Time::new();
    let failure = loop {
        if let Err(e) = w.pump(&time) { break e; }
    };
    assert_eq!(failure, t::Error::Source(t::SourceFault::ReadIo(1234)));
    assert!(!log.lock().unwrap().iter().any(|s| s.starts_with("drop") || s.starts_with("unpin")));
    assert_eq!(w.retire(), Err(t::Error::Busy));
    c.request(2).unwrap();
    r.quiesce(&mut Fake::default()).unwrap();
    w.retire().unwrap();
    let events = log.lock().unwrap();
    assert_eq!(events.iter().filter(|s| s.as_str() == "drop1").count(), 1);
    assert_eq!(events.iter().filter(|s| s.as_str() == "unpin1").count(), 1);
}
