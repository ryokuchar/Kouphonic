//! Actual writer/compiler coordinator controls; no fabricated Applied receipt.
use super::*;

#[test]
fn deferred_durable_save_retains_admitted_work_and_four_original_slots() {
    let sandbox = Sandbox::new("eq-deferred-durable");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let intent = owner.eq_runtime.compiler.intent.unwrap();
    let old = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    let jobs = owner.eq_runtime.compiler.next_job;
    let id = owner.view.eq.saved.active_profile_id;
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::Deferred(
        c::LiveDeferralReason::ResourceLimit,
    ));
    let token = saved(&mut owner, &app, preamp(id, -10.0));
    let refused = owner.view.eq.deferred.unwrap();
    assert_eq!(refused.document, owner.view.eq.saved.revision);
    assert_eq!(refused.last_admitted, Some(intent));
    assert_eq!(refused.start, c::DeferredStartState::AwaitingNewPlayback);
    assert_eq!(owner.eq_runtime.compiler.intent, Some(intent));
    assert_eq!(owner.eq_runtime.compiler.next_job, jobs);
    assert_eq!(owner.eq_runtime.compiler.ready.as_ref().unwrap().key, old);
    assert!(!state(&owner, token).unwrap().owners_pending);
    assert_eq!(
        state(&owner, token).unwrap().dsp_state,
        Some(c::DspState::Saved)
    );
    let disk = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
    assert_eq!(disk.eq, *owner.view.eq.saved);
    for _ in 0..10 {
        service(&mut owner);
    }
    assert_eq!(owner.eq_runtime.compiler.intent, Some(intent));
    assert_eq!(owner.eq_runtime.compiler.next_job, jobs);
    assert_eq!(owner.view.eq.deferred, Some(refused));
    // Original prepared owner and refused Saved result use two reservations.
    // Two further real actions fit; the fifth is Full, unchanged.
    let fourth = app
        .try_eq_action(preamp(id, -11.0), owner.view.eq.desired.revision)
        .unwrap();
    let fifth = app.try_eq_action(preamp(id, -12.0), owner.view.eq.desired.revision);
    // Initial + refused + fourth consume three, so one more action is allowed.
    assert!(fifth.is_ok());
    assert_eq!(
        app.try_eq_action(preamp(id, -13.0), owner.view.eq.desired.revision),
        Err(CommandAdmission::Full)
    );
    assert!(app.try_take_eq_result(token).unwrap().is_some());
    assert!(state(&owner, token).is_none());
    assert!(state(&owner, initial).unwrap().owners_pending);
    assert!(state(&owner, fourth).is_some());
    owner.eq_close_compiler();
}

#[test]
fn deferred_continuity_capture_and_explicit_new_start_select_distinct_intents() {
    let sandbox = Sandbox::new("eq-deferred-start-boundary");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let intent = owner.eq_runtime.compiler.intent.unwrap();
    let id = owner.view.eq.saved.active_profile_id;
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::Deferred(
        c::LiveDeferralReason::Unqualified,
    ));
    let token = saved(&mut owner, &app, preamp(id, -10.0));
    for _ in 0..3 {
        owner
            .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), false)
            .unwrap()
            .unwrap();
        assert_eq!(owner.eq_runtime.compiler.intent, Some(intent));
        assert_eq!(
            owner.view.eq.deferred.unwrap().start,
            c::DeferredStartState::AwaitingNewPlayback
        );
    }
    let setup = owner
        .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), true)
        .unwrap();
    owner.eq_startup_admitted(setup, 1);
    let next = owner.eq_runtime.compiler.intent.unwrap();
    assert!(next.revision > intent.revision);
    assert_eq!(next.document, owner.view.eq.saved.revision);
    assert_eq!(
        owner.view.eq.deferred.unwrap().start,
        c::DeferredStartState::StartupPending(next)
    );
    owner.eq_refuse_initial_dsp(NonZeroU64::new(1).unwrap(), c::DspReason::ResourceLimit);
    assert_eq!(
        owner.view.eq.deferred.unwrap().start,
        c::DeferredStartState::StartupFailed {
            intent: next,
            reason: c::DspReason::ResourceLimit
        }
    );
    assert!(app.try_take_eq_result(token).unwrap().is_some());
    owner.eq_close_compiler();
}

#[test]
fn deferred_latest_save_stays_latched_until_a_separately_qualified_user_edit() {
    let sandbox = Sandbox::new("eq-deferred-latest");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let intent = owner.eq_runtime.compiler.intent.unwrap();
    let id = owner.view.eq.saved.active_profile_id;
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::Deferred(
        c::LiveDeferralReason::ResourceLimit,
    ));
    let first = saved(&mut owner, &app, preamp(id, -10.0));
    app.try_take_eq_result(first).unwrap().unwrap();
    let latest = saved(&mut owner, &app, preamp(id, -11.0));
    assert_eq!(owner.eq_runtime.compiler.intent, Some(intent));
    assert_eq!(
        owner.view.eq.deferred.unwrap().document,
        owner.view.eq.saved.revision
    );
    app.try_take_eq_result(latest).unwrap().unwrap();
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::Qualified);
    let qualified = saved(&mut owner, &app, preamp(id, -12.0));
    assert!(owner.view.eq.deferred.is_none());
    assert!(owner.eq_runtime.compiler.intent.unwrap().revision > intent.revision);
    prepared(&mut owner, qualified);
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .unwrap()
            .key
            .document_revision,
        owner.view.eq.saved.revision
    );
    owner.eq_close_compiler();
}
