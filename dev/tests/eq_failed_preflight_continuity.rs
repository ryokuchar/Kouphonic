//! Original worker result failure injection; actual durable save/R/native flow.
use super::*;

#[test]
fn failed_newer_preflight_keeps_internal_continuity_until_explicit_new_start() {
    let sandbox = Sandbox::new("eq-failed-preflight-continuity");
    let (mut owner, mut rig, old_key) = started(&sandbox);
    let app = app(&owner);
    let admitted = owner.eq_runtime.compiler.intent.unwrap();
    let applied = owner.view.eq.applied.as_ref().unwrap().clone();
    let first = topology_edit(&mut owner, &app, -0.5);
    wait(|| {
        service(&mut owner);
        owner.view.eq.deferred.is_some()
    });
    assert!(owner.eq_runtime.compiler.saved_requires_new_start);
    app.try_take_eq_result(first).unwrap().unwrap();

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
    let failed = topology_edit(&mut owner, &app, -0.75);
    wait(|| gate.reached.load(Ordering::Acquire));
    assert!(
        owner.view.eq.deferred.is_none(),
        "displaying a fresh attempt is separate from continuity protection"
    );
    assert!(owner.eq_runtime.compiler.saved_requires_new_start);
    drop(hold);
    let shared = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .clone();
    wait(|| shared.queue.lock().unwrap().result.is_some());
    let failed_key = {
        let mut queue = shared.queue.lock().unwrap();
        let result = queue.result.as_mut().unwrap();
        assert_eq!(result.job.key.token, failed);
        assert!(
            result.result.is_ok(),
            "actual original worker completed numerical work"
        );
        // Replace only this exact original completion with a worker allocation
        // failure. This tests the real consumer error branch, not an OOM claim.
        result.result = Err(p::DspError::Allocation);
        result.job.key.clone()
    };
    service(&mut owner);
    assert!(owner.eq_runtime.compiler.preflight.is_none());
    assert!(
        owner.view.eq.deferred.is_none(),
        "a numerical failure must not become policy deferral"
    );
    let failure = owner.view.eq.dsp.as_ref().unwrap().clone();
    assert_eq!(failure.key, failed_key);
    assert_eq!(failure.state, c::DspState::Rejected);
    assert!(owner.view.eq.audio_message.contains("Allocation"));
    assert!(owner.eq_runtime.compiler.saved_requires_new_start);
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    let jobs = owner.eq_runtime.compiler.next_job;
    for _ in 0..3 {
        owner
            .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), false)
            .unwrap()
            .unwrap();
        rig.step(&mut owner);
        assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
        assert_eq!(
            owner.eq_runtime.compiler.next_job, jobs,
            "continuity must not compile unadmitted Saved"
        );
        assert!(owner.eq_runtime.compiler.saved_requires_new_start);
        assert_eq!(owner.view.eq.dsp.as_ref().unwrap().key, failed_key);
        assert!(Arc::ptr_eq(
            owner.view.eq.applied.as_ref().unwrap(),
            &applied
        ));
    }
    // Old prospective success/failure cannot clear protection or replace a
    // newer marker, even when it still names the same actual source/output.
    app.try_take_eq_result(failed).unwrap().unwrap();
    let hold = gate.arm();
    let latest = topology_edit(&mut owner, &app, -1.0);
    wait(|| gate.reached.load(Ordering::Acquire));
    assert!(
        !owner.eq_preflight_matches(&failed_key),
        "a stale key has no commit capability"
    );
    owner.eq_publish_compile(
        failed_key.clone(),
        c::DspState::Rejected,
        Some(c::DspReason::UnsafeCombination),
        "Obsolete failure",
    );
    assert!(owner.eq_runtime.compiler.preflight.is_some());
    assert!(owner.eq_runtime.compiler.saved_requires_new_start);
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    assert_eq!(
        owner.eq_runtime.compiler.published_intent.unwrap().1,
        admitted
    );
    drop(hold);
    wait(|| {
        service(&mut owner);
        owner.view.eq.deferred.is_some()
    });
    assert_eq!(
        owner.view.eq.deferred.unwrap().document,
        owner.view.eq.saved.revision
    );
    assert!(owner.eq_runtime.compiler.saved_requires_new_start);
    let saved = owner.view.eq.saved.clone();
    rig.retire_output(&mut owner);
    // Closed admission cannot release the internal latch.
    assert!(owner.eq_startup_setup_with(None, true).unwrap().is_none());
    assert!(owner.eq_runtime.compiler.saved_requires_new_start);
    let setup = owner
        .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), true)
        .unwrap();
    assert!(!owner.eq_runtime.compiler.saved_requires_new_start);
    assert_eq!(
        owner.eq_runtime.compiler.intent.unwrap().document,
        saved.revision
    );
    assert!(owner.eq_runtime.compiler.intent.unwrap().revision > old_key.dsp_revision);
    owner.eq_startup_admitted(setup, 2);
    let ctx = dense_context_for(1, -7.0, 2);
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    ready(&mut owner, initial);
    let key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    let mut fresh = Rig::new(&mut owner, &ctx);
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    for _ in 0..32 {
        fresh.step(&mut owner);
        if owner.view.eq.applied.as_ref().unwrap().key == key {
            break;
        }
    }
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, key);
    assert_eq!(
        owner.view.eq.applied.as_ref().unwrap().profile,
        *saved.active_profile().unwrap()
    );
    assert_eq!(
        owner
            .view
            .eq
            .applied
            .as_ref()
            .unwrap()
            .accepted_span
            .span
            .start,
        0
    );
    assert!(owner.view.eq.deferred.is_none());
    app.try_take_eq_result(latest).unwrap().unwrap();
    fresh.close(&mut owner);
}
