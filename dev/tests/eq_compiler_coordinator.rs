//! I2 ownership/projection controls. No native write or transition qualification.
use super::*;
use crate::{metadata::technical, test_support::Sandbox};
use std::num::NonZeroU32;
use std::time::Instant;
#[path = "eq_owner_failure.rs"]
mod owner_failure;

#[path = "eq_control_work_20261023.rs"]
mod control_improvement;

#[path = "eq_deferred_policy.rs"]
mod deferred_policy;
#[path = "eq_intent_jobs.rs"]
mod intent_jobs;
#[path = "eq_lifecycle_dispatch.rs"]
mod lifecycle_dispatch;
#[path = "eq_live_preflight.rs"]
pub(crate) mod live_preflight;
#[path = "eq_output_retirement.rs"]
mod output_retirement;
#[path = "eq_paused_preparation.rs"]
mod paused_preparation;
#[path = "eq_coefficient_projection.rs"]
mod projection;
#[cfg(not(feature = "application-queue-tests"))]
#[path = "eq_ui_projection_integration.rs"]
mod ui_projection_integration;
#[cfg(not(feature = "application-queue-tests"))]
#[path = "eq_ui_shutdown.rs"]
mod ui_shutdown;

fn wait(mut predicate: impl FnMut() -> bool) {
    let started = Instant::now();
    while !predicate() {
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "I2 owner did not complete"
        );
        thread::yield_now();
    }
}
fn service(owner: &mut Owner) {
    owner.metadata_save_tick();
    owner.eq_tick();
}
fn app(owner: &Owner) -> Application {
    Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    }
}
fn state(owner: &Owner, token: c::OperationToken) -> Option<EqOperationStatus> {
    owner
        .shared
        .eq
        .lock()
        .unwrap()
        .slots
        .iter()
        .flatten()
        .find(|s| s.status.token == token)
        .map(|s| s.status.clone())
}
fn document() -> c::EqDocument {
    let d = c::EqDocument::default();
    let id = d.active_profile_id;
    let d = d
        .apply_action(&c::ProfileAction::AddPoint { profile: id })
        .unwrap();
    let point = d.active_profile().unwrap().points.as_slice()[0].id;
    let d = d
        .apply_action(&c::ProfileAction::SetPoint {
            profile: id,
            point,
            field: c::PointField::Gain,
            value: -3.0,
        })
        .unwrap();
    let d = d
        .apply_action(&c::ProfileAction::SetEqEnabled {
            profile: id,
            enabled: true,
        })
        .unwrap();
    d.apply_action(&c::ProfileAction::SetReplayGainMode {
        profile: id,
        mode: c::ReplayGainMode::Track,
    })
    .unwrap()
}
fn owner(sandbox: &Sandbox, document: c::EqDocument) -> Owner {
    let mut owner = crate::application::tests::owner(sandbox);
    let settings = settings::Settings {
        eq: document.clone(),
        ..Default::default()
    };
    settings::save_settings_owned(&owner.paths, &settings, &owner.installation).unwrap();
    owner.initialize_eq_coordinator(document).unwrap();
    owner
}
fn context(marker: u8, gain: f64) -> Arc<EqCompileContext> {
    let facts = technical::Facts {
        format_revision: technical::FORMAT_REVISION,
        object_key: vec![marker; 40],
        file_bytes: 1000,
        modified_ns: 9,
        stream: technical::Stream {
            backend: technical::Backend::Symphonia,
            container: technical::Container::Wave,
            codec: technical::Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: 48000,
            channel_mask: 3,
            native: technical::Native::F64,
            total_kind: technical::TotalKind::Exact,
            total_frames: Some(100),
            trim: technical::Trim::None,
            timebase_num: 1,
            timebase_den: 48000,
            capability_revision: 1,
            spec_revision: 1,
        },
    };
    let source = c::SourceVersion::from_facts(&facts).unwrap();
    let empty = c::ClassicScope {
        gain: c::LoudnessKey::Missing,
        peak: c::LoudnessKey::Missing,
        peak_basis: c::PeakBasis::Unknown,
    };
    let captured = Arc::new(c::CapturedLoudness {
        track: crate::query::TrackId::new(i64::from(marker)).unwrap(),
        source: source.clone(),
        metadata_revision: NonZeroU64::new(1),
        availability: c::LoudnessAvailability::Available,
        snapshot: Some(c::LoudnessSnapshot {
            record_version: c::LOUDNESS_RECORD_VERSION,
            parser_policy: NonZeroU32::new(1).unwrap(),
            source,
            track: c::ClassicScope {
                gain: c::LoudnessKey::Valid {
                    value: c::ClassicGainDb::new(gain).unwrap(),
                    provenance: c::KeyProvenance {
                        carrier: c::Carrier::Id3v2 { major: 4 },
                        association: c::CarrierAssociation::FileContainer,
                        occurrences: 1,
                    },
                },
                ..empty
            },
            album: empty,
            r128_track: c::LoudnessKey::Missing,
            r128_album: c::LoudnessKey::Missing,
            opus_header_q78: None,
            observed_header_policy: None,
        }),
    });
    let identity = crate::pcm::Identity {
        source: u128::from(marker),
        stream: 0,
        source_generation: 1,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: 1,
        segment: u64::from(marker),
        handoff_ticket: 0,
    };
    // Deliberately native F64 fixture, never an automatic widening fallback.
    let layout = crate::pcm::Layout::from_mask(3).unwrap();
    let matrix =
        crate::pcm::Matrix::<f64>::new(layout, layout, crate::pcm::IncludeLfe::Off).unwrap();
    Arc::new(
        EqCompileContext::from_matrix(
            captured,
            None,
            None,
            identity,
            &matrix,
            48000,
            NonZeroU64::new(u64::from(marker)).unwrap(),
            64,
        )
        .unwrap(),
    )
}
fn install(owner: &mut Owner, role: EqSegmentRole, ctx: Arc<EqCompileContext>) {
    owner
        .eq_set_compile_context(role, ctx, EQ_COMPILER_WORK_BYTES)
        .unwrap();
}
fn saved(owner: &mut Owner, app: &Application, action: c::ProfileAction) -> c::OperationToken {
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

    let path = owner.paths.settings_path().to_owned();
    let original = std::fs::read(&path).unwrap();
    let saved = owner.view.eq.saved.clone();
    let submit = |owner: &mut Owner| {
        let token = app
            .try_eq_action(action.clone(), owner.view.eq.desired.revision)
            .unwrap();
        wait(|| {
            service(owner);
            state(owner, token).is_some_and(|s| s.phase.terminal())
        });
        state(owner, token).unwrap()
    };
    let mut result = submit(owner);
    if result.phase == EqOperationPhase::Rejected
        && result.failure == Some(c::SaveFailure::Storage)
        && owner.shared.eq.lock().unwrap().settings_os_rejection.take()
            == Some((result.token, ERROR_ACCESS_DENIED as i32))
    {
        assert_eq!(std::fs::read(path).unwrap(), original);
        assert_eq!(owner.view.eq.saved, saved);
        let rejected = app.try_take_eq_result(result.token).unwrap().unwrap();
        eprintln!("Confirmed Windows settings denial for {:?}; submitting a fresh edit", rejected.token);
        result = submit(owner);
        assert_ne!(result.token, rejected.token);
    }
    assert_eq!(result.phase, EqOperationPhase::Saved, "{result:?}");
    result.token
}
fn prepared(owner: &mut Owner, token: c::OperationToken) {
    wait(|| {
        service(owner);
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .is_some_and(|r| r.key.token == token)
    });
    assert_eq!(
        owner.view.eq.dsp.as_ref().unwrap().reason,
        Some(c::DspReason::PrimingUnqualified)
    );
    assert!(owner.eq_runtime.compiler.lane.is_none());
}
fn preamp(id: c::ProfileId, db: f64) -> c::ProfileAction {
    c::ProfileAction::SetPreamp {
        profile: id,
        branch: c::PreampBranch::Applied,
        value: c::PreampDb::new(db).unwrap(),
    }
}

