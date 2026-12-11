// GPL-3.0-only. Real session/coordinator with controlled preparation fences.
use super::*;
use std::alloc::{GlobalAlloc, Layout, System};

const ENDPOINT_BYTES: usize = 4093;
static COUNT_ENDPOINTS: AtomicBool = AtomicBool::new(false);
static ENDPOINT_ALLOCS: AtomicU64 = AtomicU64::new(0);
static PREPARATION_ALLOCS: AtomicU64 = AtomicU64::new(0);
static PREPARATION_BYTES: AtomicU64 = AtomicU64::new(0);
struct AllocationObserver;
#[global_allocator]
static ALLOCATOR: AllocationObserver = AllocationObserver;
unsafe impl GlobalAlloc for AllocationObserver {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNT_ENDPOINTS.load(Ordering::Relaxed) {
            PREPARATION_ALLOCS.fetch_add(1, Ordering::Relaxed);
            PREPARATION_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        if layout.size() == ENDPOINT_BYTES && COUNT_ENDPOINTS.load(Ordering::Relaxed) {
            ENDPOINT_ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[derive(Default)]
struct SetupRecord {
    inspections: AtomicU64,
    releases: AtomicU64,
    destroyed: AtomicU64,
    owner: Mutex<Option<thread::ThreadId>>,
}
struct SetupOwner {
    state: Arc<SetupRecord>,
    cancel: s::Cancellation,
    after_inspect: bool,
    registration_cancel: bool,
    inspect_error: bool,
    release_error: bool,
}
impl Drop for SetupOwner {
    fn drop(&mut self) {
        assert_eq!(
            *self.state.owner.lock().unwrap(),
            Some(thread::current().id())
        );
        self.state.destroyed.fetch_add(1, Ordering::Relaxed);
    }
}
impl t::worker::Provider for SetupOwner {
    fn validate(&mut self, _: &t::worker::Segment) -> Result<(), t::SourceFault> {
        panic!("Canceled setup cannot validate a segment")
    }
    fn pin(&mut self, _: &t::worker::Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        panic!("Canceled setup cannot pin a segment")
    }
    fn open(
        &mut self,
        _: &t::worker::Segment,
        _: t::Cancellation,
    ) -> Result<Box<dyn t::worker::Source>, t::SourceFault> {
        panic!("Canceled setup cannot open a decoder")
    }
}
impl s::DecodeOwner for SetupOwner {
    fn background(&self) -> Option<Box<dyn FnMut()>> {
        if self.registration_cancel {
            self.cancel.request().unwrap();
        }
        None
    }
    fn inspect(&mut self, _: kouphonic::decoder_core::Cancellation) -> s::Result<pcm::StreamSpec> {
        self.state.inspections.fetch_add(1, Ordering::Relaxed);
        if self.after_inspect {
            self.cancel.request().unwrap();
        }
        if self.inspect_error {
            return Err(s::Fault::Transport(t::Error::Source(
                t::SourceFault::ReadIo(-67),
            )));
        }
        Ok(pcm::StreamSpec {
            rate: 48000,
            layout: pcm::Layout::from_mask(3).unwrap(),
            native: pcm::NativeSample::F64,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: Some(64),
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Verified {
                leading: 0,
                trailing: 0,
            },
            timebase: pcm::Rational::new(1, 48000).unwrap(),
            revision: 1,
        })
    }
    fn activate(&mut self, _: policy::Decision, _: p::Stamp) -> s::Result<t::worker::Segment> {
        panic!("Canceled setup cannot activate a source")
    }
    fn release(&mut self) -> s::Result<()> {
        self.state.releases.fetch_add(1, Ordering::Relaxed);
        if self.release_error {
            Err(s::Fault::Transport(t::Error::Source(
                t::SourceFault::ReadIo(-68),
            )))
        } else {
            Ok(())
        }
    }
}

fn canceled_setup(after_inspect: bool, inspect_error: bool, release_error: bool) {
    let sig = signals();
    let output = Arc::new(Mutex::new(Record::default()));
    let state = Arc::new(SetupRecord::default());
    let (mut port, task) = s::serial::prepare(
        request(210, None),
        Factory {
            record: output.clone(),
            control: sig.output.clone(),
            hold: None,
        },
        sig,
    )
    .unwrap();
    let cancel = port.cancellation();
    let original = state.clone();
    // Cancel inside the original owner factory, after the task is accepted.
    // This bypasses the engine's earlier queued-task cancellation optimization.
    let owner = thread::spawn(move || {
        task.run(move || {
            *original.owner.lock().unwrap() = Some(thread::current().id());
            if !after_inspect {
                cancel.request().unwrap();
            }
            Ok(SetupOwner {
                state: original,
                cancel,
                after_inspect,
                registration_cancel: false,
                inspect_error,
                release_error,
            })
        })
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let report = loop {
        if let Some(report) = port.poll_retirement().unwrap() {
            break report;
        }
        assert!(Instant::now() < deadline);
        thread::yield_now();
    };
    let reusable = owner.join().unwrap();
    assert_eq!(state.releases.load(Ordering::Relaxed), 1);
    assert_eq!(state.destroyed.load(Ordering::Relaxed), 1);
    assert_eq!(
        state.inspections.load(Ordering::Relaxed),
        u64::from(after_inspect)
    );
    assert!(
        !output.lock().unwrap().entered,
        "Canceled setup entered output acquisition"
    );
    assert!(!port.applied() && port.take_ready().is_none());
    assert_eq!(report.submissions, t::Submissions::default());
    assert!(!report.output_ack && report.output_released);
    if inspect_error {
        assert!(
            matches!(
                report.decoder,
                Some(s::Fault::Transport(t::Error::Source(
                    t::SourceFault::ReadIo(-67)
                )))
            ),
            "{report:?}"
        );
    } else {
        assert!(
            matches!(
                report.decoder,
                Some(s::Fault::Transport(t::Error::Canceled))
            ),
            "{report:?}"
        );
    }
    if release_error {
        assert_eq!(
            report.source_cleanup,
            Some(t::Error::Source(t::SourceFault::ReadIo(-68)))
        );
        assert!(!reusable && !report.source_retired && !report.reusable());
    } else {
        assert!(
            reusable && report.source_retired && report.reusable(),
            "{report:?}"
        );
    }
}

#[test]
fn cancellation_after_factory_skips_inspection_and_releases_original_owner() {
    canceled_setup(false, false, false);
}
#[test]
fn cancellation_after_inspection_skips_output_acquisition() {
    canceled_setup(true, false, false);
}
#[test]
fn inspection_failure_and_release_failure_keep_their_original_identities() {
    canceled_setup(true, true, true);
}
#[test]
fn cancellation_does_not_hide_a_failed_original_release() {
    canceled_setup(false, false, true);
}

#[test]
fn cancellation_during_format_transfer_keeps_the_canceled_receipt() {
    let mut skipped = 0;
    for _ in 0..32 {
        let sig = signals();
        let output = Arc::new(Mutex::new(Record::default()));
        let state = Arc::new(SetupRecord::default());
        let (mut port, task) = s::serial::prepare(
            request(216, None),
            Factory {
                record: output.clone(),
                control: sig.output.clone(),
                hold: None,
            },
            sig,
        )
        .unwrap();
        let cancel = port.cancellation();
        let original = state.clone();
        let owner = thread::spawn(move || {
            task.run(move || {
                *original.owner.lock().unwrap() = Some(thread::current().id());
                Ok(SetupOwner {
                    state: original,
                    cancel,
                    after_inspect: false,
                    registration_cancel: true,
                    inspect_error: false,
                    release_error: false,
                })
            })
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        let report = loop {
            if let Some(report) = port.poll_retirement().unwrap() {
                break report;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        };
        assert!(owner.join().unwrap() && report.reusable(), "{report:?}");
        assert!(
            matches!(
                report.decoder,
                Some(s::Fault::Transport(t::Error::Canceled))
            ),
            "{report:?}"
        );
        assert_eq!(state.inspections.load(Ordering::Relaxed), 1);
        assert_eq!(state.releases.load(Ordering::Relaxed), 1);
        assert_eq!(state.destroyed.load(Ordering::Relaxed), 1);
        assert!(port.take_ready().is_none() && !port.applied());
        assert_eq!(report.submissions, t::Submissions::default());
        let record = output.lock().unwrap();
        skipped += usize::from(!record.entered);
        assert_eq!(record.writes, 0);
    }
    // Observed schedules vary; all must preserve cancellation rather than
    // replacing it with a channel-disconnection fault or starting playback.
    eprintln!("CANCEL_FORMAT_TRANSFER trials=32 skipped_factory={skipped}");
}

#[cfg(feature = "application-integration-controls")]
mod deterministic_refusal {
    use super::*;

    #[derive(Default)]
    struct FormatGate {
        state: Mutex<(Option<thread::ThreadId>, bool)>,
        event: Condvar,
    }
    impl FormatGate {
        fn received(&self) {
            let mut state = self.state.lock().unwrap();
            assert!(state.0.replace(thread::current().id()).is_none());
            self.event.notify_all();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !state.1 {
                let remaining = deadline.saturating_duration_since(Instant::now());
                assert!(!remaining.is_zero(), "Format gate was not released");
                state = self.event.wait_timeout(state, remaining).unwrap().0;
            }
        }
        fn wait_received(&self) -> thread::ThreadId {
            let mut state = self.state.lock().unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(owner) = state.0 {
                    return owner;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                assert!(!remaining.is_zero(), "Output did not receive the format");
                state = self.event.wait_timeout(state, remaining).unwrap().0;
            }
        }
        fn release(&self) {
            self.state.lock().unwrap().1 = true;
            self.event.notify_all();
        }
    }
    struct HeldFactory {
        inner: Factory,
        gate: Arc<FormatGate>,
        attempts: Arc<AtomicU64>,
    }
    impl s::OutputFactory for HeldFactory {
        type Device = Device;
        fn observe_format_received(&self) {
            self.gate.received();
        }
        fn open(
            self,
            spec: pcm::StreamSpec,
            settings: AudioSettings,
            cancel: &s::Cancellation,
        ) -> Result<s::Opened<Device>, s::OpenFailure> {
            self.attempts.fetch_add(1, Ordering::Relaxed);
            self.inner.open(spec, settings, cancel)
        }
    }

    #[test]
    fn cancellation_after_received_format_refuses_output_and_replies_canceled() {
        let sig = signals();
        let output = Arc::new(Mutex::new(Record::default()));
        let state = Arc::new(SetupRecord::default());
        let gate = Arc::new(FormatGate::default());
        let attempts = Arc::new(AtomicU64::new(0));
        let (mut port, task) = s::serial::prepare(
            request(218, None),
            HeldFactory {
                inner: Factory {
                    record: output.clone(),
                    control: sig.output.clone(),
                    hold: None,
                },
                gate: gate.clone(),
                attempts: attempts.clone(),
            },
            sig,
        )
        .unwrap();
        let cancel = port.cancellation();
        let original = state.clone();
        let owner = thread::spawn(move || {
            task.run(move || {
                *original.owner.lock().unwrap() = Some(thread::current().id());
                Ok(SetupOwner {
                    state: original,
                    cancel,
                    after_inspect: false,
                    registration_cancel: false,
                    inspect_error: false,
                    release_error: false,
                })
            })
        });
        let output_owner = gate.wait_received();
        // Both source-side cancellation fences have already accepted success.
        // The format is now on its original output owner, before the new fence.
        assert!(!port.cancellation().requested());
        assert_eq!(state.inspections.load(Ordering::Relaxed), 1);
        assert_eq!(state.releases.load(Ordering::Relaxed), 0);
        assert!(!owner.is_finished() && port.poll_retirement().unwrap().is_none());
        assert_ne!(output_owner, thread::current().id());
        assert_ne!(Some(output_owner), *state.owner.lock().unwrap());
        port.request_stop().unwrap();
        gate.release();
        let deadline = Instant::now() + Duration::from_secs(10);
        let report = loop {
            if let Some(report) = port.poll_retirement().unwrap() {
                break report;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        };
        assert!(owner.join().unwrap() && report.reusable(), "{report:?}");
        assert_eq!(
            attempts.load(Ordering::Relaxed),
            0,
            "Output factory entered after refusal"
        );
        assert!(
            matches!(
                report.decoder,
                Some(s::Fault::Transport(t::Error::Canceled))
            ),
            "{report:?}"
        );
        let failure = report.output.as_ref().expect("Original output refusal");
        assert!(
            matches!(failure.primary, s::Fault::Transport(t::Error::Canceled)),
            "{report:?}"
        );
        assert!(failure.cleanup.is_none() && failure.close.is_none());
        assert_eq!(state.releases.load(Ordering::Relaxed), 1);
        assert_eq!(state.destroyed.load(Ordering::Relaxed), 1);
        assert!(!report.output_ack && report.source_retired && report.output_released);
        assert!(port.take_ready().is_none() && !port.applied());
        assert_eq!(report.submissions, t::Submissions::default());
        let record = output.lock().unwrap();
        assert!(!record.entered && record.closed == 0 && record.writes == 0);
        eprintln!(
            "DETERMINISTIC_OUTPUT_REFUSAL format_received=true factory_calls=0 decoder=Canceled output=Canceled source_releases=1 source_drops=1 output_ack=false original_task_joined=true"
        );
    }
}

struct TransitionFactory(Factory);
impl s::OutputFactory for TransitionFactory {
    type Device = Device;
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Device>, s::OpenFailure> {
        let mut opened = self.0.open(spec, settings, cancel)?;
        opened.decision.endpoint.id = "Q".repeat(ENDPOINT_BYTES);
        Ok(opened)
    }
}

#[test]
fn successor_commit_preserves_exact_pcm_and_avoids_redundant_endpoint_clone() {
    let a = Fixture::new(577);
    let b = Fixture::new(1027);
    let mut engine = s::engine::Engine::<TransitionFactory>::spawn(
        || {
            (
                s::source::Owner::new(
                    Authority {
                        allowed: Arc::new(AtomicBool::new(true)),
                    },
                    p::OptionalRuntime::unavailable("Synthetic preparation control"),
                ),
                |_: &s::engine::Input| Ok(()),
            )
        },
        Arc::new(Signal::default()),
    )
    .unwrap();
    let sig = signals();
    let output = Arc::new(Mutex::new(Record {
        samples: Vec::with_capacity(65536),
        ..Default::default()
    }));
    ENDPOINT_ALLOCS.store(0, Ordering::Relaxed);
    PREPARATION_ALLOCS.store(0, Ordering::Relaxed);
    PREPARATION_BYTES.store(0, Ordering::Relaxed);
    COUNT_ENDPOINTS.store(true, Ordering::Relaxed);
    let mut port = engine
        .handle()
        .start_continuous(
            s::engine::Input {
                track: 1,
                observation: a.source.clone(),
                facts: a.facts.clone(),
                request: request(212, None),
            },
            TransitionFactory(Factory {
                record: output.clone(),
                control: sig.output.clone(),
                hold: None,
            }),
            sig,
        )
        .unwrap()
        .port;
    let mut next = request(212, None);
    next.stamp.source_generation = 2;
    next.stamp.track_segment = 2;
    next.stamp.handoff_ticket = 2;
    next.stamp.decode_generation = 213;
    port.continue_with(Some(s::engine::Input {
        track: 2,
        observation: b.source.clone(),
        facts: b.facts.clone(),
        request: next,
    }))
    .unwrap();
    // Keep both readiness records unpolled through the handoff. Capacity is two.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut finished = false;
    let mut readiness = Vec::new();
    let report = loop {
        let cursor = port.cursor();
        if cursor.identity.is_some_and(|id| id.source_generation == 2) && !finished {
            while let Some(ready) = port.take_ready() {
                readiness.push(ready);
            }
            port.continue_with(None).unwrap();
            finished = true;
        }
        if let Some(report) = port.poll_retirement().unwrap() {
            break report;
        }
        assert!(
            Instant::now() < deadline,
            "Transition did not finish: {cursor:?}"
        );
        thread::yield_now();
    };
    COUNT_ENDPOINTS.store(false, Ordering::Relaxed);
    let allocations = ENDPOINT_ALLOCS.load(Ordering::Relaxed);
    eprintln!("PREPARATION_ENDPOINT_ALLOCS {allocations}");
    eprintln!(
        "PREPARATION_REQUESTS count={} bytes={}",
        PREPARATION_ALLOCS.load(Ordering::Relaxed),
        PREPARATION_BYTES.load(Ordering::Relaxed)
    );
    assert!(report.reusable(), "{report:?}");
    assert!(finished && report.cursor.ended && report.output_ack && report.source_retired);
    assert_eq!(report.cursor.identity.unwrap().source_generation, 2);
    assert_eq!(report.cursor.source_frame, 1027);
    assert_eq!(report.submissions.content, 1604);
    assert_eq!(report.submissions.starvation, 0);
    assert_eq!(readiness.len(), 2);
    assert_eq!(readiness[0].identity.source_generation, 1);
    assert_eq!(readiness[1].identity.source_generation, 2);
    assert!(
        readiness
            .iter()
            .all(|r| r.conversion.is_some() && r.incarnation.is_some())
    );
    assert_eq!(output.lock().unwrap().closed, 1);
    let expected: Vec<_> = [577, 1027]
        .into_iter()
        .flat_map(|frames| {
            (0..frames * 2).map(|i| f64::from(0x40000001i32 - i * 991) / 2147483648.0)
        })
        .collect();
    let record = output.lock().unwrap();
    let samples: Vec<_> = record
        .samples
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    assert_eq!(&samples[..expected.len()], expected);
    assert!(samples[expected.len()..].iter().all(|v| *v == 0.0));
    drop(record);
    assert!(engine.join());
    // The retained baseline executed the same workload with 17 requests.
    // One redundant committed-Ready endpoint clone must disappear.
    assert_eq!(allocations, 16);
}

struct BackgroundOwner {
    source: s::source::SourceOwner<Authority>,
    cancel: s::Cancellation,
    opened: Arc<AtomicBool>,
    released: Arc<AtomicU64>,
    serviced: Arc<AtomicU64>,
}
impl t::worker::Provider for BackgroundOwner {
    fn validate(&mut self, segment: &t::worker::Segment) -> Result<(), t::SourceFault> {
        self.source.validate(segment)
    }
    fn pin(
        &mut self,
        segment: &t::worker::Segment,
    ) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        self.source.pin(segment)
    }
    fn open(
        &mut self,
        segment: &t::worker::Segment,
        cancel: t::Cancellation,
    ) -> Result<Box<dyn t::worker::Source>, t::SourceFault> {
        let source = self.source.open(segment, cancel)?;
        self.opened.store(true, Ordering::Release);
        Ok(source)
    }
}
impl s::DecodeOwner for BackgroundOwner {
    fn inspect(
        &mut self,
        cancel: kouphonic::decoder_core::Cancellation,
    ) -> s::Result<pcm::StreamSpec> {
        self.source.inspect(cancel)
    }
    fn activate(
        &mut self,
        decision: policy::Decision,
        stamp: p::Stamp,
    ) -> s::Result<t::worker::Segment> {
        self.source.activate(decision, stamp)
    }
    fn release(&mut self) -> s::Result<()> {
        self.released.fetch_add(1, Ordering::Relaxed);
        self.source.release()
    }
    fn background(&self) -> Option<Box<dyn FnMut()>> {
        let (opened, cancel, serviced) = (
            self.opened.clone(),
            self.cancel.clone(),
            self.serviced.clone(),
        );
        Some(Box::new(move || {
            if opened.load(Ordering::Acquire) && serviced.fetch_add(1, Ordering::Relaxed) == 0 {
                cancel.request().unwrap();
            }
        }))
    }
}

#[test]
fn background_cancellation_retires_real_source_and_output_without_publishing_pcm() {
    let f = Fixture::new(1027);
    let sig = signals();
    let output = Arc::new(Mutex::new(Record::default()));
    let (mut port, task) = s::serial::prepare(
        request(214, None),
        Factory {
            record: output.clone(),
            control: sig.output.clone(),
            hold: None,
        },
        sig,
    )
    .unwrap();
    let cancel = port.cancellation();
    let opened = Arc::new(AtomicBool::new(false));
    let released = Arc::new(AtomicU64::new(0));
    let serviced = Arc::new(AtomicU64::new(0));
    let (o, r, calls) = (opened.clone(), released.clone(), serviced.clone());
    let (observation, facts) = (f.source.clone(), f.facts.clone());
    let owner = thread::spawn(move || {
        task.run(|| {
            Ok(BackgroundOwner {
                source: s::source::Owner::new(
                    Authority {
                        allowed: Arc::new(AtomicBool::new(true)),
                    },
                    p::OptionalRuntime::unavailable("Synthetic preparation control"),
                )
                .source(observation, facts),
                cancel,
                opened: o,
                released: r,
                serviced: calls,
            })
        })
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let report = loop {
        if let Some(report) = port.poll_retirement().unwrap() {
            break report;
        }
        assert!(Instant::now() < deadline);
        thread::yield_now();
    };
    assert!(owner.join().unwrap() && report.reusable(), "{report:?}");
    assert!(opened.load(Ordering::Acquire));
    assert_eq!(released.load(Ordering::Relaxed), 1);
    assert!(serviced.load(Ordering::Relaxed) >= 1);
    assert!(!port.applied() && port.take_ready().is_none());
    assert_eq!(report.submissions, t::Submissions::default());
    assert!(report.output_ack && report.source_retired && report.output_released);
    assert_eq!(output.lock().unwrap().closed, 1);
    assert_eq!(output.lock().unwrap().writes, 0);
}
