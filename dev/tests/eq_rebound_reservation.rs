//! GPL-3.0-only. Real automatic B exchange, promoted Current and native-fake scalar admission.
use super::*;

fn drive(owner: &mut Owner, paced: &mut Paced) {
    for _ in 0..32 {
        paced.worker.pump(&worker::Monotonic::default()).unwrap();
    }
    paced
        .renderer
        .service(&mut paced.out, 480, pcm::Gain::new(1.0, false).unwrap())
        .unwrap();
    service(owner);
}
fn scalar(owner: &mut Owner, application: &Application, db: f64) -> c::OperationToken {
    let token = application
        .try_eq_action(
            c::ProfileAction::SetPreamp {
                profile: owner.view.eq.saved.active_profile_id,
                branch: c::PreampBranch::Applied,
                value: c::PreampDb::new(db).unwrap(),
            },
            owner.view.eq.saved.revision,
        )
        .unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        service(owner);
        if owner
            .eq_runtime
            .compiler
            .live_pending
            .as_ref()
            .is_some_and(|p| p.key.token == token)
            || owner.view.eq.deferred.is_some()
        {
            return token;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn settled_rebound_b_scalar_edits_authenticate_effective_binding_and_original_anchor() {
    let sandbox = Sandbox::new("eq-settled-rebound-b");
    let (mut owner, mut paced, a) =
        start_document_count_total_slot(&sandbox, document(), 4, 9600, 1200);
    let application = app(&owner);
    let anchor = owner.view.eq.applied.as_ref().unwrap().key.clone();
    let weak = Arc::downgrade(
        &owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .next()
            .unwrap()
            .preparation,
    );
    owner.eq_runtime.compiler.timing_qualification = Some(admission::TestQualification::new(
        &owner,
        snapshot(&a),
        NORMAL_RENDER_ALLOWANCE_NS.unwrap(),
    ));
    let (_, mut ready_b) = actual_ready_gain(2, 3.0);
    ready_b.buffer_frames = 2400;
    ready_b.spec.exact_presentation_total = Some(96_000);
    ready_b.identity.source_generation = 2;
    ready_b.identity.handoff_ticket = 1;
    let mut captured = context(2, 3.0).captured().clone();
    captured.source.stream.total_frames = ready_b.spec.exact_presentation_total;
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    let provider =
        crate::playback::session::source::Owner::new(NoReads, crate::playback::runtime::get());
    ready_b.dsp_facts = Some(Arc::new(crate::playback::session::source::DspFacts {
        seek_supported: true,
        loudness: Some(provider.bind_loudness(2, captured).unwrap()),
        inspection_header: None,
        expected_runtime_policy: None,
    }));
    let b = Arc::new(EqCompileContext::from_ready(&ready_b, NonZeroU64::new(2).unwrap()).unwrap());
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while owner.eq_runtime.compiler.source.submitted().is_none() {
        service(&mut owner);
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    paced
        .worker
        .next(worker::Segment {
            spec: ready_b.spec,
            identity: ready_b.identity,
            decision: ready_b.decision,
            membership_revision: 1,
            query_revision: 1,
            lossless_integer: false,
            decode_generation: 1,
        })
        .unwrap();
    for _ in 0..64 {
        drive(&mut owner, &mut paced);
        if owner.view.eq.applied.as_ref().unwrap().key.identity == b.identity {
            break;
        }
    }
    assert!(
        paced.worker.fault().is_none(),
        "worker fault: {:?}",
        paced.worker.fault()
    );
    assert!(
        paced.worker.interruption().is_none(),
        "handoff interruption: {:?}",
        paced.worker.interruption()
    );
    assert_eq!(
        owner.view.eq.applied.as_ref().unwrap().key.identity,
        b.identity
    );
    let drain = render::select_probe::attach(
        &mut paced.renderer,
        owner.eq_runtime.compiler.lane.as_mut().unwrap(),
    );
    let origin = paced.origin;
    let mut accepted = Vec::new();
    assert_eq!(b.identity.session, 1);
    assert_eq!(b.identity.source_generation, 2);
    assert!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .any(|r| r.key == anchor
                && r.binding
                    .as_ref()
                    .is_some_and(|x| x.key.identity == b.identity))
    );
    assert!(owner.eq_retire_compile_segment(a.identity));
    owner.eq_promote_compile_successor(b.identity).unwrap();
    let mut current = snapshot(&b);
    current.source_session = 2;
    let qualification =
        admission::TestQualification::new(&owner, current, NORMAL_RENDER_ALLOWANCE_NS.unwrap());
    assert_eq!(
        qualification.native_contexts(&owner, &snapshot(&a)),
        Err(c::DspReason::Stale)
    );
    owner.eq_runtime.compiler.timing_qualification = Some(qualification);
    let serial = owner.eq_runtime.compiler.source.live_binding().unwrap();
    // Use real I/R basis after promotion; no metadata-only fake promotion.
    for db in [-10.0, -11.0] {
        let previous = owner.view.eq.applied.as_ref().unwrap().key.clone();
        let token = scalar(&mut owner, &application, db);
        assert!(
            owner.view.eq.deferred.is_none(),
            "settled B scalar change must not be blanket-refused"
        );
        let key = owner
            .eq_runtime
            .compiler
            .live_pending
            .as_ref()
            .unwrap()
            .key
            .clone();
        assert_eq!(key.identity, b.identity);
        assert_eq!(key.source, b.captured().source);
        assert_ne!(key.source, anchor.source);
        drive(&mut owner, &mut paced);
        assert_eq!(phase(&owner), LivePhase::Committed);
        for _ in 0..12 {
            drive(&mut owner, &mut paced);
        }
        assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, key);
        assert_eq!(
            state(&owner, token).unwrap().dsp_state,
            Some(c::DspState::Applied)
        );
        assert_eq!(owner.view.eq.gains.applied().unwrap().key(), &key);
        assert_eq!(
            owner.eq_runtime.compiler.source.live_binding(),
            Some(serial)
        );
        assert_eq!(
            owner
                .eq_runtime
                .compiler
                .render_records
                .iter()
                .flatten()
                .count(),
            1
        );
        assert_eq!(
            owner
                .eq_runtime
                .compiler
                .lane
                .as_ref()
                .unwrap()
                .preparation_owners(),
            1
        );
        assert_ne!(previous, key);
        accepted.push(key);
    }
    assert!(
        weak.upgrade().is_none(),
        "original A preparation/numerical permit must actually retire"
    );
    let jobs = owner.eq_runtime.compiler.next_job;
    for _ in 0..8 {
        drive(&mut owner, &mut paced);
    }
    assert_eq!(
        owner.eq_runtime.compiler.next_job, jobs,
        "no duplicate same-source batch/Applied rebuild"
    );
    let admitted = owner.eq_runtime.compiler.intent;
    let applied = owner.view.eq.applied.as_ref().unwrap().key.clone();
    // A state-changing topology has no source-bound pair plan in this slice.
    edit(&mut owner, &application, -0.5);
    assert!(owner.view.eq.deferred.is_some());
    assert_eq!(owner.eq_runtime.compiler.intent, admitted);
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, applied);
    close(owner, paced);
    let trace = drain.finish(origin);
    let rows = trace["records"].as_array().unwrap();
    for key in accepted {
        assert_eq!(
            rows.iter()
                .filter(|r| r["event"] == "reply_enqueue"
                    && r["receipt_state"] == "Applied"
                    && r["receipt_token"] == key.token.get())
                .count(),
            1
        );
    }
    assert_eq!(
        rows.iter()
            .filter(|r| r["event"] == "reply_enqueue"
                && r["returned_owner"] == true
                && r["receipt_token"] == anchor.token.get())
            .count(),
        1
    );
}
