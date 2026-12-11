// GPL-3.0-only. Scoped repair controls; synthetic input and output only.
#[test]
fn repair_first_queued_resume_and_replacement_keep_capture_and_identity() {
    let mut owner = s::intent::Owner::new(AudioSettings::default()).unwrap();
    let first = owner.explicit(7, false).unwrap();
    owner.take_setup().unwrap();
    owner.applied(first, identity(1)).unwrap();
    owner.pause().unwrap();
    let queued = owner.explicit(7, true).unwrap();
    assert!(owner.take_setup().is_none());
    owner.joined(&retired(t::Cursor {
        identity: Some(identity(1)),
        source_frame: 700,
        ..Default::default()
    }));
    let resolved = owner.take_setup().unwrap();
    assert_eq!(resolved.command, queued.command);
    assert_eq!(resolved.capture.settings(), queued.capture.settings());
    assert_eq!(resolved.source_frame, 700);
    assert!(
        owner.applied(queued, identity(1)).is_err(),
        "Provisional Resume receipt is not the resolved setup"
    );
    owner.applied(resolved, identity(1)).unwrap();
    owner.pause().unwrap();
    owner.explicit(7, true).unwrap();
    let replacement = owner.explicit(8, false).unwrap();
    owner.joined(&retired(t::Cursor {
        identity: Some(identity(1)),
        source_frame: 900,
        ..Default::default()
    }));
    let setup = owner.take_setup().unwrap();
    assert_eq!(
        (setup.command, setup.track, setup.source_frame),
        (replacement.command, 8, 0)
    );
}
#[test]
fn repair_empty_source_reports_zero_terminal_extent_without_start() {
    let f = Fixture::new(0);
    let record = Arc::new(Mutex::new(Record::default()));
    let mut session = start(&f, request(2, None), record.clone(), None);
    let report = joined(&mut session);
    assert!(report.reusable(), "{report:?}");
    assert!(report.cursor.ended, "{report:?}");
    assert_eq!(report.cursor.source_frame, 0);
    assert_eq!(report.cursor.physical_frame, 0);
    assert!(!session.applied());
    assert_eq!(record.lock().unwrap().writes, 0);
}
struct BadCapacity(Factory);
impl s::OutputFactory for BadCapacity {
    type Device = Device;
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Device>, s::OpenFailure> {
        let mut opened = s::OutputFactory::open(self.0, spec, settings, cancel)?;
        opened.buffer_frames = 0;
        Ok(opened)
    }
}
#[test]
fn repair_invalid_transport_geometry_preserves_persistent_registry_and_closes_output() {
    let f = Fixture::new(64);
    let owner = s::source::Owner::new(
        Authority {
            allowed: Arc::new(AtomicBool::new(true)),
        },
        p::OptionalRuntime::unavailable("Synthetic control"),
    );
    for epoch in 2..7 {
        let sig = signals();
        let record = Arc::new(Mutex::new(Record::default()));
        let (mut port, task) = s::serial::prepare(
            request(epoch, None),
            BadCapacity(Factory {
                record: record.clone(),
                control: sig.output.clone(),
                hold: None,
            }),
            sig,
        )
        .unwrap();
        assert!(task.run(|| Ok(owner.source(f.source.clone(), f.facts.clone()))));
        let report = port.poll_retirement().unwrap().unwrap();
        assert!(report.reusable(), "{report:?}");
        assert!(
            // TransportPlan validates geometry before source activation or
            // movable-slot construction, so zero frames is a capacity refusal.
            matches!(report.decoder, Some(s::Fault::Transport(t::Error::Capacity))),
            "{report:?}"
        );
        assert!(
            port.poll_retirement().is_err(),
            "Exactly one task retirement"
        );
        let record = record.lock().unwrap();
        assert!(!record.started);
        assert_eq!(record.writes, 0);
        assert_eq!(record.closed, 1, "Original acquired output closes exactly once");
    }
    assert!(owner.retire_bindings());
}
struct HeldRelease {
    entered: Arc<AtomicBool>,
    hold: Arc<Signal>,
}
impl t::worker::Provider for HeldRelease {
    fn validate(&mut self, _: &t::worker::Segment) -> Result<(), t::SourceFault> {
        unreachable!()
    }
    fn pin(&mut self, _: &t::worker::Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        unreachable!()
    }
    fn open(
        &mut self,
        _: &t::worker::Segment,
        _: t::Cancellation,
    ) -> Result<Box<dyn t::worker::Source>, t::SourceFault> {
        unreachable!()
    }
}
impl s::DecodeOwner for HeldRelease {
    fn inspect(&mut self, _: kouphonic::decoder_core::Cancellation) -> s::Result<pcm::StreamSpec> {
        Err(s::Fault::InvalidRequest)
    }
    fn activate(&mut self, _: policy::Decision, _: p::Stamp) -> s::Result<t::worker::Segment> {
        unreachable!()
    }
    fn release(&mut self) -> s::Result<()> {
        self.entered.store(true, Ordering::Release);
        while !self.hold.wait(5).unwrap() {}
        Err(s::Fault::Transport(t::Error::Source(
            t::SourceFault::Internal,
        )))
    }
}
#[test]
fn repair_failed_setup_keeps_primary_and_waits_for_actual_failed_release() {
    let sig = signals();
    let entered = Arc::new(AtomicBool::new(false));
    let hold = Arc::new(Signal::default());
    let (e, h) = (entered.clone(), hold.clone());
    let mut session = s::Session::spawn(
        request(2, None),
        move || {
            Ok(HeldRelease {
                entered: e,
                hold: h,
            })
        },
        Factory {
            record: Arc::new(Mutex::new(Record::default())),
            control: sig.output.clone(),
            hold: None,
        },
        sig,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !entered.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    session.request_stop().unwrap();
    let premature = session.try_join().is_some();
    t::Wake::wake(&*hold).unwrap();
    assert!(!premature, "Cancellation cannot complete held cleanup");
    let report = joined(&mut session);
    assert!(matches!(report.decoder, Some(s::Fault::InvalidRequest)));
    assert_eq!(
        report.source_cleanup,
        Some(t::Error::Source(t::SourceFault::Internal))
    );
    assert!(!report.source_retired && !report.reusable());
}

struct UnknownTotal(s::source::SourceOwner<Authority>);
impl t::worker::Provider for UnknownTotal {
    fn validate(&mut self, segment: &t::worker::Segment) -> Result<(), t::SourceFault> {
        self.0.validate(segment)
    }
    fn pin(
        &mut self,
        segment: &t::worker::Segment,
    ) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        self.0.pin(segment)
    }
    fn open(
        &mut self,
        segment: &t::worker::Segment,
        cancel: t::Cancellation,
    ) -> Result<Box<dyn t::worker::Source>, t::SourceFault> {
        self.0.open(segment, cancel)
    }
}
impl s::DecodeOwner for UnknownTotal {
    fn inspect(
        &mut self,
        cancel: kouphonic::decoder_core::Cancellation,
    ) -> s::Result<pcm::StreamSpec> {
        let mut spec = self.0.inspect(cancel)?;
        spec.exact_presentation_total = None;
        Ok(spec)
    }
    fn activate(
        &mut self,
        decision: policy::Decision,
        stamp: p::Stamp,
    ) -> s::Result<t::worker::Segment> {
        self.0.activate(decision, stamp)
    }
    fn release(&mut self) -> s::Result<()> {
        self.0.release()
    }
    fn verified_end(&self) -> Option<Box<dyn Fn() -> Option<u64>>> {
        self.0.verified_end()
    }
}
#[test]
fn repair_terminal_extent_uses_verified_source_end_when_total_is_unknown() {
    let f = Fixture::new(1027);
    let sig = signals();
    let (observation, facts) = (f.source.clone(), f.facts.clone());
    let mut session = s::Session::spawn(
        request(2, Some(1027)),
        move || {
            Ok(UnknownTotal(
                s::source::Owner::new(
                    Authority {
                        allowed: Arc::new(AtomicBool::new(true)),
                    },
                    p::OptionalRuntime::unavailable("Synthetic control"),
                )
                .source(observation, facts),
            ))
        },
        Factory {
            record: Arc::new(Mutex::new(Record::default())),
            control: sig.output.clone(),
            hold: None,
        },
        sig,
    )
    .unwrap();
    let report = joined(&mut session);
    assert!(report.reusable() && report.cursor.ended, "{report:?}");
    assert_eq!(report.cursor.source_frame, 1027);
    assert_eq!(report.cursor.physical_frame, 0);
    assert!(!session.applied());
}
