//! Actual common publication branch under the existing private fixture token.
use super::*;

fn initial_setup(owner: &mut Owner, ctx: &EqCompileContext) -> render::InitialDspSetup {
    struct Allow;
    impl crate::decoder_provider::Authority for Allow {
        fn validate(&mut self, _: &worker::Segment) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    let stamp = owner.eq_runtime.compiler.intent.unwrap();
    owner
        .eq_runtime
        .compiler
        .lane
        .as_mut()
        .unwrap()
        .install_initial_dsp_intent(stamp)
        .unwrap();
    let source = crate::playback::session::source::Owner::new(
        Allow,
        crate::decoder_provider::OptionalRuntime::unavailable("Initial publication fixture"),
    );
    let capture = source.bind_loudness(1, ctx.captured().clone()).unwrap();
    render::InitialDspSetup {
        intent: owner.eq_runtime.compiler.processing_intent.unwrap(),
        active_channels: 3,
        facts: Arc::new(crate::playback::session::source::DspFacts {
        seek_supported:true,
            loudness: Some(capture),
            inspection_header: None,
            expected_runtime_policy: None,
        }),
    }
}
fn initial_drive(
    owner: &mut Owner,
    rig: &mut Rig,
    setup: &render::InitialDspSetup,
    identity: crate::pcm::Identity,
) {
    if rig.renderer.prepare_initial_dsp(setup, identity).unwrap() {
        rig.drive(owner, 1);
    } else {
        service(owner); // observation only; no service/native Write before admission
    }
}

#[test]
fn initial_coordinator_refusal_busy_retries_exact_reason_and_stale_never_relabels() {
    let sandbox = Sandbox::new("eq-initial-refusal-busy");
    let mut owner = owner(&sandbox, document());
    let ctx = long_context();
    owner.eq_advance_intent().unwrap();
    let (_writer, mut renderer, _control, _) = rig(&mut owner, 1);
    let setup = initial_setup(&mut owner, &ctx);
    owner.eq_refuse_initial_dsp(NonZeroU64::new(1).unwrap(), c::DspReason::UnsafeCombination);
    let original = owner.eq_runtime.compiler.initial_refusal.unwrap();
    owner.eq_refuse_initial_dsp(NonZeroU64::new(1).unwrap(), c::DspReason::Stale);
    assert_eq!(owner.eq_runtime.compiler.initial_refusal, Some(original));
    assert!(!renderer.prepare_initial_dsp(&setup, ctx.identity).unwrap());
    owner.eq_retry_initial_refusal();
    assert!(owner.eq_runtime.compiler.initial_refusal.is_none());
    assert_eq!(
        renderer.prepare_initial_dsp(&setup, ctx.identity),
        Err(transport::Error::InitialDspRejected(
            c::DspReason::UnsafeCombination
        ))
    );
    assert_eq!(renderer.submissions().content, 0);
    assert!(owner.view.eq.applied.is_none());

    // Stale also follows from an exact accepted intent change, regardless of
    // available control capacity. Never resend the old reason as the new stamp.
    owner.eq_runtime.compiler.initial_refusal = Some(original);
    owner.eq_advance_intent().unwrap();
    assert!(owner.eq_runtime.compiler.initial_refusal.is_none());
    owner.eq_runtime.compiler.initial_refusal = Some(original);
    owner.eq_retry_initial_refusal();
    assert!(owner.eq_runtime.compiler.initial_refusal.is_none());
    drop(renderer);
    owner.eq_output_owner_retired(&proof(1)).unwrap();
}

#[test]
fn explicit_setup_preparation_keeps_hold_and_captures_exact_zero_and_latest_volume() {
    let sandbox = Sandbox::new("eq-explicit-setup-control");
    let mut owner = owner(&sandbox, document());
    assert_eq!(owner.eq_explicit_output_setup().unwrap(), None);
    owner.view.gain = 0.0;
    owner.view.gain_processed = 0;
    let zero = owner
        .eq_explicit_output_setup_with(Some(QualifiedLiveAdmission(())))
        .unwrap()
        .unwrap();
    assert_eq!(zero.revision.get(), 1, "HOLD allocated no setup revision");
    assert_eq!(zero.volume_sequence, 0);
    assert_eq!(zero.target.to_bits(), 0.0_f64.to_bits());
    owner.view.gain = 0.75;
    owner.view.gain_processed = 9;
    let latest = owner
        .eq_explicit_output_setup_with(Some(QualifiedLiveAdmission(())))
        .unwrap()
        .unwrap();
    assert_eq!(latest.revision.get(), 2);
    assert_eq!(latest.volume_sequence, 9);
    assert_eq!(latest.target, 0.75);
    assert!(owner.view.eq.applied.is_none());
    assert!(owner.view.eq.output.accepted.is_none());
    assert_eq!(owner.eq_runtime.compiler.next_job, 0);
    assert_eq!(owner.eq_runtime.compiler.next_intent, 0);
    assert!(
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .all(Option::is_none)
    );
}

#[test]
fn common_publication_keeps_hold_then_submits_profile_and_output_without_extra_owners() {
    let sandbox = Sandbox::new("eq-production-publication-hold");
    let mut owner = owner(&sandbox, document());
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, token);
    let key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    let mut rig = Rig::new(&mut owner, &ctx);
    owner.eq_record_output_intent(0.25, 1).unwrap();
    owner.eq_compiler_tick();
    assert!(owner.eq_runtime.compiler.ready.is_some());
    assert!(!owner.eq_runtime.compiler.output.has_submission());
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        0
    );
    owner.eq_publish_available(Some(QualifiedLiveAdmission(())));
    assert!(owner.eq_runtime.compiler.ready.is_none());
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
    let revision = owner.view.eq.output.submitted_revision.unwrap();
    assert!(owner.view.eq.applied.is_none());
    rig.until_applied(&mut owner, &key);
    rig.until_output(&mut owner, revision);
    assert_eq!(owner.eq_runtime.compiler.next_job, 1);
    assert_eq!(
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .flatten()
            .count(),
        1
    );
    rig.retire(&mut owner);
    assert!(state(&owner, token).is_none());
}