#[test]
fn saved_ui_receipt_keeps_compiler_owner_and_four_slot_capacity() {
    let sandbox = Sandbox::new("i2-four-owners");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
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
    let id = owner.view.eq.saved.active_profile_id;
    let first = saved(&mut owner, &app, preamp(id, 2.0));
    wait(|| gate.reached.load(Ordering::Acquire));
    let receipt = app.try_take_eq_result(first).unwrap().unwrap();
    assert!(receipt.owners_pending);
    assert!(app.try_take_eq_result(first).unwrap().is_none());
    assert!(state(&owner, first).unwrap().owners_pending);
    let action = preamp(id, 2.0); // actual no-op; its terminal reply still reserves
    let tokens: Vec<_> = (0..3)
        .map(|_| {
            app.try_eq_action(action.clone(), owner.view.eq.saved.revision)
                .unwrap()
        })
        .collect();
    owner.eq_tick();
    assert_eq!(
        app.try_eq_action(action.clone(), owner.view.eq.saved.revision),
        Err(CommandAdmission::Full)
    );
    drop(hold);
    prepared(&mut owner, first);
    assert!(state(&owner, first).unwrap().owners_pending);
    assert!(owner.view.eq.applied.is_none());
    assert_eq!(owner.epoch, 0);
    assert_eq!(owner.shared.latest_action.load(Ordering::Acquire), 0);
    for token in tokens {
        assert_eq!(
            app.try_take_eq_result(token).unwrap().unwrap().phase,
            EqOperationPhase::NoChange
        );
    }
    owner.eq_retire_candidate(c::DspState::Interrupted);
    assert!(state(&owner, first).is_none());
    assert!(owner.eq_runtime.compiler.service.as_ref().unwrap().idle());
}

