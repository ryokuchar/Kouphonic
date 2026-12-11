// GPL-3.0-only. Deterministic actual native/source/DSP publication boundary.
use super::*;

#[test]
fn source_order_native_transfer_precedes_same_write_b_applied() {
    let old = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let view = old.preparation_view();
    let (mut w, mut r, _, mut port) = rig();
    let mut output = Sink::new(64);
    port.desire_intent(source_runtime_stamp(&old.key)).unwrap();
    send(&mut port, old);
    feed(&mut w, &mut r, &mut output, 0, 16);
    replies(&mut port);
    let basis = source_runtime_basis(&mut r, &mut port);
    let packet = source_runtime_packet(&port, basis, 1, &[(&view, 0.0, &[])]);
    assert!(port.submit_source_exchange(packet).is_ok());
    // A consumer has drained before either publication, as in the reported race.
    assert!(port.take_source_exchange_reply().is_none());
    assert!(port.take_reply().is_none());
    let gate = Arc::new(crate::playback::test_hooks::Gate::default());
    let held = gate.arm();
    r.dsp.as_mut().unwrap().source_commit_gate = Some(gate.clone());
    publish(&mut w, 2, 16, &[0.125; 32]);
    let owner = std::thread::spawn(move || {
        let result = crate::playback::pcm::assert_no_heap(|| r.service(&mut output, 16, unity()));
        (r, output, result)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !gate.reached.load(Ordering::Acquire)
        && !owner.is_finished()
        && std::time::Instant::now() < deadline
    {
        std::thread::yield_now();
    }
    let reached = gate.reached.load(Ordering::Acquire);
    let early_dsp = port.take_reply();
    let transfer = port.take_source_exchange_reply();
    // Always release and join the original worker before assertions, including
    // the intentionally failing pre-correction witness. No timing sleeps.
    drop(held);
    let (r, output, result) = owner.join().unwrap();
    let later_dsp = port.take_reply();
    assert!(reached, "actual post-source-publication seam reached");
    assert_eq!(result, Ok(16));
    assert_eq!(output.writes, 2);
    assert_eq!(r.submissions().content, 32);
    assert_eq!(r.submissions().silence, 0);
    let transfer = transfer.expect("actual SourceCommitted before DSP visibility");
    assert!(
        matches!(transfer.kind(),SourceReplyKind::Committed{span,..} if span.span==pcm::FrameSpan{start:16,frames:16})
    );
    assert_eq!(transfer.returned_count(), 0);
    assert!(
        early_dsp.is_none(),
        "dependent B DSP receipt was visible before the source-to-DSP publication seam"
    );
    let applied = later_dsp
        .expect("B Applied after source transfer publication")
        .receipt;
    assert_eq!(applied.state, contract::DspState::Applied);
    assert_eq!(applied.identity, identity(2));
    assert_eq!(applied.owner(), DescriptorOwner::from_key(view.key()));
    assert_eq!(
        applied.span.unwrap().span,
        pcm::FrameSpan {
            start: 16,
            frames: 16
        }
    );
    assert!(port.take_reply().is_none());
    assert!(port.take_source_exchange_reply().is_none());
}
