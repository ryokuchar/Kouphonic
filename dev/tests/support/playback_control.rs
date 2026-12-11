// GPL-3.0-only. Final retirement must dominate queued display telemetry.
fn wait_without_cursor(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "Original owner did not progress");
        thread::yield_now();
    }
}

#[derive(Default)]
struct ConsumptionBarrier {
    state: Mutex<(bool, bool)>,
    event: Condvar,
}
impl ConsumptionBarrier {
    fn hold(&self) {
        let mut state = self.state.lock().unwrap();
        state.0 = true;
        self.event.notify_all();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !state.1 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "Stop did not release consumption barrier"
            );
            state = self.event.wait_timeout(state, remaining).unwrap().0;
        }
    }
    fn wait_reached(&self) {
        let mut state = self.state.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !state.0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "Output did not reach consumption barrier"
            );
            state = self.event.wait_timeout(state, remaining).unwrap().0;
        }
    }
    fn release(&self) {
        self.state.lock().unwrap().1 = true;
        self.event.notify_all();
    }
}

struct ControlledFactory {
    inner: Factory,
    barrier: Option<Arc<ConsumptionBarrier>>,
}
struct ControlledDevice {
    inner: Device,
    barrier: Option<Arc<ConsumptionBarrier>>,
}
impl t::Device for ControlledDevice {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        t::Device::clock(&mut self.inner)
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> t::Result<()> {
        t::Device::write(&mut self.inner, frames, bytes)
    }
    fn halt(&mut self) -> t::Result<()> {
        t::Device::halt(&mut self.inner)
    }
}
impl s::Output for ControlledDevice {
    fn start(&mut self) -> t::Result<()> {
        s::Output::start(&mut self.inner)
    }
    fn available(&mut self) -> t::Result<usize> {
        s::Output::available(&mut self.inner)
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        let result = s::Output::wait(&mut self.inner, ms)?;
        if let Some(barrier) = &self.barrier
            && self.inner.record.lock().unwrap().consumed == 128
        {
            // Freeze the synthetic consumed clock before output can observe EOF.
            // Release only after the test has requested cancellation.
            barrier.hold();
        }
        Ok(result)
    }
    fn close(self) -> t::Result<()> {
        s::Output::close(self.inner)
    }
}
impl s::OutputFactory for ControlledFactory {
    type Device = ControlledDevice;
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Self::Device>, s::OpenFailure> {
        let opened = s::OutputFactory::open(self.inner, spec, settings, cancel)?;
        Ok(s::Opened {
            device: ControlledDevice {
                inner: opened.device,
                barrier: self.barrier,
            },
            decision: opened.decision,
            buffer_frames: opened.buffer_frames,
            period_frames: opened.period_frames,
        })
    }
}

fn assert_final_extent(cursor: t::Cursor, stop: bool, context: &str) {
    if stop {
        assert_eq!(cursor.source_frame, 128, "{context}");
        assert!(
            !cursor.ended && cursor.source_frame < 1027,
            "{context}: {cursor:?}"
        );
    } else {
        assert_eq!(cursor.source_frame, 1027, "{context}");
        assert!(cursor.ended, "{context}: {cursor:?}");
    }
    eprintln!(
        "FINAL_EXTENT {context} stop={stop} source_frame={} ended={}",
        cursor.source_frame, cursor.ended
    );
}

#[test]
fn serial_retirement_cursor_survives_unpolled_telemetry() {
    let f = Fixture::new(1027);
    // Exercise both completion APIs, EOF and Stop after the telemetry ring fills.
    for poll in [false, true] {
        for stop in [false, true] {
            let record = Arc::new(Mutex::new(Record::default()));
            let sig = signals();
            let barrier = stop.then(|| Arc::new(ConsumptionBarrier::default()));
            let (mut port, task) = s::serial::prepare(
                request(2, None),
                ControlledFactory {
                    inner: Factory {
                        record: record.clone(),
                        control: sig.output.clone(),
                        hold: None,
                    },
                    barrier: barrier.clone(),
                },
                sig,
            )
            .unwrap();
            let cancel = port.cancellation();
            let stopper = barrier.map(|barrier| {
                thread::spawn(move || {
                    barrier.wait_reached();
                    let result = cancel.request();
                    barrier.release();
                    result.unwrap();
                })
            });
            let owner = s::source::Owner::new(
                Authority {
                    allowed: Arc::new(AtomicBool::new(true)),
                },
                p::OptionalRuntime::unavailable("Synthetic control"),
            );
            assert!(task.run(|| Ok(owner.source(f.source.clone(), f.facts.clone()))));
            if let Some(stopper) = stopper {
                stopper.join().unwrap();
            }
            let report = if poll {
                port.poll_retirement().unwrap().unwrap()
            } else {
                port.take_retirement().unwrap()
            };
            assert!(
                report.reusable() && report.output_ack && report.source_retired,
                "{report:?}"
            );
            assert_final_extent(report.cursor, stop, &format!("serial poll={poll}"));
            assert_eq!(record.lock().unwrap().closed, 1);
            for _ in 0..3 {
                assert_eq!(port.cursor(), report.cursor, "poll={poll} stop={stop}");
                assert_eq!(port.submissions(), report.submissions);
            }
        }
    }
}

