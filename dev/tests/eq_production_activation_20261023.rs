//! GPL-3.0-only. Real production registries; no Application admission probe.
//! Original SQL/provider/decoder/compiler/render owners, deterministic output.
use super::*;

#[test]
fn production_registry_fresh_start_then_live_edit_applies_exact_keys() {
    let scenario = Scenario::new(false);
    scenario.clock_ceiling.store(4800, Ordering::Release);
    let f = Fixture::configured(scenario.clone(), false, None, Some(true));
    f.play();
    let first = f.applied(0).eq.applied.unwrap();
    assert!(first.accepted_span.matches(&first.key));
    scenario.wait(|| (scenario.output[0].count(probe::REFILL) > 0).then_some(()));
    order(&scenario, 0);
    let saved = f.save(c::ProfileAction::SetPoint {
        profile: first.key.profile_id,
        point: f
            .view(|_| true)
            .eq
            .saved
            .active_profile()
            .unwrap()
            .points
            .as_slice()[0]
            .id,
        field: c::PointField::Gain,
        value: -4.0,
    });
    // Leave enough running output for the live transition without racing EOF.
    scenario.clock_ceiling.store(72000, Ordering::Release);
    let v = f.view(|v| {
        v.eq.applied
            .as_ref()
            .is_some_and(|a| a.key.document_revision == saved)
    });
    let applied = v.eq.applied.unwrap();
    assert!(v.eq.deferred.is_none());
    assert_eq!(applied.key.identity, first.key.identity);
    assert_eq!(applied.key.source, first.key.source);
    assert!(applied.key.dsp_revision > first.key.dsp_revision);
    assert!(applied.accepted_span.matches(&applied.key));
    assert!(applied.accepted_span.span.start > first.accepted_span.span.start);
    assert!(
        scenario.bindings.lock().unwrap().is_empty(),
        "no injected qualification"
    );
    f.finish(false);
}

#[test]
fn production_general_startup_applies_saved_filters_on_a_different_endpoint() {
    admission::assert_production_registry_mismatch_controls();
    let scenario = Scenario::new(false);
    let f = Fixture::configured(scenario.clone(), false, None, Some(false));
    let saved = f.view(|_| true).eq.saved.revision;
    f.play();
    let v = f.applied(0);
    let applied = v.eq.applied.unwrap();
    assert_eq!(v.eq.saved.revision, saved);
    assert_eq!(applied.key.document_revision, saved);
    assert!(applied.accepted_span.matches(&applied.key));
    assert!(v.eq.deferred.is_none());
    assert!(scenario.bindings.lock().unwrap().is_empty());
    f.finish(false);
}

fn disable_filters(f: &Fixture) -> c::ProfileId {
    let profile = f.view(|_| true).eq.saved.active_profile_id;
    f.save(c::ProfileAction::SetEqEnabled {
        profile,
        enabled: false,
    });
    profile
}

#[test]
fn production_general_neutral_f32_confirms_dry_start_without_filter_applied() {
    let scenario = Scenario::new(false);
    let f = Fixture::configured_with_bits(scenario.clone(), false, None, Some(false), 32, true);
    let profile = disable_filters(&f);
    f.save(c::ProfileAction::SetReplayGainMode {
        profile,
        mode: c::ReplayGainMode::Disabled,
    });
    f.save(c::ProfileAction::SetPreamp {
        profile,
        branch: c::PreampBranch::WithoutGain,
        value: c::PreampDb::new(0.0).unwrap(),
    });
    // These saved values are inert with RG disabled. Saved nonzero filter
    // points are also inert with EQ disabled; no UI-only flatness shortcut.
    f.save(c::ProfileAction::SetPreamp {
        profile,
        branch: c::PreampBranch::Applied,
        value: c::PreampDb::new(-7.0).unwrap(),
    });
    f.save(c::ProfileAction::SetTargetLoudness {
        profile,
        target: c::TargetLoudness::Minus23Lufs,
    });
    let saved = f.view(|_| true).eq.saved.clone();
    f.play();
    let view = f.settled_processing(0);
    let observation = view.eq.processing_applied.unwrap();
    assert_eq!(observation.intent().stamp().document, saved.revision);
    assert_eq!(
        observation.phase(),
        c::ProcessingSpanPhase::SettledNewOnly(c::ProcessingMode::ScalarOnly)
    );
    scenario.wait(|| (scenario.output[0].count(probe::REFILL) > 0).then_some(()));
    assert_eq!(
        scenario.opens.lock().unwrap()[0].input_native,
        crate::pcm::NativeSample::F32
    );
    order(&scenario, 0);
    assert_eq!(view.eq.saved, saved);
    assert!(view.eq.applied.is_none());
    assert!(view.eq.gains.applied().is_none());
    assert!(view.eq.coefficients.applied.is_none());
    assert!(scenario.bindings.lock().unwrap().is_empty());
    f.finish(false);
}

