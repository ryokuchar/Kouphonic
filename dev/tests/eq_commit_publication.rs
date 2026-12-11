//! GPL-3.0-only. Deterministic CAS/publication ordering; no timing measurement.
use super::*;

#[test]
fn post_cas_pause_keeps_prior_audio_until_full_intent_observed() {
    let sandbox = Sandbox::new("eq-post-cas-publication");
    let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
    let drain = render::select_probe::attach(
        &mut paced.renderer,
        owner.eq_runtime.compiler.lane.as_mut().unwrap(),
    );
    let origin = paced.origin;
    let prior = owner.eq_runtime.compiler.intent.unwrap();
    let old = owner.view.eq.applied.as_ref().unwrap().key.clone();
    let token = edit(&mut owner, &application, -0.5);
    let key = owner
        .eq_runtime
        .compiler
        .live_pending
        .as_ref()
        .unwrap()
        .key
        .clone();
    paced.step();
    assert_eq!(phase(&owner), LivePhase::Granted);
    let gate = Arc::new(live_reservation::CommitGate::default());
    owner.eq_runtime.compiler.commit_gate = Some(gate.clone());
    let join = std::thread::spawn(move || {
        owner.eq_live_reservation_tick();
        owner
    });
    gate.reached();
    let observed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_eq!(
            application.try_command(Command::Stop),
            Err(CommandAdmission::Busy)
        );
        let before = paced.out.frames;
        paced.step(); // actual R selection plus a successful fake-native old write
        assert!(paced.out.frames > before);
        let (active, waiting) = paced.renderer.live_fixture_owner_keys();
        assert_eq!(active.as_ref(), Some(&old));
        assert_eq!(
            waiting.as_ref(),
            Some(&key),
            "CAS winner must wait, not be rejected as stale against prior desire"
        );
    }));
    gate.release();
    let mut owner = join.join().unwrap();
    owner.eq_runtime.compiler.commit_gate = None;
    if let Err(panic) = observed {
        close(owner, paced);
        std::panic::resume_unwind(panic);
    }
    assert_ne!(owner.eq_runtime.compiler.intent, Some(prior));
    assert_eq!(
        owner.eq_runtime.compiler.intent.unwrap().revision,
        key.dsp_revision
    );
    settle(&mut owner, &mut paced);
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, key);
    assert_eq!(
        state(&owner, token).unwrap().dsp_state,
        Some(c::DspState::Applied)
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
    close(owner, paced);
    assert_once(drain.finish(origin), &old, &key);
}

fn assert_once(trace: serde_json::Value, old: &c::DspKey, new: &c::DspKey) {
    let rows = trace["records"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r["event"] == "reply_enqueue"
                && r["receipt_state"] == "Applied"
                && r["receipt_token"] == new.token.get())
            .count(),
        1
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r["event"] == "reply_enqueue"
                && r["receipt_state"] == "Superseded"
                && r["receipt_token"] == old.token.get()
                && r["returned_owner"] == true)
            .count(),
        1
    );
    assert!(!rows.iter().any(|r| r["event"] == "select_reject"
        && r["reason"] == "StaleLatest"
        && r["waiting"]["token"] == new.token.get()));
}

#[test]
fn revision_visible_but_full_intent_backpressured_keeps_cas_winner_inaudible() {
    let sandbox = Sandbox::new("eq-full-publication-backpressure");
    let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
    let drain = render::select_probe::attach(
        &mut paced.renderer,
        owner.eq_runtime.compiler.lane.as_mut().unwrap(),
    );
    let origin = paced.origin;
    let prior = owner.eq_runtime.compiler.intent.unwrap();
    let old = owner.view.eq.applied.as_ref().unwrap().key.clone();
    edit(&mut owner, &application, -0.5);
    paced.step();
    let key = owner
        .eq_runtime
        .compiler
        .live_pending
        .as_ref()
        .unwrap()
        .key
        .clone();
    owner
        .eq_runtime
        .compiler
        .lane
        .as_mut()
        .unwrap()
        .live_fixture_pending_intent(prior);
    owner.eq_live_reservation_tick();
    assert_eq!(phase(&owner), LivePhase::Committed);
    assert_eq!(
        owner.eq_runtime.compiler.intent.unwrap().revision,
        key.dsp_revision
    );
    assert_eq!(
        owner.eq_runtime.compiler.published_intent.unwrap().1,
        prior,
        "full control message push was Busy"
    );
    paced.step(); // prior message drains, but no I retry/full N publication yet
    assert_eq!(
        paced.renderer.live_fixture_owner_keys(),
        (Some(old.clone()), Some(key.clone()))
    );
    assert_eq!(
        phase(&owner),
        LivePhase::Committed,
        "not consumed solely from the revision atomic"
    );
    service(&mut owner); // exact full stamp retries through original producer
    settle(&mut owner, &mut paced);
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, key);
    close(owner, paced);
    assert_once(drain.finish(origin), &old, &key);
}