#[test]
fn joined_session_cursor_survives_unpolled_telemetry() {
    let f = Fixture::new(1027);
    for stop in [false, true] {
        let record = Arc::new(Mutex::new(Record::default()));
        let sig = signals();
        let barrier = stop.then(|| Arc::new(ConsumptionBarrier::default()));
        let (observation, facts) = (f.source.clone(), f.facts.clone());
        let mut session = s::Session::spawn(
            request(2, None),
            move || {
                Ok(s::source::Owner::new(
                    Authority {
                        allowed: Arc::new(AtomicBool::new(true)),
                    },
                    p::OptionalRuntime::unavailable("Synthetic control"),
                )
                .source(observation, facts))
            },
            ControlledFactory {
                inner: Factory {
                    record: record.clone(),
                    control: sig.output.clone(),
                    hold: None,
                },
                barrier: barrier.clone(),
            },
            sig,
        )
        .unwrap();
        if let Some(barrier) = barrier {
            barrier.wait_reached();
            let result = session.request_stop();
            barrier.release();
            result.unwrap();
        }
        let mut report = None;
        wait_without_cursor(|| {
            report = session.try_join();
            report.is_some()
        });
        let report = report.unwrap();
        assert!(
            report.reusable() && report.output_ack && report.source_retired,
            "{report:?}"
        );
        assert_final_extent(report.cursor, stop, "session");
        assert_eq!(record.lock().unwrap().closed, 1);
        for _ in 0..3 {
            assert_eq!(session.cursor(), report.cursor, "stop={stop}");
            assert_eq!(session.submissions(), report.submissions);
        }
    }
}

#[test]
fn queued_cancellation_skips_source_admission_and_output_acquisition() {
    use technical::Probe as _;
    let f = Fixture::new(64);
    let hold = Arc::new(Signal::default());
    let held = hold.clone();
    let admissions = Arc::new(AtomicU64::new(0));
    let admitted = admissions.clone();
    let mut engine = s::engine::Engine::<Factory>::spawn(
        move || {
            while !held.wait(5).unwrap() {}
            let owner = s::source::Owner::new(
                Authority {
                    allowed: Arc::new(AtomicBool::new(true)),
                },
                p::OptionalRuntime::unavailable("Synthetic control"),
            );
            (owner, move |_: &s::engine::Input| {
                admitted.fetch_add(1, Ordering::Relaxed);
                Ok(())
            })
        },
        Arc::new(Signal::default()),
    )
    .unwrap();
    let handle = engine.handle();
    let sig = signals();
    let record = Arc::new(Mutex::new(Record::default()));
    let mut port = handle
        .start(
            s::engine::Input {
                track: 1,
                observation: f.source.clone(),
                facts: f.facts.clone(),
                request: request(2, None),
            },
            Factory {
                record: record.clone(),
                control: sig.output.clone(),
                hold: None,
            },
            sig,
        )
        .unwrap()
        .port;
    port.request_stop().unwrap();
    t::Wake::wake(&*hold).unwrap();
    let mut report = None;
    wait_without_cursor(|| {
        report = port.poll_retirement().unwrap();
        report.is_some()
    });
    let report = report.unwrap();
    assert!(
        report.reusable() && report.source_retired && report.output_released,
        "{report:?}"
    );
    assert_eq!(
        admissions.load(Ordering::Relaxed),
        0,
        "Canceled queued work must not enter SQL/source admission"
    );
    assert!(matches!(
        report.decoder,
        Some(s::Fault::Transport(t::Error::Canceled))
    ));
    assert!(
        !record.lock().unwrap().entered,
        "No output owner was acquired"
    );
    assert!(!port.applied() && !report.output_ack);
    // The persistent owner survives the rejected task and accepts idle probes.
    assert_eq!(
        handle
            .probe()
            .probe(&f.source, &AtomicBool::new(false))
            .unwrap(),
        f.facts
    );
    assert!(!engine.finished() && !handle.failed());
    assert!(engine.join());
}
