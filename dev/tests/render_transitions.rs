// GPL-3.0-only. Actual typed render service, generated PCM, deterministic output.
use super::*;

fn pair(bands: &[BandSpec], gain: f64) -> (Box<Prepared>, Box<Prepared>) {
    let old = prepared(1, 1, pcm::Precision::F64, 0.0, bands);
    let mut next = prepared(1, 2, pcm::Precision::F64, gain, bands);
    next.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
    next.prepare_transition_from(&old).unwrap();
    (old, next)
}
fn feed(w: &mut Writer, r: &mut Renderer, out: &mut Output, start: usize, frames: usize) {
    let input = [0.125; 512];
    publish(w, 1, start as u64, &input[..frames * 2]);
    assert_eq!(r.service(out, frames, unity()), Ok(frames));
}

#[test]
fn nominal_gain_ramp_retains_iir_matches_p_and_reports_only_new_only_native_span() {
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 100.0,
        gain_db: -3.0,
        q: 2.0,
    }];
    let (old, next) = pair(&bands, -6.0);
    let transition::Shape::Gain(plan) = &next.transition.as_ref().unwrap().shape else {
        panic!()
    };
    assert_eq!(plan.total_frames().get(), 960);
    let mut state = processing::eq::DspState::new(&old.compiled);
    let mut seed = [0.0; 32];
    state
        .process_f64(&old.compiled, &[0.125; 32], &mut seed)
        .unwrap();
    let mut expected = [0.0; 1920];
    for at in (0..960).step_by(256) {
        let n = (960 - at).min(256);
        state
            .process_gain_ramp_f64(
                &next.compiled,
                plan,
                at as u32,
                &[0.125; 512][..n * 2],
                &mut expected[at * 2..(at + n) * 2],
            )
            .unwrap();
    }
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Output::default();
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    for at in (0..960).step_by(64) {
        feed(&mut w, &mut r, &mut out, 16 + at, 64);
        assert!(
            !replies(&mut port)
                .iter()
                .any(|v| v.state == contract::DspState::Applied)
        );
    }
    let got: Vec<f64> = out.bytes[32 * 8..out.len]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(got, expected);
    assert_eq!(
        r.dsp()
            .unwrap()
            .transition_progress()
            .unwrap()
            .accepted_frames,
        960
    );
    feed(&mut w, &mut r, &mut out, 976, 16);
    let applied = replies(&mut port);
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0].state, contract::DspState::Applied);
    assert_eq!(
        applied[0].span.unwrap().span,
        pcm::FrameSpan {
            start: 976,
            frames: 16
        }
    );
    assert_eq!(r.submissions().content, 992);
    assert_eq!(out.writes, 17);
}

#[test]
fn gain_ramp_advancement_failed_native_write_is_not_accepted_or_retried() {
    let (old, next) = pair(&[], -6.0);
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Output::default();
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    publish(&mut w, 1, 16, &[0.125; 34]);
    out.fail = true;
    assert_eq!(r.service(&mut out, 17, unity()), Err(Error::WriteFailed));
    let progress = r.dsp().unwrap().transition_progress().unwrap();
    assert_eq!((progress.staged_frames, progress.accepted_frames), (17, 0));
    assert_eq!(r.submissions().content, 16);
    assert!(
        !replies(&mut port)
            .iter()
            .any(|v| v.state == contract::DspState::Applied)
    );
    assert_eq!(r.service(&mut out, 17, unity()), Err(Error::WriteFailed));
    assert_eq!(out.writes, 2);
}

#[test]
fn gain_ramp_service_and_retirement_have_no_render_heap_events() {
    let (old, next) = pair(&[], -6.0);
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Output::default();
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    publish(&mut w, 1, 16, &[0.125; 128]);
    let (result, calls, bytes) = crate::performance_support::allocations(|| {
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity()))
    });
    assert_eq!(result, Ok(64));
    assert_eq!((calls, bytes), (0, 0));
    let retired = port.take_reply().unwrap();
    assert!(retired.retired.is_some());
    drop(retired); // Original control owner, outside measured render interval.
}

