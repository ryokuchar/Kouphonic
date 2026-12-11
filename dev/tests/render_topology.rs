// GPL-3.0-only. Actual render/fake-native topology execution, synthetic input.
use super::*;
#[path = "render_candidate_discard.rs"]
mod candidate_discard;
#[path = "render_initial_dsp.rs"]
mod initial_dsp;
#[path = "render_ordinary_cost.rs"]
mod ordinary_cost;
#[cfg(windows)]
#[path = "render_resource.rs"]
mod resource;
#[path = "render_source_order.rs"]
mod source_order;

fn source_runtime_full_intent(
    key: &DspKey,
    enabled: bool,
    suppress: bool,
    bands: &[BandSpec],
    gain: f64,
) -> ProcessingIntent {
    let mut document = EqDocument::default();
    document.revision = key.document_revision;
    document.active_profile_id = key.profile_id;
    let mut profile = document.profiles.as_slice()[0].clone();
    profile.id = key.profile_id;
    profile.revision = key.profile_revision;
    profile.enabled = enabled;
    profile.rg_mode = ReplayGainMode::Disabled;
    profile.suppress_boosts = suppress;
    profile.preamp_applied_db = PreampDb::new(gain).unwrap();
    profile.preamp_without_db = PreampDb::new(gain).unwrap();
    profile.points = BoundedVec::new(
        bands
            .iter()
            .map(|band| EqPoint {
                id: PointId::new(band.id).unwrap(),
                frequency_hz: FrequencyHz::new(band.frequency_hz).unwrap(),
                gain_db: PointGainDb::new(band.gain_db).unwrap(),
                q: QualityFactor::new(band.q).unwrap(),
            })
            .collect(),
    )
    .unwrap();
    document.next_point_id =
        PointId::new(bands.iter().map(|band| band.id).max().unwrap_or(0) + 1).unwrap();
    document.profiles = BoundedVec::new(vec![profile]).unwrap();
    ProcessingIntent::capture(&document, key.dsp_revision).unwrap()
}
fn source_runtime_stamp(key: &DspKey) -> IntentStamp {
    IntentStamp {
        revision: key.dsp_revision,
        document: key.document_revision,
        profile: key.profile_id,
        profile_revision: key.profile_revision,
        target: TargetLoudness::default(),
    }
}
fn source_runtime_basis(r: &mut Renderer, port: &mut Port) -> SourceBasis {
    let mut basis = None;
    while let Some(value) = port.take_source_basis() {
        basis = Some(value);
    }
    r.dsp.as_mut().unwrap().poll_source_basis().unwrap();
    while let Some(value) = port.take_source_basis() {
        basis = Some(value);
    }
    basis.unwrap()
}
fn source_runtime_packet(
    port: &Port,
    basis: SourceBasis,
    serial: u64,
    views: &[(&PreparationView, f64, &[BandSpec])],
) -> Box<SourceExchangePacket> {
    source_runtime_packet_to(port, basis, serial, 2, views)
}
fn source_runtime_packet_to(
    port: &Port,
    basis: SourceBasis,
    serial: u64,
    segment: u64,
    views: &[(&PreparationView, f64, &[BandSpec])],
) -> Box<SourceExchangePacket> {
    let permit = port.reserve_source_exchange().unwrap();
    let mut entries = [const { None }; 3];
    for (i, (view, gain, bands)) in views.iter().enumerate() {
        let (key, selection, ready, compiled) = source_scalar_parts_to(view, segment, *gain, bands);
        entries[i] =
            Some(SourceProfileEntry::prepare(view, key, selection, ready, &compiled).unwrap());
    }
    let mut pairs = [const { None }; 3];
    let mut at = 0;
    for i in 0..views.len() {
        for j in i + 1..views.len() {
            let (_, _, _, a) = source_scalar_parts_to(views[i].0, segment, views[i].1, views[i].2);
            let (_, _, _, b) = source_scalar_parts_to(views[j].0, segment, views[j].1, views[j].2);
            pairs[at] = Some(
                SourcePairEntry::prepare(
                    entries[i].as_ref().unwrap(),
                    &a,
                    entries[j].as_ref().unwrap(),
                    &b,
                )
                .unwrap(),
            );
            at += 1;
        }
    }
    SourceExchangePacket::prepare(
        permit,
        SourceExchangeRequest {
            token: OperationToken::new(100 + serial).unwrap(),
            job: CompileJobId::new(serial).unwrap(),
            serial: SourceBindingSerial::new(serial).unwrap(),
        },
        basis,
        entries,
        pairs,
    )
    .unwrap()
}

#[test]
fn source_runtime_static_b_uses_own_gain_native_commit_and_immutable_owner() {
    let old = prepared(1, 1, pcm::Precision::F64, -3.0, &[]);
    let view = old.preparation_view();
    let anchor = old.key.clone();
    let (mut w, mut r, _, mut port) = rig();
    port.desire_intent(source_runtime_stamp(&anchor)).unwrap();
    send(&mut port, old);
    let mut out = Sink::new(2000);
    feed(&mut w, &mut r, &mut out, 0, 32);
    replies(&mut port);
    let basis = source_runtime_basis(&mut r, &mut port);
    assert_eq!(
        basis.running,
        [Some(DescriptorOwner::from_key(&anchor)), None]
    );
    let packet = source_runtime_packet(&port, basis, 1, &[(&view, -12.0, &[])]);
    let entry = packet.entry(DescriptorOwner::from_key(&anchor)).unwrap();
    let curve = entry
        .normal_template()
        .reanchor_from(&view.numerical().gain_target())
        .unwrap();
    let expected_compiled = source_scalar_parts(&view, -12.0, &[]).3;
    let mut expected_state = processing::eq::DspState::new(view.numerical());
    let mut warm = [0.0; 64];
    expected_state
        .process_f64(view.numerical(), &[0.125; 64], &mut warm)
        .unwrap();
    assert!(port.submit_source_exchange(packet).is_ok());
    assert!(port.take_source_exchange_reply().is_none());
    let mut expected = Vec::new();
    for at in (0..1024).step_by(64) {
        publish(&mut w, 2, (32 + at) as u64, &[0.125; 128]);
        assert_eq!(
            crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
            Ok(64)
        );
        let mut samples = [0.0; 128];
        if at < 960 {
            expected_state
                .process_gain_ramp_f64(
                    &expected_compiled,
                    &curve,
                    at as u32,
                    &[0.125; 128],
                    &mut samples,
                )
                .unwrap();
        } else {
            expected_state
                .process_f64(&expected_compiled, &[0.125; 128], &mut samples)
                .unwrap();
        }
        expected.extend(samples.into_iter().flat_map(f64::to_le_bytes));
        if at == 0 {
            let reply = port.take_source_exchange_reply().unwrap();
            assert!(
                matches!(reply.kind(), SourceReplyKind::Committed {serial, span, ..}
                if serial.get()==1 && span.span == pcm::FrameSpan {start:32, frames:64})
            );
            assert_eq!(reply.returned_count(), 0);
            assert!(port.reserve_source_exchange().is_ok());
        }
        let receipts = replies(&mut port);
        if at < 960 {
            assert!(
                !receipts
                    .iter()
                    .any(|r| r.state == contract::DspState::Applied)
            );
        } else {
            assert!(
                receipts
                    .iter()
                    .any(|r| r.state == contract::DspState::Applied
                        && r.identity == identity(2)
                        && r.span.unwrap().span.start == 992)
            );
        }
    }
    assert_eq!(&out.bytes[32 * 16..], expected);
    let active = r.dsp().unwrap().active.as_ref().unwrap();
    assert_eq!(active.key, anchor);
    assert_eq!(active.effective_identity(), identity(2));
    assert_eq!(port.preparation_owners(), 1);
    assert_eq!(r.submissions().content, 1056);
    assert_eq!(r.submissions().silence, 0);
}

#[test]
fn source_runtime_failed_first_b_write_keeps_packet_until_reserved_terminal_return() {
    let old = prepared(1, 1, pcm::Precision::F64, -3.0, &[]);
    let view = old.preparation_view();
    let (mut w, mut r, _, mut port) = rig();
    port.desire_intent(source_runtime_stamp(&old.key)).unwrap();
    send(&mut port, old);
    let mut out = Sink::new(128);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    let basis = source_runtime_basis(&mut r, &mut port);
    let packet = source_runtime_packet(&port, basis, 1, &[(&view, -9.0, &[])]);
    let ptr = (&*packet) as *const SourceExchangePacket;
    assert!(port.submit_source_exchange(packet).is_ok());
    publish(&mut w, 2, 16, &[0.125; 32]);
    out.fail = true;
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 16, unity())),
        Err(Error::WriteFailed)
    );
    assert!(port.take_source_exchange_reply().is_none());
    assert_eq!(r.dsp().unwrap().accepted_frames(), 16);
    assert_eq!(r.submissions().content, 16);
    assert!(
        !replies(&mut port)
            .iter()
            .any(|r| r.state == contract::DspState::Applied)
    );
    assert_eq!(r.service(&mut out, 16, unity()), Err(Error::WriteFailed));
    assert_eq!(out.writes, 2);
    assert!(matches!(
        port.reserve_source_exchange(),
        Err(Error::Canceled)
    ));
    crate::playback::pcm::assert_no_heap(|| r.retire_source_bindings(false)).unwrap();
    let mut reply = port.take_source_exchange_reply().unwrap();
    assert!(matches!(
        reply.kind(),
        SourceReplyKind::Retired {
            cleanup_safe: false,
            ..
        }
    ));
    assert_eq!(reply.returned_count(), 1);
    let actual = reply.take_returned(1).unwrap();
    assert_eq!((&*actual) as *const SourceExchangePacket, ptr);
    assert!(matches!(
        port.reserve_source_exchange(),
        Err(Error::Canceled)
    ));
}

