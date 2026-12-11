//! GPL-3.0-only. Actual renderer cutoff/write-accounting discriminators.
use super::*;

struct Output {
    ticks: u64,
    writes: Vec<usize>,
    fail: bool,
    packed: Vec<u64>,
    gate: Option<Arc<boundary::Gate>>,
}
impl Device for Output {
    fn clock(&mut self) -> Result<(u64, u64)> {
        Ok((self.ticks, 48000))
    }
    fn write(&mut self, n: usize, b: &[u8]) -> Result<()> {
        assert_eq!(b.len(), n * 16);
        if self.fail {
            return Err(Error::WriteFailed);
        }
        self.writes.push(n);
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        Ok(())
    }
    fn test_pre_eq(&mut self, m: pcm::BlockMeta, _: usize, _: usize, _: pcm::PreparedView<'_>) {
        if m.identity.segment == 2
            && let Some(gate) = &self.gate
        {
            assert!(
                gate.snapshot().committed(),
                "B reaches even pre-EQ diagnostic only after CAS"
            );
        }
        self.packed.push(m.identity.segment);
    }
}
fn identity(segment: u64) -> pcm::Identity {
    pcm::Identity {
        source: u128::from(segment),
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: 1,
        segment,
        handoff_ticket: segment - 1,
        ..Default::default()
    }
}
fn publish(w: &mut Writer, id: pcm::Identity, frames: usize) {
    let layout = pcm::Layout::from_mask(3).unwrap();
    let meta = pcm::BlockMeta {
        identity: id,
        layout,
        rate: 48000,
        frames,
        presentation: pcm::FrameSpan {
            start: 0,
            frames: frames as u64,
        },
        output_span: pcm::FrameSpan {
            start: 0,
            frames: frames as u64,
        },
        source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
        output_phase: pcm::Fraction::ZERO,
        active_channels: 3,
    };
    // This renderer-only discriminator constructs no decoder/worker owner.
    // Reuse the original eight slots with an explicitly unbound legacy record;
    // it cannot authorize the general DSP incarnation path.
    let mut offset = 0;
    while offset < frames {
        assert!(w.take().unwrap());
        let count = (frames - offset).min(w.limits.slot_frames);
        let slot = w.held.as_mut().unwrap();
        slot.prepare_data(pcm::Representation::F64, w.limits.slot_frames * layout.channels())
            .unwrap();
        let Data::F64(data) = &mut slot.data else {
            panic!("F64 fixture owner");
        };
        data[..count * layout.channels()].fill(0.25);
        let mut piece = meta;
        piece.frames = count;
        piece.output_span = pcm::FrameSpan {
            start: offset as u64,
            frames: count as u64,
        };
        piece.presentation = piece.output_span;
        slot.meta = Some(piece);
        slot.policy = pcm::PrecisionPolicy::Adaptive;
        slot.bypass = false;
        slot.incarnation = None;
        w.flush(false).unwrap();
        offset += count;
    }
}
fn end(w: &mut Writer, id: pcm::Identity, n: u64, terminal: bool) {
    w.ends
        .push(End {
            identity: id,
            output_start: 0,
            output_end: n,
            source_end: n,
            terminal,
        })
        .unwrap();
}
fn rig(mode: Mode) -> (Writer, Renderer, Arc<boundary::Gate>, Arc<boundary::Policy>) {
    let layout = pcm::Layout::from_mask(3).unwrap();
    let mut decision = super::super::output_policy::shared_decision(
        EndpointKey {
            id: "cutoff-control".into(),
            generation: 1,
        },
        super::super::output_policy::Source {
            rate: 48000,
            layout,
            native: pcm::NativeSample::F64,
        },
        Preferences::default(),
        Tuple::new(
            48000,
            3,
            pcm::Encoding::Float64,
            super::super::output_policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap();
    // No native adapter is used: actual opened mode is the renderer setup fact.
    decision.mode = mode;
    let (mut w, mut r, _) = transport(
        &decision,
        Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 1,
        },
        128,
        256,
    )
    .unwrap();
    let gate = Arc::new(boundary::Gate::new(1).unwrap());
    let policy = Arc::new(boundary::Policy::new(20, 0).unwrap());
    r.enable_boundary_cutoff(&mut w, gate.clone(), policy.clone(), identity(1))
        .unwrap();
    (w, r, gate, policy)
}
fn output() -> Output {
    Output {
        ticks: 0,
        writes: vec![],
        fail: false,
        packed: vec![],
        gate: None,
    }
}
fn gain() -> pcm::Gain<f64> {
    pcm::Gain::new(0.0, false).unwrap()
}
fn authorize(w: &mut Writer, g: &boundary::Gate, p: &boundary::Policy) {
    w.authorize_successor(SuccessorAuthorization {
        serial: 1,
        predecessor: identity(1),
        successor: identity(2),
        policy: p.load(),
    })
    .unwrap();
    g.authorize(1).unwrap();
}
#[test]
fn prepared_gapless_cutoff_precedes_b_pack_and_actual_write_is_separate() {
    for fail in [false, true] {
        let (mut w, mut r, g, p) = rig(Mode::Shared);
        publish(&mut w, identity(1), 128);
        end(&mut w, identity(1), 128, false);
        publish(&mut w, identity(2), 128);
        authorize(&mut w, &g, &p);
        let mut d = output();
        d.gate = Some(g.clone());
        d.fail = fail;
        let result = r.service(&mut d, 256, gain());
        assert!(g.snapshot().committed());
        assert_eq!(d.packed, vec![1, 2]);
        if fail {
            assert_eq!(result, Err(Error::WriteFailed));
            assert_eq!(r.submissions(), Submissions::default());
            assert_eq!(r.service(&mut d, 256, gain()), Err(Error::WriteFailed));
        } else {
            assert_eq!(result, Ok(256));
            assert_eq!(d.writes, vec![256]);
            assert_eq!(
                r.submissions(),
                Submissions {
                    content: 256,
                    ..Default::default()
                }
            );
            assert!(!r.terminal_consumed());
        }
    }
}
#[test]
fn revoked_mixed_write_has_exact_shared_prefix_or_exclusive_terminal_zeros() {
    for mode in [Mode::Shared, Mode::Exclusive] {
        let (mut w, mut r, g, p) = rig(mode);
        publish(&mut w, identity(1), 128);
        end(&mut w, identity(1), 128, false);
        publish(&mut w, identity(2), 128);
        authorize(&mut w, &g, &p);
        g.revoke(2).unwrap();
        let mut d = output();
        assert_eq!(r.service(&mut d, 256, gain()), Ok(128));
        assert_eq!(d.packed, vec![1]);
        assert!(g.snapshot().policy_draining());
        let actual = if mode == Mode::Shared { 128 } else { 256 };
        assert_eq!(d.writes, vec![actual]);
        assert_eq!(r.timeline().submitted(), actual as u64);
        assert_eq!(
            r.submissions(),
            Submissions {
                content: 128,
                silence: (actual - 128) as u64,
                padding: (actual - 128) as u64,
                starvation: 0
            }
        );
        p.publish(p.prepare(21, 1).unwrap()).unwrap();
        assert!(g.authorize(2).is_err());
        d.ticks = actual as u64;
        r.poll(&mut d).unwrap();
        assert!(r.terminal_consumed());
        assert_eq!(r.terminal_policy().unwrap().mode(), 1);
        assert_eq!(r.timeline().cursor().source_frame, 128);
    }
}
#[test]
fn shared_zero_prefix_does_not_begin_dsp_or_write_and_keeps_consumed_a_extent() {
    let (mut w, mut r, g, p) = rig(Mode::Shared);
    publish(&mut w, identity(1), 128);
    end(&mut w, identity(1), 128, false);
    let mut d = output();
    assert_eq!(r.service(&mut d, 128, gain()), Ok(128));
    d.ticks = 128;
    r.poll(&mut d).unwrap();
    assert!(r.end.iter().all(Option::is_none));
    // End was already consumed/removed; retained exact fact still authorizes drain.
    publish(&mut w, identity(2), 128);
    authorize(&mut w, &g, &p);
    g.revoke(2).unwrap();
    assert_eq!(r.service(&mut d, 128, gain()), Ok(0));
    assert_eq!(d.writes, vec![128]);
    assert_eq!(
        r.submissions(),
        Submissions {
            content: 128,
            ..Default::default()
        }
    );
    assert!(g.snapshot().policy_draining());
    r.poll(&mut d).unwrap();
    assert!(r.terminal_consumed());
}
#[test]
fn provisional_short_b_end_cannot_become_current_or_terminal_without_cutoff() {
    let (mut w, mut r, g, p) = rig(Mode::Shared);
    publish(&mut w, identity(1), 128);
    end(&mut w, identity(1), 128, false);
    publish(&mut w, identity(2), 17);
    end(&mut w, identity(2), 17, true);
    authorize(&mut w, &g, &p);
    g.revoke(2).unwrap();
    let mut d = output();
    assert_eq!(r.service(&mut d, 256, gain()), Ok(128));
    assert_eq!(d.packed, vec![1]);
    assert_ne!(r.timeline().cursor().identity, Some(identity(2)));
    d.ticks = 128;
    r.poll(&mut d).unwrap();
    assert_eq!(r.timeline().cursor().identity, Some(identity(1)));
    assert!(r.terminal_consumed());
    assert_ne!(r.terminal_end, Some(identity(2)));
}
#[test]
fn missing_exact_a_end_remains_fault_and_descriptor_lane_is_bounded() {
    let (mut w, mut r, g, p) = rig(Mode::Exclusive);
    publish(&mut w, identity(1), 128);
    publish(&mut w, identity(2), 128);
    authorize(&mut w, &g, &p);
    g.revoke(2).unwrap();
    let mut d = output();
    assert_eq!(r.service(&mut d, 256, gain()), Err(Error::HandoffNotReady));
    assert!(d.writes.is_empty());
    let a = SuccessorAuthorization {
        serial: 2,
        predecessor: identity(1),
        successor: identity(2),
        policy: p.load(),
    };
    w.authorize_successor(a).unwrap();
    assert_eq!(w.authorize_successor(a), Err(Error::Busy));
}
#[test]
fn racing_drain_publication_retains_exclusive_a_transaction_without_retry_spin() {
    use std::time::{Duration, Instant};
    for mode in [Mode::Shared, Mode::Exclusive] {
        let (mut w, mut r, g, p) = rig(mode);
        publish(&mut w, identity(1), 128);
        end(&mut w, identity(1), 128, false);
        publish(&mut w, identity(2), 128);
        authorize(&mut w, &g, &p);
        g.revoke(2).unwrap();
        let hold_gate = Arc::new(super::super::test_hooks::Gate::default());
        let held = hold_gate.arm();
        r.boundary_drain_gate = Some(hold_gate.clone());
        let owner = std::thread::spawn(move || {
            let mut d = output();
            let result = r.service(&mut d, 256, gain());
            (r, d, result)
        });
        let limit = Instant::now() + Duration::from_secs(5);
        while !hold_gate.reached.load(Ordering::Acquire) && Instant::now() < limit {
            std::thread::yield_now();
        }
        assert!(
            hold_gate.reached.load(Ordering::Acquire),
            "original drain CAS reached"
        );
        g.revoke(3).unwrap();
        drop(held);
        let (mut r, mut d, result) = owner.join().unwrap();
        assert_eq!(result, Ok(if mode == Mode::Shared { 128 } else { 0 }));
        assert_eq!(g.snapshot().state(), boundary::State::Ineligible);
        assert_eq!(d.packed, vec![1]);
        assert_eq!(
            d.writes,
            if mode == Mode::Shared {
                vec![128]
            } else {
                vec![]
            }
        );
        assert_eq!(
            r.service(&mut d, 256, gain()),
            Ok(if mode == Mode::Shared { 0 } else { 128 })
        );
        assert_eq!(d.writes, vec![if mode == Mode::Shared { 128 } else { 256 }]);
        assert_eq!(
            d.packed,
            vec![1],
            "packed A staging is retained, never packed/replayed twice"
        );
        assert!(g.snapshot().policy_draining());
        assert_eq!(r.submissions().content, 128);
        assert_eq!(r.submissions().starvation, 0);
    }
}
#[test]
fn reserved_dsp_pending_a_transaction_accepts_once_and_stop_cannot_publish_applied() {
    use std::{
        num::NonZeroU32,
        num::NonZeroU64,
        time::{Duration, Instant},
    };
    for stop in [false, true] {
        let (mut w, mut r, g, p) = rig(Mode::Exclusive);
        let mut port = r.reserve_dsp(pcm::Precision::F64).unwrap();
        let command = |revision, to| dsp::OutputCommand {
            revision: NonZeroU64::new(revision).unwrap(),
            output_epoch: NonZeroU64::new(1).unwrap(),
            plan: processing::eq::prepare_output_gain_ramp(
                pcm::Precision::F64,
                0.0,
                to,
                NonZeroU32::new(256).unwrap(),
            )
            .unwrap(),
        };
        port.submit_output(command(1, 0.5)).unwrap();
        publish(&mut w, identity(1), 128);
        end(&mut w, identity(1), 128, false);
        publish(&mut w, identity(2), 128);
        authorize(&mut w, &g, &p);
        g.revoke(2).unwrap();
        let hold = Arc::new(super::super::test_hooks::Gate::default());
        let held = hold.arm();
        r.boundary_drain_gate = Some(hold.clone());
        let owner = std::thread::spawn(move || {
            let mut d = output();
            let result = r.service(&mut d, 256, gain());
            (r, d, result)
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !hold.reached.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(hold.reached.load(Ordering::Acquire));
        g.revoke(3).unwrap();
        drop(held);
        let (mut r, mut d, result) = owner.join().unwrap();
        assert_eq!(result, Ok(0));
        assert!(r.pending_drain.is_some());
        assert_eq!(d.packed, vec![1]);
        assert!(d.writes.is_empty());
        let staged = r.dsp().unwrap().output_progress();
        assert_eq!(staged.staged_frames, 128);
        assert_eq!(staged.accepted_frames, 0);
        assert!(port.take_output_reply().is_none());
        // A genuine later scalar control arrives while the actual packed A
        // transaction is retained. It cannot repack A or activate any B slice.
        port.submit_output(command(2, 0.25)).unwrap();
        if stop {
            w.control().request(2).unwrap();
            assert_eq!(r.service(&mut d, 256, gain()), Err(Error::Canceled));
            r.quiesce(&mut d).unwrap();
            assert_eq!(r.dsp().unwrap().output_progress().accepted_frames, 0);
            assert!(d.writes.is_empty());
        } else {
            assert_eq!(r.service(&mut d, 256, gain()), Ok(128));
            assert!(r.pending_drain.is_none());
            let accepted = r.dsp().unwrap().output_progress();
            assert_eq!(accepted.staged_revision, staged.staged_revision);
            assert_eq!(accepted.staged_frames, 128);
            assert_eq!(accepted.accepted_frames, 128);
            assert_eq!(d.writes, vec![256]);
        }
        assert_eq!(d.packed, vec![1], "real DSP A packing occurs only once");
        assert!(
            port.take_output_reply().is_none(),
            "no new-only content or B Applied"
        );
        assert_eq!(r.submissions().content, if stop { 0 } else { 128 });
        assert_eq!(r.submissions().starvation, 0);
    }
}
#[test]
fn deferred_original_session_keeps_legacy_path_inert_until_owner_activation() {
    let (mut w, mut r, _, _) = rig(Mode::Shared);
    let session = Arc::new(boundary::Session::new().unwrap());
    r.cutoff.as_mut().unwrap().session = session.clone();
    publish(&mut w, identity(1), 128);
    end(&mut w, identity(1), 128, false);
    publish(&mut w, identity(2), 128);
    end(&mut w, identity(2), 128, true);
    let mut d = output();
    assert_eq!(r.service(&mut d, 256, gain()), Ok(256));
    assert_eq!(d.writes, vec![256]);
    assert_eq!(d.packed, vec![1, 2]);
    assert!(!session.enabled());
    assert!(!session.gate.snapshot().committed());
    d.ticks = 256;
    r.poll(&mut d).unwrap();
    assert!(r.terminal_consumed());
    assert!(session.observed_terminal_policy().is_none());
}
#[test]
fn positive_short_b_end_submits_once_without_waiting_for_unsubmitted_consumption() {
    for mode in [Mode::Shared, Mode::Exclusive] {
        for terminal in [false, true] {
            let (mut w, mut r, g, p) = rig(mode);
            publish(&mut w, identity(1), 128);
            end(&mut w, identity(1), 128, false);
            publish(&mut w, identity(2), 17);
            end(&mut w, identity(2), 17, terminal);
            authorize(&mut w, &g, &p);
            let mut d = output();
            d.gate = Some(g.clone());
            assert_eq!(r.service(&mut d, 256, gain()), Ok(145));
            assert!(g.snapshot().committed());
            assert!(
                r.pending_drain.is_none(),
                "positive short B cannot wait for its own unsubmitted consumption"
            );
            assert_eq!(
                d.writes,
                vec![256],
                "ordinary committed B path submits its one physical transaction"
            );
            assert_eq!(d.packed, vec![1, 2]);
            assert_eq!(
                r.submissions(),
                Submissions {
                    content: 145,
                    silence: 111,
                    padding: if terminal { 111 } else { 0 },
                    starvation: if terminal { 0 } else { 111 }
                }
            );
            d.ticks = 256;
            r.poll(&mut d).unwrap();
            assert_eq!(r.timeline().cursor().identity, Some(identity(2)));
            assert_eq!(r.timeline().cursor().source_frame, 17);
            assert!(r.pending_drain.is_none());
        }
    }
}
#[test]
fn positive_short_b_end_exclusive_never_defers_a_committed_transaction() {
    for terminal in [false, true] {
        let (mut w, mut r, g, p) = rig(Mode::Exclusive);
        publish(&mut w, identity(1), 128);
        end(&mut w, identity(1), 128, false);
        publish(&mut w, identity(2), 17);
        end(&mut w, identity(2), 17, terminal);
        authorize(&mut w, &g, &p);
        let mut d = output();
        let result = r.service(&mut d, 256, gain());
        assert!(
            r.pending_drain.is_none(),
            "committed A+B cannot defer until consumption of its unsubmitted write"
        );
        assert_eq!(result, Ok(145));
        assert_eq!(d.writes, vec![256]);
        assert!(g.snapshot().committed());
    }
}
#[test]
fn first_foreign_slot_or_missing_meta_cannot_select_policy_drain() {
    for missing_meta in [false, true] {
        let (mut w, mut r, g, p) = rig(Mode::Shared);
        publish(&mut w, identity(1), 128);
        end(&mut w, identity(1), 128, false);
        let mut d = output();
        assert_eq!(r.service(&mut d, 128, gain()), Ok(128));
        authorize(&mut w, &g, &p);
        let expected = g.snapshot();
        if missing_meta {
            r.current = Some(w.returned.pop().unwrap());
        } else {
            let mut foreign = identity(2);
            foreign.output_epoch = 2;
            publish(&mut w, foreign, 128);
        }
        assert_eq!(
            r.service(&mut d, 128, gain()),
            Err(if missing_meta {
                Error::Invariant
            } else {
                Error::Stale
            })
        );
        assert_eq!(g.snapshot(), expected);
        assert_eq!(d.writes, vec![128]);
        assert_eq!(d.packed, vec![1]);
        assert!(r.pending_drain.is_none());
        assert!(!g.snapshot().policy_draining());
    }
}
