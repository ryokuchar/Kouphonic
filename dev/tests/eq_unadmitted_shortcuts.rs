//! Durable neutral edits must not publish an earlier unadmitted topology.
use super::*;

#[test]
fn refused_topology_then_neutral_saved_edits_preserve_admitted_b_and_native_audio() {
    for missing in [false, true] {
        let sandbox = Sandbox::new("eq-unadmitted-neutral-target");
        let mut doc = dense_document();
        let id = doc.active_profile_id;
        if !missing {
            doc = doc
                .apply_action(&c::ProfileAction::SetReplayGainMode {
                    profile: id,
                    mode: c::ReplayGainMode::Disabled,
                })
                .unwrap();
        }
        let mut ctx = dense_context();
        if missing {
            let CaptureSource::Fixture(captured) = &mut Arc::get_mut(&mut ctx).unwrap().capture
            else {
                panic!("fixture capture")
            };
            let captured = Arc::get_mut(captured).unwrap();
            captured.availability = c::LoudnessAvailability::Missing;
            captured.snapshot = None;
        }
        let (mut owner, mut rig, key) = started_context(&sandbox, doc, ctx);
        let app = app(&owner);
        let admitted = owner.eq_runtime.compiler.intent.unwrap();
        let published = owner.eq_runtime.compiler.published_intent;
        let profile = owner.eq_runtime.compiler.intent_profile.clone().unwrap();
        let applied = owner.view.eq.applied.clone().unwrap();
        let b = dense_context_for(2, 3.0, 1);
        install(&mut owner, EqSegmentRole::Successor, b.clone());
        let batch = owner
            .eq_prepare_saved_segment(EqSegmentRole::Successor)
            .unwrap();
        wait(|| {
            service(&mut owner);
            owner.eq_runtime.compiler.source.ready().is_some()
        });
        let packet = owner.eq_runtime.compiler.source.ready().unwrap();
        let request = packet.request();
        let expected = packet
            .entry(c::DescriptorOwner::from_key(&key))
            .unwrap()
            .next_source_key()
            .clone();
        // Transfer the original packet before asking the same worker to run
        // preflight; its result lease intentionally excludes another compile.
        owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
        assert_eq!(owner.eq_runtime.compiler.source.submitted(), Some(request));
        let first = topology_edit(&mut owner, &app, -0.5);
        wait(|| {
            service(&mut owner);
            owner.view.eq.deferred.is_some()
        });
        app.try_take_eq_result(first).unwrap().unwrap();
        for action in [
            c::ProfileAction::SetTargetLoudness {
                profile: id,
                target: c::TargetLoudness::Minus23Lufs,
            },
            c::ProfileAction::Rename {
                profile: id,
                name: c::ProfileName::new("Retained Saved draft").unwrap(),
            },
        ] {
            let token = saved(&mut owner, &app, action);
            wait(|| {
                service(&mut owner);
                owner.eq_runtime.compiler.preflight.is_none()
            });
            assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
            assert_eq!(owner.eq_runtime.compiler.published_intent, published);
            assert!(owner.eq_runtime.compiler.saved_requires_new_start);
            assert!(Arc::ptr_eq(
                owner.eq_runtime.compiler.intent_profile.as_ref().unwrap(),
                &profile
            ));
            assert!(Arc::ptr_eq(
                owner.view.eq.applied.as_ref().unwrap(),
                &applied
            ));
            assert_eq!(owner.eq_runtime.compiler.source.submitted(), Some(request));
            assert!(state(&owner, batch).unwrap().owners_pending);
            assert!(!state(&owner, token).unwrap().owners_pending);
            assert_eq!(
                owner.view.eq.deferred.unwrap().document,
                owner.view.eq.saved.revision
            );
            assert_eq!(
                settings::load_settings_owned(&owner.paths, &owner.installation)
                    .unwrap()
                    .eq,
                *owner.view.eq.saved
            );
            app.try_take_eq_result(token).unwrap().unwrap();
        }
        queue_b(&mut rig, &b);
        for _ in 0..600 {
            rig.step(&mut owner);
            if owner.view.eq.applied.as_ref().unwrap().key == expected {
                break;
            }
        }
        assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, expected);
        assert_eq!(owner.view.eq.applied.as_ref().unwrap().profile, *profile);
        assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
        assert!(owner.eq_runtime.compiler.saved_requires_new_start);
        assert!(
            owner
                .view
                .eq
                .gains
                .applied()
                .unwrap()
                .matches_applied(owner.view.eq.applied.as_ref().unwrap())
        );
        rig.close(&mut owner);
    }
}

fn queue_b(rig: &mut Rig, b: &EqCompileContext) {
    let tuple = policy::Tuple::new(
        b.rate,
        b.layout.mask(),
        pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "I deferred fake output".into(),
            generation: 1,
        },
        policy::Source {
            rate: b.rate,
            layout: b.layout,
            native: pcm::NativeSample::F64,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    rig.worker
        .next(worker::Segment {
            spec: pcm::StreamSpec {
                rate: b.rate,
                layout: b.layout,
                native: pcm::NativeSample::F64,
                organization: pcm::Organization::Interleaved,
                exact_presentation_total: Some(8192),
                trim_owner: pcm::TrimOwner::Symphonia,
                trim: pcm::TrimStatus::Verified {
                    leading: 0,
                    trailing: 0,
                },
                timebase: pcm::Rational::new(1, u64::from(b.rate)).unwrap(),
                revision: 1,
            },
            identity: b.identity,
            decision,
            membership_revision: 1,
            query_revision: 1,
            lossless_integer: false,
            decode_generation: 1,
        })
        .unwrap();
}