#[test]
fn source_runtime_identical_b_is_sample_exact_through_priming_guard_fade_restore_and_tail() {
    fn run(split: bool, phase: TopologyPhase) -> (Vec<u8>, TopologyProgress, u64) {
        let old_bands = [BandSpec {
            id: 1,
            frequency_hz: 35.0,
            gain_db: -3.0,
            q: 8.0,
        }];
        let next_bands = [BandSpec {
            id: 1,
            frequency_hz: 80.0,
            gain_db: -6.0,
            q: 10.0,
        }];
        let old = prepared(1, 1, pcm::Precision::F64, -3.0, &old_bands);
        let ov = old.preparation_view();
        let mut next = prepared(1, 2, pcm::Precision::F64, -6.0, &next_bands);
        next.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
        next.prepare_transition_from(&old).unwrap();
        let nv = next.preparation_view();
        let stamp = source_runtime_stamp(&next.key);
        let (mut w, mut r, _, mut port) = rig();
        port.desire_intent(source_runtime_stamp(&old.key)).unwrap();
        send(&mut port, old);
        let mut out = Sink::new(7000);
        let mut at = 0;
        for _ in 0..6 {
            feed(&mut w, &mut r, &mut out, at, 256);
            at += 256;
            replies(&mut port);
        }
        port.desire_intent(stamp).unwrap();
        send(&mut port, next);
        loop {
            let state = r.dsp().unwrap().topology_progress().1;
            let offset = r.dsp().unwrap().topology.offset;
            if state.phase == phase && (phase == TopologyPhase::Priming || offset >= 256) {
                break;
            }
            assert!(at < 6000, "phase {phase:?}");
            let mut raw = [0.0; 128];
            wave(at, &mut raw);
            publish(&mut w, 1, at as u64, &raw);
            assert_eq!(r.service(&mut out, 64, unity()), Ok(64));
            at += 64;
            replies(&mut port);
        }
        if split {
            let basis = source_runtime_basis(&mut r, &mut port);
            let packet = source_runtime_packet(
                &port,
                basis,
                1,
                &[(&ov, -3.0, &old_bands), (&nv, -6.0, &next_bands)],
            );
            assert!(port.submit_source_exchange(packet).is_ok());
        }
        while at < 6500 {
            let n = 64.min(6500 - at);
            let mut raw = [0.0; 128];
            wave(at, &mut raw[..n * 2]);
            publish(&mut w, if split { 2 } else { 1 }, at as u64, &raw[..n * 2]);
            assert_eq!(
                crate::playback::pcm::assert_no_heap(|| r.service(&mut out, n, unity())),
                Ok(n)
            );
            at += n;
            replies(&mut port);
            if split {
                if let Some(reply) = port.take_source_exchange_reply() {
                    assert!(matches!(reply.kind(), SourceReplyKind::Committed { .. }));
                }
            }
        }
        assert_eq!(r.submissions().silence, 0);
        (
            out.bytes,
            r.dsp().unwrap().topology_progress().1,
            r.submissions().content,
        )
    }
    for phase in [
        TopologyPhase::Priming,
        TopologyPhase::Guard,
        TopologyPhase::Fade,
        TopologyPhase::Restore,
    ] {
        let reference = run(false, phase);
        let split = run(true, phase);
        assert_eq!(reference, split, "source split in {phase:?}");
    }
}

#[test]
fn source_runtime_full_normal_reply_still_returns_two_boxes_on_unsafe_retirement() {
    let old = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let view = old.preparation_view();
    let (mut w, mut r, _, mut port) = rig();
    port.desire_intent(source_runtime_stamp(&old.key)).unwrap();
    send(&mut port, old);
    let mut out = Sink::new(128);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    let basis = source_runtime_basis(&mut r, &mut port);
    let packet = source_runtime_packet(&port, basis, 1, &[(&view, 0.0, &[])]);
    let first = (&*packet) as *const SourceExchangePacket;
    assert!(port.submit_source_exchange(packet).is_ok());
    publish(&mut w, 2, 16, &[0.125; 32]);
    assert_eq!(r.service(&mut out, 16, unity()), Ok(16));
    let basis = source_runtime_basis(&mut r, &mut port);
    let packet = source_runtime_packet(&port, basis, 2, &[(&view, 0.0, &[])]);
    let second = (&*packet) as *const SourceExchangePacket;
    assert!(port.submit_source_exchange(packet).is_ok());
    assert!(matches!(port.reserve_source_exchange(), Err(Error::Busy)));
    crate::playback::pcm::assert_no_heap(|| r.retire_source_bindings(false)).unwrap();
    let committed = port.take_source_exchange_reply().unwrap();
    assert!(matches!(
        committed.kind(),
        SourceReplyKind::Committed { .. }
    ));
    let mut retired = port.take_source_exchange_reply().unwrap();
    assert!(matches!(
        retired.kind(),
        SourceReplyKind::Retired {
            cleanup_safe: false,
            ..
        }
    ));
    assert_eq!(retired.returned_count(), 2);
    assert_eq!(
        (&*retired.take_returned(0).unwrap()) as *const SourceExchangePacket,
        first
    );
    assert_eq!(
        (&*retired.take_returned(1).unwrap()) as *const SourceExchangePacket,
        second
    );
    r.retire_source_bindings(true).unwrap();
    assert!(port.take_source_exchange_reply().is_none());
}

#[test]
fn source_runtime_obsolete_or_unknown_owner_never_admits_b() {
    for unknown in [false, true] {
        let old = prepared(1, 1, pcm::Precision::F64, -3.0, &[]);
        let view = old.preparation_view();
        let (mut w, mut r, _, mut port) = rig();
        port.desire_intent(source_runtime_stamp(&old.key)).unwrap();
        send(&mut port, old);
        let mut out = Sink::new(128);
        feed(&mut w, &mut r, &mut out, 0, 16);
        replies(&mut port);
        let basis = source_runtime_basis(&mut r, &mut port);
        let packet = source_runtime_packet(&port, basis, 1, &[(&view, -6.0, &[])]);
        assert!(port.submit_source_exchange(packet).is_ok());
        if unknown {
            // Submitted after the actual snapshot, same accepted intent. The
            // token differs, so no guessed revision-only owner match is valid.
            let mut key = view.key().clone();
            key.token = OperationToken::new(44).unwrap();
            let mut ready = prepared(1, 1, pcm::Precision::F64, -3.0, &[])
                .readiness
                .clone();
            ready.running = BoundedVec::new(vec![key.clone()]).unwrap();
            let extra = Prepared::new(key.clone(), compile(&key, -3.0, &[]), ready).unwrap();
            assert!(port.submit(extra).is_ok());
        } else {
            port.desire(DspRevision::new(3).unwrap()).unwrap();
        }
        publish(&mut w, 2, 16, &[0.125; 32]);
        assert_eq!(
            r.service(&mut out, 16, unity()),
            Err(Error::HandoffNotReady)
        );
        assert_eq!(r.submissions().content, 16);
        assert_eq!(out.writes, 1);
        let reply = port.take_source_exchange_reply().unwrap();
        assert!(matches!(
            reply.kind(),
            SourceReplyKind::Superseded | SourceReplyKind::Rejected(_)
        ));
        assert_eq!(reply.returned_count(), 1);
    }
}

#[test]
fn source_runtime_prestart_setup_precedes_actual_output_loop_start_and_failing_write() {
    for fail in [false, true] {
        for target in [0.0, 0.5] {
            let (mut w, r, control, mut port) = rig();
            let intent = OutputSetupIntent {
                revision: std::num::NonZeroU64::new(7).unwrap(),
                volume_sequence: 0,
                target,
            };
            port.install_initial_output(intent, std::num::NonZeroU64::new(1).unwrap(), 48000)
                .unwrap();
            let metadata = port.installed_output_setup().unwrap();
            assert_eq!(metadata.intent, intent);
            assert_eq!(metadata.native_target, target);
            assert_eq!(metadata.precision, pcm::Precision::F64);
            assert!(matches!(
                port.install_initial_output(intent, std::num::NonZeroU64::new(1).unwrap(), 48000),
                Err(Error::Busy)
            ));
            publish(&mut w, 1, 0, &[0.125; 64]);
            let tuple = Tuple::new(
                48000,
                3,
                pcm::Encoding::Float64,
                super::super::super::super::output_policy::HeaderForm::Extensible,
            )
            .unwrap();
            let decision = super::super::super::super::output_policy::shared_decision(
                EndpointKey {
                    id: "prestart-fake".into(),
                    generation: 1,
                },
                super::super::super::super::output_policy::Source {
                    rate: 48000,
                    layout: tuple.layout(),
                    native: pcm::NativeSample::F64,
                },
                Preferences::default(),
                tuple.wire(),
            )
            .unwrap();
            let (r, bytes, started, closed, clean) =
                crate::playback::session::source_runtime_prestart_probe(
                    r,
                    control,
                    decision,
                    identity(1),
                    fail,
                );
            assert_eq!(closed, 1);
            assert_eq!(started, !fail);
            assert_eq!(clean, !fail);
            if fail {
                assert!(bytes.is_empty());
                assert_eq!(r.submissions().content, 0);
                assert_eq!(r.dsp().unwrap().output_progress().accepted_revision, None);
            } else {
                let mut expected = [0.125; 64];
                let plan = prepare_output_gain_ramp(
                    pcm::Precision::F64,
                    0.0,
                    target,
                    transition::nominal_frames(48000).unwrap(),
                )
                .unwrap();
                apply_output_gain_ramp_f64(&plan, 0, 2, &mut expected).unwrap();
                let expected: Vec<_> = expected.into_iter().flat_map(f64::to_le_bytes).collect();
                assert_eq!(bytes, expected);
                assert_eq!(r.submissions().content, 32);
                assert_eq!(
                    r.dsp().unwrap().output_progress().accepted_revision,
                    Some(intent.revision)
                );
                assert!(port.take_output_reply().is_none());
            }
        }
    }
}