#[test]
fn common_publication_busy_preserves_exact_latest_profile_and_output_until_actual_room() {
    let sandbox = Sandbox::new("eq-production-publication-busy");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, first);
    let mut rig = Rig::new(&mut owner, &ctx);
    let setup = initial_setup(&mut owner, &ctx);
    owner.eq_record_output_intent(0.25, 1).unwrap();
    owner.eq_publish_available(Some(QualifiedLiveAdmission(())));
    let latest = gain(&mut owner, &app, -1.0);
    wait_candidate(&mut owner, latest);
    let key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    owner.eq_record_output_intent(0.5, 2).unwrap();
    let output = owner.eq_runtime.compiler.output.pending_command().unwrap();
    let jobs = owner.eq_runtime.compiler.next_job;
    let intent = owner.eq_runtime.compiler.next_intent;
    owner.eq_publish_available(Some(QualifiedLiveAdmission(())));
    assert_eq!(owner.eq_runtime.compiler.ready.as_ref().unwrap().key, key);
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .output
            .pending_command()
            .unwrap()
            .revision,
        output.revision
    );
    assert!(state(&owner, latest).unwrap().owners_pending);
    initial_drive(&mut owner, &mut rig, &setup, ctx.identity);
    // The real owner calls the common branch on each existing tick. A single
    // service can drain the full-intent slot while the descriptor slot still
    // owns the previous command, so preserve both Busy retries independently.
    for _ in 0..128 {
        owner.eq_publish_available(Some(QualifiedLiveAdmission(())));
        if owner.eq_runtime.compiler.ready.is_none()
            && owner.eq_runtime.compiler.output.pending_command().is_none()
        {
            break;
        }
        initial_drive(&mut owner, &mut rig, &setup, ctx.identity);
    }
    assert!(owner.eq_runtime.compiler.ready.is_none());
    assert!(owner.eq_runtime.compiler.output.pending_command().is_none());
    for _ in 0..128 {
        if owner.view.eq.applied.as_ref().is_some_and(|a| a.key == key) {
            break;
        }
        initial_drive(&mut owner, &mut rig, &setup, ctx.identity);
    }
    assert!(
        owner.view.eq.applied.as_ref().is_some_and(|a| a.key == key),
        "latest={key:?}; dsp={:?}; applied={:?}; message={}; frames={:?}",
        owner.view.eq.dsp,
        owner.view.eq.applied,
        owner.view.eq.audio_message,
        rig.renderer.submissions()
    );
    rig.until_output(&mut owner, output.revision);
    assert_eq!(owner.eq_runtime.compiler.next_job, jobs);
    assert_eq!(owner.eq_runtime.compiler.next_intent, intent);
    rig.retire(&mut owner);
}
