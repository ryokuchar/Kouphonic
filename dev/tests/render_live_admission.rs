// GPL-3.0-only. Applicability/ownership controls, no timing or endpoint claims.
use super::*;
use crate::eq_contract::DspState;

const DENSE_MASK: u32 = pcm::Conventional::QuadBack.mask();

fn config(rate: u32, precision: pcm::Precision, mask: u32) -> Config {
    Config {
        rate,
        precision,
        mask,
        frames: 256,
        slow: false,
        integer: false,
        encoding: pcm::Encoding::Float64,
    }
}
fn bank(c: Config, revision: u64, profile: u64, sections: usize, gain: f64) -> Box<Prepared> {
    let key = resource_key(c, 1, revision);
    let dsp = DspCompiler::new(DspCompiler::CACHE_BYTES)
        .unwrap()
        .compile(
            CompileRequest {
                profile: ProfileDspSpec {
                    enabled: true,
                    bands: &bands(c, profile)[..sections],
                    suppress_boosts: c.slow,
                },
                gain: GainInput {
                    requested_db: gain,
                    peak: PeakInput::Unknown,
                },
                rate: c.rate,
                precision: c.precision,
                matrix: matrix(c),
                basis: InputBasis {
                    source: 1,
                    header_policy: 0,
                    matrix: 1,
                    src: 1,
                },
                horizon: 256,
            },
            || false,
        )
        .unwrap();
    let readiness = ready(&key, &dsp, vec![key.clone()]);
    Prepared::new(key, dsp, readiness).unwrap()
}
struct Capture {
    rate: u32,
    frames: u64,
    bytes: Box<[u8]>,
    len: usize,
    fail: bool,
}
impl Capture {
    fn new(rate: u32) -> Self {
        Self {
            rate,
            frames: 0,
            bytes: vec![0; 32768].into_boxed_slice(),
            len: 0,
            fail: false,
        }
    }
}
impl Device for Capture {
    fn clock(&mut self) -> Result<(u64, u64)> {
        Ok((self.frames, u64::from(self.rate)))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> Result<()> {
        if self.fail {
            return Err(Error::WriteFailed);
        }
        self.bytes[..bytes.len()].copy_from_slice(bytes);
        self.len = bytes.len();
        self.frames += frames as u64;
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        Ok(())
    }
}
fn step(g: &mut Graph, out: &mut Capture, frames: usize) -> Result<usize> {
    g.publish(1, frames);
    let result = crate::playback::pcm::assert_no_heap(|| g.renderer.service(out, frames, unity()));
    if result.is_ok() {
        g.at += frames as u64;
    }
    result
}

#[test]
fn live_applicability_boundary_uses_actual_both_bank_work_not_rate_or_document_alone() {
    for (c, sections, deferred) in [
        (config(192000, pcm::Precision::F32, 0x63f), 32, false),
        (config(192000, pcm::Precision::F64, 0x63f), 32, true),
        (config(384000, pcm::Precision::F32, 0x63f), 32, true),
        (config(384000, pcm::Precision::F32, 0x63f), 16, false),
        (config(384000, pcm::Precision::F64, 0x63f), 16, true),
        (config(384000, pcm::Precision::F64, 3), 32, false),
        (config(96000, pcm::Precision::F64, 0x63f), 32, false),
    ] {
        let old = bank(c, 1, 1, sections, 0.0);
        let next = bank(c, 2, 2, sections, 0.0);
        let expected = deferred.then_some(DspReason::PrimingUnqualified);
        assert_eq!(
            next.live_transition_refusal_from_view(&old.preparation_view()),
            expected
        );
        let bypass = bank(c, 3, 1, 0, 0.0);
        assert_eq!(
            bypass.live_transition_refusal_from_view(&old.preparation_view()),
            expected
        );
        assert_eq!(
            next.live_transition_refusal_from_view(&bypass.preparation_view()),
            expected
        );
        // Actual retained topology is unchanged, so gain-only remains separate.
        let gain = bank(c, 4, 1, sections, -3.0);
        assert_eq!(
            gain.live_transition_refusal_from_view(&old.preparation_view()),
            None
        );
    }
}

#[test]
fn live_applicability_refusal_returns_original_box_keeps_exact_old_output_and_permits_latest() {
    // Four channels at maximum rate still exceed the dense replay threshold
    // while fitting the constructor's fixed memory allowance.
    for (precision, slow) in [
        (pcm::Precision::F32, false),
        (pcm::Precision::F64, false),
        (pcm::Precision::F64, true),
    ] {
        let mut c = config(384000, precision, DENSE_MASK);
        c.slow = slow;
        let mut g = Graph::new_enforcing_live_policy(c).unwrap();
        let mut reference = Graph::new_enforcing_live_policy(c).unwrap();
        let (mut out, mut expected) = (Capture::new(c.rate), Capture::new(c.rate));
        let old = bank(c, 1, 1, 32, 0.0);
        let old_pointer = &*old as *const Prepared;
        g.submit(old, 0).unwrap();
        reference.submit(bank(c, 1, 1, 32, 0.0), 0).unwrap();
        assert_eq!(step(&mut g, &mut out, 64), Ok(64));
        step(&mut reference, &mut expected, 64).unwrap();
        assert_eq!(replies(&mut g.port)[0].state, DspState::Applied);
        reference.drain();
        let next = bank(c, 2, 2, 32, 0.0);
        let pointer = &*next as *const Prepared;
        // Deliberately omit the advisory API: render must enforce itself.
        g.submit(next, 1).unwrap();
        let weak = Arc::downgrade(g.views[1].as_ref().unwrap());
        for frames in [17, 63, 128] {
            assert_eq!(step(&mut g, &mut out, frames), Ok(frames));
            step(&mut reference, &mut expected, frames).unwrap();
            assert_eq!(&out.bytes[..out.len], &expected.bytes[..expected.len]);
        }
        let f = g.renderer.dsp().unwrap();
        assert_eq!(
            &**f.active.as_ref().unwrap() as *const Prepared,
            old_pointer
        );
        assert!(f.second.is_none() && f.waiting.is_none());
        assert!(!f.topology.processing() && !f.topology.recovering());
        assert_eq!(f.accepted_frames(), 272);
        assert_eq!(out.frames, 272);
        let reply = g.port.take_reply().unwrap();
        assert_eq!(reply.receipt.revision, DspRevision::new(2).unwrap());
        assert_eq!(reply.receipt.state, DspState::Rejected);
        assert_eq!(reply.receipt.reason, Some(DspReason::PrimingUnqualified));
        assert_eq!(reply.receipt.span, None);
        assert_eq!(
            &**reply.retired.as_ref().unwrap() as *const Prepared,
            pointer
        );
        assert!(g.port.take_reply().is_none());
        drop(reply);
        assert_eq!(g.port.preparation_owners(), 2); // I-style retained view.
        drop(g.views[1].take());
        assert!(weak.upgrade().is_none());
        assert_eq!(g.port.preparation_owners(), 1);
        // Latest same-state revision may still adopt; no retry/deferred lane.
        g.submit(bank(c, 3, 1, 32, 0.0), 1).unwrap();
        step(&mut g, &mut out, 64).unwrap();
        step(&mut reference, &mut expected, 64).unwrap();
        assert_eq!(&out.bytes[..out.len], &expected.bytes[..expected.len]);
        let receipts = replies(&mut g.port);
        assert!(
            receipts
                .iter()
                .any(|r| r.revision.get() == 3 && r.state == DspState::Applied)
        );
        assert!(
            !receipts
                .iter()
                .any(|r| r.revision.get() == 2 && r.state == DspState::Applied)
        );
    }
}

#[test]
fn live_applicability_refusal_survives_native_failure_without_candidate_progress() {
    let c = config(384000, pcm::Precision::F64, DENSE_MASK);
    let mut g = Graph::new_enforcing_live_policy(c).unwrap();
    let mut out = Capture::new(c.rate);
    g.submit(bank(c, 1, 1, 32, 0.0), 0).unwrap();
    step(&mut g, &mut out, 64).unwrap();
    g.drain();
    let next = bank(c, 2, 2, 32, 0.0);
    let pointer = &*next as *const Prepared;
    g.submit(next, 1).unwrap();
    out.fail = true;
    assert_eq!(step(&mut g, &mut out, 64), Err(Error::WriteFailed));
    assert_eq!(out.frames, 64);
    assert_eq!(g.renderer.dsp().unwrap().accepted_frames(), 64);
    let reply = g.port.take_reply().unwrap();
    assert_eq!(reply.receipt.state, DspState::Rejected);
    assert_eq!(reply.receipt.reason, Some(DspReason::PrimingUnqualified));
    assert_eq!(
        &**reply.retired.as_ref().unwrap() as *const Prepared,
        pointer
    );
    assert!(replies(&mut g.port).iter().all(|r| r.revision.get() != 2));
}

#[test]
fn live_applicability_fresh_dense_saved_intent_still_waits_then_installs_before_first_write() {
    use crate::playback::session;
    struct Allow;
    impl crate::decoder_provider::Authority for Allow {
        fn validate(&mut self, _: &worker::Segment) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    let c = config(384000, pcm::Precision::F64, DENSE_MASK);
    let mut g = Graph::new_enforcing_live_policy(c).unwrap();
    let old = bank(c, 1, 1, 32, 0.0);
    let mut fresh = bank(c, 2, 2, 32, 0.0);
    assert_eq!(
        fresh.live_transition_refusal_from_view(&old.preparation_view()),
        Some(DspReason::PrimingUnqualified)
    );
    fresh.prepare_transition_from(&old).unwrap();
    let key = fresh.key.clone();
    let owner = session::source::Owner::new(
        Allow,
        crate::decoder_provider::OptionalRuntime::unavailable("synthetic deferred-start fixture"),
    );
    let captured = CapturedLoudness {
        track: crate::query::TrackId::new(1).unwrap(),
        source: key.source.clone(),
        metadata_revision: key.metadata_revision,
        availability: LoudnessAvailability::Missing,
        snapshot: None,
    };
    let setup = InitialDspSetup {
        intent: source_runtime_full_intent(
            &key,
            true,
            c.slow,
            &bands(c, 2),
            fresh.compiled.gain().requested_db,
        ),
        active_channels: (1u32 << c.mask.count_ones()) - 1,
        facts: Arc::new(session::source::DspFacts {
        seek_supported:true,
            loudness: Some(owner.bind_loudness(1, captured).unwrap()),
            inspection_header: None,
            expected_runtime_policy: key.header_policy,
        }),
    };
    assert!(
        !g.renderer
            .prepare_initial_dsp(&setup, key.identity)
            .unwrap()
    );
    assert_eq!(g.renderer.dsp().unwrap().accepted_frames(), 0);
    assert!(g.renderer.dsp().unwrap().active.is_none());
    g.submit(fresh, 0).unwrap();
    assert!(
        g.renderer
            .prepare_initial_dsp(&setup, key.identity)
            .unwrap()
    );
    assert!(g.renderer.dsp().unwrap().second.is_none());
    let mut out = Capture::new(c.rate);
    step(&mut g, &mut out, 64).unwrap();
    assert_eq!(out.frames, 64);
    let receipts = replies(&mut g.port);
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].revision, key.dsp_revision);
    assert_eq!(receipts[0].state, DspState::Applied);
    assert!(receipts[0].span.is_some());
}

#[test]
fn live_applicability_ordinary_two_bank_path_and_probe_scope_remain_distinct() {
    assert!(!live_probe::enabled());
    {
        let _explicit_unqualified_probe = live_probe::Scope::enter();
        assert!(live_probe::enabled());
    }
    assert!(!live_probe::enabled());
    let c = config(48000, pcm::Precision::F64, 3);
    let mut g = Graph::new_enforcing_live_policy(c).unwrap();
    let mut out = Capture::new(c.rate);
    g.submit(bank(c, 1, 1, 32, 0.0), 0).unwrap();
    step(&mut g, &mut out, 64).unwrap();
    g.drain();
    g.submit(bank(c, 2, 2, 32, 0.0), 1).unwrap();
    for _ in 0..64 {
        step(&mut g, &mut out, 128).unwrap();
        let receipts = replies(&mut g.port);
        assert!(!receipts.iter().any(|r| r.state == DspState::Rejected));
        if receipts
            .iter()
            .any(|r| r.revision.get() == 2 && r.state == DspState::Applied)
        {
            return;
        }
    }
    panic!("Ordinary transition did not reach native-confirmed Applied");
}
