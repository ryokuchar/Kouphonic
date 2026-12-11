//! I maximum logical-owner fixture through actual compiler and actual R topology.
use super::*;
use serde_json::{Value, json};
#[path = "eq_i_writer_retention.rs"]
mod writer_retention;
fn max_document() -> c::EqDocument {
    let mut d = document();
    let id = d.active_profile_id;
    for _ in 1..32 {
        d = d
            .apply_action(&c::ProfileAction::AddPoint { profile: id })
            .unwrap();
    }
    for i in 0..8 {
        if i > 0 {
            d = d
                .apply_action(&c::ProfileAction::Duplicate {
                    profile: id,
                    name: c::ProfileName::new(
                        &char::from_u32(0x1f600 + i).unwrap().to_string().repeat(64),
                    )
                    .unwrap(),
                })
                .unwrap();
        }
        let pid = if i == 0 { id } else { d.active_profile_id };
        d = d
            .apply_action(&c::ProfileAction::Rename {
                profile: pid,
                name: c::ProfileName::new(
                    &char::from_u32(0x1f600 + i).unwrap().to_string().repeat(64),
                )
                .unwrap(),
            })
            .unwrap();
        let points = d.active_profile().unwrap().points.as_slice().to_vec();
        for (j, point) in points.iter().enumerate() {
            d = d
                .apply_action(&c::ProfileAction::SetPoint {
                    profile: pid,
                    point: point.id,
                    field: c::PointField::Frequency,
                    value: 1000.0 + 20.0 * j as f64 + i as f64,
                })
                .unwrap();
            d = d
                .apply_action(&c::ProfileAction::SetPoint {
                    profile: pid,
                    point: point.id,
                    field: c::PointField::Gain,
                    value: -0.25,
                })
                .unwrap();
        }
    }
    d = d
        .apply_action(&c::ProfileAction::Select { profile: id })
        .unwrap();
    assert_eq!(d.profiles.as_slice().len(), 8);
    assert!(
        d.profiles
            .as_slice()
            .iter()
            .all(|p| p.points.as_slice().len() == 32 && p.name.as_str().len() == 256)
    );
    d
}
fn build_maximum(
    sandbox: &Sandbox,
    doc: c::EqDocument,
) -> (Owner, Rig, [c::DspKey; 3], c::OperationToken, Application) {
    let mut owner = owner(sandbox, doc);
    let mut ctx = long_context();
    let value = Arc::get_mut(&mut ctx).unwrap();
    let CaptureSource::Fixture(captured) = &mut value.capture else {
        panic!("Fixture")
    };
    let captured = Arc::get_mut(captured).unwrap();
    captured.source.object_key = c::BoundedVec::new(vec![1; 128]).unwrap();
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, token);
    let mut rig = Rig::new(&mut owner, &ctx);
    let (first, _) = publish(&mut owner);
    rig.until_applied(&mut owner, &first);
    rig.drive(&mut owner, 1);
    let app = app(&owner);
    let profiles: Vec<_> = owner
        .view
        .eq
        .saved
        .profiles
        .as_slice()
        .iter()
        .map(|p| p.id)
        .collect();
    let second = saved(
        &mut owner,
        &app,
        c::ProfileAction::Select {
            profile: profiles[1],
        },
    );
    app.try_take_eq_result(second).unwrap().unwrap();
    wait_candidate(&mut owner, second);
    let second_key = publish_retry(&mut owner, &mut rig);
    for _ in 0..128 {
        let accepted = rig.renderer.dsp().unwrap().topology_progress().1;
        if accepted.phase == render::TopologyPhase::Fade && accepted.fade_frames > 0 {
            break;
        }
        rig.drive(&mut owner, 1);
    }
    assert_eq!(
        rig.renderer.dsp().unwrap().topology_progress().1.phase,
        render::TopologyPhase::Fade,
        "actual second bank must be audible before newer intent"
    );
    assert!(
        rig.renderer
            .dsp()
            .unwrap()
            .topology_progress()
            .1
            .fade_frames
            > 0,
        "Fade at offset0 has not submitted the second bank yet"
    );
    let third = saved(
        &mut owner,
        &app,
        c::ProfileAction::Select {
            profile: profiles[2],
        },
    );
    app.try_take_eq_result(third).unwrap().unwrap();
    wait_candidate(&mut owner, third);
    let third_key = publish_retry(&mut owner, &mut rig);
    rig.drive(&mut owner, 1); // R publishes exact two-running/one-pending basis
    let basis = owner.eq_runtime.compiler.source.basis().unwrap();
    assert_eq!(basis.running.iter().flatten().count(), 2);
    assert_eq!(
        basis.pending,
        Some(c::DescriptorOwner::from_key(&third_key))
    );
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        3
    );
    let mut b = b_context();
    let value = Arc::get_mut(&mut b).unwrap();
    let CaptureSource::Fixture(captured) = &mut value.capture else {
        panic!("Fixture")
    };
    let captured = Arc::get_mut(captured).unwrap();
    captured.source.object_key = c::BoundedVec::new(vec![2; 128]).unwrap();
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    install(&mut owner, EqSegmentRole::Successor, b);
    let batch = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    assert_eq!(packet.request().token, batch);
    for key in [&first, &second_key, &third_key] {
        let entry = packet.entry(c::DescriptorOwner::from_key(key)).unwrap();
        assert_eq!(entry.anchor_key(), key);
        assert_eq!(entry.gain_selection().requested_db, 3.0);
    }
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
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        3
    );
    assert!(
        owner.eq_runtime.compiler.ready.is_none(),
        "B creates no fourth Prepared"
    );
    assert!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .reserve_source_exchange()
            .is_err(),
        "initial packet quota already belongs to the one batch"
    );
    owner.eq_hold_paused_context();
    (owner, rig, [first, second_key, third_key], batch, app)
}

