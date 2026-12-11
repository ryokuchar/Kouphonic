// GPL-3.0-only. Preserve the independent full-slot repro and prior controls.
include!("typed_transport_rereview.rs");

#[derive(Clone, Copy, PartialEq)]
enum BoundaryCall {
    Clock,
    Write,
}
struct BoundaryDevice {
    inner: Fake,
    call: Option<BoundaryCall>,
    release: Option<std::sync::mpsc::SyncSender<()>>,
    entered: std::sync::mpsc::Receiver<()>,
}
impl BoundaryDevice {
    fn publish_end(&mut self) {
        if let Some(release) = self.release.take() {
            release.send(()).unwrap();
            self.entered.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }
    fn at(&mut self, call: BoundaryCall) {
        if self.call == Some(call) {
            self.publish_end();
            self.call = None;
        }
    }
}
impl t::Device for BoundaryDevice {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        self.at(BoundaryCall::Clock);
        t::Device::clock(&mut self.inner)
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> t::Result<()> {
        self.at(BoundaryCall::Write);
        t::Device::write(&mut self.inner, frames, bytes)
    }
    fn halt(&mut self) -> t::Result<()> {
        t::Device::halt(&mut self.inner)
    }
}
struct BoundaryRig {
    render: t::Renderer,
    control: Arc<t::Control>,
    device: BoundaryDevice,
    log: Arc<Mutex<Vec<String>>>,
    retire_release: std::sync::mpsc::SyncSender<()>,
    done: std::sync::mpsc::Receiver<t::Result<Progress>>,
    stop: std::sync::mpsc::SyncSender<()>,
    producer: std::thread::JoinHandle<()>,
}
impl BoundaryRig {
    fn new(frames: u64, next: bool, submitted: bool) -> Self {
        let a = segment(
            1,
            frames,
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
        let (etx, erx) = std::sync::mpsc::sync_channel(1);
        let (ertx, errx) = std::sync::mpsc::sync_channel(1);
        let (rtx, rrx) = std::sync::mpsc::sync_channel(1);
        let (rrtx, rrrx) = std::sync::mpsc::sync_channel(1);
        let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
        let (stop_tx, stop_rx) = std::sync::mpsc::sync_channel(1);
        let producer = std::thread::spawn(move || {
            let mut w = Worker::new(
                EofOrderFactory {
                    inner: Factory {
                        log: worker_log,
                        error: None,
                        stale: Arc::new(AtomicBool::new(false)),
                    },
                    eof_entered: etx,
                    eof_release: Some(errx),
                    retire_entered: rtx,
                    retire_release: Some(rrrx),
                },
                writer,
            );
            w.start(a, None).unwrap();
            if next {
                w.next(segment(
                    2,
                    300,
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
                    Ok(p @ Progress::ProducedEnd(_)) => {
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
            done_tx.send(result).unwrap();
            stop_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            w.retire().unwrap();
        });
        erx.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut fake = Fake::default();
        if submitted {
            assert_eq!(render.service(&mut fake, 128, unity()), Ok(128));
        }
        Self {
            render,
            control,
            device: BoundaryDevice {
                inner: fake,
                call: None,
                release: Some(ertx),
                entered: rrx,
            },
            log,
            retire_release: rrtx,
            done: done_rx,
            stop: stop_tx,
            producer,
        }
    }
    // Every caller collects results before releasing/joining, and only asserts
    // afterwards. A failed semantic assertion cannot strand either owner.
    fn finish(mut self) -> Vec<String> {
        self.device.publish_end();
        self.retire_release.send(()).unwrap();
        let outcome = self.done.recv_timeout(Duration::from_secs(5)).unwrap();
        if self.control.requested() == 1 {
            self.control.request(2).unwrap();
        }
        self.device.inner.clock_fault = None;
        self.device.inner.fail = false;
        self.device.inner.halt_fail = false;
        let paused = self.render.quiesce(&mut self.device);
        self.stop.send(()).unwrap();
        self.producer.join().unwrap();
        assert!(outcome.is_ok(), "worker outcome: {outcome:?}");
        assert!(paused.is_ok(), "stop outcome: {paused:?}");
        let log = self.log.lock().unwrap().clone();
        for name in ["drop1", "unpin1"] {
            assert_eq!(log.iter().filter(|s| s.as_str() == name).count(), 1);
        }
        assert!(!log.iter().any(|s| s == "open2"));
        log
    }
}

#[test]
fn boundary_clock_end_snapshot_covers_poll_and_service() {
    for service in [false, true] {
        for ticks in [64, 128, 129] {
            let mut rig = BoundaryRig::new(128, false, true);
            rig.device.inner.ticks = ticks;
            rig.device.call = Some(BoundaryCall::Clock);
            let result = if service {
                rig.render
                    .service(&mut rig.device, 128, unity())
                    .map(|_| rig.render.timeline().cursor())
            } else {
                rig.render.poll(&mut rig.device)
            };
            let underruns = rig.render.underruns;
            let consumed = rig.render.timeline().consumed();
            let before = rig.log.lock().unwrap().clone();
            rig.device.inner.ticks = 257;
            let final_cursor = rig.render.poll(&mut rig.device);
            rig.finish();
            let cursor = result.unwrap();
            assert_eq!(cursor.source_frame, ticks.min(128));
            assert_eq!(cursor.ended, ticks >= 128);
            assert_eq!(consumed, ticks.min(128));
            assert_eq!(underruns, 0);
            assert!(final_cursor.unwrap().ended);
            assert!(!before.iter().any(|s| s == "drop1" || s == "unpin1"));
        }
    }
}

#[test]
fn boundary_clock_unsubmitted_final_tail_is_real_starvation() {
    for service in [false, true] {
        let mut rig = BoundaryRig::new(129, false, true);
        rig.device.inner.ticks = 129;
        rig.device.call = Some(BoundaryCall::Clock);
        let result = if service {
            rig.render
                .service(&mut rig.device, 128, unity())
                .map(|_| rig.render.timeline().cursor())
        } else {
            rig.render.poll(&mut rig.device)
        };
        let cursor = rig.render.timeline().cursor();
        let underruns = rig.render.underruns;
        let writes = rig.device.inner.writes;
        rig.finish();
        assert_eq!(result, Err(t::Error::Underrun));
        assert_eq!(cursor.source_frame, 128);
        assert!(!cursor.ended);
        assert_eq!(underruns, 1);
        assert_eq!(writes, 1);
    }
}

#[test]
fn boundary_pending_next_end_during_clock_never_exempts_starvation() {
    for service in [false, true] {
        let mut rig = BoundaryRig::new(128, true, true);
        rig.device.inner.ticks = 129;
        rig.device.call = Some(BoundaryCall::Clock);
        let result = if service {
            rig.render
                .service(&mut rig.device, 128, unity())
                .map(|_| rig.render.timeline().cursor())
        } else {
            rig.render.poll(&mut rig.device)
        };
        let underruns = rig.render.underruns;
        rig.finish();
        assert_eq!(result, Err(t::Error::Underrun));
        assert_eq!(underruns, 1);
    }
}

#[test]
fn boundary_write_refreshes_end_without_premature_consumption() {
    for (frames, submitted) in [(0, false), (128, false), (128, true)] {
        let mut rig = BoundaryRig::new(frames, false, submitted);
        rig.device.inner.ticks = if submitted { 64 } else { 0 };
        rig.device.call = Some(BoundaryCall::Write);
        let written = rig.render.service(&mut rig.device, 128, unity());
        let before = rig.render.timeline().cursor();
        let underruns = rig.render.underruns;
        let zeros = frames == 0 || submitted;
        let last_zero = rig
            .device
            .inner
            .bytes
            .iter()
            .rev()
            .take(2048)
            .all(|x| *x == 0);
        rig.device.inner.ticks = 257;
        let cursor = rig.render.poll(&mut rig.device);
        rig.finish();
        assert_eq!(written, Ok(if zeros { 0 } else { 128 }));
        assert!(!before.ended);
        assert_eq!(before.source_frame, if submitted { 64 } else { 0 });
        assert_eq!(last_zero, zeros);
        assert_eq!(underruns, 0);
        assert!(cursor.unwrap().ended);
        assert_eq!(cursor.unwrap().source_frame, frames);
    }
}

#[test]
fn boundary_write_cannot_hide_missing_tail_or_pending_next() {
    for (frames, next) in [(129, false), (128, true)] {
        let mut rig = BoundaryRig::new(frames, next, true);
        rig.device.inner.ticks = 64;
        rig.device.call = Some(BoundaryCall::Write);
        let written = rig.render.service(&mut rig.device, 128, unity());
        let underruns = rig.render.underruns;
        rig.device.inner.ticks = 257;
        let cursor = rig.render.poll(&mut rig.device);
        rig.finish();
        assert_eq!(written, Ok(0));
        assert_eq!(underruns, 1);
        assert_eq!(cursor, Err(t::Error::Underrun));
    }
}

#[test]
fn boundary_device_errors_survive_concurrent_end_publication() {
    for call in [BoundaryCall::Clock, BoundaryCall::Write] {
        let mut rig = BoundaryRig::new(128, false, true);
        rig.device.call = Some(call);
        let expected = match call {
            BoundaryCall::Clock => {
                rig.device.inner.clock_fault = Some(t::Error::Device(-47));
                t::Error::Device(-47)
            }
            BoundaryCall::Write => {
                rig.device.inner.fail = true;
                t::Error::WriteFailed
            }
        };
        let result = rig.render.service(&mut rig.device, 128, unity());
        let submitted = rig.render.timeline().submitted();
        let fault = rig.render.fault();
        rig.device.inner.clock_fault = None;
        rig.device.inner.fail = false;
        let again = rig.render.poll(&mut rig.device);
        rig.finish();
        assert_eq!(result, Err(expected));
        assert_eq!(fault, Some(expected));
        assert_eq!(again, Err(expected));
        assert_eq!(submitted, 128);
    }
}

#[test]
fn boundary_unknown_eof_is_not_inferred_or_retroactively_erased() {
    let mut rig = BoundaryRig::new(128, false, true);
    rig.device.inner.ticks = 129;
    let unknown = rig.render.poll(&mut rig.device);
    rig.device.publish_end();
    let known_later = rig.render.poll(&mut rig.device);
    let underruns = rig.render.underruns;
    rig.finish();
    assert_eq!(unknown, Err(t::Error::Underrun));
    assert_eq!(known_later, Err(t::Error::Underrun));
    assert_eq!(underruns, 1);
}

#[test]
fn boundary_halt_clock_preserves_position_and_failure_ack_fences() {
    let mut rig = BoundaryRig::new(128, false, true);
    rig.device.publish_end();
    rig.device.inner.ticks = 64;
    rig.control.request(2).unwrap();
    rig.device.inner.halt_fail = true;
    let halt = rig.render.quiesce(&mut rig.device);
    let ack_halt = rig.control.acknowledged();
    rig.device.inner.halt_fail = false;
    rig.device.inner.clock_fault = Some(t::Error::Clock);
    let clock = rig.render.quiesce(&mut rig.device);
    let ack_clock = rig.control.acknowledged();
    rig.device.inner.clock_fault = None;
    let paused = rig.render.quiesce(&mut rig.device);
    let acknowledged = rig.control.acknowledged();
    let underruns = rig.render.underruns;
    rig.finish();
    assert!(matches!(halt, Err(t::Error::Cleanup { .. })));
    assert_eq!(clock, Err(t::Error::Clock));
    assert_eq!(ack_halt, 0);
    assert_eq!(ack_clock, 0);
    assert_eq!(acknowledged, 2);
    assert_eq!(paused.unwrap().source_frame, 64);
    assert!(!paused.unwrap().ended);
    assert_eq!(underruns, 0);
}
