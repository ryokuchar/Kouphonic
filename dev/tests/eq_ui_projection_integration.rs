//! Positive I compiler/projector -> actual U Coordinator/Binding/graph execution.
//! Accepted write receipts here are explicit protocol fixtures, not native proof.
use super::*;
use std::rc::Rc;

fn submitted(owner: &mut Owner) -> (c::DspKey, Box<render::Prepared>) {
    let candidate = owner.eq_runtime.compiler.ready.take().unwrap();
    let key = candidate.key.clone();
    owner
        .eq_runtime
        .compiler
        .service
        .as_mut()
        .unwrap()
        .release(&key);
    let index = owner
        .eq_runtime
        .compiler
        .render_records
        .iter()
        .position(Option::is_none)
        .unwrap();
    owner.eq_runtime.compiler.render_records[index] = Some(RenderRecord {
        processing_intent: candidate.processing_intent,
        binding: None,
        key: key.clone(),
        preparation: candidate.prepared.preparation_view(),
        profile: candidate.profile,
        coefficients: candidate.coefficients,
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
        .find(|s| s.status.token == key.token)
        .unwrap()
        .pipeline_owner = PipelineOwner::Render;
    (key, candidate.prepared)
}
fn receipt(key: &c::DspKey, start: u64) -> render::Receipt {
    render::Receipt {
        token: key.token,
        revision: key.dsp_revision,
        identity: key.identity,
        state: c::DspState::Applied,
        reason: None,
        span: Some(c::AcceptedOutputSpan {
            output_epoch: NonZeroU64::new(key.identity.output_epoch).unwrap(),
            span: crate::pcm::FrameSpan { start, frames: 8 },
        }),
    }
}

#[test]
fn owner_projection_reaches_actual_ui_candidate_applied_and_receipt_fences() {
    let sandbox = Sandbox::new("actual-i-u-coefficient-projection");
    let mut owner = owner(&sandbox, document());
    let app = Rc::new(app(&owner));
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, first);
    let original = owner.view.eq.coefficients.candidate().unwrap().clone();
    assert!(!original.geometry().views().is_empty());
    crate::ui::with_eq_projection_integration(app.clone(), true, |view, present, finish, counters| {
        present(&owner.view);
        view.invoke_eq_open();
        present(&owner.view);
        finish();
        let candidate_path = view.get_eq_composite_path();
        assert!(
            !candidate_path.is_empty(),
            "actual I coefficients must reach U's positive graph path"
        );
        assert!(view.get_eq_actual_path().is_empty());
        assert!(view.get_eq_graph_status().contains("Saved EQ preview composite"));
        let candidate = counters();
        assert!(candidate.0.evaluations > 0);

        let (key, descriptor) = submitted(&mut owner);
        let wrong_span = c::AcceptedOutputSpan {
            output_epoch: NonZeroU64::new(2).unwrap(),
            span: crate::pcm::FrameSpan {
                start: 0,
                frames: 8,
            },
        };
        owner.eq_render_reply(render::Reply {
            receipt: render::Receipt {
                span: Some(wrong_span),
                ..receipt(&key, 0)
            },
            retired: None,
        });
        assert!(owner.view.eq.applied.is_none());
        present(&owner.view);
        finish();
        assert!(
            view.get_eq_actual_path().is_empty(),
            "a rejected accepted-span identity cannot create Applied"
        );

        owner.eq_render_reply(render::Reply {
            receipt: receipt(&key, 0),
            retired: None,
        });
        let applied = owner.view.eq.coefficients.applied().unwrap().clone();
        assert!(applied.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
        assert_eq!(applied.key(), &key);
        present(&owner.view);
        finish();
        let actual_path = view.get_eq_actual_path();
        assert!(actual_path.is_empty(), "Legacy Applied lacks a canonical write observation");
        assert!(view.get_eq_graph_status().contains("No confirmed applied response"));
        let accepted = counters();

        // Canonical span advances while the coefficient receipt is still older:
        // this is a deliberately inconsistent snapshot, never a new constructor.
        let mut stale = owner.view.clone();
        let mut canonical = stale.eq.applied.as_ref().unwrap().as_ref().clone();
        canonical.accepted_span.span.start = 8;
        stale.eq.applied = Some(Arc::new(canonical));
        present(&stale);
        finish();
        assert!(
            view.get_eq_actual_path().is_empty(),
            "U must withhold same-key/stale-span geometry"
        );
        assert_eq!(view.get_eq_composite_path(), candidate_path);
        assert_eq!(counters().0.evaluations, accepted.0.evaluations);

        owner.eq_render_reply(render::Reply {
            receipt: receipt(&key, 8),
            retired: None,
        });
        assert!(Arc::ptr_eq(
            applied.geometry(),
            owner.view.eq.coefficients.applied().unwrap().geometry()
        ));
        present(&owner.view);
        finish();
        assert_eq!(view.get_eq_actual_path(), actual_path);
        assert_eq!(counters().0.evaluations, accepted.0.evaluations);
        assert_eq!((counters().1, counters().2), (accepted.1, accepted.2));

        let profile = owner.view.eq.saved.active_profile_id;
        owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
        let second = saved(&mut owner, &app, preamp(profile, 2.0));
        prepared(&mut owner, second);
        assert!(Arc::ptr_eq(
            original.geometry(),
            owner.view.eq.coefficients.candidate().unwrap().geometry()
        ));
        assert_ne!(
            owner.view.eq.coefficients.candidate().unwrap().key(),
            original.key()
        );
        present(&owner.view);
        finish();
        assert_eq!(view.get_eq_composite_path(), candidate_path);
        assert_eq!(view.get_eq_actual_path(), actual_path);
        assert_eq!(counters().0.evaluations, accepted.0.evaluations);
        assert_eq!((counters().1, counters().2), (accepted.1, accepted.2));

        let (rejected_key, rejected_descriptor) = submitted(&mut owner);
        owner.eq_render_reply(render::Reply {
            receipt: render::Receipt {
                state: c::DspState::Rejected,
                span: None,
                reason: Some(c::DspReason::PrimingUnqualified),
                ..receipt(&rejected_key, 16)
            },
            retired: Some(rejected_descriptor),
        });
        assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, key);
        assert_ne!(owner.view.eq.applied.as_ref().unwrap().key, rejected_key);
        present(&owner.view);
        finish();
        assert_eq!(
            view.get_eq_actual_path(),
            actual_path,
            "Rejecting the next profile must not manufacture an actual curve"
        );
        assert_eq!(counters().0.evaluations, accepted.0.evaluations);
        view.invoke_eq_close();
        let hidden = counters();
        for _ in 0..50 {
            present(&owner.view);
        }
        assert_eq!(counters(), hidden);
        eprintln!(
            "I->U candidate and withheld legacy actual: source={} point_count={} rate={} precision={:?} evals={} main_paths={} selected_paths={}",
            key.identity.source,
            original.geometry().views().len(),
            key.rate,
            key.precision,
            accepted.0.evaluations,
            accepted.1,
            accepted.2
        );
        owner.eq_render_reply(render::Reply {
            receipt: render::Receipt {
                state: c::DspState::Superseded,
                span: None,
                ..receipt(&key, 0)
            },
            retired: Some(descriptor),
        });
    });
    owner.eq_close_compiler();
}
