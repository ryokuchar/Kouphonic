//! Paused saves share original facts, await actual retirement and never prime.
use super::*;

fn ready(owner: &mut Owner, token: c::OperationToken) -> c::DspKey {
    wait(|| {
        service(owner);
        owner
            .view
            .eq
            .dsp
            .as_ref()
            .is_some_and(|d| d.key.token == token && d.state == c::DspState::Ready)
    });
    let key = owner.view.eq.dsp.as_ref().unwrap().key.clone();
    assert!(owner.view.eq.dsp.as_ref().unwrap().accepted_span.is_none());
    assert!(owner.view.eq.applied.is_none());
    assert!(owner.eq_runtime.compiler.lane.is_none());
    assert!(state(owner, token).unwrap().owners_pending);
    key
}
fn save(owner: &mut Owner, app: &Application, value: f64) -> c::OperationToken {
    // Exercise the low-level paused compiler separately from the public
    // prospective-save path, which waits for a newly admitted Resume context.
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let id = owner.view.eq.saved.active_profile_id;
    let token = saved(
        owner,
        app,
        c::ProfileAction::SetPreamp {
            profile: id,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(value).unwrap(),
        },
    );
    app.try_take_eq_result(token).unwrap().unwrap();
    token
}

#[test]
fn final_consumed_b_promotion_rebinds_paused_capture_before_waiting_save_compiles() {
    let sandbox = Sandbox::new("eq-paused-final-b");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let a = context(1, -7.0);
    let b = context(2, 3.0);
    install(&mut owner, EqSegmentRole::Current, a.clone());
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    owner.eq_hold_paused_context();
    let token = save(&mut owner, &app, -1.0);
    assert!(owner.eq_retire_compile_segment(a.identity));
    owner.eq_promote_compile_successor(b.identity).unwrap();
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .paused
            .context
            .as_ref()
            .unwrap()
            .captured(),
        b.captured()
    );
    assert!(owner.eq_retire_compile_segment(b.identity));
    let key = ready(&mut owner, token);
    assert_eq!(key.identity, b.identity);
    assert_eq!(key.source, b.captured().source);
    assert_eq!(owner.eq_runtime.compiler.next_job, 1);
}

#[test]
fn new_ready_waits_actual_paused_job_cancellation_before_releasing_capture_and_slot() {
    let sandbox = Sandbox::new("eq-paused-active-cancel");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let current = context(1, -7.0);
    install(&mut owner, EqSegmentRole::Current, current.clone());
    owner.eq_hold_paused_context();
    assert!(owner.eq_retire_compile_segment(current.identity));
    let gate = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .gate
        .clone();
    let hold = gate.arm();
    let token = save(&mut owner, &app, -1.0);
    wait(|| {
        service(&mut owner);
        gate.reached.load(Ordering::Acquire)
    });
    let next = context(2, 3.0);
    assert!(
        owner
            .eq_set_compile_context(EqSegmentRole::Current, next.clone(), EQ_COMPILER_WORK_BYTES)
            .is_err()
    );
    assert!(state(&owner, token).unwrap().owners_pending);
    assert!(owner.eq_runtime.compiler.paused.context.is_some());
    assert!(owner.eq_runtime.compiler.contexts[0].is_none());
    drop(hold);
    wait(|| {
        service(&mut owner);
        state(&owner, token).is_none() && owner.eq_runtime.compiler.paused.context.is_none()
    });
    owner
        .eq_set_compile_context(EqSegmentRole::Current, next, EQ_COMPILER_WORK_BYTES)
        .unwrap();
    assert!(owner.eq_runtime.compiler.ready.is_none());
    assert!(owner.view.eq.applied.is_none());
}

#[test]
fn paused_save_waits_original_retirement_shares_capture_and_prepares_ready_without_audio() {
    let sandbox = Sandbox::new("eq-paused-ready");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let current = context(1, -7.0);
    install(&mut owner, EqSegmentRole::Current, current.clone());
    owner.eq_hold_paused_context();
    let paused = owner
        .eq_runtime
        .compiler
        .paused
        .context
        .as_ref()
        .unwrap()
        .clone();
    assert!(
        !Arc::ptr_eq(&current, &paused),
        "independent cancellation identity"
    );
    match (&current.capture, &paused.capture) {
        (CaptureSource::Fixture(a), CaptureSource::Fixture(b)) => assert!(Arc::ptr_eq(a, b)),
        _ => panic!("fixture capture expected"),
    }
    let token = save(&mut owner, &app, -1.0);
    for _ in 0..3 {
        service(&mut owner);
    }
    assert_eq!(owner.eq_runtime.compiler.next_job, 0);
    assert!(state(&owner, token).unwrap().owners_pending);
    assert!(owner.eq_retire_compile_segment(current.identity));
    assert!(!paused.retired.load(Ordering::Acquire));
    let key = ready(&mut owner, token);
    assert_eq!(key.identity, current.identity);
    assert_eq!(key.source, current.captured().source);
    assert_eq!(owner.eq_runtime.compiler.next_job, 1);
    owner.eq_discard_paused();
    assert!(owner.eq_runtime.compiler.paused.context.is_none());
    wait(|| {
        service(&mut owner);
        state(&owner, token).is_none()
    });
}

#[test]
fn paused_supersession_retires_pending_save_and_resume_requires_fresh_context() {
    let sandbox = Sandbox::new("eq-paused-supersession");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let current = context(1, -7.0);
    install(&mut owner, EqSegmentRole::Current, current.clone());
    owner.eq_hold_paused_context();
    let first = save(&mut owner, &app, -1.0);
    let latest = save(&mut owner, &app, -2.0);
    assert!(state(&owner, first).is_none());
    assert_eq!(owner.eq_runtime.compiler.next_job, 0);
    assert!(owner.eq_retire_compile_segment(current.identity));
    let old_key = ready(&mut owner, latest);
    let mut resumed = context(2, 3.0);
    Arc::get_mut(&mut resumed).unwrap().revision = NonZeroU64::new(2).unwrap();
    owner
        .eq_set_compile_context(
            EqSegmentRole::Current,
            resumed.clone(),
            EQ_COMPILER_WORK_BYTES,
        )
        .unwrap();
    assert!(state(&owner, latest).is_none());
    assert!(owner.eq_runtime.compiler.paused.context.is_none());
    assert!(owner.eq_runtime.compiler.ready.is_none());
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, token);
    let new_key = &owner.eq_runtime.compiler.ready.as_ref().unwrap().key;
    assert_eq!(new_key.identity, resumed.identity);
    assert_eq!(new_key.source, resumed.captured().source);
    assert_ne!(new_key.source, old_key.source);
    assert_ne!(new_key.token, old_key.token);
    assert!(owner.view.eq.applied.is_none());
}
