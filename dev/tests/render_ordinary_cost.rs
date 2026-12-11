// GPL-3.0-only. Exact private-plan selection; no positive cost claim or timing.
use super::*;

#[test]
fn ordinary_cost_inputs_select_exact_primary_and_alternate_without_heap_or_owners() {
    let a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let b = prepared(1, 2, pcm::Precision::F64, -3.0, &[]);
    let av = a.preparation_view();
    let bv = b.preparation_view();
    let mut c = prepared(1, 3, pcm::Precision::F64, -6.0, &[]);
    c.prepare_transition_from_view(&av).unwrap();
    c.prepare_transition_from_view(&bv).unwrap();
    c.selected_alternate = true;
    for (view, expected) in [
        (&*av, c.transition.as_ref().unwrap()),
        (&*bv, c.alternate_transition.as_ref().unwrap()),
    ] {
        let inputs =
            crate::playback::pcm::assert_no_heap(|| c.ordinary_scalar_inputs_from_view(view))
                .unwrap();
        let OrdinaryScalarPlanInputs::Gain {
            predecessor,
            successor,
            curve,
        } = inputs
        else {
            panic!("gain input expected")
        };
        assert!(std::ptr::eq(predecessor, view));
        assert!(std::ptr::eq(successor, &*c.preparation));
        let transition::Shape::Gain(original) = &expected.shape else {
            panic!()
        };
        assert!(std::ptr::eq(curve, original));
    }
    assert_eq!(Arc::strong_count(&av), 2);
    assert_eq!(Arc::strong_count(&bv), 2);
    let wrong = prepared(2, 1, pcm::Precision::F64, 0.0, &[]).preparation_view();
    assert!(matches!(
        c.ordinary_scalar_inputs_from_view(&wrong),
        Err(DspReason::Stale)
    ));
    c.key.metadata_revision = std::num::NonZeroU64::new(2);
    assert!(matches!(
        c.ordinary_scalar_inputs_from_view(&av),
        Err(DspReason::Stale)
    ));
}

#[test]
fn ordinary_cost_inputs_cover_all_three_b_entries_and_pairs_without_new_owners() {
    let a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let b = prepared(1, 2, pcm::Precision::F64, 0.0, &[]);
    let c = prepared(1, 3, pcm::Precision::F64, 0.0, &[]);
    let views = [
        a.preparation_view(),
        b.preparation_view(),
        c.preparation_view(),
    ];
    let (_, _, _, port) = rig();
    let basis = SourceBasis {
        sequence: std::num::NonZeroU64::MIN,
        output_epoch: std::num::NonZeroU64::MIN,
        source: identity(1),
        binding: None,
        running: [
            Some(DescriptorOwner::from_key(&a.key)),
            Some(DescriptorOwner::from_key(&b.key)),
        ],
        pending: Some(DescriptorOwner::from_key(&c.key)),
        latest: source_runtime_stamp(&c.key),
    };
    let packet = source_runtime_packet(
        &port,
        basis,
        1,
        &[
            (&views[0], -3.0, &[]),
            (&views[1], -6.0, &[]),
            (&views[2], -9.0, &[]),
        ],
    );
    let (entries, pairs) = crate::playback::pcm::assert_no_heap(|| {
        (packet.ordinary_entries(), packet.ordinary_pairs())
    });
    assert_eq!(entries.iter().flatten().count(), 3);
    assert_eq!(pairs.iter().flatten().count(), 3);
    for (entry, view) in entries.iter().flatten().zip(&views) {
        assert!(std::ptr::eq(
            entry,
            packet.entry(DescriptorOwner::from_key(view.key())).unwrap()
        ));
        assert_eq!(entry.horizon(), view.numerical().horizon());
        assert_eq!(entry.active_channels(), view.numerical().active_channels());
        assert_eq!(entry.eq_channels(), view.numerical().eq_channels());
        assert_eq!(Arc::strong_count(view), 2);
    }
    assert_eq!(port.preparation_owners(), 0);
    assert!(matches!(port.reserve_source_exchange(), Err(Error::Busy)));
    drop(packet);
    assert!(port.reserve_source_exchange().is_ok());
}