#[test]
fn active_cancel_and_latest_pending_retire_actual_owners_without_stale_labels() {
    let sandbox = Sandbox::new("i2-latest");
    let mut owner = owner(&sandbox, document());
    wait(|| {
        owner.metadata_save_tick();
        owner.view.fields.actions_current()
    });
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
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
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    let id = owner.view.eq.saved.active_profile_id;
    let second = saved(
        &mut owner,
        &app,
        c::ProfileAction::SetTargetLoudness {
            profile: id,
            target: c::TargetLoudness::Minus23Lufs,
        },
    );
    app.try_take_eq_result(second).unwrap().unwrap();
    let third = saved(&mut owner, &app, preamp(id, 2.0));
    assert!(
        state(&owner, second).is_none(),
        "superseded pending owner really returned"
    );
    assert!(
        state(&owner, first).unwrap().owners_pending,
        "cancel request is not completion"
    );
    assert_eq!(owner.view.eq.dsp.as_ref().unwrap().key.token, third);
    drop(hold);
    prepared(&mut owner, third);
    assert!(state(&owner, first).is_none());
    let ready = owner.eq_runtime.compiler.ready.as_ref().unwrap();
    assert_eq!(ready.selection.requested_db, -10.0);
    assert_eq!(ready.key.dsp_revision.get(), 3);
    assert_eq!(owner.view.eq.dsp.as_ref().unwrap().key, ready.key);
    assert!(owner.view.eq.applied.is_none());
    app.try_take_eq_result(third).unwrap().unwrap();
    owner.eq_close_compiler();
    assert!(state(&owner, third).is_none());
}

#[test]
fn target_and_preamp_reuse_real_certificates_and_coefficient_design() {
    let sandbox = Sandbox::new("i2-cache");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let ready = owner.eq_runtime.compiler.ready.as_ref().unwrap();
    let (stats, response) = (ready.stats, ready.response.clone());
    assert!(stats.builds > 0 && stats.coefficient_designs > 0);
    let id = owner.view.eq.saved.active_profile_id;
    for action in [
        c::ProfileAction::SetTargetLoudness {
            profile: id,
            target: c::TargetLoudness::Minus23Lufs,
        },
        preamp(id, 2.0),
    ] {
        let token = saved(&mut owner, &app, action);
        prepared(&mut owner, token);
        let ready = owner.eq_runtime.compiler.ready.as_ref().unwrap();
        assert_eq!(ready.stats.builds, stats.builds);
        assert_eq!(ready.stats.coefficient_designs, stats.coefficient_designs);
        assert!(
            ready.stats.hits > stats.hits && ready.stats.coefficient_hits > stats.coefficient_hits
        );
        assert_eq!(ready.response, response);
        app.try_take_eq_result(token).unwrap().unwrap();
    }
    assert!(state(&owner, initial).is_none());
    owner.eq_close_compiler();
}