#[test]
fn production_general_startup_confirms_gain_without_reporting_filters_applied() {
    for processing in 0..3 {
        let scenario = Scenario::new(false);
        let f =
            Fixture::configured_with_bits(scenario.clone(), false, None, Some(false), 32, false);
        let profile = disable_filters(&f);
        if processing != 0 {
            f.save(c::ProfileAction::SetPreamp {
                profile,
                branch: c::PreampBranch::WithoutGain,
                value: c::PreampDb::new(0.0).unwrap(),
            });
            f.save(if processing == 1 {
                c::ProfileAction::SetReplayGainMode {
                    profile,
                    mode: c::ReplayGainMode::Track,
                }
            } else {
                c::ProfileAction::SetSuppression {
                    profile,
                    enabled: true,
                }
            });
        }
        let saved = f.view(|_| true).eq.saved.clone();
        f.play();
        let view = f.settled_processing(0);
        let observation = view.eq.processing_applied.unwrap();
        assert_eq!(view.eq.saved, saved);
        assert_eq!(observation.intent().stamp().document, saved.revision);
        assert_eq!(
            observation.phase(),
            c::ProcessingSpanPhase::SettledNewOnly(c::ProcessingMode::ScalarOnly)
        );
        assert!(view.eq.applied.is_none());
        assert!(view.eq.coefficients.applied.is_none());
        assert!(scenario.bindings.lock().unwrap().is_empty());
        f.finish(false);
    }
}

#[test]
fn production_general_startup_applies_f32_filters_on_a_different_endpoint() {
    let scenario = Scenario::new(false);
    let f = Fixture::configured_with_bits(scenario.clone(), false, None, Some(false), 32, false);
    f.play();
    let view = f.applied(0);
    let applied = view.eq.applied.unwrap();
    assert_eq!(applied.key.precision, crate::pcm::Precision::F32);
    assert!(applied.accepted_span.matches(&applied.key));
    assert!(scenario.bindings.lock().unwrap().is_empty());
    f.finish(false);
}

#[test]
fn production_registry_named_default_saves_once_and_rechecks_explicit_start() {
    for bits in [32, 64] {
        let scenario = Scenario::new(false);
        scenario.clock_ceiling.store(4800, Ordering::Release);
        let f =
            Fixture::configured_with_bits(scenario.clone(), false, None, Some(true), bits, false);
        let old = disable_filters(&f);
        f.save(c::ProfileAction::SetReplayGainMode {
            profile: old,
            mode: c::ReplayGainMode::Disabled,
        });
        f.save(c::ProfileAction::SetPreamp {
            profile: old,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(0.).unwrap(),
        });
        f.play();
        let initial = f.settled_processing(0);
        let before = initial.eq.saved;
        let original = initial.eq.processing_applied.unwrap();
        assert_eq!(original.intent().stamp().document, before.revision);
        assert!(initial.eq.applied.is_none());
        let revision = f.save(c::ProfileAction::NewNamed {
            name: c::ProfileName::new("Named playback default").unwrap(),
        });
        scenario.clock_ceiling.store(72000, Ordering::Release);
        let updated = f.view(|v| {
            v.eq.deferred.is_some_and(|d| d.document == revision)
                || v.eq.processing_applied.is_some_and(|observation| {
                    observation.intent().stamp().document == revision
                        && observation.content().identity() == original.content().identity()
                })
        });
        assert_eq!(revision.get(), before.revision.get() + 1);
        assert_eq!(
            updated.eq.saved.profiles.as_slice()[0],
            before.profiles.as_slice()[0]
        );
        let created = updated.eq.saved.active_profile().unwrap();
        assert_ne!(created.id, old);
        assert_eq!(created.rg_mode, c::ReplayGainMode::TrackFallbackAlbum);
        assert!(!created.is_source_independent_passthrough());
        let id = created.id;
        f.command(|| Command::Stop);
        f.view(|v| {
            v.playback.as_ref().is_some_and(|p| {
                p.state == crate::playback::device::DeviceState::Stopped && p.worker_completed
            })
        });
        f.play();
        let applied = f.settled_processing(1).eq.processing_applied.unwrap();
        assert_eq!(applied.intent().stamp().profile, id);
        assert_eq!(applied.intent().stamp().document, revision);
        assert_eq!(
            applied.phase(),
            c::ProcessingSpanPhase::SettledNewOnly(c::ProcessingMode::ScalarOnly)
        );
        assert!(scenario.bindings.lock().unwrap().is_empty());
        f.finish(false);
    }
}