#[test]
fn source_runtime_same_write_a_b_finishes_fade_with_own_b_targets_and_final_output_ramp() {
    for fail in [false, true] {
        let (old, next) = topology_pair();
        let ov = old.preparation_view();
        let nv = next.preparation_view();
        let transition::Shape::TwoBank {
            guard_down,
            old_guard,
            new_guard,
            mix,
            ..
        } = &next.selected_transition().unwrap().shape
        else {
            panic!()
        };
        let (down, og, ng, mix) = (
            guard_down.clone(),
            old_guard.clone(),
            new_guard.clone(),
            mix.clone(),
        );
        let mut os = processing::eq::DspState::new(ov.numerical());
        let mut ns = processing::eq::DspState::new(nv.numerical());
        let mut ob = [0.0; 512];
        let mut nb = [0.0; 512];
        os.process_f64(ov.numerical(), &[0.125; 32], &mut ob[..32])
            .unwrap();
        ns.process_gain_target_f64(nv.numerical(), &ng, &[0.125; 32], &mut nb[..32])
            .unwrap();
        let (mut w, mut r, _, mut port) = rig();
        port.desire_intent(source_runtime_stamp(&old.key)).unwrap();
        send(&mut port, old);
        let mut out = Sink::new(2400);
        feed(&mut w, &mut r, &mut out, 0, 16);
        replies(&mut port);
        port.desire_intent(source_runtime_stamp(&next.key)).unwrap();
        send(&mut port, next);
        let mut at = 16;
        for offset in (0..960).step_by(240) {
            feed(&mut w, &mut r, &mut out, at, 240);
            at += 240;
            replies(&mut port);
            os.process_gain_ramp_f64(
                ov.numerical(),
                &down,
                offset as u32,
                &[0.125; 480],
                &mut ob[..480],
            )
            .unwrap();
            ns.process_gain_target_f64(nv.numerical(), &ng, &[0.125; 480], &mut nb[..480])
                .unwrap();
        }
        let mut fade = 0;
        while fade < 944 {
            let n = 240.min(944 - fade);
            feed(&mut w, &mut r, &mut out, at, n);
            at += n;
            fade += n;
            replies(&mut port);
            os.process_gain_target_f64(
                ov.numerical(),
                &og,
                &[0.125; 512][..n * 2],
                &mut ob[..n * 2],
            )
            .unwrap();
            ns.process_gain_target_f64(
                nv.numerical(),
                &ng,
                &[0.125; 512][..n * 2],
                &mut nb[..n * 2],
            )
            .unwrap();
        }
        assert_eq!(r.dsp().unwrap().topology_progress().1.fade_frames, 944);
        let basis = source_runtime_basis(&mut r, &mut port);
        let bands = [BandSpec {
            id: 1,
            frequency_hz: 200.0,
            gain_db: -3.0,
            q: 2.0,
        }];
        let packet =
            source_runtime_packet(&port, basis, 1, &[(&ov, -12.0, &[]), (&nv, -18.0, &bands)]);
        let (_, _, _, bc_old) = source_scalar_parts(&ov, -12.0, &[]);
        let (_, _, _, bc_next) = source_scalar_parts(&nv, -18.0, &bands);
        let guards = transition_guard_targets(&bc_old, &bc_next).unwrap();
        let bd_old = prepare_gain_ramp(
            &bc_old,
            &guards.old,
            &guards.old,
            transition::nominal_frames(48000).unwrap(),
        )
        .unwrap()
        .reanchor_from(&og)
        .unwrap();
        let bd_next = prepare_gain_ramp(
            &bc_next,
            &guards.new,
            &guards.new,
            transition::nominal_frames(48000).unwrap(),
        )
        .unwrap()
        .reanchor_from(&ng)
        .unwrap();
        let mut expected = [0.0; 128];
        os.process_gain_target_f64(ov.numerical(), &og, &[0.125; 16], &mut ob[..16])
            .unwrap();
        ns.process_gain_target_f64(nv.numerical(), &ng, &[0.125; 16], &mut nb[..16])
            .unwrap();
        mix_f64(&mix, 944, 2, &ob[..16], &nb[..16], &mut expected[..16]).unwrap();
        os.process_gain_ramp_f64(&bc_old, &bd_old, 0, &[0.125; 16], &mut ob[..16])
            .unwrap();
        ns.process_gain_ramp_f64(&bc_next, &bd_next, 0, &[0.125; 16], &mut nb[..16])
            .unwrap();
        mix_f64(&mix, 952, 2, &ob[..16], &nb[..16], &mut expected[16..32]).unwrap();
        let normal = bc_next.gain_target();
        let restore = prepare_gain_ramp(
            &bc_next,
            &normal,
            &normal,
            transition::nominal_frames(48000).unwrap(),
        )
        .unwrap()
        .reanchor_from(&bd_next.target_at(8).unwrap())
        .unwrap();
        ns.process_gain_ramp_f64(&bc_next, &restore, 0, &[0.125; 96], &mut expected[32..])
            .unwrap();
        let output = output_command(1, pcm::Precision::F64, 1.0, 0.5);
        apply_output_gain_ramp_f64(&output.plan, 0, 2, &mut expected).unwrap();
        assert!(port.submit_source_exchange(packet).is_ok());
        port.submit_output(output).unwrap();
        publish(&mut w, 1, at as u64, &[0.125; 16]);
        publish(&mut w, 2, (at + 8) as u64, &[0.125; 112]);
        out.fail = fail;
        let result = crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity()));
        if fail {
            assert_eq!(result, Err(Error::WriteFailed));
            assert!(port.take_source_exchange_reply().is_none());
            assert_eq!(r.dsp().unwrap().topology_progress().1.fade_frames, 944);
            assert_eq!(r.dsp().unwrap().output_progress().accepted_revision, None);
            assert_eq!(r.submissions().content, at as u64);
            assert!(
                !replies(&mut port)
                    .iter()
                    .any(|r| r.state == contract::DspState::Applied)
            );
            let writes = out.writes;
            assert_eq!(r.service(&mut out, 64, unity()), Err(Error::WriteFailed));
            assert_eq!(out.writes, writes);
            r.retire_source_bindings(false).unwrap();
            assert_eq!(
                port.take_source_exchange_reply().unwrap().returned_count(),
                1
            );
        } else {
            assert_eq!(result, Ok(64));
            let expected: Vec<_> = expected.into_iter().flat_map(f64::to_le_bytes).collect();
            assert_eq!(&out.bytes[at * 16..], expected);
            let reply = port.take_source_exchange_reply().unwrap();
            assert!(
                matches!(reply.kind(),SourceReplyKind::Committed{span,..} if span.span==pcm::FrameSpan{start:(at+8) as u64,frames:56})
            );
            let progress = r.dsp().unwrap().topology_progress().1;
            assert_eq!(progress.fade_frames, 960);
            assert_eq!(progress.restore_frames, 48);
            assert_eq!(r.submissions().content, (at + 64) as u64);
            assert_eq!(r.submissions().silence, 0);
        }
    }
}

#[test]
fn source_runtime_b_guard_supersession_refreshes_three_exact_owners_and_returns_old_packet() {
    let (old, next) = topology_pair();
    let ov = old.preparation_view();
    let nv = next.preparation_view();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(2500);
    port.desire_intent(source_runtime_stamp(&old.key)).unwrap();
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    port.desire_intent(source_runtime_stamp(&next.key)).unwrap();
    send(&mut port, next);
    feed(&mut w, &mut r, &mut out, 16, 256);
    replies(&mut port);
    assert_eq!(
        r.dsp().unwrap().topology_progress().1.phase,
        TopologyPhase::Guard
    );
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 200.0,
        gain_db: -3.0,
        q: 2.0,
    }];
    let basis = source_runtime_basis(&mut r, &mut port);
    let packet = source_runtime_packet(&port, basis, 1, &[(&ov, -12.0, &[]), (&nv, -18.0, &bands)]);
    let first = (&*packet) as *const SourceExchangePacket;
    assert!(port.submit_source_exchange(packet).is_ok());
    publish(&mut w, 2, 272, &[0.125; 32]);
    assert_eq!(r.service(&mut out, 16, unity()), Ok(16));
    assert!(matches!(
        port.take_source_exchange_reply().unwrap().kind(),
        SourceReplyKind::Committed { .. }
    ));
    replies(&mut port);
    let mut latest = prepared(2, 3, pcm::Precision::F64, -9.0, &[]);
    latest.readiness.running = BoundedVec::new(vec![ov.key().clone(), nv.key().clone()]).unwrap();
    latest.prepare_transition_from_view(&ov).unwrap();
    let lv = latest.preparation_view();
    port.desire_intent(source_runtime_stamp(&latest.key))
        .unwrap();
    send(&mut port, latest);
    let basis = source_runtime_basis(&mut r, &mut port);
    assert_eq!(basis.latest.revision.get(), 3);
    assert_eq!(basis.binding.unwrap().get(), 1);
    assert_eq!(basis.pending, Some(DescriptorOwner::from_key(lv.key())));
    let packet = source_runtime_packet(
        &port,
        basis,
        2,
        &[(&ov, -12.0, &[]), (&nv, -18.0, &bands), (&lv, -9.0, &[])],
    );
    let second = (&*packet) as *const SourceExchangePacket;
    assert!(port.submit_source_exchange(packet).is_ok());
    publish(&mut w, 2, 288, &[0.125; 128]);
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
        Ok(64)
    );
    let mut reply = port.take_source_exchange_reply().unwrap();
    assert!(matches!(reply.kind(),SourceReplyKind::Committed{serial,..} if serial.get()==2));
    assert_eq!(reply.returned_count(), 1);
    assert!(
        matches!(port.reserve_source_exchange(), Err(Error::Busy)),
        "old actual packet still held in reply"
    );
    let returned = reply.take_returned(0).unwrap();
    assert_eq!((&*returned) as *const SourceExchangePacket, first);
    drop(returned);
    assert!(port.reserve_source_exchange().is_ok());
    let receipts = replies(&mut port);
    assert!(
        receipts
            .iter()
            .any(|r| r.revision.get() == 2 && r.state == contract::DspState::Superseded)
    );
    assert_eq!(r.dsp().unwrap().active.as_ref().unwrap().key, *lv.key());
    assert_eq!(
        r.dsp()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .effective_identity(),
        identity(2)
    );
    assert!(r.dsp().unwrap().second.is_none());
    r.retire_source_bindings(true).unwrap();
    let mut reply = port.take_source_exchange_reply().unwrap();
    assert!(matches!(
        reply.kind(),
        SourceReplyKind::Retired {
            cleanup_safe: true,
            ..
        }
    ));
    assert_eq!(
        (&*reply.take_returned(0).unwrap()) as *const SourceExchangePacket,
        second
    );
}

