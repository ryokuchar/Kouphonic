//! UI-only requested-capacity and original-owner release controls. No endpoint.
use super::super::eq_graph::resource_observer::CurveSnapshot;
use super::*;
use kouphonic::pcm::Precision;
use std::collections::BTreeSet;

#[path = "eq_u_native_resource_20261023.rs"]
mod native_observation;

fn resource_publication(profile: u64, enabled: bool) -> eq_graph::Publication {
    let points = (0..MAX_POINTS)
        .map(|index| EqPoint {
            id: PointId::new(index as u64 + 1).unwrap(),
            frequency_hz: FrequencyHz::new(40. * 450_f64.powf(index as f64 / 31.)).unwrap(),
            gain_db: PointGainDb::new(if index % 2 == 0 { 0.5 } else { -0.5 }).unwrap(),
            q: QualityFactor::new(1.).unwrap(),
        })
        .collect();
    eq_graph::Publication {
        intent: eq_graph::Intent {
            shape: eq_graph::Shape {
                profile: ProfileId::new(profile).unwrap(),
                enabled,
                points: BoundedVec::new(points).unwrap(),
            },
            rate: 48000,
            precision: Precision::F32,
            draft: false,
            fallback: true,
        },
        saved_or_draft: None,
        preview_current: false,
        display_only: true,
        preview_error: None,
        disabled_preview: None,
        applied: None,
    }
}
fn assert_curves(snapshot: &CurveSnapshot) {
    assert!(snapshot.bands_len <= MAX_POINTS);
    assert!(snapshot.bands_capacity >= snapshot.bands_len);
    assert!(snapshot.curves.len() <= MAX_POINTS + 3);
    for record in &snapshot.curves {
        assert!(record.len <= record.vertex_limit);
        assert!(record.capacity >= record.len);
        assert!(record.weak.upgrade().is_some());
    }
}

#[test]
fn ui_resource_graph_supersession_hide_reopen_deduplicates_and_joins_original_worker() {
    let view = crate::ui::tests::isolated_component();
    let mut graph = GraphUi::new(&view);
    let probe = graph.resource_probe();
    let initial = resource_publication(1, true);
    graph.sync(initial.intent.clone(), None);
    graph.request_preview(&initial.intent).unwrap();
    graph.start();
    assert!(probe.wait_idle());
    graph.collect();
    let cache = probe.snapshot().cache;
    let ui = graph.result.as_ref().unwrap().resource_snapshot();
    assert_curves(&cache);
    assert_curves(&ui);
    assert_eq!(cache.bands_len, MAX_POINTS);
    assert_eq!(ui.bands_len, MAX_POINTS);
    let cache_ids: BTreeSet<_> = cache.curves.iter().map(|curve| curve.id).collect();
    assert!(ui.curves.iter().all(|curve| cache_ids.contains(&curve.id)));
    let cache_bytes = CurveSnapshot::unique_vertex_capacity_bytes([&cache]);
    assert!(cache_bytes > 0);
    assert_eq!(
        cache_bytes,
        CurveSnapshot::unique_vertex_capacity_bytes([&cache, &ui]),
        "cache and UI references must not double-charge shared vertex payloads"
    );
    assert!(
        !graph
            .projection(Some(PointId::new(1).unwrap()))
            .main
            .is_empty()
    );

    let held = probe.hold_next();
    let canceled = resource_publication(2, true);
    graph.sync(canceled.intent.clone(), None);
    graph.request_preview(&canceled.intent).unwrap();
    graph.start();
    assert!(probe.wait_entered());
    let latest = resource_publication(3, false);
    graph.sync(latest.intent.clone(), None);
    graph.request_preview(&latest.intent).unwrap();
    graph.start();
    let occupied = probe.snapshot();
    assert!(occupied.active && occupied.visible && occupied.pending && !occupied.reply);
    let old_publication = occupied.local_publication.unwrap();
    let queued_publication = occupied.pending_publication.unwrap();
    let hiding = occupied.hiding;
    let controller_probe = probe.clone();
    let controller = std::thread::spawn(move || {
        let saw_hide = controller_probe.wait_hiding_after(hiding);
        held.release(); // Also releases on unwind; never wait for UI hide to return.
        saw_hide
    });
    graph.hide();
    let released_after_hide = controller.join().unwrap();
    assert!(released_after_hide);
    assert!(probe.wait_idle());
    let hidden = probe.snapshot();
    assert!(!hidden.visible && !hidden.active && !hidden.pending && !hidden.reply);
    assert!(!hidden.gate_timeout);
    assert_eq!(hidden.started, hidden.finished);
    assert!(hidden.parks > 0);
    assert!(old_publication.upgrade().is_none());
    assert!(queued_publication.upgrade().is_none());
    let stopped = graph.counters();
    for _ in 0..3 {
        graph.start();
        graph.collect();
    }
    assert_eq!(graph.counters(), stopped);

    let mut final_curves = CurveSnapshot::default();
    for profile in 4..=6 {
        let next = resource_publication(profile, false);
        graph.sync(next.intent.clone(), None);
        graph.request_preview(&next.intent).unwrap();
        graph.start();
        assert!(probe.wait_idle());
        graph.collect();
        let result = graph.result.as_ref().unwrap();
        assert_eq!(result.intent, next.intent);
        assert!(result.disabled_preview_available && result.disabled_flat.is_some());
        final_curves = result.resource_snapshot();
        assert_curves(&final_curves);
        let paths = graph.projection(Some(PointId::new(1).unwrap()));
        assert!(!paths.main.is_empty() && !paths.disabled_preview.is_empty());
        graph.hide();
        assert!(probe.wait_idle());
    }
    assert!(
        cache
            .curves
            .iter()
            .all(|curve| curve.weak.upgrade().is_none())
    );
    drop(graph);
    assert_eq!(probe.join_outcome(), (1, Some(true)));
    assert!(probe.shared_released());
    assert!(
        final_curves
            .curves
            .iter()
            .all(|curve| curve.weak.upgrade().is_none())
    );
    // The records retain Weak allocation shells, never curve payloads.
    println!(
        "UI_RESOURCE_GRAPH unique_initial_vertex_capacity_bytes={cache_bytes} cycles=3 original_join=true"
    );
}

