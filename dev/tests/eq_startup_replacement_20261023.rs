//! GPL-3.0-only. Original Application-loop startup replacement controls.
use super::*;

fn edit(f: &Fixture) -> c::DocumentRevision {
    f.save(c::ProfileAction::SetPreamp {
        profile: f.view(|_| true).eq.saved.active_profile_id,
        branch: c::PreampBranch::WithoutGain,
        value: c::PreampDb::new(-9.0).unwrap(),
    })
}

fn replace(before_ready: bool) {
    let scenario = Scenario::new(true);
    scenario.trace_native.store(true, Ordering::Release);
    if before_ready {
        scenario.hold_ready.store(true, Ordering::Release);
    } else {
        scenario.hold_publication.store(true, Ordering::Release);
    }
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    let bit = if before_ready {
        probe::ACTUAL_READY
    } else {
        probe::PUBLICATION_HELD
    };
    scenario.wait(|| scenario.seen(bit).then_some(()));
    f.no_start(0);
    let old_view = f.view(|v| before_ready || v.eq.coefficients.candidate.is_some());
    let old = old_view.eq.saved.revision;
    let old_key = old_view
        .eq
        .coefficients
        .candidate
        .as_ref()
        .map(|v| v.key().clone());
    let generation = scenario.opens.lock().unwrap()[0].epoch;
    let saved = edit(&f);
    assert!(saved > old);
    let expected = f.view(|_| true).eq.saved.clone();
    if !before_ready {
        f.view(|v| {
            v.eq.coefficients
                .candidate
                .as_ref()
                .is_some_and(|c| c.key().document_revision == saved)
        });
    }
    f.no_start(0);
    // Keep the fake endpoint at prefill until the Application observes its
    // successful write. One native transaction can publish several spans.
    scenario.clock_ceiling.store(0, Ordering::Release);
    scenario.release();
    let view = f.view(|v| {
        v.eq.applied
            .as_ref()
            .is_some_and(|a| a.key.document_revision == saved)
            || v.playback.as_ref().is_some_and(|p| p.failure.is_some())
    });
    assert!(
        view.playback.as_ref().unwrap().failure.is_none(),
        "{view:?}"
    );
    let applied = view.eq.applied.as_ref().unwrap();
    let key = applied.key.clone();
    assert_eq!(key.document_revision, saved);
    assert_eq!(key.identity.output_epoch, generation);
    assert_eq!(applied.profile, *expected.active_profile().unwrap());
    assert!(applied.accepted_span.matches(&key));
    let content = view.eq.processing_applied.unwrap().content();
    assert_eq!(content.transaction().sequence().get(), 1);
    assert_eq!(content.content_output(), applied.accepted_span.span);
    assert!(
        applied.accepted_span.span.end().unwrap()
            <= scenario.output[0]
                .first_write_frames
                .load(Ordering::Acquire)
    );
    if let Some(old_key) = old_key {
        assert_eq!(key.identity, old_key.identity);
        assert_eq!(key.source, old_key.source);
        assert_eq!(key.metadata_revision, old_key.metadata_revision);
        assert!(key.dsp_revision > old_key.dsp_revision);
    }
    assert!(view.eq.deferred.is_none());
    assert_eq!(*scenario.bindings.lock().unwrap(), vec![key.clone()]);
    scenario.clock_ceiling.store(u64::MAX, Ordering::Release);
    scenario.release();
    scenario.wait(|| (scenario.output[0].count(probe::REFILL) > 0).then_some(()));
    order(&scenario, 0);
    f.finish(false);
    let trace = scenario.native_trace_json();
    assert_eq!(trace[0]["overflow"], false);
    let rows = trace[0]["rows"].as_array().unwrap();
    let first_write = rows
        .iter()
        .find(|r| r["op"] == "write" && r["successful"] == true)
        .unwrap();
    assert_eq!(
        first_write["values"][0].as_u64(),
        Some(scenario.output[0].first_write_frames.load(Ordering::Acquire)),
        "the original prefill wrote the captured frame count"
    );
}

#[test]
fn startup_edit_before_ready_uses_replacement() {
    replace(true);
}

#[test]
fn startup_edit_after_compilation_uses_replacement() {
    replace(false);
}

#[test]
fn submitted_startup_keeps_original_receipt_and_defers_later_saved() {
    let scenario = Scenario::new(true);
    scenario.hold_adoption.store(true, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    scenario.wait(|| scenario.seen(probe::SUBMITTED).then_some(()));
    f.no_start(0);
    let original = scenario.bindings.lock().unwrap()[0].clone();
    scenario.clock_ceiling.store(4800, Ordering::Release);
    let saved = edit(&f);
    let view = f.view(|v| v.eq.deferred.is_some_and(|d| d.document == saved));
    assert!(view.eq.applied.is_none());
    assert_eq!(*scenario.bindings.lock().unwrap(), vec![original.clone()]);
    scenario.release();
    let view = f.applied(0);
    assert_eq!(view.eq.applied.as_ref().unwrap().key, original);
    assert!(view.eq.deferred.is_some_and(|d| d.document == saved));
    f.command(|| Command::Stop);
    f.view(|v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.output_stop_acknowledged && p.worker_completed)
    });
    f.play();
    let fresh = f.applied(1);
    assert_eq!(
        fresh.eq.applied.as_ref().unwrap().key.document_revision,
        saved
    );
    assert!(fresh.eq.deferred.is_none());
    f.finish(false);
}

#[test]
fn held_replacement_stop_and_close_never_write_or_revive_audio() {
    for close in [false, true] {
        let scenario = Scenario::new(true);
        scenario.hold_publication.store(true, Ordering::Release);
        let f = Fixture::new(scenario.clone(), false);
        f.play();
        scenario.wait(|| scenario.seen(probe::PUBLICATION_HELD).then_some(()));
        let saved = edit(&f);
        f.view(|v| {
            v.eq.coefficients
                .candidate
                .as_ref()
                .is_some_and(|c| c.key().document_revision == saved)
        });
        f.no_start(0);
        if close {
            f.app().request_close();
            scenario.wait(|| f.app().is_finished().then_some(()));
        } else {
            f.command(|| Command::Stop);
            f.view(|v| {
                v.playback
                    .as_ref()
                    .is_some_and(|p| p.output_stop_acknowledged && p.worker_completed)
            });
            scenario.release();
            let old = f.view(|_| true).query_generation;
            f.command(|| Command::Query(Query::new("", Direction::Ascending).unwrap()));
            f.view(|v| v.query_generation > old);
        }
        f.no_start(0);
        f.finish(false);
        let bindings = scenario.bindings.lock().unwrap();
        assert!(bindings.is_empty(), "close={close}, unexpected startup bindings: {bindings:?}");
        assert_eq!(scenario.output[0].count(probe::WRITE), 0);
        assert_eq!(scenario.output[0].count(probe::START), 0);
    }
}