#[test]
fn source_runtime_close_fences_an_inflight_control_push_without_render_wait_or_lost_box() {
    let old = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let view = old.preparation_view();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(64);
    port.desire_intent(source_runtime_stamp(&old.key)).unwrap();
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    let basis = source_runtime_basis(&mut r, &mut port);
    let packet = source_runtime_packet(&port, basis, 1, &[(&view, 0.0, &[])]);
    let pointer = (&*packet) as *const SourceExchangePacket;
    // Hold the actual admission section across native retirement, just before
    // its sole SPSC push. No receipt or acceptance producer is fabricated.
    let quota = port.source_quota.clone();
    let publishing = quota.begin_publication().unwrap();
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.retire_source_bindings(false)),
        Err(Error::Busy)
    );
    assert!(port.take_source_exchange_reply().is_none());
    assert!(port.source_send.push(packet).is_ok());
    drop(publishing);
    r.finish_source_retirement(false).unwrap();
    let mut reply = port.take_source_exchange_reply().unwrap();
    assert!(matches!(
        reply.kind(),
        SourceReplyKind::Retired {
            cleanup_safe: false,
            ..
        }
    ));
    assert_eq!(
        (&*reply.take_returned(1).unwrap()) as *const SourceExchangePacket,
        pointer
    );
    assert!(port.source_quota.begin_publication().is_err());
}

#[test]
fn source_runtime_f32_b_then_c_matches_p_with_one_filter_state_and_two_packet_bound() {
    fn publish32(w: &mut Writer, segment: u64, start: u64) {
        let mut slot = w.returned.pop().unwrap();
        if !matches!(slot.data, Data::F32(_)) {
            slot.data = Data::F32(vec![0.125; 512].into_boxed_slice());
        }
        slot.rep = pcm::Representation::F32;
        slot.meta = Some(pcm::BlockMeta {
            identity: identity(segment),
            layout: w.tuple.layout(),
            rate: 48000,
            frames: 64,
            presentation: pcm::FrameSpan { start, frames: 64 },
            output_span: pcm::FrameSpan { start, frames: 64 },
            source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
            output_phase: pcm::Fraction::ZERO,
            active_channels: 3,
        });
        assert!(w.ready.push(slot).is_ok());
    }
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 35.0,
        gain_db: -3.0,
        q: 8.0,
    }];
    let old = prepared(1, 1, pcm::Precision::F32, -3.0, &bands);
    let view = old.preparation_view();
    let numerical = view.numerical() as *const CompiledDsp;
    let mut oracle = processing::eq::DspState::new(view.numerical());
    let mut expected = [0.0f32; 128];
    oracle
        .process_f32(view.numerical(), &[0.125; 128], &mut expected)
        .unwrap();
    let (mut w, mut r, _, mut port) = rig_precision(pcm::Precision::F32);
    let mut out = Sink::new(2200);
    port.desire_intent(source_runtime_stamp(&old.key)).unwrap();
    send(&mut port, old);
    publish32(&mut w, 1, 0);
    assert_eq!(r.service(&mut out, 64, unity()), Ok(64));
    replies(&mut port);
    let mut at = 64;
    let mut actual = view.numerical().gain_target();
    let mut old_pointer = None;
    for (segment, gain) in [(2, -12.0), (3, -6.0)] {
        assert!(
            w.ends
                .push(End {
                    identity: identity(segment - 1),
                    output_start: if segment == 2 { 0 } else { 64 },
                    output_end: at as u64,
                    source_end: at as u64,
                    terminal: false
                })
                .is_ok()
        );
        let basis = source_runtime_basis(&mut r, &mut port);
        let packet =
            source_runtime_packet_to(&port, basis, segment - 1, segment, &[(&view, gain, &bands)]);
        let pointer = (&*packet) as *const SourceExchangePacket;
        let entry = packet.entry(DescriptorOwner::from_key(view.key())).unwrap();
        let curve = entry.normal_template().reanchor_from(&actual).unwrap();
        actual = entry.target().clone();
        let compiled = source_scalar_parts_to(&view, segment, gain, &bands).3;
        assert!(port.submit_source_exchange(packet).is_ok());
        let start = at;
        for offset in (0..1024).step_by(64) {
            publish32(&mut w, segment, at as u64);
            assert_eq!(
                crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
                Ok(64)
            );
            if offset < 960 {
                oracle
                    .process_gain_ramp_f32(
                        &compiled,
                        &curve,
                        offset as u32,
                        &[0.125; 128],
                        &mut expected,
                    )
                    .unwrap();
            } else {
                oracle
                    .process_f32(&compiled, &[0.125; 128], &mut expected)
                    .unwrap();
            }
            let bytes: Vec<_> = expected
                .into_iter()
                .flat_map(|s| f64::from(s).to_le_bytes())
                .collect();
            assert_eq!(
                &out.bytes[at * 16..],
                bytes,
                "source {segment} offset {offset}"
            );
            if offset == 0 {
                let mut reply = port.take_source_exchange_reply().unwrap();
                assert!(
                    matches!(reply.kind(),SourceReplyKind::Committed{span,..} if span.span==pcm::FrameSpan{start:start as u64,frames:64})
                );
                if let Some(old) = old_pointer {
                    assert!(matches!(port.reserve_source_exchange(), Err(Error::Busy)));
                    let returned = reply.take_returned(0).unwrap();
                    assert_eq!((&*returned) as *const SourceExchangePacket, old);
                    drop(returned);
                } else {
                    assert_eq!(reply.returned_count(), 0);
                }
            }
            let receipts = replies(&mut port);
            if offset == 960 {
                assert!(
                    receipts
                        .iter()
                        .any(|r| r.state == contract::DspState::Applied
                            && r.identity == identity(segment))
                );
            }
            at += 64;
        }
        old_pointer = Some(pointer);
    }
    assert_eq!(view.numerical() as *const CompiledDsp, numerical);
    assert_eq!(r.dsp().unwrap().active.as_ref().unwrap().key, *view.key());
    assert_eq!(port.preparation_owners(), 1);
    assert!(matches!(r.dsp().unwrap().scratch, Scratch::F32 { .. }));
    assert_eq!(r.submissions().content, at as u64);
    assert_eq!(r.submissions().silence, 0);
}

fn topology_pair() -> (Box<Prepared>, Box<Prepared>) {
    let old = prepared(1, 1, pcm::Precision::F64, -3.0, &[]);
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 200.0,
        gain_db: -3.0,
        q: 2.0,
    }];
    let mut next = prepared(1, 2, pcm::Precision::F64, -6.0, &bands);
    next.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
    next.prepare_transition_from(&old).unwrap();
    (old, next)
}

fn source_scalar_parts(
    anchor: &PreparationView,
    gain: f64,
    bands: &[BandSpec],
) -> (DspKey, GainSelection, SuccessorDspReadiness, CompiledDsp) {
    source_scalar_parts_to(anchor, 2, gain, bands)
}
fn source_scalar_parts_to(
    anchor: &PreparationView,
    segment: u64,
    gain: f64,
    bands: &[BandSpec],
) -> (DspKey, GainSelection, SuccessorDspReadiness, CompiledDsp) {
    let mut next = anchor.key().clone();
    let source = key(segment, next.dsp_revision.get(), next.precision);
    next.identity = source.identity;
    next.source = source.source;
    next.metadata_revision = source.metadata_revision;
    next.header_policy = source.header_policy;
    let compiled = compile(&next, gain, bands);
    let selection = GainSelection {
        requested_mode: ReplayGainMode::Disabled,
        availability: GainAvailability::Disabled,
        target: TargetLoudness::default(),
        selected: None,
        preamp_branch: PreampBranch::WithoutGain,
        preamp_db: PreampDb::new(gain).unwrap(),
        requested_db: gain,
        diagnostics: BoundedVec::new(vec![]).unwrap(),
    };
    let ready = SuccessorDspReadiness {
        source: next.source.clone(),
        identity: next.identity,
        metadata_revision: next.metadata_revision,
        header_policy: next.header_policy,
        running: BoundedVec::new(vec![anchor.key().clone()]).unwrap(),
        latest_desired_revision: next.dsp_revision,
        target: selection.target,
        eq_channels: compiled.eq_channels(),
        compatibility_revision: std::num::NonZeroU64::new(1).unwrap(),
    };
    (next, selection, ready, compiled)
}