#[test]
fn production_registry_rejected_start_corrected_saved_same_track_activation() {
    let scenario = Scenario::new(false);
    scenario.fail_write.store(true, Ordering::Release);
    let f = Fixture::configured_with_bits(scenario.clone(), false, None, Some(true), 32, false);
    let profile = disable_filters(&f);
    f.save(c::ProfileAction::SetPreamp {
        profile,
        branch: c::PreampBranch::WithoutGain,
        value: c::PreampDb::new(-3.0).unwrap(),
    });
    f.play();
    let failed = f.failed();
    let first_generation = failed.playback.as_ref().unwrap().generation;
    f.no_start(0);
    assert!(scenario.output[0].write_failed.load(Ordering::Acquire));
    let corrected = f.save(c::ProfileAction::SetReplayGainMode {
        profile,
        mode: c::ReplayGainMode::Disabled,
    });
    let saved = f
        .view(|v| v.eq.saved.revision == corrected)
        .eq
        .saved
        .clone();
    let page = failed.page.as_ref().unwrap().stamp();
    let track = failed.selected.unwrap();
    scenario.fail_write.store(false, Ordering::Release);
    f.command(|| Command::Activate { track, stamp: page });
    let retried = f.settled_processing(1);
    assert!(retried.playback.as_ref().unwrap().generation > first_generation);
    assert_eq!(
        scenario.output[1].count(probe::START),
        1,
        "same-track activation did not start: {:?}",
        retried.error
    );
    assert_eq!(retried.eq.saved, saved);
    assert!(retried.eq.deferred.is_none());
    assert_eq!(scenario.output[1].count(probe::BARRIER), 1);
    let applied = retried.eq.processing_applied.unwrap();
    assert_eq!(applied.intent().stamp().document, corrected);
    assert_eq!(scenario.output[0].count(probe::CLOSE), 1);
    assert!(scenario.bindings.lock().unwrap().is_empty());
    f.finish(false);
}

#[test]
fn production_registry_factory_defaults_apply_proved_integer_and_float_startup() {
    for (bits, integer) in [(16, true), (24, true), (32, false), (64, false)] {
        let scenario = Scenario::new(false);
        let f = Fixture::factory_defaults(scenario.clone(), bits, integer);
        let saved = f.view(|_| true).eq.saved.clone();
        f.play();
        let applied = f.settled_processing(0).eq;
        let observation = applied.processing_applied.unwrap();
        assert_eq!(observation.intent().stamp().profile, saved.active_profile_id);
        assert_eq!(observation.intent().stamp().document, saved.revision);
        assert_eq!(
            observation.phase(),
            c::ProcessingSpanPhase::SettledNewOnly(c::ProcessingMode::ScalarOnly)
        );
        assert_eq!(
            applied.processing_applied_key.unwrap().precision,
            if bits == 64 {
                crate::pcm::Precision::F64
            } else {
                crate::pcm::Precision::F32
            }
        );
        assert!(scenario.bindings.lock().unwrap().is_empty());
        f.finish(false);
    }
}

