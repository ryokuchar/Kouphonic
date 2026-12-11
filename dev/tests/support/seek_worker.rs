// GPL-3.0-only. Real worker fences; synthetic source cancellation and cleanup.
use super::*;

thread_local! {
    static ALLOCATIONS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}
pub(super) fn allocation_event(bytes: usize) {
    let _ = WATCH.try_with(|watch| {
        if watch.get() {
            let _ = ALLOCATIONS.try_with(|v| {
                let (count, total) = v.get();
                v.set((count + 1, total + bytes));
            });
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Boundary {
    Pin,
    Open,
    Seek,
}
struct CancelFactory {
    inner: Factory,
    control: Arc<t::Control>,
    boundary: Boundary,
    cleanup_fails: bool,
    seek_fails: bool,
}
struct CancelSource {
    inner: Box<dyn Source>,
    control: Arc<t::Control>,
    boundary: Boundary,
    cleanup_fails: bool,
    seek_fails: bool,
    log: Arc<Mutex<Vec<String>>>,
}
impl Provider for CancelFactory {
    fn validate(&mut self, s: &Segment) -> Result<(), t::SourceFault> {
        self.inner.validate(s)
    }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        let lease = self.inner.pin(s)?;
        if self.boundary == Boundary::Pin {
            self.control.request(3).unwrap();
        }
        Ok(lease)
    }
    fn open(
        &mut self,
        s: &Segment,
        cancel: t::Cancellation,
    ) -> Result<Box<dyn Source>, t::SourceFault> {
        let inner = self.inner.open(s, cancel)?;
        if self.boundary == Boundary::Open {
            self.control.request(3).unwrap();
        }
        Ok(Box::new(CancelSource {
            inner,
            control: self.control.clone(),
            boundary: self.boundary,
            cleanup_fails: self.cleanup_fails,
            seek_fails: self.seek_fails,
            log: self.inner.log.clone(),
        }))
    }
}
impl Source for CancelSource {
    fn decode_generation(&self) -> u64 {
        self.inner.decode_generation()
    }
    fn read(&mut self, id: pcm::Identity) -> Result<Read<'_>, t::SourceFault> {
        self.inner.read(id)
    }
    fn seek(&mut self, fence: t::worker::SourceFence, frame: u64) -> Result<(), t::SourceFault> {
        self.log.lock().unwrap().push("seek".into());
        if self.boundary == Boundary::Seek {
            self.control.request(3).unwrap();
        }
        if self.seek_fails {
            return Err(t::SourceFault::ReadIo(123));
        }
        self.inner.seek(fence, frame)
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        self.inner.retire()?;
        if self.cleanup_fails {
            Err(t::SourceFault::ReadIo(456))
        } else {
            Ok(())
        }
    }
}

#[test]
fn seek_position_cancellation_at_pin_open_and_seek_never_publishes_active_source() {
    for boundary in [Boundary::Pin, Boundary::Open, Boundary::Seek] {
        for cleanup_fails in [false, true] {
            for seek_fails in [false, true] {
                let mut a = segment(
                    1,
                    900,
                    pcm::NativeSample::F64,
                    48000,
                    tuple(pcm::Encoding::Float64),
                );
                a.identity.output_epoch = 2;
                let fence = t::Fence {
                    epoch: 2,
                    device: 1,
                    session: 1,
                    settings: 7,
                };
                let (writer, mut render, control) =
                    t::transport(&a.decision, fence, 128, 128).unwrap();
                let log = Arc::new(Mutex::new(Vec::new()));
                let mut worker = Worker::new(
                    CancelFactory {
                        inner: Factory {
                            log: log.clone(),
                            error: None,
                            stale: Arc::new(AtomicBool::new(false)),
                        },
                        control: control.clone(),
                        boundary,
                        cleanup_fails,
                        seek_fails,
                    },
                    writer,
                );
                let result = worker.start(a, Some(211));
                let no_active = worker.incarnation().is_err();
                let cursor = render.quiesce(&mut Fake::default()).unwrap();
                // Retire any baseline incorrectly published source before asserting.
                let _ = worker.retire();
                drop(worker);
                let events = log.lock().unwrap();
                let acquired = boundary != Boundary::Pin;
                assert_eq!(
                    events.iter().filter(|e| e.starts_with("open")).count(),
                    usize::from(acquired),
                    "{boundary:?}: {events:?}"
                );
                assert_eq!(
                    events.iter().filter(|e| e.as_str() == "seek").count(),
                    usize::from(boundary == Boundary::Seek),
                    "{boundary:?}: {events:?}"
                );
                assert_eq!(
                    events.iter().filter(|e| e.starts_with("retire")).count(),
                    usize::from(acquired)
                );
                assert_eq!(
                    events.iter().filter(|e| e.starts_with("drop")).count(),
                    usize::from(acquired)
                );
                assert_eq!(events.iter().filter(|e| e.starts_with("unpin")).count(), 1);
                assert!(no_active, "canceled source became active at {boundary:?}");
                assert_eq!(cursor.identity, None);
                let primary = if boundary == Boundary::Seek && seek_fails {
                    t::SourceFault::ReadIo(123)
                } else {
                    t::SourceFault::Canceled
                };
                if acquired && cleanup_fails {
                    assert!(
                        matches!(result, Err(t::Error::SourceCleanup { primary: p, cleanup: t::SourceFault::ReadIo(456) }) if p == primary),
                        "{boundary:?}: {result:?}"
                    );
                } else if primary != t::SourceFault::Canceled {
                    assert!(
                        matches!(result, Err(t::Error::Source(p)) if p == primary),
                        "{result:?}"
                    );
                } else {
                    assert!(
                        matches!(result, Err(t::Error::Canceled)),
                        "{boundary:?}: {result:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn seek_position_constructs_one_pipeline_for_origin_and_seek() {
    let mut observations = Vec::new();
    for native in [
        pcm::NativeSample::F64,
        pcm::NativeSample::F32,
        pcm::NativeSample::Integer(
            pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
        ),
    ] {
        let mut counts = Vec::new();
        for target in [None, Some(211)] {
            let mut a = segment(1, 900, native, 48000, tuple(pcm::Encoding::Float64));
            a.identity.output_epoch = 2;
            let (writer, mut render, control) = t::transport(
                &a.decision,
                t::Fence {
                    epoch: 2,
                    device: 1,
                    session: 1,
                    settings: 7,
                },
                128,
                128,
            )
            .unwrap();
            let mut worker = Worker::new(
                Factory {
                    log: Arc::new(Mutex::new(Vec::with_capacity(16))),
                    error: None,
                    stale: Arc::new(AtomicBool::new(false)),
                },
                writer,
            );
            EVENTS.with(|v| v.set(0));
            ALLOCATIONS.with(|v| v.set((0, 0)));
            WATCH.with(|v| v.set(true));
            let result = worker.start(a, target);
            WATCH.with(|v| v.set(false));
            counts.push((EVENTS.with(Cell::get), ALLOCATIONS.with(Cell::get)));
            result.unwrap();
            fill(&mut worker, &Time::new());
            let mut device = Fake::default();
            render.service(&mut device, 128, unity()).unwrap();
            assert_eq!(
                f64::from_le_bytes(device.bytes[..8].try_into().unwrap()),
                match native {
                    pcm::NativeSample::Integer(_) => {
                        let frame = target.unwrap_or(0);
                        value(1, frame, 0) + (frame % 11) as f64 / 2147483648.0
                    }
                    _ => value(1, target.unwrap_or(0), 0),
                }
            );
            control.request(3).unwrap();
            render.quiesce(&mut device).unwrap();
            worker.retire().unwrap();
        }
        eprintln!(
            "SEEK_SETUP_HEAP_EVENTS native={native:?} origin={:?} seek={:?}",
            counts[0], counts[1]
        );
        observations.push((native, counts));
    }
    for (native, counts) in observations {
        assert_eq!(
            counts[0], counts[1],
            "seek reconstructed an already allocated pipeline: {native:?}"
        );
    }
}

#[test]
fn seek_position_integer_bypass_keeps_exact_low_bits_and_consumed_suffix() {
    for target in [0, 1, 211, 899, 900] {
        let mut a = segment(
            1,
            900,
            pcm::NativeSample::Integer(
                pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
            ),
            48000,
            tuple(pcm::Encoding::Pcm32),
        );
        a.identity.output_epoch = 2;
        let (writer, mut render, control) = t::transport(
            &a.decision,
            t::Fence {
                epoch: 2,
                device: 1,
                session: 1,
                settings: 7,
            },
            128,
            128,
        )
        .unwrap();
        let log = Arc::new(Mutex::new(Vec::with_capacity(16)));
        let mut worker = Worker::new(
            Factory {
                log: log.clone(),
                error: None,
                stale: Arc::new(AtomicBool::new(false)),
            },
            writer,
        );
        let identity = a.identity;
        worker.start(a, Some(target)).unwrap();
        let mut device = Fake::default();
        let time = Time::new();
        if target == 900 {
            // Empty initial seek is completed by Session from ProducedEnd,
            // without starting render or inventing a consumed timeline span.
            assert!(fill(&mut worker, &time).contains(&Progress::ProducedEnd(identity)));
            assert_eq!(worker.writer().queued_slots(), 0);
            let cursor = render.poll(&mut device).unwrap();
            assert_eq!(cursor.identity, None);
            assert_eq!(cursor.physical_frame, 0);
            assert_eq!(device.writes, 0);
        } else {
            for _ in 0..1000 {
                fill(&mut worker, &time);
                render.service(&mut device, 37, unity()).unwrap();
                device.ticks += 37;
                if render.poll(&mut device).unwrap().ended {
                    break;
                }
            }
            let cursor = render.poll(&mut device).unwrap();
            assert!(
                cursor.ended,
                "integer seek target={target} did not reach verified EOF: {cursor:?}"
            );
            assert_eq!(cursor.source_frame, 900);
        }
        let frames = (900 - target) as usize;
        assert!(device.bytes.len() >= frames * 2 * 4);
        for (index, bytes) in device.bytes[..frames * 2 * 4].chunks_exact(4).enumerate() {
            let frame = target + (index / 2) as u64;
            let expected = (value(1, frame, index % 2) * 2147483648.0) as i32 + (frame % 11) as i32;
            assert_eq!(
                i32::from_le_bytes(bytes.try_into().unwrap()),
                expected,
                "target={target} frame={frame}"
            );
        }
        control.request(3).unwrap();
        render.quiesce(&mut device).unwrap();
        worker.retire().unwrap();
        let events = log.lock().unwrap();
        assert_eq!(events.iter().filter(|e| e.starts_with("open")).count(), 1);
        assert_eq!(events.iter().filter(|e| e.starts_with("retire")).count(), 1);
        assert_eq!(events.iter().filter(|e| e.starts_with("drop")).count(), 1);
        assert_eq!(events.iter().filter(|e| e.starts_with("unpin")).count(), 1);
    }
}