#[test]
fn genuinely_greater_admitted_revision_keeps_existing_stale_rejection() {
    let sandbox = Sandbox::new("eq-committed-newer-revision");
    let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
    let prior = owner.eq_runtime.compiler.intent.unwrap();
    let old = owner.view.eq.applied.as_ref().unwrap().key.clone();
    let token = edit(&mut owner, &application, -0.5);
    paced.step();
    owner
        .eq_runtime
        .compiler
        .lane
        .as_mut()
        .unwrap()
        .live_fixture_pending_intent(prior);
    owner.eq_live_reservation_tick();
    paced.step();
    let admitted = owner.eq_runtime.compiler.intent.unwrap();
    let newer = c::IntentStamp {
        revision: c::DspRevision::new(admitted.revision.get() + 1).unwrap(),
        ..admitted
    };
    // A distinct genuinely greater admitted transport intent, through the real
    // Port publication API. This is a bounded protocol control, not a factory
    // claim that overlapping EQ edits are themselves qualified.
    owner
        .eq_runtime
        .compiler
        .lane
        .as_mut()
        .unwrap()
        .desire_intent(newer)
        .unwrap();
    paced.step();
    owner.eq_render_replies();
    assert_eq!(
        state(&owner, token).unwrap().dsp_state,
        Some(c::DspState::Superseded)
    );
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, old);
    assert!(owner.eq_runtime.compiler.live_pending.is_none());
    close(owner, paced);
}

#[test]
fn newer_public_saved_edit_does_not_falsely_supersede_winning_admitted_revision() {
    let sandbox = Sandbox::new("eq-committed-newer-saved");
    let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
    edit(&mut owner, &application, -0.5);
    paced.step();
    owner.eq_live_reservation_tick();
    let winning = owner
        .eq_runtime
        .compiler
        .live_pending
        .as_ref()
        .unwrap()
        .key
        .clone();
    let intent = owner.eq_runtime.compiler.intent;
    let newer = topology_edit(&mut owner, &application, -0.75);
    assert!(owner.view.eq.saved.revision > winning.document_revision);
    assert_eq!(state(&owner, newer).unwrap().phase, EqOperationPhase::Saved);
    assert_ne!(owner.view.eq.applied.as_ref().unwrap().key, winning);
    assert_eq!(owner.eq_runtime.compiler.intent, intent);
    wait(|| {
        paced.step();
        service(&mut owner);
        owner.view.eq.applied.as_ref().is_some_and(|a| a.key == winning)
    });
    assert_eq!(owner.eq_runtime.compiler.intent, intent);
    close(owner, paced);
}

#[test]
fn close_at_post_cas_barrier_and_stop_after_it_preserve_commit_and_original_cleanup() {
    for close_at_barrier in [true, false] {
        let sandbox = Sandbox::new(if close_at_barrier {
            "eq-cas-close"
        } else {
            "eq-cas-stop"
        });
        let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
        let old = owner.view.eq.applied.as_ref().unwrap().key.clone();
        edit(&mut owner, &application, -0.5);
        paced.step();
        let key = owner
            .eq_runtime
            .compiler
            .live_pending
            .as_ref()
            .unwrap()
            .key
            .clone();
        let gate = Arc::new(live_reservation::CommitGate::default());
        owner.eq_runtime.compiler.commit_gate = Some(gate.clone());
        let join = std::thread::spawn(move || {
            owner.eq_live_reservation_tick();
            owner
        });
        gate.reached();
        if close_at_barrier {
            application.request_close();
        }
        let observed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            paced.step();
            assert_eq!(
                paced.renderer.live_fixture_owner_keys(),
                (Some(old.clone()), Some(key.clone()))
            );
        }));
        gate.release();
        let mut owner = join.join().unwrap();
        owner.eq_runtime.compiler.commit_gate = None;
        if let Err(panic) = observed {
            close(owner, paced);
            std::panic::resume_unwind(panic);
        }
        if !close_at_barrier {
            application.try_command(Command::Stop).unwrap();
        }
        assert_eq!(
            owner.eq_runtime.compiler.intent.unwrap().revision,
            key.dsp_revision,
            "postcommit cancellation never undoes admitted truth"
        );
        assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, old);
        assert!(
            owner.eq_runtime.compiler.live_pending.is_some(),
            "cancel alone is not R return"
        );
        close(owner, paced); // original request/quiesce/destroy/proof, no winning native Applied
    }
}