#[test]
fn stale_predecessor_and_missing_actual_running_seal_preserve_last_good() {
    for stale in [true, false] {
        let (old, mut next) = pair(&[], -6.0);
        if stale {
            next.transition.as_mut().unwrap().predecessor.dsp_revision =
                DspRevision::new(99).unwrap();
        } else {
            next.readiness.running = BoundedVec::new(vec![next.key.clone()]).unwrap();
        }
        let (mut w, mut r, _, mut port) = rig();
        let mut out = Output::default();
        send(&mut port, old);
        feed(&mut w, &mut r, &mut out, 0, 16);
        replies(&mut port);
        send(&mut port, next);
        feed(&mut w, &mut r, &mut out, 16, 16);
        let report = replies(&mut port);
        assert_eq!(report.len(), 1);
        assert_eq!(report[0].reason, Some(contract::DspReason::Stale));
        assert_eq!(
            r.dsp()
                .unwrap()
                .transition_progress()
                .unwrap()
                .revision
                .get(),
            1
        );
        for b in out.bytes[..out.len].chunks_exact(8) {
            assert_eq!(f64::from_le_bytes(b.try_into().unwrap()), 0.125);
        }
    }
}

#[test]
fn gain_ramp_boundary_and_new_only_receipt_are_invariant_to_service_splits() {
    fn run(chunk: usize) -> (Vec<u8>, Vec<Receipt>) {
        let (old, next) = pair(&[], -6.0);
        let (mut w, mut r, _, mut port) = rig();
        let mut out = Output::default();
        send(&mut port, old);
        feed(&mut w, &mut r, &mut out, 0, 16);
        replies(&mut port);
        send(&mut port, next);
        let mut receipts = Vec::new();
        let mut at = 0;
        while at < 976 {
            let n = chunk.min(976 - at);
            feed(&mut w, &mut r, &mut out, 16 + at, n);
            receipts.extend(replies(&mut port));
            at += n;
        }
        (out.bytes[..out.len].to_vec(), receipts)
    }
    let a = run(256);
    let b = run(17);
    assert_eq!(a.0, b.0);
    for receipts in [&a.1, &b.1] {
        let applied: Vec<_> = receipts
            .iter()
            .filter(|r| r.state == contract::DspState::Applied)
            .collect();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].span.unwrap().span.start, 976);
    }
}

#[test]
fn first_window_numerical_rejection_preserves_the_last_good_bank_and_history() {
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 1000.0,
        gain_db: -3.0,
        q: 1.0,
    }];
    let (old, next) = pair(&bands, 200.0);
    let mut oracle = processing::eq::DspState::new(&old.compiled);
    let mut expected = [0.0; 64];
    oracle
        .process_f64(&old.compiled, &[0.125; 64], &mut expected)
        .unwrap();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Output::default();
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    feed(&mut w, &mut r, &mut out, 16, 16);
    let report = replies(&mut port);
    assert_eq!(report.len(), 1);
    assert_eq!(report[0].state, contract::DspState::Rejected);
    assert_eq!(report[0].reason, Some(contract::DspReason::NumericalFault));
    assert_eq!(
        r.dsp()
            .unwrap()
            .transition_progress()
            .unwrap()
            .revision
            .get(),
        1
    );
    let actual: Vec<_> = out.bytes[..out.len]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn completed_ramp_new_only_failure_suppresses_applied_but_later_clock_fault_retains_it() {
    for write_fail in [true, false] {
        let (old, next) = pair(&[], -6.0);
        let (mut w, mut r, _, mut port) = rig();
        let mut out = Output::default();
        send(&mut port, old);
        feed(&mut w, &mut r, &mut out, 0, 16);
        replies(&mut port);
        send(&mut port, next);
        for at in (0..960).step_by(240) {
            feed(&mut w, &mut r, &mut out, 16 + at, 240);
            assert!(
                !replies(&mut port)
                    .iter()
                    .any(|v| v.state == contract::DspState::Applied)
            );
        }
        publish(&mut w, 1, 976, &[0.125; 32]);
        out.fail = write_fail;
        assert_eq!(
            r.service(&mut out, 16, unity()),
            if write_fail {
                Err(Error::WriteFailed)
            } else {
                Ok(16)
            }
        );
        if !write_fail {
            out.clock_fail = true;
            assert_eq!(r.poll(&mut out), Err(Error::Clock));
        }
        let report = replies(&mut port);
        let applied: Vec<_> = report
            .iter()
            .filter(|v| v.state == contract::DspState::Applied)
            .collect();
        assert_eq!(applied.len(), usize::from(!write_fail));
        if !write_fail {
            assert_eq!(
                applied[0].span.unwrap().span,
                pcm::FrameSpan {
                    start: 976,
                    frames: 16
                }
            );
        }
        assert_eq!(r.submissions().content, if write_fail { 976 } else { 992 });
        assert_eq!(
            r.dsp()
                .unwrap()
                .transition_progress()
                .unwrap()
                .accepted_frames,
            960
        );
    }
}