#[test]
fn ordinary_cost_inputs_include_both_guards_restore_and_recovery() {
    let (a, b) = topology_pair();
    let view = a.preparation_view();
    let inputs =
        crate::playback::pcm::assert_no_heap(|| b.ordinary_scalar_inputs_from_view(&view)).unwrap();
    let OrdinaryScalarPlanInputs::TwoBank {
        predecessor,
        successor,
        guard_down,
        old_guard,
        new_guard,
        mix,
        restore,
        old_restore,
    } = inputs
    else {
        panic!()
    };
    assert!(std::ptr::eq(predecessor, &*view));
    assert!(std::ptr::eq(successor, &*b.preparation));
    let transition::Shape::TwoBank {
        guard_down: gd,
        old_guard: og,
        new_guard: ng,
        mix: m,
        restore: r,
        old_restore: or,
    } = &b.transition.as_ref().unwrap().shape
    else {
        panic!()
    };
    assert!(
        std::ptr::eq(guard_down, gd) && std::ptr::eq(old_guard, og) && std::ptr::eq(new_guard, ng)
    );
    assert!(std::ptr::eq(mix, m) && std::ptr::eq(restore, r) && std::ptr::eq(old_restore, or));
}

#[test]
fn ordinary_cost_inputs_refuse_after_submission_without_taking_a_lease() {
    let a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let view = a.preparation_view();
    let mut b = prepared(1, 2, pcm::Precision::F64, -3.0, &[]);
    b.prepare_transition_from_view(&view).unwrap();
    let (_, mut renderer, _, mut port) = rig();
    send(&mut port, b);
    let submitted = renderer.dsp.as_mut().unwrap().receive.pop().unwrap();
    assert!(matches!(
        submitted.ordinary_scalar_inputs_from_view(&view),
        Err(DspReason::Stale)
    ));
    assert_eq!(port.preparation_owners(), 1);
    drop(submitted);
    assert_eq!(port.preparation_owners(), 0);
}

fn guarded_old(port: &mut Port) -> (Box<Prepared>, Arc<PreparationView>) {
    port.install_initial_output(
        OutputSetupIntent {
            revision: std::num::NonZeroU64::MIN,
            volume_sequence: 0,
            target: 0.5,
        },
        std::num::NonZeroU64::MIN,
        48000,
    )
    .unwrap();
    let mut a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let view = a.preparation_view();
    a.require_ordinary_scalar_cost().unwrap();
    (a, view)
}

#[test]
fn ordinary_cost_guard_checks_exact_selected_and_every_alternate_plan() {
    let a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let b = prepared(1, 2, pcm::Precision::F64, -10000.0, &[]);
    let av = a.preparation_view();
    let bv = b.preparation_view();
    let mut c = prepared(1, 3, pcm::Precision::F64, -3.0, &[]);
    c.prepare_transition_from_view(&av).unwrap();
    c.prepare_transition_from_view(&bv).unwrap();
    let selected =
        crate::playback::pcm::assert_no_heap(|| c.ordinary_scalar_cost_from_view(&av)).unwrap();
    assert_eq!(selected.predecessor(), DescriptorOwner::from_key(&a.key));
    assert_eq!(selected.successor(), DescriptorOwner::from_key(&c.key));
    assert_eq!(
        selected.numerical().revision(),
        processing::eq::ORDINARY_COST_POLICY
    );
    assert!(matches!(
        c.ordinary_scalar_cost_from_view(&bv),
        Err(DspReason::PrimingUnqualified)
    ));
    assert!(matches!(
        c.require_ordinary_scalar_cost(),
        Err(DspReason::PrimingUnqualified)
    ));
    assert!(!c.ordinary_guard);
}

#[test]
fn ordinary_cost_guard_final_boundary_refuses_bad_unused_plan_without_write_or_owner_drift() {
    let (mut w, mut r, _, mut port) = rig();
    let (a, av) = guarded_old(&mut port);
    send(&mut port, a);
    let mut out = Output::default();
    publish(&mut w, 1, 0, &[0.125; 128]);
    r.service(&mut out, 64, unity()).unwrap();
    replies(&mut port);
    assert!(port.ordinary_scalar_guard_active());
    let b = prepared(1, 2, pcm::Precision::F64, 0.0, &[]);
    let bv = b.preparation_view();
    let mut c = prepared(1, 3, pcm::Precision::F64, -3.0, &[]);
    c.readiness.running = BoundedVec::new(vec![av.key().clone(), bv.key().clone()]).unwrap();
    c.prepare_transition_from_view(&av).unwrap();
    c.prepare_transition_from_view(&bv).unwrap();
    c.ordinary_scalar_cost_from_view(&av).unwrap();
    c.ordinary_scalar_cost_from_view(&bv).unwrap();
    c.require_ordinary_scalar_cost().unwrap();
    send(&mut port, c);
    let mut queued = r.dsp.as_mut().unwrap().receive.pop().unwrap();
    let mut bad = prepared(1, 2, pcm::Precision::F64, -10000.0, &[]);
    bad.key = b.key.clone();
    queued.alternate_transition =
        Some(transition::Plan::prepare(&bad.preparation, &queued).unwrap());
    assert!(port.send.push(queued).is_ok());
    publish(&mut w, 1, 64, &[0.125; 128]);
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
        Ok(64)
    );
    let mut rejected = port.take_reply().unwrap();
    assert_eq!(rejected.receipt.state, contract::DspState::Rejected);
    assert_eq!(rejected.receipt.reason, Some(DspReason::PrimingUnqualified));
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
    assert_eq!(r.submissions().content, 128);
    assert!(rejected.retired.take().is_some());
    drop(rejected);
    assert_eq!(port.preparation_owners(), 1);
}