#[test]
fn production_registry_failed_start_after_write_retains_continuity_intent() {
    let scenario = Scenario::new(false);
    scenario.fail_start.store(true, Ordering::Release);
    let f = Fixture::configured(scenario.clone(), false, None, Some(true));
    f.play();
    f.failed();
    let first = f.applied(0).eq.applied.unwrap();
    assert_eq!(scenario.output[0].count(probe::WRITE), 1);
    let profile = disable_filters(&f);
    f.save(c::ProfileAction::SetReplayGainMode {
        profile,
        mode: c::ReplayGainMode::Disabled,
    });
    let revision = f.save(c::ProfileAction::SetPreamp {
        profile,
        branch: c::PreampBranch::WithoutGain,
        value: c::PreampDb::new(0.0).unwrap(),
    });
    f.view(|v| {
        v.eq.saved.revision == revision
            && v.eq.deferred.is_some_and(|status| status.document == revision)
            && v.eq.applied.as_ref().is_some_and(|value| value.key == first.key)
    });
    scenario.fail_start.store(false, Ordering::Release);
    f.play();
    let resumed = f.applied(1);
    assert_eq!(resumed.eq.saved.revision, revision);
    assert_eq!(
        resumed.eq.applied.as_ref().unwrap().key.document_revision,
        first.key.document_revision
    );
    assert_eq!(scenario.output[1].count(probe::BARRIER), 1);
    f.finish(false);
}

#[test]
fn production_registry_rejected_start_unsafe_cleanup_cannot_capture_saved_retry() {
    let scenario = Scenario::new(false);
    scenario.fail_write.store(true, Ordering::Release);
    scenario.fail_close.store(true, Ordering::Release);
    let f = Fixture::factory_defaults(scenario.clone(), 32, true);
    f.play();
    let failed = f.failed();
    f.no_start(0);
    assert!(scenario.output[0].write_failed.load(Ordering::Acquire));
    assert!(failed.playback.as_ref().unwrap().teardown_failure.is_some());
    let profile = failed.eq.saved.active_profile_id;
    f.save(c::ProfileAction::SetReplayGainMode {
        profile,
        mode: c::ReplayGainMode::Disabled,
    });
    f.play();
    // Public query fences the rejected Play without a sleep or extra playback.
    let query = f.view(|_| true).query_generation;
    f.command(|| Command::Query(Query::new("", Direction::Ascending).unwrap()));
    let blocked = f.view(|v| v.query_generation > query);
    assert!(blocked.error.is_some());
    assert_eq!(scenario.opens.lock().unwrap().len(), 1);
    assert!(blocked.eq.applied.is_none());
    f.finish(true);
}

#[test]
fn production_registry_continuity_rejection_does_not_promise_saved_recapture() {
    let scenario = Scenario::new(false);
    scenario.clock_ceiling.store(4800, Ordering::Release);
    let f = Fixture::configured(scenario.clone(), false, None, Some(true));
    f.play();
    let first = f.applied(0).eq.applied.unwrap();
    let playing = f.view(|v| {
        v.playback.as_ref().is_some_and(|p| {
            p.state == crate::playback::device::DeviceState::Playing
                && p.generation == first.key.identity.output_epoch
                && p.clock_available
                && p.played_position_frames > 0
        })
    });
    let consumed = playing.playback.unwrap().played_position_frames;
    f.command(|| Command::Pause);
    f.view(|v| {
        v.playback.as_ref().is_some_and(|p| {
            p.state == crate::playback::device::DeviceState::Paused
                && p.worker_completed
                && p.output_stop_acknowledged
                && p.played_position_frames >= consumed
        })
    });
    let revision = f.save(c::ProfileAction::SetEqEnabled {
        profile: first.key.profile_id,
        enabled: false,
    });
    assert_ne!(revision, first.key.document_revision);
    // Fail the first write of the replacement output after a real pause.
    scenario.fail_write.store(true, Ordering::Release);
    f.play();
    let failed = f.failed();
    let playback = failed.playback.as_ref().unwrap();
    assert_ne!(playback.generation, first.key.identity.output_epoch);
    let index = scenario.opens.lock().unwrap().iter()
        .position(|open| open.epoch == playback.generation)
        .unwrap_or_else(|| panic!("Replacement output was never opened: {playback:?}"));
    assert!(scenario.output[index].write_failed.load(Ordering::Acquire), "{playback:?}");
    assert_eq!(failed.eq.saved.revision, revision);
    assert_eq!(failed.eq.applied.as_ref().unwrap().key, first.key);
    assert_eq!(scenario.output[index].count(probe::WRITE), 0);
    assert_eq!(scenario.output[index].count(probe::START), 0);
    assert!(scenario.bindings.lock().unwrap().is_empty());
    f.finish(false);
}
