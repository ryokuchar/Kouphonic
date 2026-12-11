//! GPL-3.0-only. Synthetic typed session lifecycle; no native endpoint/GUI.
#![cfg(windows)]
#[path = "support/playback_preparation.rs"]
mod preparation_controls;
#[path = "support/playback_transition_fences.rs"]
mod transition_fence_controls;
use kouphonic::{
    decoder_provider as p, import_source,
    metadata::technical,
    pcm,
    playback::{output_policy as policy, session as s, typed_transport as t},
    settings::audio::AudioSettings,
};
use s::DecodeOwner as _;
use s::Signal as _;
use std::{
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use t::worker::Provider as _;

#[derive(Default)]
struct Signal {
    value: Mutex<bool>,
    event: Condvar,
}
impl t::Wake for Signal {
    fn wake(&self) -> t::Result<()> {
        *self.value.lock().unwrap() = true;
        self.event.notify_all();
        Ok(())
    }
}
impl s::Signal for Signal {
    fn wait(&self, ms: u32) -> t::Result<bool> {
        let mut flag = self.value.lock().unwrap();
        if !*flag {
            flag = self
                .event
                .wait_timeout(flag, Duration::from_millis(u64::from(ms)))
                .unwrap()
                .0;
        }
        let result = *flag;
        *flag = false;
        Ok(result)
    }
}
fn signals() -> s::Signals {
    s::Signals {
        decoder: Arc::new(Signal::default()),
        output: Arc::new(Signal::default()),
    }
}
struct Fixture {
    root: PathBuf,
    source: import_source::IdentifiedSource,
    facts: technical::Facts,
}
impl Fixture {
    fn new(frames: usize) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("session-fixtures");
        std::fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("synthetic.renamed");
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + frames as u32 * 8).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(48000u32.to_le_bytes());
        b.extend(384000u32.to_le_bytes());
        b.extend(8u16.to_le_bytes());
        b.extend(32u16.to_le_bytes());
        b.extend(b"data");
        b.extend((frames as u32 * 8).to_le_bytes());
        for i in 0..frames * 2 {
            b.extend((0x40000001i32 - i as i32 * 991).to_le_bytes());
        }
        std::fs::write(&path, b).unwrap();
        let source = import_source::identify(&path).unwrap();
        let inspection = p::inspect(source.clone(), Default::default()).unwrap();
        let facts = s::source::facts(&source, &inspection).unwrap();
        drop(inspection);
        Self {
            root,
            source,
            facts,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let path = self.root.canonicalize().unwrap();
        assert!(path.parent().unwrap().ends_with("session-fixtures"));
        std::fs::remove_dir_all(path).unwrap();
    }
}
struct Authority {
    allowed: Arc<AtomicBool>,
}
impl p::Authority for Authority {
    fn validate(&mut self, _: &t::worker::Segment) -> p::Result<()> {
        if self.allowed.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(p::Error {
                fault: t::SourceFault::SourceChanged,
                diagnostic: p::Diagnostic {
                    cause: p::Cause::Stale,
                    os_code: None,
                    detail: "Session fixture revoked".into(),
                },
            })
        }
    }
}
#[derive(Default)]
struct Record {
    submitted: u64,
    consumed: u64,
    started: bool,
    writes: usize,
    closed: usize,
    owner: Option<thread::ThreadId>,
    entered: bool,
    halt_fail: bool,
    close_fail: bool,
    samples: Vec<u8>,
}
struct Factory {
    record: Arc<Mutex<Record>>,
    control: Arc<dyn s::Signal>,
    hold: Option<Arc<Signal>>,
}
struct Device {
    record: Arc<Mutex<Record>>,
    control: Arc<dyn s::Signal>,
    owner: thread::ThreadId,
}
impl Device {
    fn check(&self) {
        assert_eq!(self.owner, thread::current().id());
    }
}
impl t::Device for Device {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        self.check();
        Ok((self.record.lock().unwrap().consumed, 48000))
    }
    fn write(&mut self, n: usize, bytes: &[u8]) -> t::Result<()> {
        self.check();
        let mut r = self.record.lock().unwrap();
        assert!(r.submitted - r.consumed + n as u64 <= 64);
        r.submitted += n as u64;
        r.writes += 1;
        r.samples.extend(bytes);
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        self.check();
        let mut r = self.record.lock().unwrap();
        r.started = false;
        if r.halt_fail {
            Err(t::Error::Device(-41))
        } else {
            Ok(())
        }
    }
}
impl s::Output for Device {
    fn start(&mut self) -> t::Result<()> {
        self.check();
        self.record.lock().unwrap().started = true;
        Ok(())
    }
    fn available(&mut self) -> t::Result<usize> {
        self.check();
        let r = self.record.lock().unwrap();
        Ok(64 - (r.submitted - r.consumed) as usize)
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        self.check();
        let wake = self.control.wait(ms.min(1))?;
        let mut r = self.record.lock().unwrap();
        if r.started {
            r.consumed = (r.consumed + 16).min(r.submitted);
            Ok(true)
        } else {
            Ok(wake)
        }
    }
    fn close(self) -> t::Result<()> {
        self.check();
        let mut r = self.record.lock().unwrap();
        r.closed += 1;
        if r.close_fail {
            Err(t::Error::Device(-42))
        } else {
            Ok(())
        }
    }
}
impl s::OutputFactory for Factory {
    type Device = Device;
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &s::Cancellation,
    ) -> std::result::Result<s::Opened<Device>, s::OpenFailure> {
        self.record.lock().unwrap().entered = true;
        if let Some(hold) = self.hold {
            while !hold.wait(5).unwrap() {}
        }
        if cancel.requested() {
            return Err(s::OpenFailure {
                primary: s::Fault::Transport(t::Error::Canceled),
                cleanup: None,
                close: None,
            });
        }
        let owner = thread::current().id();
        self.record.lock().unwrap().owner = Some(owner);
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: "fake-no-endpoint".into(),
                generation: 1,
            },
            policy::Source {
                rate: spec.rate,
                layout: spec.layout,
                native: spec.native,
            },
            settings.config.negotiation().unwrap().1,
            policy::Tuple::new(
                48000,
                spec.layout.mask(),
                pcm::Encoding::Float64,
                policy::HeaderForm::Extensible,
            )
            .unwrap()
            .wire(),
        )
        .unwrap();
        Ok(s::Opened {
            device: Device {
                record: self.record,
                control: self.control,
                owner,
            },
            decision,
            buffer_frames: 64,
            period_frames: 16,
        })
    }
}
fn request(epoch: u64, target: Option<u64>) -> s::Request {
    let mut settings = AudioSettings::default();
    settings.config.force_f64 = true;
    s::Request {
        stamp: p::Stamp {
            source_generation: 1,
            session: epoch,
            output_epoch: epoch,
            device_generation: 1,
            settings_revision: 1,
            track_segment: 1,
            handoff_ticket: 0,
            decode_generation: epoch,
            membership_revision: 1,
            query_revision: 1,
        },
        settings,
        target,
        gain: 1.0,
        muted: false,
    }
}
fn start(
    f: &Fixture,
    request: s::Request,
    record: Arc<Mutex<Record>>,
    hold: Option<Arc<Signal>>,
) -> s::Session {
    let signals = signals();
    let control = signals.output.clone();
    let observation = f.source.clone();
    let facts = f.facts.clone();
    let allowed = Arc::new(AtomicBool::new(true));
    s::Session::spawn(
        request,
        move || {
            Ok(s::source::Owner::new(
                Authority { allowed },
                p::OptionalRuntime::unavailable("Synthetic Symphonia-only control"),
            )
            .source(observation, facts))
        },
        Factory {
            record,
            control,
            hold,
        },
        signals,
    )
    .unwrap()
}
fn joined(session: &mut s::Session) -> s::Joined {
    let start = Instant::now();
    loop {
        session.cursor();
        if let Some(result) = session.try_join() {
            return result;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "Session did not retire"
        );
        thread::yield_now();
    }
}