#[test]
fn source_scalar_extraction_retains_no_numerical_view_descriptor_or_bank_permit() {
    let old = prepared(1, 1, pcm::Precision::F64, -3.0, &[]);
    let view = old.preparation_view();
    let (_, _r, _, mut port) = rig();
    send(&mut port, old);
    let before = Arc::strong_count(&view);
    let pointer = view.numerical() as *const CompiledDsp;
    let (key, selection, ready, b) = source_scalar_parts(&view, -6.0, &[]);
    let expected = b.gain_target();
    let entry = SourceProfileEntry::prepare(&view, key, selection, ready, &b).unwrap();
    drop(b); // B compile scratch is gone before any future packet publication.
    assert_eq!(entry.target(), &expected);
    assert_eq!(entry.normal_template().target_at(0).unwrap(), expected);
    assert_eq!(entry.anchor_key(), view.key());
    assert_eq!(entry.next_source_key().identity, identity(2));
    assert_eq!(entry.conversion_basis().source, 2);
    assert_eq!(entry.gain_selection().requested_db, -6.0);
    assert_eq!(Arc::strong_count(&view), before);
    assert_eq!(view.numerical() as *const CompiledDsp, pointer);
    assert_eq!(port.preparation_owners(), 1);
    assert_eq!(port.latest.load(Ordering::Acquire), 1);
}

#[test]
fn source_scalar_pairs_use_b_guard_facts_and_refuse_a_or_mismatched_b_scratch() {
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 200.0,
        gain_db: -3.0,
        q: 2.0,
    }];
    let a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let b = prepared(1, 2, pcm::Precision::F64, 0.0, &bands);
    let av = a.preparation_view();
    let bv = b.preparation_view();
    let (ka, sa, ra, ba) = source_scalar_parts(&av, -3.0, &[]);
    let (kb, sb, rb, bb) = source_scalar_parts(&bv, -6.0, &bands);
    let ea = SourceProfileEntry::prepare(&av, ka, sa, ra, &ba).unwrap();
    let eb = SourceProfileEntry::prepare(&bv, kb, sb, rb, &bb).unwrap();
    let expected = transition_guard_targets(&ba, &bb).unwrap();
    let pair = SourcePairEntry::prepare(&ea, &ba, &eb, &bb).unwrap();
    assert_eq!(pair.guard_target(0).unwrap(), &expected.old);
    assert_eq!(pair.guard_target(1).unwrap(), &expected.new);
    assert_eq!(
        pair.guard_down(0).unwrap().target_at(960).unwrap(),
        expected.old
    );
    assert_eq!(
        pair.restore(1).unwrap().target_at(960).unwrap(),
        bb.gain_target()
    );
    assert_eq!(pair.anchor_key(0).unwrap(), av.key());
    assert!(pair.guard_target(2).is_none());
    assert!(matches!(
        SourcePairEntry::prepare(&ea, av.numerical(), &eb, &bb),
        Err(Error::HandoffNotReady)
    ));
    let (mut k, s, mut r, wrong) = source_scalar_parts(&bv, -6.0, &bands);
    k.metadata_revision = std::num::NonZeroU64::new(99);
    r.metadata_revision = k.metadata_revision;
    let eb_wrong = SourceProfileEntry::prepare(&bv, k, s, r, &wrong).unwrap();
    assert!(matches!(
        SourcePairEntry::prepare(&ea, &ba, &eb_wrong, &wrong),
        Err(Error::HandoffNotReady)
    ));
    drop(ba);
    drop(bb);
    assert_eq!(
        pair.restore(0).unwrap().target_at(960).unwrap(),
        *ea.target()
    );
}

#[test]
fn source_scalar_refuses_wrong_owner_metadata_selection_and_physical_representation() {
    let a = prepared(1, 1, pcm::Precision::F32, 0.0, &[]);
    let view = a.preparation_view();
    let (mut k, s, r, b) = source_scalar_parts(&view, -6.0, &[]);
    k.profile_revision = ProfileRevision::new(2).unwrap();
    assert!(matches!(
        SourceProfileEntry::prepare(&view, k, s, r, &b),
        Err(Error::HandoffNotReady)
    ));
    let (k, s, mut r, b) = source_scalar_parts(&view, -6.0, &[]);
    r.metadata_revision = std::num::NonZeroU64::new(99);
    assert!(matches!(
        SourceProfileEntry::prepare(&view, k, s, r, &b),
        Err(Error::HandoffNotReady)
    ));
    let (k, mut s, r, b) = source_scalar_parts(&view, -6.0, &[]);
    s.requested_db = -3.0;
    assert!(matches!(
        SourceProfileEntry::prepare(&view, k, s, r, &b),
        Err(Error::HandoffNotReady)
    ));
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 200.0,
        gain_db: -3.0,
        q: 2.0,
    }];
    let (k, s, r, incompatible) = source_scalar_parts(&view, -6.0, &bands);
    assert!(matches!(
        SourceProfileEntry::prepare(&view, k, s, r, &incompatible),
        Err(Error::HandoffNotReady)
    ));
}

#[test]
fn legacy_output_recheck_records_changed_topology_scalar_and_mute_before_first_command() {
    fn run(muted: bool, planned: bool) -> Vec<u8> {
        let (old, next) = topology_pair();
        let (mut w, mut r, _, mut port) = rig();
        let mut out = Sink::new(128);
        send(&mut port, old);
        publish(&mut w, 1, 0, &[0.125; 32]);
        assert_eq!(
            r.service(&mut out, 16, pcm::Gain::new(0.25, false).unwrap()),
            Ok(16)
        );
        replies(&mut port);
        send(&mut port, next);
        publish(&mut w, 1, 16, &[0.125; 32]);
        assert_eq!(
            crate::playback::pcm::assert_no_heap(|| r.service(
                &mut out,
                16,
                pcm::Gain::new(0.5, muted).unwrap()
            )),
            Ok(16)
        );
        let facade = r.dsp().unwrap();
        assert_eq!(facade.topology_progress().1.phase, TopologyPhase::Guard);
        assert_eq!(
            facade.output.unplanned_actual,
            Some(if muted { 0.0 } else { 0.5 })
        );
        if planned {
            port.submit_output(output_command(1, pcm::Precision::F64, 0.0, 1.0))
                .unwrap();
        }
        publish(&mut w, 1, 32, &[0.125; 34]);
        assert_eq!(
            crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 17, unity())),
            Ok(17)
        );
        assert_eq!(r.submissions().content, 49);
        assert_eq!(r.submissions().silence, 0);
        out.bytes[32 * 16..].to_vec()
    }
    for muted in [false, true] {
        let bare = run(muted, false);
        let actual = run(muted, true);
        let mut expected: Vec<_> = bare
            .chunks_exact(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let plan = output_command(1, pcm::Precision::F64, 0.0, 1.0)
            .plan
            .reanchor_from(if muted { 0.0 } else { 0.5 })
            .unwrap();
        apply_output_gain_ramp_f64(&plan, 0, 2, &mut expected).unwrap();
        let expected: Vec<_> = expected.into_iter().flat_map(f64::to_le_bytes).collect();
        assert_eq!(actual, expected);
    }
}

#[test]
fn legacy_output_recheck_f32_first_command_uses_actual_native_zero_after_legacy_underflow() {
    let old = prepared(1, 1, pcm::Precision::F32, -3.0, &[]);
    let mut next = prepared(
        1,
        2,
        pcm::Precision::F32,
        -6.0,
        &[BandSpec {
            id: 1,
            frequency_hz: 200.0,
            gain_db: -3.0,
            q: 2.0,
        }],
    );
    next.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
    next.prepare_transition_from(&old).unwrap();
    let (mut w, mut r, _, mut port) = rig_precision(pcm::Precision::F32);
    fn publish32(w: &mut Writer, r: &mut Renderer, start: u64) {
        publish(w, 1, start, &[0.125; 32]);
        let mut slot = r.ready.pop().unwrap();
        slot.data = Data::F32(vec![0.125; 512].into_boxed_slice());
        slot.rep = pcm::Representation::F32;
        w.ready.push(slot).unwrap_or_else(|_| panic!());
    }
    let mut out = Sink::new(128);
    send(&mut port, old);
    publish32(&mut w, &mut r, 0);
    assert_eq!(
        r.service(&mut out, 16, pcm::Gain::new(0.25, false).unwrap()),
        Ok(16)
    );
    replies(&mut port);
    send(&mut port, next);
    publish32(&mut w, &mut r, 16);
    // The existing f32 final pack rounds this legacy scalar to actual zero.
    assert_eq!(
        r.service(
            &mut out,
            16,
            pcm::Gain::new(f64::MIN_POSITIVE, false).unwrap()
        ),
        Ok(16)
    );
    assert!(out.bytes[16 * 16..].iter().all(|b| *b == 0));
    port.submit_output(output_command(1, pcm::Precision::F32, 0.0, 1.0))
        .unwrap();
    publish32(&mut w, &mut r, 32);
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 16, unity())),
        Ok(16)
    );
    assert_eq!(r.submissions().content, 48);
    assert_eq!(r.dsp().unwrap().output_progress().accepted_frames, 16);
    assert!(port.take_output_reply().is_none());
}