#[test]
fn ui_resource_binding_maximum_rows_draft_and_component_release_original_worker() {
    let view = crate::ui::tests::isolated_component();
    let binding = Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        Admission::Accepted
    });
    let weak_binding = Rc::downgrade(&binding);
    let weak_view = view.as_weak();
    let probe = binding.graph.borrow().resource_probe();
    let mut saved = EqDocument::default();
    saved.profiles = BoundedVec::new(
        (1..=MAX_PROFILES as u64)
            .map(|id| {
                let mut profile = EqProfile::flat(
                    ProfileId::new(id).unwrap(),
                    ProfileName::new(&format!("Resource 音楽 {id}")).unwrap(),
                );
                let points = resource_publication(id, true).intent.shape.points;
                for (index, point) in points.as_slice().iter().enumerate() {
                    assert_eq!(point.id.get(), index as u64 + 1);
                }
                // Give every profile distinct canonical point IDs.
                let points = points
                    .as_slice()
                    .iter()
                    .enumerate()
                    .map(|(index, point)| EqPoint {
                        id: PointId::new((id - 1) * MAX_POINTS as u64 + index as u64 + 1).unwrap(),
                        ..point.clone()
                    })
                    .collect();
                profile.points = BoundedVec::new(points).unwrap();
                profile
            })
            .collect(),
    )
    .unwrap();
    saved.next_profile_id = ProfileId::new(MAX_PROFILES as u64 + 1).unwrap();
    saved.next_point_id = PointId::new((MAX_PROFILES * MAX_POINTS + 1) as u64).unwrap();
    binding.publish(
        EditorViewModel {
            saved,
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: "Resource projection".into(),
        },
        None,
    );
    view.show().unwrap();
    view.invoke_eq_open();
    assert_eq!(binding.points.row_count(), MAX_POINTS);
    assert_eq!(binding.scalars.row_count(), 5);
    assert_eq!(binding.names.row_count(), MAX_PROFILES);
    assert_eq!(binding.profile_ids.row_count(), MAX_PROFILES);
    assert!(binding.graph_ticks.row_count() <= 12);
    let token = view.invoke_eq_begin("".into(), 0);
    assert!(!token.is_empty());
    view.invoke_eq_edit(token.clone(), "9".repeat(129).into());
    assert_eq!(
        binding
            .editor
            .borrow()
            .transaction
            .as_ref()
            .unwrap()
            .text
            .len(),
        MAX_EDIT_BYTES
    );
    view.invoke_eq_edit(token.clone(), "1.25".into());
    view.invoke_eq_finish(token, false);
    assert!(binding.editor.borrow().pending());
    drop(binding);
    assert!(
        weak_binding.upgrade().is_some(),
        "component callbacks still own Binding"
    );
    // Same retirement helper as ordinary UI exit; no Application/native owner.
    kouphonic::ui_lifetime::retire(view, slint::Timer::default()).unwrap();
    assert!(weak_view.upgrade().is_none());
    assert!(weak_binding.upgrade().is_none());
    assert_eq!(probe.join_outcome(), (1, Some(true)));
    assert!(probe.shared_released());
    println!(
        "UI_RESOURCE_BINDING profiles=8 points=32 scalars=5 component_and_worker_released=true"
    );
}