#[test]
fn disabled_or_missing_gain_target_is_saved_without_compiler_work() {
    for missing in [false, true] {
        let sandbox = Sandbox::new("i2-no-target-work");
        let doc = if missing {
            document()
        } else {
            let mut doc = c::EqDocument::default();
            let mut profile = doc.profiles.as_slice()[0].clone();
            profile.rg_mode = c::ReplayGainMode::Disabled;
            doc.profiles = c::BoundedVec::new(vec![profile]).unwrap();
            doc
        };
        let mut owner = owner(&sandbox, doc);
        let app = app(&owner);
        let mut ctx = context(1, -7.0);
        if missing {
            let CaptureSource::Fixture(captured) = &mut Arc::get_mut(&mut ctx).unwrap().capture
            else {
                unreachable!()
            };
            let captured = Arc::get_mut(captured).unwrap();
            captured.availability = c::LoudnessAvailability::Missing;
            captured.snapshot = None;
        }
        install(&mut owner, EqSegmentRole::Current, ctx);
        let id = owner.view.eq.saved.active_profile_id;
        let token = saved(
            &mut owner,
            &app,
            c::ProfileAction::SetTargetLoudness {
                profile: id,
                target: c::TargetLoudness::Minus23Lufs,
            },
        );
        assert_eq!(
            owner
                .view
                .eq
                .saved
                .active_profile()
                .unwrap()
                .target_loudness,
            c::TargetLoudness::Minus23Lufs
        );
        assert_eq!(owner.eq_runtime.compiler.next_job, 0);
        assert!(owner.eq_runtime.compiler.service.as_ref().unwrap().idle());
        wait(|| {
            service(&mut owner);
            !state(&owner, token).unwrap().owners_pending
        });
        app.try_take_eq_result(token).unwrap().unwrap();
    }
}

#[test]
fn default_mode_compiles_track_album_fallback_and_missing_capture_without_changing_saved() {
    for case in 0..3 {
        let sandbox = Sandbox::new("default-rg-captured-scope");
        let doc = c::EqDocument::default();
        let mut owner = owner(&sandbox, doc.clone());
        let mut ctx = context(1, -7.);
        let CaptureSource::Fixture(captured) = &mut Arc::get_mut(&mut ctx).unwrap().capture else {
            unreachable!()
        };
        let captured = Arc::get_mut(captured).unwrap();
        if case == 1 {
            let snapshot = captured.snapshot.as_mut().unwrap();
            snapshot.album = snapshot.track;
            snapshot.track.gain = c::LoudnessKey::Missing;
        } else if case == 2 {
            captured.availability = c::LoudnessAvailability::Missing;
            captured.snapshot = None;
        }
        install(&mut owner, EqSegmentRole::Current, ctx);
        let token = owner
            .eq_prepare_saved_segment(EqSegmentRole::Current)
            .unwrap();
        prepared(&mut owner, token);
        let selection = &owner.eq_runtime.compiler.ready.as_ref().unwrap().selection;
        assert_eq!(
            selection.requested_mode,
            c::ReplayGainMode::TrackFallbackAlbum
        );
        if case == 2 {
            assert!(selection.selected.is_none());
            assert_eq!(selection.requested_db, -10.);
            assert_eq!(selection.preamp_branch, c::PreampBranch::WithoutGain);
        } else {
            let selected = selection.selected.as_ref().unwrap();
            assert_eq!(
                selected.scope,
                if case == 0 {
                    c::GainScope::Track
                } else {
                    c::GainScope::Album
                }
            );
            assert_eq!(selection.requested_db, -7.);
            assert_eq!(selection.preamp_branch, c::PreampBranch::Applied);
        }
        assert_eq!(owner.view.eq.saved.as_ref(), &doc);
        assert!(owner.view.eq.applied.is_none());
        owner.eq_close_compiler();
    }
}

#[test]
fn rejected_save_keeps_prepared_audio_and_does_not_schedule_compile() {
    let sandbox = Sandbox::new("i2-save-refused");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    let before = owner.view.eq.saved.clone();
    let bytes = br#"{"schema_version":4,"preserve":"I2 refused storage"}"#;
    std::fs::write(owner.paths.settings_path(), bytes).unwrap();
    let token = app
        .try_eq_action(preamp(before.active_profile_id, 2.0), before.revision)
        .unwrap();
    wait(|| {
        service(&mut owner);
        state(&owner, token).unwrap().phase == EqOperationPhase::Rejected
    });
    assert_eq!(owner.view.eq.saved, before);
    assert_eq!(owner.eq_runtime.compiler.next_job, 1);
    assert_eq!(owner.eq_runtime.compiler.ready.as_ref().unwrap().key, key);
    assert_eq!(std::fs::read(owner.paths.settings_path()).unwrap(), bytes);
    owner.eq_tick();
    assert_eq!(std::fs::read(owner.paths.settings_path()).unwrap(), bytes);
}