#[test]
fn audible_gain_ramp_finishes_while_latest_wins_inaudible_pending_owner() {
    let (old, next) = pair(&[], -6.0);
    let mut pending = prepared(1, 3, pcm::Precision::F64, -9.0, &[]);
    pending.readiness.running =
        BoundedVec::new(vec![next.key.clone(), pending.key.clone()]).unwrap();
    pending.prepare_transition_from(&next).unwrap();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Output::default();
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    feed(&mut w, &mut r, &mut out, 16, 16);
    replies(&mut port);
    send(&mut port, pending);
    port.desire(DspRevision::new(4).unwrap()).unwrap();
    let mut at = 16;
    while at < 960 {
        let n = 240.min(960 - at);
        feed(&mut w, &mut r, &mut out, 16 + at, n);
        assert!(replies(&mut port).is_empty());
        assert_eq!(
            r.dsp()
                .unwrap()
                .transition_progress()
                .unwrap()
                .revision
                .get(),
            2
        );
        at += n;
    }
    feed(&mut w, &mut r, &mut out, 976, 16);
    assert_eq!(replies(&mut port)[0].state, contract::DspState::Applied);
    feed(&mut w, &mut r, &mut out, 992, 16);
    let report = replies(&mut port);
    assert_eq!(report.len(), 1);
    assert_eq!(report[0].revision.get(), 3);
    assert_eq!(report[0].state, contract::DspState::Superseded);
    assert_eq!(
        r.dsp()
            .unwrap()
            .transition_progress()
            .unwrap()
            .revision
            .get(),
        2
    );
}

#[test]
fn empty_native_padding_cannot_finish_a_gain_ramp_or_fabricate_applied() {
    let (old, next) = pair(&[], -6.0);
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Output::default();
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    feed(&mut w, &mut r, &mut out, 16, 17);
    replies(&mut port);
    assert_eq!(r.service(&mut out, 64, unity()), Ok(0));
    let progress = r.dsp().unwrap().transition_progress().unwrap();
    assert_eq!((progress.staged_frames, progress.accepted_frames), (17, 17));
    assert!(replies(&mut port).is_empty());
    assert_eq!(r.submissions().content, 33);
    assert_eq!(r.submissions().silence, 64);
}

