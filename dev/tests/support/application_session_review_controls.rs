// GPL-3.0-only. Review-only regressions against frozen production source.
// Existing test helpers are included by the copied integration test module.
#[test]
fn review_resume_during_second_pause_uses_final_cursor() {
    let mut owner = s::intent::Owner::new(AudioSettings::default()).unwrap();
    let first = owner.explicit(7, false).unwrap();
    owner.take_setup().unwrap();
    owner.applied(first, identity(1)).unwrap();
    owner.pause().unwrap();
    owner.joined(&retired(t::Cursor {
        identity: Some(identity(1)), source_frame: 513, ..Default::default()
    }));
    let resume = owner.explicit(7, true).unwrap();
    owner.take_setup().unwrap();
    owner.applied(resume, identity(1)).unwrap();
    owner.pause().unwrap();
    // A quick Resume is accepted while the second Pause is still retiring.
    owner.explicit(7, true).unwrap();
    assert!(owner.take_setup().is_none());
    owner.joined(&retired(t::Cursor {
        identity: Some(identity(1)), source_frame: 1000, ..Default::default()
    }));
    assert_eq!(owner.consumed(), Some((7, 1000)));
    assert_eq!(owner.take_setup().unwrap().source_frame, 1000);
}

#[test]
fn review_seek_to_end_preserves_source_anchor() {
    let f = Fixture::new(1027);
    let record = Arc::new(Mutex::new(Record::default()));
    let mut session = start(&f, request(2, Some(1027)), record, None);
    let report = joined(&mut session);
    assert!(report.reusable(), "{report:?}");
    assert!(report.cursor.ended);
    assert!(!session.applied());
    assert_eq!(report.cursor.source_frame, 1027);
}

struct InspectFailure {
    released: Arc<AtomicBool>,
}
impl t::worker::Provider for InspectFailure {
    fn validate(&mut self, _: &t::worker::Segment) -> Result<(), t::SourceFault> { unreachable!() }
    fn pin(&mut self, _: &t::worker::Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> { unreachable!() }
    fn open(&mut self, _: &t::worker::Segment, _: t::Cancellation) -> Result<Box<dyn t::worker::Source>, t::SourceFault> { unreachable!() }
}
impl s::DecodeOwner for InspectFailure {
    fn inspect(&mut self, _: kouphonic::decoder_core::Cancellation) -> s::Result<pcm::StreamSpec> {
        Err(s::Fault::Transport(t::Error::Source(t::SourceFault::Internal)))
    }
    fn activate(&mut self, _: policy::Decision, _: p::Stamp) -> s::Result<t::worker::Segment> { unreachable!() }
    fn release(&mut self) -> s::Result<()> {
        self.released.store(true, Ordering::Release);
        Err(s::Fault::Transport(t::Error::Source(t::SourceFault::Internal)))
    }
}
#[test]
fn review_failed_inspection_does_not_certify_safe_retirement() {
    let sig = signals();
    let released = Arc::new(AtomicBool::new(false));
    let marker = released.clone();
    let mut session = s::Session::spawn(
        request(2, None), move || Ok(InspectFailure { released: marker }),
        Factory { record: Arc::new(Mutex::new(Record::default())), control: sig.output.clone(), hold: None },
        sig,
    ).unwrap();
    let report = joined(&mut session);
    assert!(!report.reusable(), "Unsafe owner certified reusable; release_called={}, report={report:?}", released.load(Ordering::Acquire));
}