#[test]
fn ordinary_cost_guard_returns_unqualified_b_packet_before_publication() {
    let (mut w, mut r, _, mut port) = rig();
    let (a, av) = guarded_old(&mut port);
    port.desire_intent(source_runtime_stamp(&a.key)).unwrap();
    send(&mut port, a);
    let mut out = Output::default();
    publish(&mut w, 1, 0, &[0.125; 128]);
    r.service(&mut out, 64, unity()).unwrap();
    replies(&mut port);
    let basis = source_runtime_basis(&mut r, &mut port);
    // The large finite value is raw track gain, not an out-of-range user
    // preamp. Exercise a numerically valid fallback placement explicitly.
    let (key, mut selection, ready, _) = source_scalar_parts(&av, 0.0, &[]);
    let numerical = compile(&key, -10000.0, &[]);
    selection.requested_mode = ReplayGainMode::Track;
    selection.preamp_branch = PreampBranch::Applied;
    selection.requested_db = -10000.0;
    selection.selected = Some(SelectedGain {
        scheme: GainScheme::ClassicReplayGain,
        scope: GainScope::Track,
        provenance: KeyProvenance {
            carrier: Carrier::Id3v2 { major: 4 },
            association: CarrierAssociation::FileContainer,
            occurrences: 1,
        },
        raw_db: -10000.0,
        target_correction_db: 0.0,
        matching_peak: None,
    });
    let entry = SourceProfileEntry::prepare(&av, key, selection, ready, &numerical).unwrap();
    let packet = SourceExchangePacket::prepare(
        port.reserve_source_exchange().unwrap(),
        SourceExchangeRequest {
            token: OperationToken::new(101).unwrap(),
            job: CompileJobId::new(1).unwrap(),
            serial: SourceBindingSerial::new(1).unwrap(),
        },
        basis,
        [Some(entry), None, None],
        [None, None, None],
    )
    .unwrap();
    assert!(matches!(
        packet.ordinary_scalar_cost_class(),
        Err(DspReason::PrimingUnqualified)
    ));
    let address = &*packet as *const SourceExchangePacket;
    let returned = port.submit_source_exchange(packet).unwrap_err();
    assert_eq!(&*returned as *const SourceExchangePacket, address);
    assert!(port.take_source_exchange_reply().is_none());
    assert_eq!(
        r.dsp()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .effective_identity(),
        identity(1)
    );
    drop(returned);
    assert!(port.reserve_source_exchange().is_ok());
}