#[test]
fn f32_integer_gain_ramp_uses_policy_width_and_preserves_original_lease() {
    let old = prepared(1, 1, pcm::Precision::F32, 0.0, &[]);
    let mut next = prepared(1, 2, pcm::Precision::F32, -6.0, &[]);
    next.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
    next.prepare_transition_from(&old).unwrap();
    let transition::Shape::Gain(plan) = &next.transition.as_ref().unwrap().shape else {
        panic!()
    };
    let mut oracle = processing::eq::DspState::new(&old.compiled);
    let mut expected = [0.0_f32; 128];
    oracle
        .process_gain_ramp_f32(&next.compiled, plan, 0, &[0.125_f32; 128], &mut expected)
        .unwrap();
    let (mut w, mut r, _, mut port) = rig_precision(pcm::Precision::F32);
    let mut slot = w.returned.pop().unwrap();
    slot.data = Data::I32(vec![0x10000000; 512].into_boxed_slice());
    slot.rep = pcm::Representation::I32 { valid_bits: 24 };
    slot.policy = pcm::PrecisionPolicy::Adaptive;
    slot.meta = Some(pcm::BlockMeta {
        identity: identity(1),
        layout: w.tuple.layout(),
        rate: 48000,
        frames: 128,
        presentation: pcm::FrameSpan {
            start: 0,
            frames: 128,
        },
        output_span: pcm::FrameSpan {
            start: 0,
            frames: 128,
        },
        source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
        output_phase: pcm::Fraction::ZERO,
        active_channels: 3,
    });
    w.ready.push(slot).unwrap_or_else(|_| panic!());
    let mut out = Output::default();
    send(&mut port, old);
    assert_eq!(r.service(&mut out, 16, unity()), Ok(16));
    replies(&mut port);
    send(&mut port, next);
    let result = crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity()));
    assert_eq!(result, Ok(64));
    for (bytes, expected) in out.bytes[32 * 8..out.len].chunks_exact(8).zip(expected) {
        assert_eq!(
            f64::from_le_bytes(bytes.try_into().unwrap()),
            f64::from(expected)
        );
    }
    let Data::I32(original) = &r.current.as_ref().unwrap().data else {
        panic!()
    };
    assert!(original.iter().all(|value| *value == 0x10000000));
    assert_eq!(
        r.dsp()
            .unwrap()
            .transition_progress()
            .unwrap()
            .accepted_frames,
        64
    );
}

#[test]
fn mixed_a_b_gain_start_native_failure_has_no_unaccepted_receipt_or_retry() {
    for fail in [false, true] {
        let old = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
        let mut next = prepared(2, 2, pcm::Precision::F64, -6.0, &[]);
        next.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
        next.prepare_transition_from(&old).unwrap();
        let (mut writer, mut renderer, _, mut port) = rig();
        publish(&mut writer, 1, 0, &[0.125; 32]);
        publish(&mut writer, 2, 0, &[0.125; 64]);
        send(&mut port, old);
        let gate = Arc::new(crate::playback::test_hooks::Gate::default());
        let hold = gate.arm();
        renderer.dsp_slice_gate = Some(gate.clone());
        let producer = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !gate.reached.load(Ordering::Acquire) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "A physical slice not reached"
                );
                std::thread::yield_now();
            }
            send(&mut port, next);
            drop(hold);
            port
        });
        let mut out = Output {
            fail,
            ..Default::default()
        };
        let result =
            crate::playback::pcm::assert_no_heap(|| renderer.service(&mut out, 48, unity()));
        let mut port = producer.join().unwrap();
        assert_eq!(
            result,
            if fail {
                Err(Error::WriteFailed)
            } else {
                Ok(48)
            }
        );
        let report = replies(&mut port);
        let applied: Vec<_> = report
            .iter()
            .filter(|v| v.state == contract::DspState::Applied)
            .collect();
        assert_eq!(applied.len(), usize::from(!fail));
        if !fail {
            assert_eq!(applied[0].identity, identity(1));
            assert_eq!(
                applied[0].span.unwrap().span,
                pcm::FrameSpan {
                    start: 0,
                    frames: 16
                }
            );
        }
        let progress = renderer.dsp().unwrap().transition_progress().unwrap();
        assert_eq!(progress.revision.get(), 2);
        assert_eq!(
            (progress.staged_frames, progress.accepted_frames),
            (32, if fail { 0 } else { 32 })
        );
        assert_eq!(renderer.submissions().content, if fail { 0 } else { 48 });
        if fail {
            assert_eq!(
                renderer.service(&mut out, 48, unity()),
                Err(Error::WriteFailed)
            );
        }
        assert_eq!(out.writes, 1);
    }
}
