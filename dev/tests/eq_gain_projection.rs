//! Real compiler facts -> native-write receipts, independently fenced from Saved.
use super::*;
use std::rc::Rc;

fn submit(owner: &mut Owner, rig: &mut Rig) -> c::DspKey {
    let key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    for _ in 0..16 {
        owner.eq_publish_available(Some(QualifiedLiveAdmission(())));
        if owner.eq_runtime.compiler.ready.is_none() {
            return key;
        }
        rig.drive(owner, 1);
    }
    panic!("bounded native publication did not accept prepared owner");
}

#[test]
fn compiler_gain_projection_is_prepared_then_actual_native_applied_and_survives_retirement() {
    let sandbox = Sandbox::new("eq-gain-native-projection");
    let mut owner = owner(&sandbox, document());
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, token);
    let prepared = owner.view.eq.gains.candidate().unwrap().clone();
    assert_eq!(prepared.key().token, token);
    assert!(prepared.accepted_span().is_none());
    assert!(owner.view.eq.gains.applied().is_none());
    assert_eq!(prepared.facts().selection().requested_db, -7.0);
    assert_eq!(prepared.facts().numerical().requested_db, -7.0);
    assert_eq!(prepared.facts().header(), &EqHeaderGainStatus::NotOpus);
    assert!(!prepared.facts().numerical().peak_known);
    let mut rig = Rig::new(&mut owner, &ctx);
    let key = submit(&mut owner, &mut rig);
    rig.until_applied(&mut owner, &key);
    let applied = owner.view.eq.gains.applied().unwrap().clone();
    assert!(applied.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
    assert_eq!(applied.facts(), prepared.facts());
    assert!(
        prepared.accepted_span().is_none(),
        "Saved/Prepared object is immutable"
    );
    assert!(!Arc::ptr_eq(&applied, &prepared));
    assert_eq!(rig.renderer.submissions().silence, 0);
    rig.retire(&mut owner);
    assert!(Arc::ptr_eq(
        owner.view.eq.gains.applied().unwrap(),
        &applied
    ));
    assert!(owner.view.eq.gains.candidate().is_none());
    assert!(state(&owner, token).is_none());
}

#[test]
fn latest_gain_candidate_and_stale_span_never_replace_prior_actual_applied() {
    let sandbox = Sandbox::new("eq-gain-latest-native");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, token);
    let mut rig = Rig::new(&mut owner, &ctx);
    let first = submit(&mut owner, &mut rig);
    rig.until_applied(&mut owner, &first);
    let original = owner.view.eq.gains.applied().unwrap().clone();
    let profile = owner.view.eq.saved.active_profile_id;
    // Prepare the candidate for the receipt/provenance oracle below. Public
    // live admission is independently closed and is not this fixture's subject.
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let changed = saved(
        &mut owner,
        &app,
        c::ProfileAction::SetPreamp {
            profile,
            branch: c::PreampBranch::Applied,
            value: c::PreampDb::new(-2.0).unwrap(),
        },
    );
    app.try_take_eq_result(changed).unwrap().unwrap();
    wait_candidate(&mut owner, changed);
    let candidate = owner.view.eq.gains.candidate().unwrap().clone();
    assert_eq!(candidate.facts().selection().requested_db, -9.0);
    assert!(Arc::ptr_eq(
        owner.view.eq.gains.applied().unwrap(),
        &original
    ));
    let key = candidate.key();
    owner.eq_render_reply(render::Reply {
        receipt: render::Receipt {
            token: key.token,
            revision: key.dsp_revision,
            identity: key.identity,
            state: c::DspState::Applied,
            reason: None,
            span: Some(c::AcceptedOutputSpan {
                output_epoch: NonZeroU64::new(99).unwrap(),
                span: crate::pcm::FrameSpan {
                    start: 0,
                    frames: 32,
                },
            }),
        },
        retired: None,
    });
    assert!(Arc::ptr_eq(
        owner.view.eq.gains.applied().unwrap(),
        &original
    ));
    let latest = submit(&mut owner, &mut rig);
    rig.until_applied(&mut owner, &latest);
    let actual = owner.view.eq.gains.applied().unwrap();
    assert!(actual.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
    assert_eq!(actual.facts().selection().requested_db, -9.0);
    assert_eq!(actual.facts().numerical().requested_db, -9.0);
    assert_ne!(actual.key(), original.key());
    rig.retire(&mut owner);
}