#[test]
fn ordinary_cost_guard_output_actual_reanchor_refuses_without_losing_old_progress() {
    let (mut w, mut r, _, mut port) = rig();
    let tiny = f64::from_bits(12u64 << 52);
    port.install_initial_output(
        OutputSetupIntent {
            revision: std::num::NonZeroU64::MIN,
            volume_sequence: 0,
            target: tiny,
        },
        std::num::NonZeroU64::MIN,
        48000,
    )
    .unwrap();
    let mut a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    a.require_ordinary_scalar_cost().unwrap();
    send(&mut port, a);
    let mut out = Output::default();
    publish(&mut w, 1, 0, &[0.125; 2]);
    r.service(&mut out, 1, unity()).unwrap();
    replies(&mut port);
    let plan = processing::eq::prepare_output_gain_ramp(
        pcm::Precision::F64,
        0.0,
        0.0,
        std::num::NonZeroU32::new(960).unwrap(),
    )
    .unwrap();
    assert!(plan.ordinary_cost_class().is_some());
    port.submit_output(OutputCommand {
        revision: std::num::NonZeroU64::new(2).unwrap(),
        output_epoch: std::num::NonZeroU64::MIN,
        plan,
    })
    .unwrap();
    publish(&mut w, 1, 1, &[0.125; 2]);
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 1, unity())),
        Ok(1)
    );
    assert_eq!(r.dsp().unwrap().output.command.unwrap().revision.get(), 1);
    assert_eq!(r.dsp().unwrap().output_progress().accepted_frames, 2);
    assert!(port.take_output_reply().is_none());
    assert!(
        port.submit_output(OutputCommand {
            revision: std::num::NonZeroU64::new(3).unwrap(),
            output_epoch: std::num::NonZeroU64::MIN,
            plan
        })
        .is_err()
    );
    assert_eq!(port.take_output_cost_refusal().unwrap().get(), 2);
    assert!(port.take_output_cost_refusal().is_none());
    println!(
        "R_ORDINARY_LAYOUT:prepared={}:view={}:source_quota={}:output={}:facade={}:source_entry={}:source_pair={}",
        std::mem::size_of::<Prepared>(),
        std::mem::size_of::<PreparationView>(),
        std::mem::size_of::<transition::SourceQuota>(),
        std::mem::size_of::<OutputRuntime>(),
        std::mem::size_of::<Facade>(),
        std::mem::size_of::<SourceProfileEntry>(),
        std::mem::size_of::<SourcePairEntry>()
    );
}

fn legacy_then_guarded() -> (Writer, Renderer, Port, Output, Arc<PreparationView>) {
    let (mut w, mut r, _, mut port) = rig();
    port.install_initial_output(
        OutputSetupIntent {
            revision: std::num::NonZeroU64::MIN,
            volume_sequence: 0,
            target: 0.5,
        },
        std::num::NonZeroU64::MIN,
        48000,
    )
    .unwrap();
    let a = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let av = a.preparation_view();
    send(&mut port, a);
    let mut out = Output::default();
    publish(&mut w, 1, 0, &[0.125; 128]);
    r.service(&mut out, 64, unity()).unwrap();
    replies(&mut port);
    let mut c = prepared(1, 2, pcm::Precision::F64, -3.0, &[]);
    c.readiness.running = BoundedVec::new(vec![av.key().clone()]).unwrap();
    c.prepare_transition_from_view(&av).unwrap();
    c.ordinary_scalar_cost_from_view(&av).unwrap();
    c.require_ordinary_scalar_cost().unwrap();
    send(&mut port, c);
    assert!(
        !port.ordinary_scalar_guard_active(),
        "Enqueue is not accepted admission"
    );
    (w, r, port, out, av)
}
#[test]
fn ordinary_cost_fence_refused_first_candidate_never_changes_epoch_policy() {
    let (mut w, mut r, mut port, mut out, _av) = legacy_then_guarded();
    let mut queued = r.dsp.as_mut().unwrap().receive.pop().unwrap();
    let bad = prepared(1, 1, pcm::Precision::F64, -10000.0, &[]);
    queued.alternate_transition =
        Some(transition::Plan::prepare(&bad.preparation, &queued).unwrap());
    assert!(port.send.push(queued).is_ok());
    publish(&mut w, 1, 64, &[0.125; 128]);
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
        Ok(64)
    );
    let rejected = port.take_reply().unwrap();
    assert_eq!(rejected.receipt.state, contract::DspState::Rejected);
    assert!(!port.ordinary_scalar_guard_active());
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
    assert_eq!(r.submissions().content, 128);
    drop(rejected);
    assert!(
        port.source_quota.begin_publication().is_ok(),
        "Refusal releases the existing publication fence"
    );
}
#[test]
fn ordinary_cost_fence_busy_publication_defers_without_blocking_then_accepts() {
    let (mut w, mut r, port, mut out, _av) = legacy_then_guarded();
    let quota = port.source_quota.clone();
    let publication = quota.begin_publication().unwrap();
    publish(&mut w, 1, 64, &[0.125; 128]);
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
        Ok(64)
    );
    assert!(!port.ordinary_scalar_guard_active());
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
    assert!(r.dsp().unwrap().waiting.is_some());
    drop(publication);
    publish(&mut w, 1, 128, &[0.125; 128]);
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
        Ok(64)
    );
    assert!(port.ordinary_scalar_guard_active());
    assert_eq!(r.submissions().content, 192);
}