#[test]
fn actual_processing_tuple_refusal_has_no_automatic_precision_fallback() {
    let sandbox = Sandbox::new("i2-tuple-refusal");
    let mut owner = owner(&sandbox, document());
    let mut ctx = context(1, -7.0);
    // Fault injection after valid setup: actual P rejects mismatched matrix width.
    Arc::get_mut(&mut ctx).unwrap().precision = crate::pcm::Precision::F32;
    install(&mut owner, EqSegmentRole::Current, ctx);
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait(|| {
        service(&mut owner);
        state(&owner, token).is_none()
    });
    let reply = owner.view.eq.dsp.as_ref().unwrap();
    assert_eq!(reply.state, c::DspState::Rejected);
    assert_eq!(reply.key.precision, crate::pcm::Precision::F32);
    assert!(owner.eq_runtime.compiler.ready.is_none());
    assert_eq!(owner.eq_runtime.compiler.next_job, 1);
    assert!(owner.view.eq.applied.is_none());
    assert!(owner.view.eq.audio_message.contains("Tuple"));
}

#[test]
fn current_successor_tags_and_actual_retirement_remain_independent() {
    let sandbox = Sandbox::new("i2-two-captures");
    let mut owner = owner(&sandbox, document());
    let a = context(1, -7.0);
    let b = context(2, 2.0);
    install(&mut owner, EqSegmentRole::Current, a.clone());
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, first);
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .unwrap()
            .selection
            .requested_db,
        -7.0
    );
    let second = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    assert_eq!(
        owner.eq_runtime.compiler.ready.as_ref().unwrap().key.token,
        first
    );
    assert!(state(&owner, first).unwrap().owners_pending);
    assert!(owner.eq_promote_compile_successor(b.identity).is_err());
    assert!(owner.eq_retire_compile_segment(a.identity));
    owner.eq_promote_compile_successor(b.identity).unwrap();
    prepared(&mut owner, second);
    assert!(state(&owner, first).is_none());
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .unwrap()
            .selection
            .requested_db,
        2.0
    );
    assert_eq!(
        owner.eq_runtime.compiler.ready.as_ref().unwrap().key.source,
        b.captured().source
    );
    assert!(Arc::ptr_eq(
        owner.eq_runtime.compiler.contexts[0].as_ref().unwrap(),
        &b
    ));
    assert!(owner.eq_runtime.compiler.contexts[1].is_none());
    owner.eq_close_compiler();
    assert!(state(&owner, second).is_none());
}

#[test]
fn retiring_active_context_waits_for_actual_cancellation_and_budget_is_explicit() {
    eprintln!(
        "I fixed work charge={} source work={} compiler runtime={} context={} gain snapshot={} initial refusal={}",
        EQ_COMPILER_WORK_BYTES,
        source_exchange::WORK_BYTES,
        std::mem::size_of::<CompilerRuntime>(),
        std::mem::size_of::<EqCompileContext>(),
        std::mem::size_of::<EqGainSnapshot>(),
        std::mem::size_of::<activation::InitialRefusal>()
    );
    let sandbox = Sandbox::new("i2-context-retire");
    let mut owner = owner(&sandbox, document());
    let ctx = context(1, -7.0);
    assert!(
        owner
            .eq_set_compile_context(
                EqSegmentRole::Current,
                ctx.clone(),
                EQ_COMPILER_WORK_BYTES - 1
            )
            .is_err()
    );
    assert!(owner.eq_runtime.compiler.service.is_none());
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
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
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    assert!(!owner.eq_retire_compile_segment(ctx.identity));
    assert!(owner.eq_runtime.compiler.contexts[0].is_some());
    assert!(state(&owner, token).unwrap().owners_pending);
    assert!(
        owner
            .eq_set_compile_context(
                EqSegmentRole::Current,
                context(3, 0.0),
                EQ_COMPILER_WORK_BYTES
            )
            .is_err()
    );
    drop(hold);
    wait(|| {
        service(&mut owner);
        state(&owner, token).is_none()
    });
    assert!(owner.eq_retire_compile_segment(ctx.identity));
    assert!(owner.eq_runtime.compiler.contexts[0].is_none());
    owner.eq_close_compiler();
    assert!(owner.eq_runtime.compiler.service.is_none());
}