#[test]
fn gain_availability_survives_actual_pending_and_failed_save_without_new_applied() {
    let sandbox = Sandbox::new("gain-availability-save-preservation");
    let mut owner = owner(&sandbox, document());
    let fixture = long_context();
    let mut capture = fixture.captured().clone();
    capture.availability = c::LoudnessAvailability::Partial;
    let matrix =
        crate::pcm::Matrix::<f64>::new(fixture.layout, fixture.layout, crate::pcm::IncludeLfe::Off)
            .unwrap();
    let ctx = Arc::new(
        EqCompileContext::from_matrix(
            Arc::new(capture),
            None,
            None,
            fixture.identity,
            &matrix,
            fixture.rate,
            NonZeroU64::new(2).unwrap(),
            64,
        )
        .unwrap(),
    );
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, initial);
    let mut rig = Rig::new(&mut owner, &ctx);
    let key = submit(&mut owner, &mut rig);
    rig.until_applied(&mut owner, &key);
    let candidate = owner.view.eq.gains.candidate().unwrap().clone();
    let gain = owner.view.eq.gains.applied().unwrap().clone();
    let applied = owner.view.eq.applied.as_ref().unwrap().clone();
    let saved = owner.view.eq.saved.clone();
    assert_eq!(
        gain.facts().selection().availability,
        c::GainAvailability::MetadataUnavailable(c::LoudnessAvailability::Partial)
    );
    assert!(gain.facts().selection().selected.is_none());
    assert_eq!(candidate.facts(), gain.facts());

    // Only this generated sandbox file is deliberately incompatible/preserved.
    let bytes = br#"{"schema_version":4,"preserve":"availability save rejection"}"#;
    std::fs::write(owner.paths.settings_path(), bytes).unwrap();
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    let app = app(&owner);
    let token = app
        .try_eq_action(
            c::ProfileAction::SetPreamp {
                profile: saved.active_profile_id,
                branch: c::PreampBranch::WithoutGain,
                value: c::PreampDb::new(4.0).unwrap(),
            },
            saved.revision,
        )
        .unwrap();
    wait(|| {
        service(&mut owner);
        gate.reached.load(Ordering::Acquire)
    });
    assert_eq!(
        state(&owner, token).unwrap().phase,
        EqOperationPhase::Saving
    );
    assert_eq!(owner.view.eq.saved, saved);
    assert!(Arc::ptr_eq(
        owner.view.eq.gains.candidate().unwrap(),
        &candidate
    ));
    assert!(Arc::ptr_eq(owner.view.eq.gains.applied().unwrap(), &gain));
    assert!(Arc::ptr_eq(
        owner.view.eq.applied.as_ref().unwrap(),
        &applied
    ));
    drop(hold);
    wait(|| {
        service(&mut owner);
        state(&owner, token).unwrap().phase == EqOperationPhase::Rejected
    });
    assert_eq!(
        state(&owner, token).unwrap().failure,
        Some(c::SaveFailure::Storage)
    );
    assert_eq!(owner.view.eq.saved, saved);
    assert!(Arc::ptr_eq(
        owner.view.eq.gains.candidate().unwrap(),
        &candidate
    ));
    assert!(Arc::ptr_eq(owner.view.eq.gains.applied().unwrap(), &gain));
    assert!(Arc::ptr_eq(
        owner.view.eq.applied.as_ref().unwrap(),
        &applied
    ));
    assert_eq!(owner.eq_runtime.compiler.next_job, 1);
    assert_eq!(std::fs::read(owner.paths.settings_path()).unwrap(), bytes);
    rig.retire(&mut owner);
}

