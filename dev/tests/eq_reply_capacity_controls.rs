//! Finite source-protocol controls, actual select/commit/pop; no timing inference.
use super::super::select_probe;
use super::*;
use std::time::Instant;
fn setup() -> (Writer, Renderer, Arc<Control>, Port, Output) {
    let (mut w, mut r, c, mut p) = rig();
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    publish(&mut w, 1, 0, &[0.125; 512]);
    let mut o = Output::default();
    r.service(&mut o, 256, unity()).unwrap();
    replies(&mut p);
    o.len = 0;
    (w, r, c, p, o)
}
fn candidate(r: &Renderer) -> Box<Prepared> {
    let mut b = prepared(1, 2, pcm::Precision::F64, -6.0, &[]);
    let a = r.dsp.as_ref().unwrap().active.as_ref().unwrap();
    b.readiness.running = BoundedVec::new(vec![a.key.clone()]).unwrap();
    b.prepare_transition_from_view(&a.preparation_view())
        .unwrap();
    b
}
fn cleanup(mut r: Renderer, c: Arc<Control>, mut p: Port, mut o: Output) {
    c.request(2).unwrap();
    let _ = r.quiesce(&mut o);
    drop(r);
    replies(&mut p);
    assert_eq!(p.preparation_owners(), 0);
}
#[test]
fn two_slots_preserve_candidate_three_after_original_drain_adopt_once() {
    let (mut w, mut r, c, mut p, mut o) = setup();
    let origin = Instant::now();
    let trace = select_probe::attach(&mut r, &mut p);
    let a = r
        .dsp
        .as_ref()
        .unwrap()
        .active
        .as_ref()
        .unwrap()
        .preparation_view();
    let b = candidate(&r);
    let bkey = b.key.clone();
    send(&mut p, b);
    // Explicit unconsumed-receipt fillers, never labelled native Applied evidence.
    let f = r.dsp.as_mut().unwrap();
    while f.replies.slots() > 2 {
        let receipt = f
            .active
            .as_ref()
            .unwrap()
            .receipt(contract::DspState::Ready, None);
        f.replies
            .push(Reply {
                receipt,
                retired: None,
            })
            .ok()
            .unwrap();
    }
    assert_eq!(r.dsp.as_ref().unwrap().replies.slots(), 2);
    publish(&mut w, 1, 256, &[0.125; 512]);
    r.service(&mut o, 256, unity()).unwrap();
    let f = r.dsp.as_ref().unwrap();
    assert_eq!(f.active.as_ref().unwrap().key.token.get(), 1);
    assert_eq!(f.waiting.as_ref().unwrap().key, bkey);
    assert!(Arc::ptr_eq(
        &a,
        &f.active.as_ref().unwrap().preparation_view()
    ));
    assert!(!f.ramping);
    assert_eq!(p.preparation_owners(), 2);
    for b in o.bytes[..o.len].chunks_exact(8) {
        assert_eq!(f64::from_le_bytes(b.try_into().unwrap()), 0.125);
    }
    let original = p.take_reply().unwrap();
    assert_eq!(original.receipt.state, contract::DspState::Ready);
    drop(original);
    assert_eq!(r.dsp.as_ref().unwrap().replies.slots(), 3);
    let mut at = 512;
    for _ in 0..6 {
        o.len = 0;
        publish(&mut w, 1, at, &[0.125; 512]);
        at += 256;
        r.service(&mut o, 256, unity()).unwrap();
    }
    let receipts = replies(&mut p);
    assert_eq!(
        receipts
            .iter()
            .filter(|q| q.token == bkey.token && q.state == contract::DspState::Applied)
            .count(),
        1
    );
    assert_eq!(
        receipts
            .iter()
            .filter(|q| q.token.get() == 1 && q.state == contract::DspState::Superseded)
            .count(),
        1
    );
    drop(a);
    cleanup(r, c, p, o);
    let trace = trace.finish(origin);
    let rows = trace["records"].as_array().unwrap();
    assert!(rows.iter().any(|q| q["reason"] == "RoomAdoption"
        && q["reply_free"] == 2
        && q["requested_events"] == 2
        && q["last_room_check"]["reply_free"] == 2
        && q["last_room_check"]["requested_events"] == 2));
    assert!(
        rows.iter()
            .any(|q| q["reason"] == "ReservationSatisfied"
                && q["last_room_check"]["reply_free"] == 3)
    );
    assert_eq!(
        rows.iter()
            .filter(|q| q["event"] == "select_adopt" && q["reason"] == "GainPending")
            .count(),
        1
    );
}
#[test]
fn applied_ramp_stale_and_source_fences_have_distinct_reasons() {
    let (_w, mut r, c, mut p, o) = setup();
    let origin = Instant::now();
    let trace = select_probe::attach(&mut r, &mut p);
    let b = candidate(&r);
    send(&mut p, b);
    let meta = pcm::BlockMeta {
        identity: identity(1),
        layout: pcm::Layout::from_mask(3).unwrap(),
        rate: 48000,
        frames: 256,
        presentation: pcm::FrameSpan {
            start: 256,
            frames: 256,
        },
        output_span: pcm::FrameSpan {
            start: 256,
            frames: 256,
        },
        source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
        output_phase: pcm::Fraction::ZERO,
        active_channels: 3,
    };
    let fence = r.fence;
    let f = r.dsp.as_mut().unwrap();
    f.topology.staged.phase = TopologyPhase::Done;
    f.applied = false;
    f.select(meta, fence).unwrap();
    assert!(f.waiting.is_none());
    f.applied = true;
    f.topology.clear();
    f.ramping = true;
    f.select(meta, fence).unwrap();
    f.ramping = false;
    p.desire(DspRevision::new(3).unwrap()).unwrap();
    r.dsp.as_mut().unwrap().select(meta, fence).unwrap();
    let q = p.take_reply();
    assert!(q.is_none(), "staging alone is not native write acceptance");
    // Flush the non-adoption rejection; this direct protocol control claims no native Applied.
    r.dsp.as_mut().unwrap().flush_staged();
    let q = p.take_reply().unwrap();
    assert_eq!(q.receipt.state, contract::DspState::Superseded);
    drop(q);
    let mut different = prepared(2, 4, pcm::Precision::F64, 0.0, &[]);
    different.readiness.running = BoundedVec::new(vec![different.key.clone()]).unwrap();
    send(&mut p, different);
    r.dsp.as_mut().unwrap().select(meta, fence).unwrap();
    assert_eq!(
        r.dsp
            .as_ref()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .key
            .token
            .get(),
        1
    );
    cleanup(r, c, p, o);
    let j = trace.finish(origin);
    let rows = j["records"].as_array().unwrap();
    for reason in [
        "PriorAppliedPending",
        "RampOrAppliedPending",
        "StaleLatest",
        "WaitingDifferentSource",
    ] {
        assert!(rows.iter().any(|q| q["reason"] == reason), "{reason}");
    }
}
#[test]
fn failed_write_does_not_enqueue_staged_applied() {
    let (mut w, mut r, c, mut p) = rig();
    let origin = Instant::now();
    let trace = select_probe::attach(&mut r, &mut p);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    publish(&mut w, 1, 0, &[0.125; 512]);
    let mut o = Output {
        fail: true,
        ..Default::default()
    };
    assert_eq!(r.service(&mut o, 256, unity()), Err(Error::WriteFailed));
    assert!(
        !replies(&mut p)
            .iter()
            .any(|q| q.state == contract::DspState::Applied)
    );
    o.fail = false;
    cleanup(r, c, p, o);
    let j = trace.finish(origin);
    let rows = j["records"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|q| q["event"] == "receipt_stage" && q["receipt_state"] == "Applied")
    );
    assert!(!rows.iter().any(|q| q["event"] == "native_commit"));
    assert!(
        !rows
            .iter()
            .any(|q| q["event"] == "reply_enqueue" && q["receipt_state"] == "Applied")
    );
}