#[test]
fn deleted_applied_snapshot_requires_explicit_span_and_real_owner_return() {
    let sandbox = Sandbox::new("i2-applied-protocol");
    let doc = document();
    let old_id = doc.active_profile_id;
    let doc = doc
        .apply_action(&c::ProfileAction::Duplicate {
            profile: old_id,
            name: c::ProfileName::new("Second").unwrap(),
        })
        .unwrap();
    let doc = doc
        .apply_action(&c::ProfileAction::Select { profile: old_id })
        .unwrap();
    let mut owner = owner(&sandbox, doc);
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let ready = owner.eq_runtime.compiler.ready.as_ref().unwrap();
    let old = Arc::new(c::AppliedProfileSnapshot {
        profile: ready.profile.as_ref().clone(),
        key: ready.key.clone(),
        accepted_span: c::AcceptedOutputSpan {
            output_epoch: NonZeroU64::new(1).unwrap(),
            span: crate::pcm::FrameSpan {
                start: 0,
                frames: 8,
            },
        },
    });
    // Explicit receipt-consumer fixture, not a claimed native acceptance.
    owner.view.eq.applied = Some(old.clone());
    let token = saved(
        &mut owner,
        &app,
        c::ProfileAction::Delete { profile: old_id },
    );
    prepared(&mut owner, token);
    assert!(
        owner
            .view
            .eq
            .saved
            .profiles
            .as_slice()
            .iter()
            .all(|p| p.id != old_id)
    );
    assert!(Arc::ptr_eq(owner.view.eq.applied.as_ref().unwrap(), &old));
    app.try_take_eq_result(token).unwrap().unwrap();
    let candidate = owner.eq_runtime.compiler.ready.take().unwrap();
    let key = candidate.key.clone();
    // Model ownership having moved to R, without opening QualifiedLiveAdmission.
    owner
        .eq_runtime
        .compiler
        .service
        .as_mut()
        .unwrap()
        .release(&key);
    owner.eq_runtime.compiler.render_records[0] = Some(RenderRecord {
        processing_intent: candidate.processing_intent,
        binding: None,
        key: key.clone(),
        preparation: candidate.prepared.preparation_view(),
        profile: candidate.profile,
        coefficients: candidate.coefficients.clone(),
        gains: Some(candidate.gains),
    });
    owner
        .shared
        .eq
        .lock()
        .unwrap()
        .slots
        .iter_mut()
        .flatten()
        .find(|s| s.status.token == token)
        .unwrap()
        .pipeline_owner = PipelineOwner::Render;
    let receipt = render::Receipt {
        token,
        revision: key.dsp_revision,
        identity: key.identity,
        state: c::DspState::Applied,
        span: None,
        reason: None,
    };
    owner.eq_render_reply(render::Reply {
        receipt,
        retired: None,
    });
    assert!(Arc::ptr_eq(owner.view.eq.applied.as_ref().unwrap(), &old));
    let span = c::AcceptedOutputSpan {
        output_epoch: NonZeroU64::new(1).unwrap(),
        span: crate::pcm::FrameSpan {
            start: 8,
            frames: 8,
        },
    };
    let wrong = render::Receipt {
        identity: context(2, 0.0).identity,
        span: Some(span),
        ..receipt
    };
    owner.eq_render_reply(render::Reply {
        receipt: wrong,
        retired: None,
    });
    assert!(Arc::ptr_eq(owner.view.eq.applied.as_ref().unwrap(), &old));
    owner.eq_render_reply(render::Reply {
        receipt: render::Receipt {
            span: Some(span),
            ..receipt
        },
        retired: None,
    });
    let latest = owner.view.eq.applied.as_ref().unwrap().clone();
    assert_eq!(latest.profile.id, key.profile_id);
    assert_ne!(latest.profile.id, old_id);
    assert!(
        state(&owner, token).unwrap().owners_pending,
        "Applied does not return ownership"
    );
    owner.eq_render_reply(render::Reply {
        receipt: render::Receipt {
            state: c::DspState::Superseded,
            ..receipt
        },
        retired: Some(candidate.prepared),
    });
    assert!(state(&owner, token).is_none());
    assert!(owner.eq_runtime.compiler.render_records[0].is_none());
    let bytes = br#"{"schema_version":4,"preserve":"failed later save"}"#;
    std::fs::write(owner.paths.settings_path(), bytes).unwrap();
    let fail = app
        .try_eq_action(preamp(key.profile_id, 3.0), owner.view.eq.saved.revision)
        .unwrap();
    wait(|| {
        service(&mut owner);
        state(&owner, fail).unwrap().phase == EqOperationPhase::Rejected
    });
    assert!(Arc::ptr_eq(
        owner.view.eq.applied.as_ref().unwrap(),
        &latest
    ));
    assert_eq!(std::fs::read(owner.paths.settings_path()).unwrap(), bytes);
}