#[test]
fn joined_ui_save_compiler_native_gain_and_real_failed_compile_keep_distinct_provenance() {
    let sandbox = Sandbox::new("eq-joined-gain-ui-native");
    let mut doc = document();
    // Adopt P's existing near-Nyquist rounded-pole refusal oracle. Initially
    // disabled, it is valid at the first actual fixture output; the subsequent
    // 8k/f32 candidate is refused by P itself when enabled, before any transfer.
    let profile = doc.active_profile_id;
    let point = doc.active_profile().unwrap().points.as_slice()[0].id;
    for (field, value) in [
        (c::PointField::Frequency, 4000.0_f64.next_down()),
        (c::PointField::Gain, 6.0),
        (c::PointField::Q, 20.0),
    ] {
        doc = doc
            .apply_action(&c::ProfileAction::SetPoint {
                profile,
                point,
                field,
                value,
            })
            .unwrap();
    }
    doc = doc
        .apply_action(&c::ProfileAction::SetEqEnabled {
            profile,
            enabled: false,
        })
        .unwrap();
    let mut owner = owner(&sandbox, doc);
    let app = Rc::new(app(&owner));
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let mut rig = Rig::new(&mut owner, &ctx);
    crate::ui::with_eq_projection_integration(app.clone(), true, |view, present, finish, _| {
        present(&owner.view);
        view.invoke_eq_open();
        present(&owner.view);
        // This synthetic 32-frame descriptor rig is not the production
        // 480/2400 live route. Like the refusal leg below and adjacent gain()
        // controls, request only P preparation here; real render-write receipts
        // are still required by this provenance test's explicit submit path.
        owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
        let gesture = view.invoke_eq_begin("".into(), 0);
        assert!(!gesture.is_empty());
        view.invoke_eq_edit(gesture.clone(), "-1".into());
        view.invoke_eq_finish(gesture.clone(), false);
        view.invoke_eq_finish(gesture, true); // real duplicate commit fence
        let token = c::OperationToken::new(owner.shared.eq.lock().unwrap().latest_token).unwrap();
        wait(|| {
            service(&mut owner);
            state(&owner, token).is_some_and(|s| s.phase == EqOperationPhase::Saved)
        });
        assert_eq!(owner.saved_eq_settings(), owner.view.eq.saved.as_ref());
        assert_eq!(
            owner
                .view
                .eq
                .saved
                .active_profile()
                .unwrap()
                .preamp_applied_db
                .get(),
            -1.0
        );
        wait_candidate(&mut owner, token);
        let prepared = owner.view.eq.gains.candidate().unwrap().clone();
        let key = prepared.key().clone();
        assert_eq!(key.token, token);
        assert_eq!(key.document_revision, owner.view.eq.saved.revision);
        assert_eq!(
            key.profile_revision,
            owner.view.eq.saved.active_profile().unwrap().revision
        );
        assert_eq!(key.identity, ctx.identity);
        assert_eq!(key.source, ctx.captured().source);
        assert_eq!(key.metadata_revision, ctx.captured().metadata_revision);
        assert_eq!(
            owner.eq_runtime.compiler.intent.unwrap().revision,
            key.dsp_revision
        );
        assert_eq!(owner.eq_runtime.compiler.next_job, 1);
        present(&owner.view);
        finish();
        let text = view.get_eq_gain_status();
        assert!(text.contains("Saved gain"), "{text}");
        assert!(text.contains("Track ReplayGain"), "{text}");
        assert!(text.contains("ReplayGain -7.00 dB"), "{text}");
        assert!(text.contains("Requested -8.00 dB"), "{text}");
        assert!(text.contains("Applied gain unavailable"), "{text}");
        assert_eq!(submit(&mut owner, &mut rig), key);
        rig.until_applied(&mut owner, &key);
        let accepted = owner.view.eq.applied.as_ref().unwrap().clone();
        let gain = owner.view.eq.gains.applied().unwrap().clone();
        assert!(gain.matches_applied(&accepted));
        assert_eq!(gain.facts(), prepared.facts());
        assert!(accepted.accepted_span.matches(&key));
        assert!(rig.renderer.submissions().content >= accepted.accepted_span.span.end().unwrap());
        assert_eq!(rig.renderer.submissions().silence, 0);
        present(&owner.view);
        finish();
        assert!(view.get_eq_gain_status().contains("\nApplied"));
        assert!(
            !view
                .get_eq_gain_status()
                .contains("Applied gain unavailable")
        );
        // U must compare the full canonical span and source, not just labels or
        // intent/token. These inconsistent DTOs never enter the audio pipeline.
        for change_source in [false, true] {
            let mut stale = owner.view.clone();
            let mut canonical = accepted.as_ref().clone();
            if change_source {
                canonical.key.source.modified_ns += 1;
            } else {
                canonical.accepted_span.span.start += 1;
            }
            stale.eq.applied = Some(Arc::new(canonical));
            present(&stale);
            finish();
            assert!(
                view.get_eq_gain_status()
                    .contains("Applied gain unavailable")
            );
        }
        present(&owner.view);
        finish();

        // A new valid typed source/tuple fixture; no synthetic completion/error.
        // Prior native48k audio remains independent while P refuses 8k/f32 work.
        let fixture = context(2, 3.0);
        let mut captured = fixture.captured().clone();
        captured.source.stream.native = technical::Native::F32;
        captured.snapshot.as_mut().unwrap().source = captured.source.clone();
        let matrix = crate::pcm::Matrix::<f32>::new(
            fixture.layout,
            fixture.layout,
            crate::pcm::IncludeLfe::Off,
        )
        .unwrap();
        let failed_context = Arc::new(
            EqCompileContext::from_matrix(
                Arc::new(captured),
                None,
                None,
                fixture.identity,
                &matrix,
                8000,
                NonZeroU64::new(2).unwrap(),
                64,
            )
            .unwrap(),
        );
        install(&mut owner, EqSegmentRole::Current, failed_context.clone());
        // Exercise P's actual numerical refusal, rather than stopping earlier
        // at the deliberately closed live-admission gate for the changed source.
        owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
        let failed = saved(
            &mut owner,
            &app,
            c::ProfileAction::SetEqEnabled {
                profile,
                enabled: true,
            },
        );
        wait(|| {
            service(&mut owner);
            owner.view.eq.coefficients.unavailable().is_some()
        });
        let failure = owner.view.eq.coefficients.unavailable().unwrap();
        assert_eq!(failure.error, p::DspError::UnstableRoundedPoles);
        assert_eq!(failure.key.token, failed);
        assert_eq!(failure.key.identity, failed_context.identity);
        assert_eq!(failure.key.source, failed_context.captured().source);
        assert_eq!(failure.key.document_revision, owner.view.eq.saved.revision);
        assert!(owner.view.eq.gains.candidate().is_none());
        assert!(Arc::ptr_eq(owner.view.eq.gains.applied().unwrap(), &gain));
        assert!(Arc::ptr_eq(
            owner.view.eq.applied.as_ref().unwrap(),
            &accepted
        ));
        present(&owner.view);
        finish();
        let text = view.get_eq_gain_status();
        assert!(text.starts_with("Saved gain unavailable"), "{text}");
        assert!(text.contains("\nApplied"), "{text}");
        assert!(text.contains("Requested -8.00 dB"), "{text}");
        assert!(!text.contains("ReplayGain +3.00 dB"), "{text}");
        assert_eq!(owner.eq_runtime.compiler.next_job, 2);
        assert_eq!(owner.eq_runtime.compiler.next_intent, 2);
        eprintln!(
            "joined gain trace: token={} doc={} intent={} source={} epoch={} accepted={}+{}; next token={} actual P refusal={:?}",
            key.token.get(),
            key.document_revision.get(),
            key.dsp_revision.get(),
            key.identity.source,
            key.identity.output_epoch,
            accepted.accepted_span.span.start,
            accepted.accepted_span.span.frames,
            failed.get(),
            failure.error
        );
        view.invoke_eq_close();
    });
    rig.retire(&mut owner);
}