pub(super) fn run() -> Value {
    let sandbox = Sandbox::new("eq-i-maximum-accounting");
    let document = max_document();
    let (before, _) = crate::performance_support::observation();
    let ((mut owner, rig, keys, batch, app), calls, bytes) =
        crate::performance_support::allocations(|| build_maximum(&sandbox, document));
    let runtime = &owner.eq_runtime.compiler;
    {
        let queue = runtime
            .service
            .as_ref()
            .unwrap()
            .shared
            .queue
            .lock()
            .unwrap();
        assert!(queue.active.is_none() && queue.pending.is_none() && queue.result.is_none());
        assert!(
            queue.leased.is_some(),
            "The exact prepared source packet retains its numerical result lease until transfer/retirement"
        );
    }
    let (held, _) = crate::performance_support::observation();
    let records: Vec<_> = runtime.render_records.iter().flatten().collect();
    assert_eq!(records.len(), 3);
    let geometry_weaks: Vec<_> = records
        .iter()
        .map(|r| Arc::downgrade(r.coefficients.geometry()))
        .collect();
    let profile_weaks: Vec<_> = records.iter().map(|r| Arc::downgrade(&r.profile)).collect();
    let context_weaks: Vec<_> = runtime
        .contexts
        .iter()
        .flatten()
        .chain(runtime.paused.context.iter())
        .map(Arc::downgrade)
        .collect();
    assert_eq!(context_weaks.len(), 3);
    let saved = &owner.view.eq.saved;
    let profile_facts:Vec<_>=saved.profiles.as_slice().iter().map(|p|json!({"id":p.id.get(),"points_len":p.points.as_slice().len(),"points_capacity":p.points.retained_capacity(),"name_bytes":p.name.as_str().len()})).collect();
    let graph = json!({"saved_desired_alias":Arc::ptr_eq(saved,&owner.view.eq.desired),"document_profiles_capacity":saved.profiles.retained_capacity(),"profiles":profile_facts,"context_wrappers":context_weaks.len(),"unique_raw_captures":2,"paused_shares_current_capture":match (&runtime.contexts[0].as_ref().unwrap().capture,&runtime.paused.context.as_ref().unwrap().capture){(CaptureSource::Fixture(a),CaptureSource::Fixture(b))=>Arc::ptr_eq(a,b),_=>false},"source_key_capacities":runtime.contexts.iter().flatten().map(|c|json!({"raw":c.captured().source.object_key.retained_capacity(),"snapshot":c.captured().snapshot.as_ref().unwrap().source.object_key.retained_capacity(),"header_present":c.header.is_some()})).collect::<Vec<_>>(),"records":records.iter().map(|r|json!({"token":r.key.token.get(),"profile_address":format!("{:p}",Arc::as_ptr(&r.profile)),"profile_points_capacity":r.profile.points.retained_capacity(),"key_capacity":r.key.source.object_key.retained_capacity(),"geometry_address":format!("{:p}",Arc::as_ptr(r.coefficients.geometry())),"geometry_capacity":r.coefficients.geometry().retained_capacity(),"gain_diagnostics_capacity":r.gains.as_ref().map(|g|g.facts().selection().diagnostics.retained_capacity())})).collect::<Vec<_>>(),"packet_diagnostics":keys.iter().map(|k|{let d=&runtime.source.ready().unwrap().entry(c::DescriptorOwner::from_key(k)).unwrap().gain_selection().diagnostics;json!({"len":d.as_slice().len(),"original_capacity":d.retained_capacity(),"cloned_capacity":d.clone().retained_capacity()})}).collect::<Vec<_>>(),"operations":owner.shared.eq.lock().unwrap().slots.iter().flatten().count()});
    let (_, plateau_calls, plateau_bytes) = crate::performance_support::allocations(|| {
        for _ in 0..1024 {
            std::hint::black_box(&owner.eq_runtime.compiler);
        }
    });
    assert_eq!((plateau_calls, plateau_bytes), (0, 0));
    drop(records);
    let (_, retire_calls, retire_bytes) = crate::performance_support::allocations(|| {
        owner.eq_retire_source_candidate(c::DspState::Interrupted);
        assert!(state(&owner, batch).is_none());
        rig.retire(&mut owner);
        owner.eq_close_compiler();
        assert!(owner.eq_runtime.compiler.service.is_none());
        drop(app);
        drop(owner);
    });
    assert!(geometry_weaks.iter().all(|w| w.upgrade().is_none()));
    assert!(profile_weaks.iter().all(|w| w.upgrade().is_none()));
    assert!(context_weaks.iter().all(|w| w.upgrade().is_none()));
    let (retired, _) = crate::performance_support::observation();
    json!({"qualification":"Actual I original worker and real R topology fixture;32 bands/profile,3 descriptors/3 source pairs/4 operations/8x32 document/256byte names/2 raw captures/3 wrappers. Stereo48k f64 graph; not all native/UI/header/active+pending maxima. Allocations are cumulative requests on named threads, not net retained/allocator-overhead bytes. Own-process PrivateBytes/WorkingSet include whole fixture and runtime; no causal Rust/native subtraction.","graph":graph,"setup_thread":format!("{:?}",std::thread::current().id()),"setup_thread_name":std::thread::current().name(),"setup_build_allocation_calls":calls,"setup_build_allocation_request_bytes":bytes,"plateau_observation_calls":plateau_calls,"plateau_observation_bytes":plateau_bytes,"retirement_allocation_calls":retire_calls,"retirement_allocation_request_bytes":retire_bytes,"original_compiler_joined_before_owner_disposal":true,"all_observed_profile_geometry_context_weaks_dead_after_disposal":true,"process_before":before,"process_held":held,"process_retired":retired,"native_ui_boundary":"No Slint/native UI objects instantiated; U/parent owns native graph/font/subscription clone qualification. No WASAPI/device."})
}
