//! Synthetic controls for the proposed live capacity envelope.
use super::*;
use crate::playback::typed_transport::dsp::select_probe;
#[test]
fn normal_proposal_stale_control_and_derived_saved_deferral() {
    let sandbox = Sandbox::new("eq-proposal-controls");
    let (mut owner, mut rig, ctx) = start_document(&sandbox, dense_document());
    let trace = admission::TestQualification::new(
        &owner,
        snapshot(&ctx),
        NORMAL_RENDER_ALLOWANCE_NS.unwrap(),
    );
    owner.eq_runtime.compiler.timing_qualification = Some(trace);
    let application = app(&owner);
    let p = owner.view.eq.saved.active_profile().unwrap();
    let tok = application
        .try_eq_action(
            c::ProfileAction::SetPoint {
                profile: p.id,
                point: p.points.as_slice()[0].id,
                field: c::PointField::Gain,
                value: -0.5,
            },
            owner.view.eq.desired.revision,
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while event(
        owner
            .eq_runtime
            .compiler
            .timing_qualification
            .as_ref()
            .unwrap(),
        tok,
        "submitted",
    )
    .is_none()
    {
        service(&mut owner);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert_eq!(
        select_probe::normal_current(&rig.renderer),
        "EligibleProposedNormal32V1"
    );
    application.try_command(Command::CancelImport).unwrap();
    // Accepted public control invalidates the existing proof before I consumes it.
    assert_eq!(
        select_probe::normal_current(&rig.renderer),
        "StaleControlVersion"
    );
    // Existing generic playback remains unchanged; the proposed envelope is a shadow check.
    for _ in 0..3 {
        rig.step();
        service(&mut owner);
    }
    let reason = select_probe::normal_current(&rig.renderer);
    assert_eq!(reason, "UnverifiedAudibleOverlap");
    let admitted = owner.eq_runtime.compiler.intent;
    let applied = owner.view.eq.applied.clone();
    owner.eq_runtime.compiler.next_live_decision = Some(match reason {
        "EligibleProposedNormal32V1" => SavedLiveDecision::Assess,
        _ => SavedLiveDecision::Deferred(c::LiveDeferralReason::Unqualified),
    });
    let p = owner.view.eq.saved.active_profile().unwrap();
    let saved = application
        .try_eq_action(
            c::ProfileAction::SetPoint {
                profile: p.id,
                point: p.points.as_slice()[0].id,
                field: c::PointField::Gain,
                value: -0.75,
            },
            owner.view.eq.desired.revision,
        )
        .unwrap();
    while state(&owner, saved).is_none_or(|s| s.phase != EqOperationPhase::Saved) {
        service(&mut owner);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(owner.view.eq.deferred.is_some());
    assert_eq!(owner.eq_runtime.compiler.intent, admitted);
    assert_eq!(
        owner.view.eq.applied.as_ref().map(|p| &p.key),
        applied.as_ref().map(|p| &p.key)
    );
    assert!(owner.eq_runtime.compiler.preflight.is_none());
    assert!(owner.eq_live_admission().is_none());
    rig.close();
    owner.eq_close_compiler();
}
