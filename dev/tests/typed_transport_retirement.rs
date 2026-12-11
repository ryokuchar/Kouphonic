// GPL-3.0-only. Retain independent controls verbatim; select repair_* separately.
include!("typed_transport_review.rs");

struct RepairGateSource {
    inner: Box<dyn Source>,
    entered: std::sync::mpsc::SyncSender<()>,
    release: std::sync::mpsc::Receiver<()>,
    once: bool,
    failure: Option<t::SourceFault>,
}
impl Source for RepairGateSource {
    fn decode_generation(&self) -> u64 {
        self.inner.decode_generation()
    }
    fn consume(
        &mut self,
        f: t::worker::SourceFence,
        c: &mut dyn t::worker::ChunkConsumer,
    ) -> Result<t::worker::ReadStatus, t::worker::ReadFailure> {
        self.inner.consume(f, c)
    }
    fn seek(&mut self, f: t::worker::SourceFence, a: u64) -> Result<(), t::SourceFault> {
        self.inner.seek(f, a)
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        if !self.once {
            self.once = true;
            self.entered.send(()).unwrap();
            self.release.recv_timeout(Duration::from_secs(5)).unwrap();
            if let Some(e) = self.failure.take() {
                return Err(e);
            }
        }
        self.inner.retire()
    }
}
struct RepairGateFactory {
    inner: Factory,
    segment: u64,
    entered: std::sync::mpsc::SyncSender<()>,
    release: Option<std::sync::mpsc::Receiver<()>>,
    failure: Option<t::SourceFault>,
}
impl Provider for RepairGateFactory {
    fn validate(&mut self, s: &Segment) -> Result<(), t::SourceFault> {
        self.inner.validate(s)
    }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        self.inner.pin(s)
    }
    fn open(&mut self, s: &Segment, c: t::Cancellation) -> Result<Box<dyn Source>, t::SourceFault> {
        let inner = self.inner.open(s, c)?;
        if s.identity.segment != self.segment {
            return Ok(inner);
        }
        Ok(Box::new(RepairGateSource {
            inner,
            entered: self.entered.clone(),
            release: self.release.take().unwrap(),
            once: false,
            failure: self.failure,
        }))
    }
}
struct HeldObservation {
    entered: bool,
    initial: t::Result<t::Cursor>,
    writes: Vec<t::Result<usize>>,
    cursor: t::Result<t::Cursor>,
    again: t::Result<t::Cursor>,
    paused: t::Result<t::Cursor>,
    underruns: u64,
    outcome: Result<Progress, t::Error>,
    fault: Option<t::Error>,
    before: Vec<String>,
    after: Vec<String>,
}
fn held_retirement(
    frames: u64,
    next: Option<u64>,
    gate_segment: u64,
    failure: Option<t::SourceFault>,
) -> HeldObservation {
    let a = segment(
        1,
        frames,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (writer, mut renderer, control) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        128,
    )
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let worker_log = log.clone();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::sync_channel(1);
    let producer = std::thread::spawn(move || {
        let factory = RepairGateFactory {
            inner: Factory {
                log: worker_log,
                error: None,
                stale: Arc::new(AtomicBool::new(false)),
            },
            segment: gate_segment,
            entered: entered_tx,
            release: Some(release_rx),
            failure,
        };
        let mut w = Worker::new(factory, writer);
        w.start(a, None).unwrap();
        if let Some(n) = next {
            w.next(segment(
                2,
                n,
                pcm::NativeSample::F64,
                48000,
                tuple(pcm::Encoding::Float64),
            ))
            .unwrap();
        }
        let time = Time::new();
        let mut result = Err(t::Error::Invariant);
        for _ in 0..1000 {
            match w.pump(&time) {
                Ok(p @ Progress::ProducedEnd(id)) if id.segment == gate_segment => {
                    result = Ok(p);
                    break;
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
                _ => {}
            }
        }
        if next.is_some() && gate_segment == 1 && result.is_ok() {
            result = w.pump(&time);
        }
        done_tx.send(result).unwrap();
        stop_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        w.retire().unwrap();
        w.fault()
    });
    let entered = entered_rx.recv_timeout(Duration::from_secs(5)).is_ok();
    let mut device = Fake::default();
    let initial = renderer.poll(&mut device);
    let mut writes = Vec::new();
    let content = frames + if gate_segment == 2 { next.unwrap() } else { 0 };
    let mut remaining = content;
    while remaining > 0 {
        writes.push(renderer.service(&mut device, 128, unity()));
        device.ticks += 128;
        remaining = remaining.saturating_sub(128);
    }
    if content > 0 {
        device.ticks += 1;
    }
    let cursor = renderer.poll(&mut device);
    let underruns = renderer.underruns;
    let before = log.lock().unwrap().clone();
    // Release and join original owners on every assertion path, including an
    // unexpected production error. No timeout is an arbitrary-driver guarantee.
    let _ = release_tx.send(());
    let outcome = done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let again = renderer.poll(&mut device);
    control.request(2).unwrap();
    let paused = renderer.quiesce(&mut device);
    stop_tx.send(()).unwrap();
    let fault = producer.join().unwrap();
    let after = log.lock().unwrap().clone();
    HeldObservation {
        entered,
        initial,
        writes,
        cursor,
        again,
        paused,
        underruns,
        outcome,
        fault,
        before,
        after,
    }
}

#[test]
fn repair_terminal_knowledge_precedes_held_retirement_for_full_and_partial_tails() {
    for frames in [0, 1, 128, 129, 256] {
        let o = held_retirement(frames, None, 1, None);
        assert!(o.entered);
        if frames > 0 {
            assert!(!o.initial.unwrap().ended);
        }
        for (i, result) in o.writes.iter().enumerate() {
            assert_eq!(*result, Ok((frames as usize - i * 128).min(128)));
        }
        let cursor = o.cursor.unwrap();
        assert!(cursor.ended);
        assert_eq!(cursor.source_frame, frames);
        assert_eq!(o.underruns, 0);
        assert_eq!(o.again.unwrap(), cursor);
        assert!(o.paused.is_ok());
        assert!(matches!(o.outcome, Ok(Progress::ProducedEnd(_))));
        assert_eq!(o.fault, None);
        assert!(!o.before.iter().any(|e| e == "drop1" || e == "unpin1"));
        assert_eq!(o.after.iter().filter(|e| *e == "drop1").count(), 1);
        assert_eq!(o.after.iter().filter(|e| *e == "unpin1").count(), 1);
    }
}
#[test]
fn repair_nonterminal_retirement_keeps_real_starvation_and_blocks_early_next() {
    let o = held_retirement(129, Some(300), 1, None);
    assert!(o.entered);
    assert_eq!(o.cursor, Err(t::Error::Underrun));
    assert!(o.underruns > 0);
    assert_eq!(
        o.outcome,
        Ok(Progress::Interrupted(t::Error::HandoffNotReady))
    );
    assert!(!o.before.iter().any(|e| e == "open2"));
    assert!(!o.after.iter().any(|e| e == "open2"));
    assert!(o.paused.is_ok());
}
#[test]
fn repair_later_retirement_error_preserves_terminal_cursor_and_failure() {
    let error = t::Error::Source(t::SourceFault::ReadIo(4321));
    let o = held_retirement(129, None, 1, Some(t::SourceFault::ReadIo(4321)));
    assert!(o.entered);
    let cursor = o.cursor.unwrap();
    assert!(cursor.ended);
    assert_eq!(cursor.source_frame, 129);
    assert_eq!(o.underruns, 0);
    assert_eq!(o.outcome, Err(error));
    assert_eq!(o.fault, Some(error));
    assert_eq!(o.again.unwrap(), cursor);
    assert!(!o.before.iter().any(|e| e == "drop1" || e == "unpin1"));
    assert!(o.paused.is_ok());
    assert_eq!(o.after.iter().filter(|e| *e == "drop1").count(), 1);
    assert_eq!(o.after.iter().filter(|e| *e == "unpin1").count(), 1);
}
#[test]
fn repair_short_successor_notice_is_once_before_commit_and_retirement() {
    let o = held_retirement(577, Some(37), 2, None);
    assert!(o.entered);
    let cursor = o.cursor.unwrap();
    assert_eq!(cursor.identity.unwrap().segment, 2);
    assert_eq!(cursor.source_frame, 37);
    assert!(cursor.ended);
    assert_eq!(o.underruns, 0);
    assert!(matches!(o.outcome,Ok(Progress::ProducedEnd(id)) if id.segment==2));
    assert_eq!(o.fault, None);
    assert_eq!(o.again.unwrap(), cursor);
    assert!(
        !o.before
            .iter()
            .any(|e| e == "drop2" || e.starts_with("unpin"))
    );
    for name in ["drop1", "drop2", "unpin1", "unpin2"] {
        assert_eq!(o.after.iter().filter(|e| e.as_str() == name).count(), 1);
    }
}

struct EofOrderSource {
    inner: Box<dyn Source>,
    eof_entered: std::sync::mpsc::SyncSender<()>,
    eof_release: std::sync::mpsc::Receiver<()>,
    retire_entered: std::sync::mpsc::SyncSender<()>,
    retire_release: std::sync::mpsc::Receiver<()>,
    once: bool,
}
impl Source for EofOrderSource {
    fn decode_generation(&self) -> u64 {
        self.inner.decode_generation()
    }
    fn consume(
        &mut self,
        f: t::worker::SourceFence,
        c: &mut dyn t::worker::ChunkConsumer,
    ) -> Result<t::worker::ReadStatus, t::worker::ReadFailure> {
        let result = self.inner.consume(f, c)?;
        if matches!(result, t::worker::ReadStatus::VerifiedEnd { .. }) {
            self.eof_entered.send(()).unwrap();
            self.eof_release
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }
        Ok(result)
    }
    fn seek(&mut self, f: t::worker::SourceFence, a: u64) -> Result<(), t::SourceFault> {
        self.inner.seek(f, a)
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        if !self.once {
            self.once = true;
            self.retire_entered.send(()).unwrap();
            self.retire_release
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }
        self.inner.retire()
    }
}
struct EofOrderFactory {
    inner: Factory,
    eof_entered: std::sync::mpsc::SyncSender<()>,
    eof_release: Option<std::sync::mpsc::Receiver<()>>,
    retire_entered: std::sync::mpsc::SyncSender<()>,
    retire_release: Option<std::sync::mpsc::Receiver<()>>,
}
impl Provider for EofOrderFactory {
    fn validate(&mut self, s: &Segment) -> Result<(), t::SourceFault> {
        self.inner.validate(s)
    }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        self.inner.pin(s)
    }
    fn open(&mut self, s: &Segment, c: t::Cancellation) -> Result<Box<dyn Source>, t::SourceFault> {
        Ok(Box::new(EofOrderSource {
            inner: self.inner.open(s, c)?,
            eof_entered: self.eof_entered.clone(),
            eof_release: self.eof_release.take().unwrap(),
            retire_entered: self.retire_entered.clone(),
            retire_release: self.retire_release.take().unwrap(),
            once: false,
        }))
    }
}
struct ObserveOrderDevice {
    inner: Fake,
    release: Option<std::sync::mpsc::SyncSender<()>>,
    entered: std::sync::mpsc::Receiver<()>,
}
impl t::Device for ObserveOrderDevice {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        if let Some(release) = self.release.take() {
            release.send(()).unwrap();
            if self.entered.recv_timeout(Duration::from_secs(5)).is_err() {
                return Err(t::Error::Invariant);
            }
        }
        t::Device::clock(&mut self.inner)
    }
    fn write(&mut self, f: usize, b: &[u8]) -> t::Result<()> {
        t::Device::write(&mut self.inner, f, b)
    }
    fn halt(&mut self) -> t::Result<()> {
        t::Device::halt(&mut self.inner)
    }
}
#[test]
fn repair_end_arriving_after_initial_observe_is_seen_with_new_final_pcm() {
    let a = segment(
        1,
        129,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (writer, mut render, control) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        128,
    )
    .unwrap();
    let (etx, erx) = std::sync::mpsc::sync_channel(1);
    let (ertx, errx) = std::sync::mpsc::sync_channel(1);
    let (rtx, rrx) = std::sync::mpsc::sync_channel(1);
    let (rrtx, rrrx) = std::sync::mpsc::sync_channel(1);
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::sync_channel(1);
    let producer = std::thread::spawn(move || {
        let factory = EofOrderFactory {
            inner: Factory {
                log: Arc::new(Mutex::new(Vec::new())),
                error: None,
                stale: Arc::new(AtomicBool::new(false)),
            },
            eof_entered: etx,
            eof_release: Some(errx),
            retire_entered: rtx,
            retire_release: Some(rrrx),
        };
        let mut w = Worker::new(factory, writer);
        w.start(a, None).unwrap();
        let time = Time::new();
        let result = loop {
            match w.pump(&time) {
                Ok(p @ Progress::ProducedEnd(_)) => break Ok(p),
                Err(e) => break Err(e),
                _ => {}
            }
        };
        done_tx.send(result).unwrap();
        stop_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        w.retire().unwrap();
    });
    let at_eof = erx.recv_timeout(Duration::from_secs(5)).is_ok();
    let mut fake = Fake::default();
    let first = render.service(&mut fake, 128, unity());
    fake.ticks = 128;
    // clock executes after observe's first notice drain, then releases EOF and
    // waits until the terminal notice and final tail were published before retire.
    let mut device = ObserveOrderDevice {
        inner: fake,
        release: Some(ertx),
        entered: rrx,
    };
    let tail = render.service(&mut device, 128, unity());
    device.inner.ticks = 257;
    let cursor = render.poll(&mut device);
    let underruns = render.underruns;
    let _ = rrtx.send(());
    let outcome = done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    control.request(2).unwrap();
    let paused = render.quiesce(&mut device);
    stop_tx.send(()).unwrap();
    producer.join().unwrap();
    assert!(at_eof);
    assert_eq!(first, Ok(128));
    assert_eq!(tail, Ok(1));
    assert!(cursor.unwrap().ended);
    assert_eq!(underruns, 0);
    assert!(outcome.is_ok());
    assert!(paused.is_ok());
}
#[test]
fn repair_consumed_short_successor_keeps_lease_until_its_source_retires() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let b = segment(
        2,
        37,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (writer, mut render, control) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        128,
    )
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let worker_log = log.clone();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let (committed_tx, committed_rx) = std::sync::mpsc::sync_channel(1);
    let (continue_tx, continue_rx) = std::sync::mpsc::sync_channel(1);
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::sync_channel(1);
    let producer = std::thread::spawn(move || {
        let factory = RepairGateFactory {
            inner: Factory {
                log: worker_log,
                error: None,
                stale: Arc::new(AtomicBool::new(false)),
            },
            segment: 2,
            entered: entered_tx,
            release: Some(release_rx),
            failure: None,
        };
        let mut w = Worker::new(factory, writer);
        w.start(a, None).unwrap();
        w.next(b).unwrap();
        let time = Time::new();
        loop {
            match w.pump(&time).unwrap() {
                Progress::CommittedNext(id) if id.segment == 2 => {
                    committed_tx.send(()).unwrap();
                    continue_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                Progress::ProducedEnd(id) if id.segment == 2 => break,
                _ => {}
            }
        }
        // Consume the already received feedback after source retirement. It
        // must not have been discarded by collecting it before the retire call.
        w.pump(&time).unwrap();
        done_tx.send(()).unwrap();
        stop_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        w.retire().unwrap();
    });
    let committed = committed_rx.recv_timeout(Duration::from_secs(5)).is_ok();
    let mut d = Fake::default();
    let mut writes = Vec::new();
    for _ in 0..5 {
        writes.push(render.service(&mut d, 128, unity()));
        d.ticks += 128;
    }
    let cursor = render.poll(&mut d);
    let _ = continue_tx.send(());
    let held = entered_rx.recv_timeout(Duration::from_secs(5)).is_ok();
    let before = log.lock().unwrap().clone();
    let _ = release_tx.send(());
    done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let after = log.lock().unwrap().clone();
    control.request(2).unwrap();
    let paused = render.quiesce(&mut d);
    stop_tx.send(()).unwrap();
    producer.join().unwrap();
    assert!(committed && held);
    assert_eq!(writes, vec![Ok(128), Ok(128), Ok(128), Ok(128), Ok(102)]);
    assert!(cursor.unwrap().ended);
    assert!(paused.is_ok());
    assert_eq!(before.iter().filter(|e| e.as_str() == "unpin1").count(), 1);
    assert!(!before.iter().any(|e| e == "unpin2" || e == "drop2"));
    for name in ["unpin1", "unpin2", "drop1", "drop2"] {
        assert_eq!(after.iter().filter(|e| e.as_str() == name).count(), 1);
    }
}