#[test]
fn output_topology_final_ramp_matches_p_after_mix_and_keeps_native_frame_counts() {
    fn run(with_output: bool) -> Vec<u8> {
        let (old, next) = topology_pair();
        let (mut w, mut r, _, mut port) = rig();
        let mut out = Sink::new(3200);
        send(&mut port, old);
        feed(&mut w, &mut r, &mut out, 0, 16);
        replies(&mut port);
        send(&mut port, next);
        if with_output {
            port.submit_output(output_command(1, pcm::Precision::F64, 0.0, 0.5))
                .unwrap();
        }
        for at in (16..3056).step_by(64) {
            let n = 64.min(3056 - at);
            feed(&mut w, &mut r, &mut out, at, n);
            replies(&mut port);
            port.take_output_reply();
        }
        assert_eq!(
            r.dsp().unwrap().topology_progress().1.phase,
            TopologyPhase::Idle
        );
        assert_eq!(r.submissions().content, 3056);
        assert_eq!(r.submissions().silence, 0);
        out.bytes
    }
    let bare = run(false);
    let actual = run(true);
    let mut expected: Vec<_> = bare
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    // Late enable begins from the preceding actual unity output, not template zero.
    let plan = output_command(1, pcm::Precision::F64, 0.0, 0.5)
        .plan
        .reanchor_from(1.0)
        .unwrap();
    for at in (0..960).step_by(64) {
        apply_output_gain_ramp_f64(
            &plan,
            at as u32,
            2,
            &mut expected[(16 + at) * 2..(16 + at + 64) * 2],
        )
        .unwrap();
    }
    let held = plan.reanchor_from(0.5).unwrap();
    for at in (976..3056).step_by(64) {
        let n = 64.min(3056 - at);
        apply_output_gain_ramp_f64(&held, 0, 2, &mut expected[at * 2..(at + n) * 2]).unwrap();
    }
    let expected: Vec<_> = expected.into_iter().flat_map(f64::to_le_bytes).collect();
    assert_eq!(actual, expected);
}
struct Sink {
    bytes: Vec<u8>,
    writes: usize,
    fail: bool,
}
impl Sink {
    fn new(frames: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(frames * 16),
            writes: 0,
            fail: false,
        }
    }
}
impl Device for Sink {
    fn clock(&mut self) -> Result<(u64, u64)> {
        Ok(((self.bytes.len() / 16) as u64, 48000))
    }
    fn write(&mut self, _: usize, bytes: &[u8]) -> Result<()> {
        self.writes += 1;
        if self.fail {
            return Err(Error::WriteFailed);
        }
        assert!(self.bytes.len() + bytes.len() <= self.bytes.capacity());
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        Ok(())
    }
}
fn feed(w: &mut Writer, r: &mut Renderer, out: &mut Sink, start: usize, frames: usize) {
    publish(w, 1, start as u64, &[0.125; 512][..frames * 2]);
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(out, frames, unity())),
        Ok(frames)
    );
}

#[test]
fn two_bank_replay_guard_fade_restore_uses_real_frames_and_native_only_applied() {
    let (old, next) = topology_pair();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(7000);
    send(&mut port, old);
    for at in (0..1536).step_by(256) {
        feed(&mut w, &mut r, &mut out, at, 256);
        replies(&mut port);
    }
    assert_eq!(r.dsp().unwrap().history_frames, 1536);
    send(&mut port, next);
    let mut at = 1536;
    let mut applied = None;
    while at < 6500 {
        let n = 64.min(6500 - at);
        feed(&mut w, &mut r, &mut out, at, n);
        at += n;
        for receipt in replies(&mut port) {
            if receipt.state == contract::DspState::Applied {
                applied = Some(receipt);
            }
        }
        if applied.is_some() {
            break;
        }
    }
    let receipt = applied.expect("real new-only frame after restore");
    let facade = r.dsp().unwrap();
    let (staged, accepted) = facade.topology_progress();
    assert_eq!(staged.phase, TopologyPhase::Done);
    assert_eq!(staged, accepted);
    assert!(staged.replayed_frames >= 1536);
    assert!(staged.replayed_frames <= 3072);
    assert_eq!(
        (
            staged.guard_frames,
            staged.fade_frames,
            staged.restore_frames
        ),
        (960, 960, 960)
    );
    assert_eq!(facade.active.as_ref().unwrap().key.dsp_revision.get(), 2);
    assert!(facade.second.is_none());
    assert_eq!(r.submissions().content, at as u64);
    assert_eq!(r.submissions().silence, 0);
    assert_eq!(out.bytes.len(), at * 16);
    assert!(receipt.span.unwrap().span.start >= 1536 + 2880);
    assert!(
        out.bytes
            .chunks_exact(8)
            .all(|b| f64::from_le_bytes(b.try_into().unwrap()).is_finite())
    );
}

#[test]
fn native_failure_during_topology_commits_no_private_progress_and_never_retries() {
    let (old, next) = topology_pair();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(2048);
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 256);
    replies(&mut port);
    send(&mut port, next);
    publish(&mut w, 1, 256, &[0.125; 128]);
    out.fail = true;
    assert_eq!(r.service(&mut out, 64, unity()), Err(Error::WriteFailed));
    let (staged, accepted) = r.dsp().unwrap().topology_progress();
    assert!(staged.replayed_frames > 0);
    assert_eq!(accepted.replayed_frames, 0);
    assert_eq!(accepted.phase, TopologyPhase::Idle);
    assert_eq!(r.submissions().content, 256);
    assert!(
        !replies(&mut port)
            .iter()
            .any(|v| v.state == contract::DspState::Applied)
    );
    assert_eq!(r.service(&mut out, 64, unity()), Err(Error::WriteFailed));
    assert_eq!(out.writes, 2);
}

#[test]
fn inaudible_replay_supersession_retires_old_candidate_before_latest_work() {
    let (old, next) = topology_pair();
    let old_view = old.preparation_view();
    let mut latest = prepared(
        1,
        3,
        pcm::Precision::F64,
        -9.0,
        &[BandSpec {
            id: 2,
            frequency_hz: 1000.0,
            gain_db: -2.0,
            q: 1.0,
        }],
    );
    latest.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
    latest.prepare_transition_from_view(&old_view).unwrap();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(2048);
    send(&mut port, old);
    for at in (0..1536).step_by(256) {
        feed(&mut w, &mut r, &mut out, at, 256);
        replies(&mut port);
    }
    send(&mut port, next);
    feed(&mut w, &mut r, &mut out, 1536, 16);
    assert_eq!(
        r.dsp().unwrap().topology_progress().0.phase,
        TopologyPhase::Priming
    );
    assert_eq!(r.dsp().unwrap().topology_progress().0.replayed_frames, 32);
    send(&mut port, latest);
    feed(&mut w, &mut r, &mut out, 1552, 16);
    let report = replies(&mut port);
    assert_eq!(report.len(), 1);
    assert_eq!(report[0].revision.get(), 2);
    assert_eq!(report[0].state, contract::DspState::Superseded);
    let progress = r.dsp().unwrap().topology_progress().0;
    assert_eq!(progress.revision.unwrap().get(), 3);
    assert_eq!(progress.replayed_frames, 32);
    assert_eq!(
        r.dsp()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .key
            .dsp_revision
            .get(),
        1
    );
    assert_eq!(port.preparation_owners(), 2);
    drop(old_view);
}

#[test]
fn preparation_view_has_no_state_and_holds_actual_three_descriptor_permit() {
    let a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let view = a.preparation_view();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(256);
    send(&mut port, a);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, prepared(1, 2, pcm::Precision::F64, 0.0, &[]));
    feed(&mut w, &mut r, &mut out, 16, 16);
    replies(&mut port);
    assert_eq!(
        port.preparation_owners(),
        2,
        "retired A view still holds quota"
    );
    send(&mut port, prepared(1, 3, pcm::Precision::F64, 0.0, &[]));
    let unsent = prepared(1, 4, pcm::Precision::F64, 0.0, &[]);
    assert!(port.submit(unsent).is_err());
    assert_eq!(view.key().dsp_revision.get(), 1);
    drop(view);
    assert_eq!(port.preparation_owners(), 2);
}

#[test]
fn two_possible_predecessor_plans_choose_actual_running_view_without_state_sharing() {
    let a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let b = prepared(1, 2, pcm::Precision::F64, 0.0, &[]);
    let a_view = a.preparation_view();
    let b_view = b.preparation_view();
    let mut c = prepared(1, 3, pcm::Precision::F64, -6.0, &[]);
    c.readiness.running = BoundedVec::new(vec![a.key.clone(), b.key.clone()]).unwrap();
    c.prepare_transition_from_view(&a_view).unwrap();
    c.prepare_transition_from_view(&b_view).unwrap();
    assert_eq!(c.prepare_transition_from_view(&a_view), Err(Error::Stale));
    let d = prepared(1, 4, pcm::Precision::F64, 0.0, &[]);
    assert_eq!(
        c.prepare_transition_from_view(&d.preparation_view()),
        Err(Error::Capacity)
    );
    drop(a);
    drop(a_view);
    drop(d);
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(256);
    send(&mut port, b);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, c);
    feed(&mut w, &mut r, &mut out, 16, 16);
    assert!(r.dsp().unwrap().active.as_ref().unwrap().selected_alternate);
    assert_eq!(
        r.dsp()
            .unwrap()
            .transition_progress()
            .unwrap()
            .revision
            .get(),
        3
    );
    assert_eq!(
        r.dsp()
            .unwrap()
            .transition_progress()
            .unwrap()
            .accepted_frames,
        16
    );
    drop(b_view);
}

