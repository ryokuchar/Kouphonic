//! Distinct four-operation plateau: one render, active compiler, writer, buffer.
use super::*;

#[test]
fn original_writer_retains_bounded_documents_and_joins_with_compiler_overlap() {
    let sandbox = Sandbox::new("eq-i-writer-retention");
    let mut owner = owner(&sandbox, max_document());
    let writer_observation = owner.eq_resource_writer_begin();
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, initial);
    let mut rig = Rig::new(&mut owner, &ctx);
    let (key, _) = publish(&mut owner);
    rig.until_applied(&mut owner, &key);
    let subscriber = owner.view.clone();
    let document_weak = Arc::downgrade(&subscriber.eq.saved);
    let applied_weak = Arc::downgrade(subscriber.eq.applied.as_ref().unwrap());
    let app = app(&owner);
    let compiler_gate = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .gate
        .clone();
    let compiler_hold = compiler_gate.arm();
    let profile = owner.view.eq.saved.active_profile_id;
    let first = saved(
        &mut owner,
        &app,
        c::ProfileAction::SetPreamp {
            profile,
            branch: c::PreampBranch::Applied,
            value: c::PreampDb::new(-1.0).unwrap(),
        },
    );
    wait(|| compiler_gate.reached.load(Ordering::Acquire));
    app.try_take_eq_result(first).unwrap().unwrap();
    let writer_gate = owner.shared.metadata_write_gate.clone();
    let writer_hold = writer_gate.arm();
    let second = app
        .try_eq_action(
            c::ProfileAction::SetTargetLoudness {
                profile,
                target: c::TargetLoudness::Minus23Lufs,
            },
            owner.view.eq.desired.revision,
        )
        .unwrap();
    wait(|| {
        service(&mut owner);
        writer_gate.reached.load(Ordering::Acquire)
    });
    let third = app
        .try_eq_action(
            c::ProfileAction::SetPreamp {
                profile,
                branch: c::PreampBranch::Applied,
                value: c::PreampDb::new(-2.0).unwrap(),
            },
            owner.view.eq.desired.revision,
        )
        .unwrap();
    service(&mut owner);
    assert!(owner.eq_runtime.active.is_some());
    assert!(owner.eq_runtime.buffer.pending().is_some());
    assert_eq!(
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .flatten()
            .count(),
        4
    );
    assert_eq!(
        app.try_eq_action(
            c::ProfileAction::SetTargetLoudness {
                profile,
                target: c::TargetLoudness::Minus18Lufs
            },
            owner.view.eq.desired.revision
        ),
        Err(CommandAdmission::Full)
    );
    let writer = owner.eq_resource_writer_snapshot();
    let documents = json!({"saved":Owner::eq_resource_document("presentation_saved",&owner.view.eq.saved),"desired":Owner::eq_resource_document("presentation_desired",&owner.view.eq.desired),"active":Owner::eq_resource_document("active_save",&owner.eq_runtime.active.as_ref().unwrap().candidate),"buffer":Owner::eq_resource_document("unsent_buffer",&owner.eq_runtime.buffer.pending().unwrap().document),"subscriber":Owner::eq_resource_document("controlled_old_subscriber",&subscriber.eq.saved)});
    let (held, _) = crate::performance_support::observation();
    let layouts = json!({"compile_context_inline":std::mem::size_of::<EqCompileContext>(),"compiler_runtime_inline":std::mem::size_of::<CompilerRuntime>(),"coordinator_runtime_inline":std::mem::size_of_val(&owner.eq_runtime),"owner_snapshot_inline":std::mem::size_of_val(&owner.view)});
    drop(writer_hold);
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.active.is_none() && owner.eq_runtime.buffer.pending().is_none()
    });
    app.try_take_eq_result(second).unwrap().unwrap();
    app.try_take_eq_result(third).unwrap().unwrap();
    drop(compiler_hold);
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.preflight.is_none()
    });
    rig.retire(&mut owner);
    owner.eq_close_compiler();
    drop(app);
    drop(owner);
    assert!(document_weak.upgrade().is_some());
    assert!(applied_weak.upgrade().is_some());
    drop(subscriber);
    assert!(document_weak.upgrade().is_none());
    assert!(applied_weak.upgrade().is_none());
    let report = json!({"debug_assertions":cfg!(debug_assertions),"documents":documents,"writer_held":writer,"writer":writer_observation.report(),"held_process":held,"static_layouts":layouts,"operations":4,"fifth_full":true,"original_compiler_and_writer_joined":true,"controlled_subscriber_extends_original_payload_lifetime_until_its_disposal":true,"scope":"Actual original writer and I compiler/render ownership, 8x32 profiles, 256-byte names. One render + active compiler + active writer + one unsent buffer. Separate from three-render/source-packet maximum; never add incompatible plateaus. Rust snapshot clone only; no Slint/native UI or hardware instantiated."});
    println!("EQ_WRITER_RETENTION {report}");
}
