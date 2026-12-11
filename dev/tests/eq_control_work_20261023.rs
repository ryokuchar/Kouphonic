//! GPL-3.0-only. Actual retained compiler owners and local work counters.
use super::*;

#[test]
fn idle_tick_adds_no_slot_allocation_or_release_to_stable_compiler_work() {
    let sandbox = Sandbox::new("eq-idle-retained-work");
    let mut owner = owner(&sandbox, document());
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, token);
    let key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    let saved = owner.view.eq.saved.clone();
    let intent = owner.eq_runtime.compiler.intent;
    let (_, compiler_calls, compiler_bytes) =
        crate::performance_support::allocations(|| owner.eq_compiler_tick());
    let (_, calls, bytes) = crate::performance_support::allocations(|| owner.eq_tick());
    assert_eq!(
        (calls, bytes),
        (compiler_calls, compiler_bytes),
        "slot projection must not add an unused vector to unchanged compiler work"
    );
    eprintln!(
        "stable compiler: {compiler_calls} allocations/{compiler_bytes} requested bytes; complete EQ tick: {calls}/{bytes}"
    );
    assert_eq!(owner.eq_runtime.compiler.ready.as_ref().unwrap().key, key);
    assert!(state(&owner, token).unwrap().owners_pending);
    assert_eq!(owner.eq_runtime.compiler.intent, intent);
    assert!(Arc::ptr_eq(&saved, &owner.view.eq.saved));
    assert!(owner.view.eq.applied.is_none());
    owner.eq_close_compiler();
}

#[test]
fn stale_original_completion_cannot_replace_rebound_startup_intent() {
    let sandbox = Sandbox::new("eq-startup-stale-original");
    let mut owner = owner(&sandbox, document());
    let ctx = context(1, -7.0);
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let setup = owner
        .eq_explicit_startup_setup_with(Some(QualifiedStartupAdmission(())))
        .unwrap();
    owner.eq_startup_admitted(setup, ctx.identity.output_epoch);
    let sequence = owner.eq_runtime.compiler.next_startup;
    let shared = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .clone();
    let hold = shared.gate.arm();
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait(|| shared.gate.reached.load(Ordering::Acquire));
    let old = shared.queue.lock().unwrap().active.clone().unwrap();
    let application = app(&owner);
    let profile = owner.view.eq.saved.active_profile_id;
    let latest = saved(&mut owner, &application, preamp(profile, -9.0));
    assert!(
        state(&owner, first).unwrap().owners_pending,
        "cancellation is not return"
    );
    assert_eq!(owner.eq_runtime.compiler.next_startup, sequence);
    let new_intent = owner.eq_runtime.compiler.intent.unwrap();
    assert!(new_intent.revision > old.dsp_revision);
    drop(hold);
    wait(|| {
        shared
            .queue
            .lock()
            .unwrap()
            .result
            .as_ref()
            .is_some_and(|r| r.job.key == old)
    });
    wait(|| {
        owner.eq_compiler_tick();
        state(&owner, first).is_none()
    });
    assert!(owner.view.eq.applied.is_none());
    prepared(&mut owner, latest);
    let new = &owner.eq_runtime.compiler.ready.as_ref().unwrap().key;
    assert_eq!(new.dsp_revision, new_intent.revision);
    assert!(owner.eq_startup_receipt_matches(new));
    assert!(!owner.eq_startup_receipt_matches(&old));
    assert_eq!(new.identity, old.identity);
    assert_eq!(new.source, old.source);
    owner.eq_close_compiler();
}

#[test]
fn unchanged_blocked_capacity_keeps_job_until_changed_capacity_wakes_it() {
    let sandbox = Sandbox::new("eq-capacity-real-pending");
    let mut owner = owner(&sandbox, document());
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, token);
    owner.eq_retire_candidate(c::DspState::Superseded);
    let token = owner.eq_reserve_preparation().unwrap();
    let runtime = &mut owner.eq_runtime.compiler;
    let service = runtime.service.as_ref().unwrap();
    service.capacity(false);
    // Exercise the original worker's real pending queue under blocked capacity.
    let shared = service.shared.clone();
    let context = runtime.contexts[0].clone().unwrap();
    let profile = runtime.intent_profile.clone().unwrap();
    let intent = runtime.intent.unwrap();
    let key = context.key(token, &owner.view.eq.saved, &profile, intent.revision);
    // A real job is submitted while capacity remains false; no descriptor lease
    // or render owner is fabricated and no timer is used as a completion fence.
    runtime.next_job += 1;
    let job = Job {
        id: c::CompileJobId::new(runtime.next_job).unwrap(),
        role: EqSegmentRole::Current,
        intent,
        processing_intent: runtime.processing_intent.unwrap(),
        key: key.clone(),
        profile,
        context,
        source: None,
    };
    runtime.service.as_mut().unwrap().submit(job);
    runtime.service.as_ref().unwrap().capacity(false);
    {
        let queue = shared.queue.lock().unwrap();
        assert_eq!(queue.pending.as_ref().unwrap().key, key);
        assert!(queue.active.is_none() && queue.result.is_none());
    }
    runtime.service.as_ref().unwrap().capacity(true);
    wait(|| {
        shared
            .queue
            .lock()
            .unwrap()
            .result
            .as_ref()
            .is_some_and(|r| r.job.key == key)
    });
    owner.eq_close_compiler();
}