#[test]
fn guard_fade_restoration_matches_native_p_sequence_and_split_output_exactly() {
    fn run(chunk: usize) -> (Vec<u8>, u64) {
        let (old, next) = topology_pair();
        let (mut w, mut r, _, mut port) = rig();
        let mut out = Sink::new(4000);
        send(&mut port, old);
        feed(&mut w, &mut r, &mut out, 0, 16);
        replies(&mut port);
        send(&mut port, next);
        let mut at = 16;
        while at < 16 + 2880 + 16 {
            let n = chunk.min(16 + 2880 + 16 - at);
            feed(&mut w, &mut r, &mut out, at, n);
            replies(&mut port);
            at += n;
        }
        (out.bytes, r.submissions().content)
    }
    let a = run(256);
    let b = run(17);
    // Both histories fit and catch up before the first current frame, so the
    // guard/fade boundary is exactly frame16 under either physical service split.
    assert_eq!(a, b);
    let (old, next) = topology_pair();
    let transition::Shape::TwoBank {
        guard_down,
        old_guard,
        new_guard,
        mix,
        restore,
        ..
    } = &next.transition.as_ref().unwrap().shape
    else {
        panic!()
    };
    let mut old_state = processing::eq::DspState::new(&old.compiled);
    let mut new_state = processing::eq::DspState::new(&next.compiled);
    let mut expected = Vec::with_capacity(2896 * 2);
    let mut old_out = [0.0; 512];
    let mut new_out = [0.0; 512];
    let mut out = [0.0; 512];
    old_state
        .process_f64(&old.compiled, &[0.125; 32], &mut old_out[..32])
        .unwrap();
    expected.extend_from_slice(&old_out[..32]);
    new_state
        .process_gain_target_f64(&next.compiled, new_guard, &[0.125; 32], &mut new_out[..32])
        .unwrap();
    for phase in 0..3 {
        for at in (0..960).step_by(256) {
            let n = (960 - at).min(256);
            let raw = &[0.125; 512][..n * 2];
            match phase {
                0 => {
                    new_state
                        .process_gain_target_f64(
                            &next.compiled,
                            new_guard,
                            raw,
                            &mut new_out[..n * 2],
                        )
                        .unwrap();
                    old_state
                        .process_gain_ramp_f64(
                            &old.compiled,
                            guard_down,
                            at as u32,
                            raw,
                            &mut out[..n * 2],
                        )
                        .unwrap();
                }
                1 => {
                    new_state
                        .process_gain_target_f64(
                            &next.compiled,
                            new_guard,
                            raw,
                            &mut new_out[..n * 2],
                        )
                        .unwrap();
                    old_state
                        .process_gain_target_f64(
                            &old.compiled,
                            old_guard,
                            raw,
                            &mut old_out[..n * 2],
                        )
                        .unwrap();
                    processing::eq::mix_f64(
                        mix,
                        at as u32,
                        2,
                        &old_out[..n * 2],
                        &new_out[..n * 2],
                        &mut out[..n * 2],
                    )
                    .unwrap();
                }
                _ => {
                    new_state
                        .process_gain_ramp_f64(
                            &next.compiled,
                            restore,
                            at as u32,
                            raw,
                            &mut out[..n * 2],
                        )
                        .unwrap();
                }
            }
            expected.extend_from_slice(&out[..n * 2]);
        }
    }
    new_state
        .process_f64(&next.compiled, &[0.125; 32], &mut out[..32])
        .unwrap();
    expected.extend_from_slice(&out[..32]);
    let actual: Vec<_> =
        a.0.chunks_exact(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
            .collect();
    assert_eq!(actual, expected);
}

#[test]
fn unsafe_inaudible_replay_rejects_candidate_and_keeps_last_good_output() {
    let old = prepared(1, 1, pcm::Precision::F64, -3.0, &[]);
    let mut next = prepared(
        1,
        2,
        pcm::Precision::F64,
        200.0,
        &[BandSpec {
            id: 1,
            frequency_hz: 1000.0,
            gain_db: -3.0,
            q: 1.0,
        }],
    );
    next.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
    next.prepare_transition_from(&old).unwrap();
    let mut oracle = processing::eq::DspState::new(&old.compiled);
    let mut expected = [0.0; 64];
    oracle
        .process_f64(&old.compiled, &[0.125; 64], &mut expected)
        .unwrap();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(256);
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    feed(&mut w, &mut r, &mut out, 16, 16);
    let receipt = replies(&mut port);
    assert_eq!(receipt.len(), 1);
    assert_eq!(receipt[0].state, contract::DspState::Rejected);
    assert_eq!(receipt[0].reason, Some(contract::DspReason::NumericalFault));
    assert_eq!(
        r.dsp()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .key
            .dsp_revision
            .get(),
        1
    );
    assert!(r.dsp().unwrap().second.is_none());
    let actual: Vec<_> = out
        .bytes
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn audible_fade_finishes_before_latest_pending_uses_exact_destination_view() {
    let (old, next) = topology_pair();
    let old_view = old.preparation_view();
    let next_view = next.preparation_view();
    let mut latest = prepared(
        1,
        3,
        pcm::Precision::F64,
        -9.0,
        &[BandSpec {
            id: 1,
            frequency_hz: 200.0,
            gain_db: -3.0,
            q: 2.0,
        }],
    );
    latest.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
    latest.prepare_transition_from_view(&old_view).unwrap();
    latest.prepare_transition_from_view(&next_view).unwrap();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(4000);
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    let mut at = 16;
    for _ in 0..4 {
        feed(&mut w, &mut r, &mut out, at, 240);
        at += 240;
        replies(&mut port);
    }
    assert_eq!(
        r.dsp().unwrap().topology_progress().0.phase,
        TopologyPhase::Fade
    );
    feed(&mut w, &mut r, &mut out, at, 16);
    at += 16;
    send(&mut port, latest);
    while r.dsp().unwrap().topology_progress().0.phase != TopologyPhase::Done {
        feed(&mut w, &mut r, &mut out, at, 16);
        at += 16;
        assert!(!replies(&mut port).iter().any(|r| r.revision.get() == 3));
    }
    feed(&mut w, &mut r, &mut out, at, 16);
    at += 16;
    let applied = replies(&mut port);
    assert!(
        applied
            .iter()
            .any(|r| r.revision.get() == 2 && r.state == contract::DspState::Applied)
    );
    drop(old_view);
    feed(&mut w, &mut r, &mut out, at, 16);
    let current = r.dsp().unwrap().active.as_ref().unwrap();
    assert_eq!(current.key.dsp_revision.get(), 3);
    assert!(current.selected_alternate);
    assert_eq!(
        r.dsp()
            .unwrap()
            .transition_progress()
            .unwrap()
            .accepted_frames,
        16
    );
    drop(next_view);
}

#[test]
fn partial_guard_reanchors_old_recovery_but_missing_b_snapshot_halts() {
    for missing_guard in [true, false] {
        let (old, next) = topology_pair();
        let (mut w, mut r, _, mut port) = rig();
        let mut out = Sink::new(256);
        send(&mut port, old);
        feed(&mut w, &mut r, &mut out, 0, 16);
        replies(&mut port);
        send(&mut port, next);
        feed(&mut w, &mut r, &mut out, 16, 16);
        assert_eq!(
            r.dsp().unwrap().topology_progress().0.phase,
            TopologyPhase::Guard
        );
        if missing_guard {
            port.desire(DspRevision::new(3).unwrap()).unwrap();
        }
        publish(
            &mut w,
            if missing_guard { 1 } else { 2 },
            if missing_guard { 32 } else { 0 },
            &[0.125; 32],
        );
        assert_eq!(
            r.service(&mut out, 16, unity()),
            if missing_guard {
                Ok(16)
            } else {
                Err(Error::HandoffNotReady)
            }
        );
        assert_eq!(out.writes, if missing_guard { 3 } else { 2 });
        assert_eq!(r.submissions().content, if missing_guard { 48 } else { 32 });
        let report = replies(&mut port);
        assert!(
            !report
                .iter()
                .any(|r| r.state == contract::DspState::Applied)
        );
        if missing_guard {
            assert_eq!(report[0].state, contract::DspState::Superseded);
            assert!(r.dsp().unwrap().second.is_none());
            assert_eq!(r.dsp().unwrap().topology.recovery_offset, 16);
        }
    }
}

fn suppress_compiled(key: &DspKey, gain: f64, bands: &[BandSpec]) -> CompiledDsp {
    let matrix = MatrixBasis::from_matrix(
        &pcm::Matrix::<f64>::new(key.layout, key.layout, pcm::IncludeLfe::Off).unwrap(),
        48000,
        48000,
    )
    .unwrap();
    DspCompiler::new(DspCompiler::CACHE_BYTES)
        .unwrap()
        .compile(
            CompileRequest {
                profile: ProfileDspSpec {
                    enabled: true,
                    bands,
                    suppress_boosts: true,
                },
                gain: GainInput {
                    requested_db: gain,
                    peak: PeakInput::Unknown,
                },
                rate: 48000,
                precision: pcm::Precision::F64,
                matrix,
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
        .unwrap()
}

#[test]
fn partially_attenuated_guard_supersession_uses_actual_p_gain_and_preserves_iir() {
    let old_base = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let old = Prepared::new(
        old_base.key.clone(),
        suppress_compiled(&old_base.key, 0.0, &[]),
        old_base.readiness.clone(),
    )
    .unwrap();
    let mut next_base = prepared(1, 2, pcm::Precision::F64, -6.0, &[]);
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 1000.0,
        gain_db: 6.0,
        q: 1.0,
    }];
    next_base.readiness.running =
        BoundedVec::new(vec![old.key.clone(), next_base.key.clone()]).unwrap();
    let mut next = Prepared::new(
        next_base.key.clone(),
        suppress_compiled(&next_base.key, -6.0, &bands),
        next_base.readiness.clone(),
    )
    .unwrap();
    next.prepare_transition_from(&old).unwrap();
    let transition::Shape::TwoBank {
        guard_down,
        old_restore,
        ..
    } = &next.transition.as_ref().unwrap().shape
    else {
        panic!()
    };
    let mut oracle = processing::eq::DspState::new(&old.compiled);
    let mut expected = [0.0; 32];
    oracle
        .process_f64(&old.compiled, &[0.125; 32], &mut expected)
        .unwrap();
    oracle
        .process_gain_ramp_f64(&old.compiled, guard_down, 0, &[0.125; 32], &mut expected)
        .unwrap();
    assert!(expected[30] < 0.125, "nontrivial guard attenuation");
    let actual = guard_down.target_at(16).unwrap();
    let recovery = old_restore.reanchor_from(&actual).unwrap();
    oracle
        .process_gain_ramp_f64(&old.compiled, &recovery, 0, &[0.125; 32], &mut expected)
        .unwrap();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(256);
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    feed(&mut w, &mut r, &mut out, 16, 16);
    port.desire(DspRevision::new(3).unwrap()).unwrap();
    feed(&mut w, &mut r, &mut out, 32, 16);
    let actual: Vec<_> = out.bytes[32 * 16..]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(actual, expected);
    let report = replies(&mut port);
    assert_eq!(report.len(), 1);
    assert_eq!(report[0].state, contract::DspState::Superseded);
    assert_eq!(
        r.dsp()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .key
            .dsp_revision
            .get(),
        1
    );
}

fn wave(at: usize, out: &mut [f64]) {
    for (frame, row) in out.chunks_exact_mut(2).enumerate() {
        let value = (((at + frame) * 13 % 31) as i32 - 15) as f64 / 128.0;
        row[0] = value;
        row[1] = -value * 0.5;
    }
}

#[test]
fn wrapped_pre_profile_history_replays_chronologically_without_old_gain_baking() {
    let (old, next) = topology_pair();
    let view = next.preparation_view();
    let mut oracle = processing::eq::DspState::new(&view.compiled);
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(8000);
    let mut values = [0.0; 512];
    send(&mut port, old);
    for at in (0..2304).step_by(256) {
        wave(at, &mut values);
        publish(&mut w, 1, at as u64, &values);
        assert_eq!(r.service(&mut out, 256, unity()), Ok(256));
        replies(&mut port);
    }
    assert_eq!(r.dsp().unwrap().history_total, 2304);
    assert_eq!(r.dsp().unwrap().history_frames, 1536);
    send(&mut port, next);
    let mut at = 2304;
    let mut applied = None;
    while applied.is_none() && at < 7800 {
        wave(at, &mut values[..128]);
        publish(&mut w, 1, at as u64, &values[..128]);
        assert_eq!(
            crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
            Ok(64)
        );
        at += 64;
        for receipt in replies(&mut port) {
            if receipt.state == contract::DspState::Applied {
                applied = Some(receipt);
            }
        }
    }
    let span = applied
        .expect("real post-restoration frames")
        .span
        .unwrap()
        .span;
    let mut discarded = [0.0; 512];
    let target = view.compiled.gain_target();
    let mut frame = 768; //2304-min(32ms,4096), the actual oldest retained raw frame.
    while frame < span.start as usize {
        let n = 256.min(span.start as usize - frame);
        wave(frame, &mut values[..n * 2]);
        oracle
            .process_gain_target_f64(
                &view.compiled,
                &target,
                &values[..n * 2],
                &mut discarded[..n * 2],
            )
            .unwrap();
        frame += n;
    }
    let n = span.frames as usize;
    wave(frame, &mut values[..n * 2]);
    oracle
        .process_f64(&view.compiled, &values[..n * 2], &mut discarded[..n * 2])
        .unwrap();
    let actual: Vec<_> = out.bytes[frame * 16..(frame + n) * 16]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(actual, &discarded[..n * 2]);
    assert_eq!(r.submissions().content, at as u64);
    assert_eq!(out.bytes.len(), at * 16);
}

#[test]
fn f32_topology_runs_all_phases_without_widening_its_bank_or_raw_scratch() {
    let old = prepared(1, 1, pcm::Precision::F32, -3.0, &[]);
    let mut next = prepared(
        1,
        2,
        pcm::Precision::F32,
        -6.0,
        &[BandSpec {
            id: 1,
            frequency_hz: 200.0,
            gain_db: -3.0,
            q: 2.0,
        }],
    );
    next.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
    next.prepare_transition_from(&old).unwrap();
    let (mut w, mut r, _, mut port) = rig_precision(pcm::Precision::F32);
    let mut out = Sink::new(4000);
    fn publish32(w: &mut Writer, start: usize, frames: usize) {
        let mut slot = w.returned.pop().unwrap();
        if !matches!(slot.data, Data::F32(_)) {
            slot.data = Data::F32(vec![0.125; 512].into_boxed_slice());
        }
        slot.rep = pcm::Representation::F32;
        let Data::F32(values) = &mut slot.data else {
            panic!()
        };
        values.fill(0.125);
        slot.meta = Some(pcm::BlockMeta {
            identity: identity(1),
            layout: w.tuple.layout(),
            rate: 48000,
            frames,
            presentation: pcm::FrameSpan {
                start: start as u64,
                frames: frames as u64,
            },
            output_span: pcm::FrameSpan {
                start: start as u64,
                frames: frames as u64,
            },
            source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
            output_phase: pcm::Fraction::ZERO,
            active_channels: 3,
        });
        w.ready.push(slot).unwrap_or_else(|_| panic!());
    }
    send(&mut port, old);
    publish32(&mut w, 0, 16);
    assert_eq!(r.service(&mut out, 16, unity()), Ok(16));
    replies(&mut port);
    send(&mut port, next);
    let mut at = 16;
    let mut applied = false;
    while at < 3000 && !applied {
        publish32(&mut w, at, 64);
        assert_eq!(
            crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
            Ok(64)
        );
        at += 64;
        applied = replies(&mut port)
            .iter()
            .any(|r| r.state == contract::DspState::Applied);
    }
    assert!(applied);
    let facade = r.dsp().unwrap();
    assert!(matches!(facade.scratch, Scratch::F32 { .. }));
    assert_eq!(
        facade.active.as_ref().unwrap().compiled.precision(),
        pcm::Precision::F32
    );
    assert_eq!(facade.topology_progress().0.phase, TopologyPhase::Done);
    assert_eq!(r.submissions().content, at as u64);
    assert!(
        out.bytes
            .chunks_exact(8)
            .all(|b| f64::from_le_bytes(b.try_into().unwrap()).is_finite())
    );
}

#[test]
fn native_failure_on_last_fade_window_preserves_earlier_accepted_progress() {
    let (old, next) = topology_pair();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(3000);
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    let mut at = 16;
    for _ in 0..4 {
        feed(&mut w, &mut r, &mut out, at, 240);
        at += 240;
        replies(&mut port);
    }
    let mut fade = 0;
    while fade < 944 {
        let n = 240.min(944 - fade);
        feed(&mut w, &mut r, &mut out, at, n);
        at += n;
        fade += n;
        replies(&mut port);
    }
    assert_eq!(r.dsp().unwrap().topology_progress().1.fade_frames, 944);
    publish(&mut w, 1, at as u64, &[0.125; 32]);
    out.fail = true;
    let writes = out.writes;
    assert_eq!(r.service(&mut out, 16, unity()), Err(Error::WriteFailed));
    let (staged, accepted) = r.dsp().unwrap().topology_progress();
    assert_eq!(staged.fade_frames, 960);
    assert_eq!(staged.phase, TopologyPhase::Restore);
    assert_eq!(accepted.fade_frames, 944);
    assert_eq!(accepted.phase, TopologyPhase::Fade);
    assert_eq!(r.submissions().content, at as u64);
    assert!(
        !replies(&mut port)
            .iter()
            .any(|r| r.state == contract::DspState::Applied)
    );
    assert_eq!(r.service(&mut out, 16, unity()), Err(Error::WriteFailed));
    assert_eq!(out.writes, writes + 1);
}

#[test]
fn latest_gain_after_partial_guard_starts_from_actual_placement_without_recovery_jump() {
    let base = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let old = Prepared::new(
        base.key.clone(),
        suppress_compiled(&base.key, 0.0, &[]),
        base.readiness.clone(),
    )
    .unwrap();
    let old_view = old.preparation_view();
    let mut next_base = prepared(1, 2, pcm::Precision::F64, -6.0, &[]);
    next_base.readiness.running =
        BoundedVec::new(vec![old.key.clone(), next_base.key.clone()]).unwrap();
    let mut next = Prepared::new(
        next_base.key.clone(),
        suppress_compiled(
            &next_base.key,
            -6.0,
            &[BandSpec {
                id: 1,
                frequency_hz: 1000.0,
                gain_db: 6.0,
                q: 1.0,
            }],
        ),
        next_base.readiness.clone(),
    )
    .unwrap();
    next.prepare_transition_from_view(&old_view).unwrap();
    let mut latest = prepared(1, 3, pcm::Precision::F64, -3.0, &[]);
    latest.readiness.running = BoundedVec::new(vec![old.key.clone(), next.key.clone()]).unwrap();
    latest.prepare_transition_from_view(&old_view).unwrap();
    let transition::Shape::TwoBank { guard_down, .. } = &next.transition.as_ref().unwrap().shape
    else {
        panic!()
    };
    let transition::Shape::Gain(template) = &latest.transition.as_ref().unwrap().shape else {
        panic!()
    };
    let actual = guard_down.target_at(16).unwrap();
    let ramp = template.reanchor_from(&actual).unwrap();
    let mut oracle = processing::eq::DspState::new(&old.compiled);
    let mut expected = [0.0; 32];
    oracle
        .process_f64(&old.compiled, &[0.125; 32], &mut expected)
        .unwrap();
    oracle
        .process_gain_ramp_f64(&old.compiled, guard_down, 0, &[0.125; 32], &mut expected)
        .unwrap();
    oracle
        .process_gain_ramp_f64(&latest.compiled, &ramp, 0, &[0.125; 32], &mut expected)
        .unwrap();
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Sink::new(256);
    send(&mut port, old);
    feed(&mut w, &mut r, &mut out, 0, 16);
    replies(&mut port);
    send(&mut port, next);
    feed(&mut w, &mut r, &mut out, 16, 16);
    send(&mut port, latest);
    feed(&mut w, &mut r, &mut out, 32, 16);
    let actual: Vec<_> = out.bytes[32 * 16..]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(
        r.dsp()
            .unwrap()
            .transition_progress()
            .unwrap()
            .revision
            .get(),
        3
    );
    assert_eq!(
        r.dsp()
            .unwrap()
            .transition_progress()
            .unwrap()
            .accepted_frames,
        16
    );
    assert!(!r.dsp().unwrap().topology.recovering());
    let report = replies(&mut port);
    assert_eq!(
        report
            .iter()
            .filter(|r| r.state == contract::DspState::Superseded)
            .count(),
        2
    );
    drop(old_view);
    assert_eq!(port.preparation_owners(), 1);
}