#[test]
fn actual_ready_hook_shares_raw_capture_and_refuses_mismatched_tuple_facts() {
    use crate::playback::{output_policy as policy, session};
    struct Allow;
    impl crate::decoder_provider::Authority for Allow {
        fn validate(
            &mut self,
            _: &crate::playback::typed_transport::worker::Segment,
        ) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    let source_owner = session::source::Owner::new(
        Allow,
        crate::decoder_provider::OptionalRuntime::unavailable("I2 synthetic Ready hook"),
    );
    let a_fixture = context(1, -7.0);
    let b_fixture = context(2, 2.0);
    let a = source_owner
        .bind_loudness(1, a_fixture.captured().clone())
        .unwrap();
    let b = source_owner
        .bind_loudness(2, b_fixture.captured().clone())
        .unwrap();
    let facts = Arc::new(session::source::DspFacts {
        seek_supported:true,
        loudness: Some(a),
        inspection_header: None,
        expected_runtime_policy: None,
    });
    let layout = crate::pcm::Layout::from_mask(3).unwrap();
    let tuple = policy::Tuple::new(
        48000,
        3,
        crate::pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "I2-fake".into(),
            generation: 1,
        },
        policy::Source {
            rate: 48000,
            layout,
            native: crate::pcm::NativeSample::F64,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    let mut ready = session::Ready {
        identity: a_fixture.identity,
        spec: crate::pcm::StreamSpec {
            rate: 48000,
            layout,
            native: crate::pcm::NativeSample::F64,
            organization: crate::pcm::Organization::Interleaved,
            exact_presentation_total: Some(100),
            trim_owner: crate::pcm::TrimOwner::Symphonia,
            trim: crate::pcm::TrimStatus::Verified {
                leading: 0,
                trailing: 0,
            },
            timebase: crate::pcm::Rational::new(1, 48000).unwrap(),
            revision: 1,
        },
        decision,
        period_frames: 32,
        buffer_frames: 64,
        boundary_trim_unknown: false,
        incarnation: None, // This fixture does not create a decoder worker.
        conversion: None,
        dsp_facts: Some(facts.clone()),
    };
    let ctx = EqCompileContext::from_ready(&ready, NonZeroU64::new(9).unwrap()).unwrap();
    let CaptureSource::Ready(retained) = &ctx.capture else {
        unreachable!()
    };
    assert!(Arc::ptr_eq(retained, &facts));
    assert_eq!(ctx.precision, crate::pcm::Precision::F64);
    assert_eq!(ctx.rate, 48000);
    ready.spec.rate = 44100;
    assert!(matches!(
        EqCompileContext::from_ready(&ready, NonZeroU64::new(10).unwrap()),
        Err(c::ContractError::Identity)
    ));
    ready.spec.rate = 48000;
    ready.decision.processing_precision = crate::pcm::Precision::F32;
    assert!(matches!(
        EqCompileContext::from_ready(&ready, NonZeroU64::new(10).unwrap()),
        Err(c::ContractError::Identity)
    ));
    ready.dsp_facts = None;
    drop(ready);
    drop(facts);
    assert!(
        !source_owner.capture_available(),
        "compiler still shares A's actual record"
    );
    assert!(
        source_owner
            .bind_loudness(3, a_fixture.captured().clone())
            .is_err()
    );
    drop(ctx);
    assert!(source_owner.capture_available());
    let c = source_owner
        .bind_loudness(3, a_fixture.captured().clone())
        .unwrap();
    assert_ne!(b.captured.source, c.captured.source);
}

pub(super) fn accounting_maximum() -> serde_json::Value {
    output_retirement::accounting_maximum()
}

#[path = "eq_f64_capability_20261024.rs"]
mod f64_capability;
#[path = "eq_integer_capability_20261024.rs"]
mod integer_capability;