#[test]
fn serial_engine_reuses_one_provider_for_probe_and_successive_retired_tasks() {
    use technical::Probe as _;
    let f = Fixture::new(64);
    let created = Arc::new(AtomicU64::new(0));
    let threads = Arc::new(Mutex::new(Vec::new()));
    let (c, ids) = (created.clone(), threads.clone());
    let mut engine = s::engine::Engine::<Factory>::spawn(
        move || {
            c.fetch_add(1, Ordering::AcqRel);
            let owner = s::source::Owner::new(
                Authority {
                    allowed: Arc::new(AtomicBool::new(true)),
                },
                p::OptionalRuntime::unavailable("Synthetic Symphonia-only control"),
            );
            (owner, move |_: &s::engine::Input| {
                ids.lock().unwrap().push(thread::current().id());
                Ok(())
            })
        },
        Arc::new(Signal::default()),
    )
    .unwrap();
    let handle = engine.handle();
    assert_eq!(
        handle
            .probe()
            .probe(&f.source, &AtomicBool::new(false))
            .unwrap(),
        f.facts
    );
    // More than the bounded registry capacity verifies that every completed
    // task releases its actual source registration before admitting another.
    for epoch in 2..7 {
        let signals = signals();
        let record = Arc::new(Mutex::new(Record {
            samples: Vec::with_capacity(65536),
            ..Default::default()
        }));
        let mut port = handle
            .start(
                s::engine::Input {
                    track: 1,
                    observation: f.source.clone(),
                    facts: f.facts.clone(),
                    request: request(epoch, None),
                },
                Factory {
                    record: record.clone(),
                    control: signals.output.clone(),
                    hold: None,
                },
                signals,
            )
            .unwrap()
            .port;
        let deadline = Instant::now() + Duration::from_secs(10);
        let report = loop {
            if let Some(report) = port.poll_retirement().unwrap() {
                break report;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        };
        assert!(report.reusable(), "{report:?}");
        assert_eq!(report.cursor.source_frame, 64);
        assert_eq!(report.submissions.content, 64);
        assert_eq!(
            report.submissions.silence,
            record.lock().unwrap().submitted - 64
        );
        assert_eq!(port.submissions(), report.submissions);
        assert!(report.cursor.ended && port.applied());
        assert_eq!(record.lock().unwrap().closed, 1);
        assert_eq!(
            handle
                .probe()
                .probe(&f.source, &AtomicBool::new(false))
                .unwrap(),
            f.facts
        );
    }
    assert_eq!(created.load(Ordering::Acquire), 1);
    let ids = threads.lock().unwrap();
    assert_eq!(ids.len(), 5);
    assert!(
        ids.iter()
            .all(|id| *id == ids[0] && *id != thread::current().id())
    );
    assert!(!engine.finished());
    engine.request_close();
    assert!(engine.join());
    assert!(engine.finished());
    assert_eq!(
        handle.probe().probe(&f.source, &AtomicBool::new(false)),
        Err(technical::ProbeError::RuntimeUnavailable)
    );
}

#[test]
fn session_seek_to_end_finishes_without_claiming_output_started() {
    let f = Fixture::new(1027);
    let record = Arc::new(Mutex::new(Record {
        samples: Vec::with_capacity(65536),
        ..Default::default()
    }));
    let mut session = start(&f, request(2, Some(1027)), record.clone(), None);
    let report = joined(&mut session);
    assert!(report.reusable(), "{report:?}");
    assert!(report.cursor.ended);
    assert!(!session.applied(), "No native Start was acknowledged");
    assert_eq!(report.submissions, t::Submissions::default());
    assert_eq!(record.lock().unwrap().submitted, 0);
    assert!(!record.lock().unwrap().started);
    assert_eq!(record.lock().unwrap().closed, 1);
}

#[test]
fn session_typed_complete_eof_uses_consumed_clock_and_original_close() {
    let f = Fixture::new(1027);
    let record = Arc::new(Mutex::new(Record {
        samples: Vec::with_capacity(65536),
        ..Default::default()
    }));
    let mut session = start(&f, request(2, None), record.clone(), None);
    let report = joined(&mut session);
    assert!(report.reusable(), "{report:?}");
    assert!(report.cursor.ended);
    assert!(session.applied());
    assert_eq!(report.cursor.source_frame, 1027);
    assert!(report.output_ack && report.source_retired);
    assert_eq!(record.lock().unwrap().closed, 1);
    let r = record.lock().unwrap();
    assert_eq!(report.submissions.content, 1027);
    assert_eq!(report.submissions.silence, r.submitted - 1027);
    assert_eq!(report.submissions.padding, r.submitted - 1027);
    assert_eq!(report.submissions.starvation, 0);
    assert_eq!(session.submissions(), report.submissions);
    let expected = (0..1027 * 2)
        .map(|i| f64::from(0x40000001i32 - i * 991) / 2147483648.0)
        .collect::<Vec<_>>();
    let samples = r
        .samples
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect::<Vec<_>>();
    assert_eq!(&samples[..expected.len()], expected);
    assert!(samples[expected.len()..].iter().all(|x| *x == 0.0));
}
#[test]
fn session_stop_during_setup_waits_for_original_owners_without_ready() {
    let f = Fixture::new(1027);
    let record = Arc::new(Mutex::new(Record::default()));
    let hold = Arc::new(Signal::default());
    let mut session = start(&f, request(4, None), record.clone(), Some(hold.clone()));
    let deadline = Instant::now();
    while !record.lock().unwrap().entered {
        assert!(deadline.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    session.request_stop().unwrap();
    assert!(session.try_join().is_none());
    t::Wake::wake(&*hold).unwrap();
    let report = joined(&mut session);
    assert!(report.reusable(), "{report:?}");
    assert_eq!(report.submissions, t::Submissions::default());
    assert_eq!(record.lock().unwrap().submitted, 0);
    assert!(session.take_ready().is_none());
    assert_eq!(record.lock().unwrap().writes, 0);
}
#[test]
fn session_seek_reconstructs_exact_anchor_in_a_fresh_epoch() {
    let f = Fixture::new(1027);
    let record = Arc::new(Mutex::new(Record {
        samples: Vec::with_capacity(65536),
        ..Default::default()
    }));
    let mut session = start(&f, request(6, Some(513)), record.clone(), None);
    let report = joined(&mut session);
    assert!(report.reusable(), "{report:?}");
    assert_eq!(report.cursor.source_frame, 1027);
    let r = record.lock().unwrap();
    let first = f64::from_le_bytes(r.samples[..8].try_into().unwrap());
    assert_eq!(
        first,
        f64::from(0x40000001i32 - 513 * 2 * 991) / 2147483648.0
    );
}
#[test]
fn session_primary_quiesce_and_consuming_close_failures_are_all_retained() {
    let f = Fixture::new(1027);
    let record = Arc::new(Mutex::new(Record {
        samples: Vec::with_capacity(65536),
        halt_fail: true,
        close_fail: true,
        ..Default::default()
    }));
    let mut session = start(&f, request(8, None), record.clone(), None);
    let report = joined(&mut session);
    assert!(!report.reusable());
    let failure = report.output.unwrap();
    assert_eq!(failure.cleanup, Some(t::Error::Device(-41)));
    assert_eq!(failure.close, Some(t::Error::Device(-42)));
    assert!(!report.output_ack);
    assert_eq!(record.lock().unwrap().closed, 1);
}

#[test]
fn probe_port_uses_the_same_provider_and_stays_busy_through_source_retire() {
    let f = Fixture::new(64);
    let owner = s::source::Owner::new(
        Authority {
            allowed: Arc::new(AtomicBool::new(true)),
        },
        p::OptionalRuntime::unavailable("No optional runtime in this fixture"),
    );
    let mut source_owner = owner.source(f.source.clone(), f.facts.clone());
    let spec = source_owner.inspect(Default::default()).unwrap();
    let req = request(10, None);
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "synthetic".into(),
            generation: 1,
        },
        policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        },
        req.settings.config.negotiation().unwrap().1,
        policy::Tuple::new(
            48000,
            3,
            pcm::Encoding::Float64,
            policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap();
    let segment = source_owner.activate(decision.clone(), req.stamp).unwrap();
    let (_writer, renderer, control) = t::transport(
        &decision,
        t::Fence {
            epoch: 10,
            device: 1,
            session: 10,
            settings: 1,
        },
        16,
        64,
    )
    .unwrap();
    let mut active = source_owner
        .open(&segment, control.cancellation(10))
        .unwrap();
    let wake = Arc::new(Signal::default());
    let (client, mut server) = s::probe::channel(wake.clone());
    let mut ask = || {
        let client = client.clone();
        let source = f.source.clone();
        let caller = thread::spawn(move || {
            technical::Probe::probe(&*client, &source, &AtomicBool::new(false))
        });
        let deadline = Instant::now();
        while !server.service(&owner) {
            assert!(deadline.elapsed() < Duration::from_secs(5));
            wake.wait(5).unwrap();
        }
        caller.join().unwrap()
    };
    assert_eq!(ask(), Err(technical::ProbeError::Busy));
    active.retire().unwrap();
    assert_eq!(ask(), Err(technical::ProbeError::Busy));
    drop(active);
    assert_eq!(ask().unwrap(), f.facts);
    source_owner.release().unwrap();
    drop(renderer);
    server.close();
    assert_eq!(
        technical::Probe::probe(&*client, &f.source, &AtomicBool::new(false)),
        Err(technical::ProbeError::RuntimeUnavailable)
    );
}

fn identity(revision: u64) -> pcm::Identity {
    pcm::Identity {
        source: 1,
        stream: 0,
        source_generation: 1,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: revision,
        segment: 1,
        handoff_ticket: 0,
    }
}
fn retired(cursor: t::Cursor) -> s::Joined {
    s::Joined {
        decoder: None,
        source_cleanup: None,
        output: None,
        cursor,
        submissions: Default::default(),
        output_ack: true,
        source_retired: true,
        output_released: true,
    }
}
#[test]
fn intent_save_pause_resume_and_coalescing_use_actual_joined_cursor() {
    let mut owner = s::intent::Owner::new(AudioSettings::default()).unwrap();
    let first = owner.explicit(7, false).unwrap();
    assert_eq!(owner.take_setup().unwrap().command, first.command);
    assert!(owner.take_setup().is_none());
    owner.applied(first, identity(1)).unwrap();
    let mut draft = owner.audio().saved();
    draft.config.force_f64 = true;
    let saved = draft.saved_after(owner.audio().saved()).unwrap();
    owner.save_acknowledged(saved).unwrap();
    assert_eq!(owner.state(), s::intent::State::Playing);
    assert_eq!(owner.audio().active().unwrap().revision, 1);
    assert!(owner.audio().pending());
    owner.pause().unwrap();
    assert!(owner.take_setup().is_none());
    owner.joined(&retired(t::Cursor {
        identity: Some(identity(1)),
        source_frame: 513,
        output_frame: 200,
        physical_frame: 240,
        ended: false,
    }));
    assert_eq!(owner.state(), s::intent::State::Paused);
    let resume = owner.explicit(7, true).unwrap();
    assert_eq!(resume.source_frame, 513);
    assert_eq!(resume.capture.settings(), saved);
    assert_eq!(owner.take_setup().unwrap().command, resume.command);
    let replacement = owner.explicit(8, false).unwrap();
    assert!(owner.take_setup().is_none());
    assert!(owner.applied(resume, identity(2)).is_err());
    owner.joined(&retired(Default::default()));
    assert_eq!(owner.take_setup().unwrap().command, replacement.command);
}
#[test]
fn intent_failed_cleanup_blocks_replacement_and_keeps_last_consumed_cursor() {
    let mut owner = s::intent::Owner::new(AudioSettings::default()).unwrap();
    let first = owner.explicit(7, false).unwrap();
    owner.take_setup().unwrap();
    owner.applied(first, identity(1)).unwrap();
    owner.pause().unwrap();
    let mut report = retired(t::Cursor {
        identity: Some(identity(1)),
        source_frame: 33,
        ..Default::default()
    });
    report.output_released = false;
    owner.joined(&report);
    assert_eq!(owner.state(), s::intent::State::Failed);
    assert_eq!(owner.consumed(), Some((7, 33)));
    assert!(owner.explicit(8, false).is_err());
    assert!(owner.take_setup().is_none());
}

// Exact original independent repros remain unchanged in this included module.
mod original_review_controls {
    use super::*;
    include!("support/application_session_review_controls.rs");
}
mod repair_controls {
    use super::*;
    include!("support/application_session_repair.rs");
}

mod control_regressions {
    use super::*;
    include!("support/playback_control.rs");
}

#[test]
fn intent_rejected_resume_preserves_setup() {
    for taken in [false, true] {
        let mut owner = s::intent::Owner::new(AudioSettings::default()).unwrap();
        let first = owner.explicit(7, false).unwrap();
        if taken {
            assert_eq!(owner.take_setup().unwrap().command, first.command);
        }
        let state = owner.state();
        let snapshot = owner.audio().active();
        assert!(matches!(
            owner.explicit(8, true),
            Err(s::Fault::InvalidRequest)
        ));
        assert!(matches!(
            owner.explicit(0, false),
            Err(s::Fault::InvalidRequest)
        ));
        assert_eq!(owner.state(), state);
        assert_eq!(owner.audio().active(), snapshot);
        if !taken {
            assert_eq!(owner.take_setup().unwrap().command, first.command);
        }
        owner.applied(first, identity(1)).unwrap();
        assert_eq!(owner.state(), s::intent::State::Playing);
        let snapshot = owner.audio().active();
        assert!(owner.explicit(8, true).is_err());
        assert_eq!(owner.audio().active(), snapshot);
        assert_eq!(owner.state(), s::intent::State::Playing);
    }
    let mut owner = s::intent::Owner::new(AudioSettings::default()).unwrap();
    let first = owner.explicit(7, false).unwrap();
    owner.take_setup().unwrap();
    let second = owner.explicit(8, false).unwrap();
    assert_eq!(second.command, first.command + 1);
    assert!(owner.applied(first, identity(1)).is_err());
    assert!(owner.take_setup().is_none());
    owner.joined(&retired(Default::default()));
    assert_eq!(owner.take_setup().unwrap().command, second.command);
    owner.applied(second, identity(1)).unwrap();
}

#[test]
fn intent_stop_resets_resume_origin_in_all_retirement_orders() {
    // Pause-only control, Stop after Pause, active Stop with Resume after join,
    // and active Stop with Resume queued before join.
    for order in 0..4 {
        let mut owner = s::intent::Owner::new(AudioSettings::default()).unwrap();
        let first = owner.explicit(7, false).unwrap();
        owner.take_setup().unwrap();
        owner.applied(first, identity(1)).unwrap();
        let report = retired(t::Cursor {
            identity: Some(identity(1)),
            source_frame: 513,
            ..Default::default()
        });
        if order <= 1 {
            owner.pause().unwrap();
            owner.joined(&report);
            assert_eq!(owner.state(), s::intent::State::Paused);
            if order == 1 {
                owner.stop().unwrap();
            }
        } else {
            owner.stop().unwrap();
            assert!(owner.take_setup().is_none());
            if order == 3 {
                assert_eq!(owner.explicit(7, true).unwrap().source_frame, 0);
                assert!(owner.take_setup().is_none());
            }
            owner.joined(&report);
        }
        assert_eq!(owner.consumed(), Some((7, 513))); // actual diagnostics
        if order != 3 {
            owner.explicit(7, true).unwrap();
        }
        let resume = owner.take_setup().unwrap();
        assert_eq!(resume.source_frame, if order == 0 { 513 } else { 0 });
        owner.applied(resume, identity(1)).unwrap();
        // A successful new session restores ordinary Pause/Resume targeting.
        owner.pause().unwrap();
        owner.joined(&report);
        assert_eq!(owner.explicit(7, true).unwrap().source_frame, 513);
    }
}
