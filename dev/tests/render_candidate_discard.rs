// GPL-3.0-only. Original processing owners and bounded reply lanes, synthetic PCM.
use super::*;

fn bank_b() -> Box<Prepared> {
    let mut key = key(2, 2, pcm::Precision::F64);
    key.identity.source_generation = 2;
    let compiled = compile(&key, -6.0, &[]);
    let ready = SuccessorDspReadiness {
        source: key.source.clone(),
        identity: key.identity,
        metadata_revision: key.metadata_revision,
        header_policy: key.header_policy,
        running: BoundedVec::new(vec![key.clone()]).unwrap(),
        latest_desired_revision: key.dsp_revision,
        target: TargetLoudness::default(),
        eq_channels: compiled.eq_channels(),
        compatibility_revision: std::num::NonZeroU64::new(1).unwrap(),
    };
    Prepared::new(key, compiled, ready).unwrap()
}
fn packet_b(
    port: &Port,
    basis: SourceBasis,
    view: &PreparationView,
    serial: u64,
) -> Box<SourceExchangePacket> {
    let (mut key, selection, mut ready, compiled) = source_scalar_parts_to(view, 2, -6.0, &[]);
    key.identity.source_generation = 2;
    ready.identity = key.identity;
    let entry = SourceProfileEntry::prepare(view, key, selection, ready, &compiled).unwrap();
    SourceExchangePacket::prepare(
        port.reserve_source_exchange().unwrap(),
        SourceExchangeRequest {
            token: OperationToken::new(serial + 100).unwrap(),
            job: CompileJobId::new(serial).unwrap(),
            serial: SourceBindingSerial::new(serial).unwrap(),
        },
        basis,
        [Some(entry), None, None],
        [None, None, None],
    )
    .unwrap()
}

#[test]
fn candidate_discard_returns_original_b_boxes_and_preserves_unaccepted_a_processing_transaction() {
    let old = prepared(1, 1, pcm::Precision::F64, -3.0, &[]);
    let view = old.preparation_view();
    let (mut w, mut r, _, mut port) = rig();
    port.desire_intent(source_runtime_stamp(view.key()))
        .unwrap();
    send(&mut port, old);
    let mut out = Sink::new(256);
    feed(&mut w, &mut r, &mut out, 0, 32);
    replies(&mut port);
    let basis = source_runtime_basis(&mut r, &mut port);
    let packet = packet_b(&port, basis, &view, 1);
    let packet_address = packet.as_ref() as *const SourceExchangePacket;
    let bank = bank_b();
    let bank_address = bank.as_ref() as *const Prepared;
    port.submit_output(output_command(1, pcm::Precision::F64, 1.0, 0.25))
        .unwrap();
    publish(&mut w, 1, 32, &[0.125; 64]);
    let slot = r.ready.pop().unwrap();
    let fence = r.fence;
    let dsp = r.dsp.as_mut().unwrap();
    dsp.begin().unwrap();
    let mut packed = [0u8; 512];
    dsp.pack(
        &slot,
        0,
        32,
        unity(),
        pcm::Encoding::Float64,
        &mut packed,
        fence,
        32,
    )
    .unwrap();
    let before = dsp.output_progress();
    let accepted = dsp.accepted_frames();
    assert_eq!((before.staged_frames, before.accepted_frames), (32, 0));
    let old_key = dsp.active.as_ref().unwrap().key.clone();
    assert!(port.submit_source_exchange(packet).is_ok());
    assert!(port.submit(bank).is_ok());
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| dsp.discard_source_candidate(2)),
        Ok(true)
    );
    assert_eq!(dsp.output_progress(), before);
    assert_eq!(dsp.accepted_frames(), accepted);
    assert_eq!(dsp.active.as_ref().unwrap().key, old_key);
    let returned = port
        .take_reply()
        .expect("original B bank returned through its receipt lane");
    assert_eq!(returned.receipt.state, contract::DspState::Superseded);
    assert_eq!(
        returned.retired.as_deref().unwrap() as *const Prepared,
        bank_address
    );
    assert_eq!(returned.receipt.identity.source_generation, 2);
    let mut source = port.take_source_exchange_reply().unwrap();
    assert!(matches!(source.kind(), SourceReplyKind::Superseded));
    assert_eq!(source.returned_count(), 1);
    let returned_packet = source.take_returned(0).unwrap();
    assert_eq!(
        returned_packet.as_ref() as *const SourceExchangePacket,
        packet_address
    );
    assert!(port.take_output_reply().is_none());
    assert_eq!(port.source_quota.closed.load(Ordering::Acquire), false);
    // This is the original A acceptance operation. Cleanup neither invokes it
    // early nor starts a second transaction on the retained packed slice.
    dsp.commit(32);
    assert_eq!(dsp.output_progress().accepted_frames, 32);
    assert_eq!(dsp.accepted_frames(), accepted + 32);
    assert!(port.take_reply().is_none());
    drop(returned);
    drop(returned_packet);
    drop(source);
    drop(slot);
    let late = bank_b();
    let late_address = late.as_ref() as *const Prepared;
    let late = port.submit(late).unwrap_err();
    assert_eq!(late.as_ref() as *const Prepared, late_address);
    assert_eq!(
        port.preparation_owners(),
        1,
        "A alone retains the original bank permit"
    );
}

#[test]
fn candidate_discard_waits_for_original_publication_and_refuses_late_source_packet_without_closing_a()
 {
    let old = prepared(1, 1, pcm::Precision::F64, -3.0, &[]);
    let view = old.preparation_view();
    let (mut w, mut r, _, mut port) = rig();
    port.desire_intent(source_runtime_stamp(view.key()))
        .unwrap();
    send(&mut port, old);
    let mut out = Sink::new(256);
    feed(&mut w, &mut r, &mut out, 0, 32);
    replies(&mut port);
    let basis = source_runtime_basis(&mut r, &mut port);
    let late = packet_b(&port, basis, &view, 1);
    let address = late.as_ref() as *const SourceExchangePacket;
    let quota = port.source_quota.clone();
    let publisher = quota.begin_publication().unwrap();
    assert_eq!(
        r.dsp.as_mut().unwrap().discard_source_candidate(2),
        Ok(false)
    );
    drop(publisher);
    assert_eq!(
        r.dsp.as_mut().unwrap().discard_source_candidate(2),
        Ok(true)
    );
    let late = port.submit_source_exchange(late).unwrap_err();
    assert_eq!(late.as_ref() as *const SourceExchangePacket, address);
    assert!(!quota.closed.load(Ordering::Acquire));
    feed(&mut w, &mut r, &mut out, 32, 32);
    assert_eq!(
        r.dsp
            .as_ref()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .effective_identity(),
        identity(1)
    );
    assert!(
        port.take_source_exchange_reply().is_none(),
        "never submitted late work has no invented return receipt"
    );
}
