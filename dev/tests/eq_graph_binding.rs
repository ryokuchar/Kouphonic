// GPL-3.0-only. Real generated controls and graph worker; no app/files/endpoint.
use super::*;

#[test]
fn eq_graph_measured_plot_gutter_pointer_hits_and_resizing_share_geometry() {
    use kouphonic::{eq_contract::*, pcm::Precision};
    use slint::platform::{PointerEventButton, WindowEvent};
    let view = tests::isolated_component();
    view.set_motion_speed_index(3);
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        eq_editor::Admission::Accepted
    });
    let publication = eq_graph::tests::publication(
        &[
            (20., 0., 1.),
            (200., 0., 1.),
            (1000., 0., 1.),
            (20000., 0., 1.),
        ],
        Precision::F32,
        48000,
        true,
    );
    let mut saved = EqDocument::default();
    let mut profile = saved.profiles.as_slice()[0].clone();
    profile.enabled = true;
    profile.points = publication.intent.shape.points.clone();
    saved.profiles = BoundedVec::new(vec![profile]).unwrap();
    saved.next_point_id = PointId::new(5).unwrap();
    binding.publish(
        eq_editor::EditorViewModel {
            saved,
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: String::new(),
        },
        None,
    );
    view.invoke_eq_open();
    view.invoke_eq_graph_start();
    binding.inject_graph(publication).unwrap();
    binding.finish_graph_test();
    let cold = binding.graph_counters();
    view.show().unwrap();
    let click = |x: f32, y: f32| {
        let position = slint::LogicalPosition::new(x, y);
        view.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        view.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    };
    for (width, font) in [(1000., 14.), (640., 14.), (1000., 36.), (640., 36.)] {
        view.window()
            .set_size(slint::LogicalSize::new(width, 1000.));
        view.set_song_font_size(font);
        let _ = view.window().take_snapshot().unwrap();
        view.invoke_reveal_eq_graph();
        let _ = view.window().take_snapshot().unwrap();
        assert!(view.get_eq_plot_width() > 0.);
        assert!(view.get_eq_db_label_right() <= view.get_eq_plot_x() - 7.5);
        let y = view.get_eq_plot_y() + view.get_eq_plot_height() * 0.5;
        for (id, hz) in [(1, 20.), (2, 200.), (3, 1000.), (4, 20000.)] {
            let x = view.get_eq_plot_x()
                + (eq_graph::x(hz) as f32 * view.get_eq_plot_width())
                    .clamp(1., view.get_eq_plot_width() - 1.);
            click(x, y);
            assert_eq!(
                view.get_eq_selected_id().as_str(),
                id.to_string(),
                "width={width} font={font} hz={hz}"
            );
            view.invoke_eq_select_point(id.to_string().into(), false);
        }
        click(view.get_eq_plot_x() - 10., y);
        assert_eq!(view.get_eq_selected_id().as_str(), "");
        assert!(view.get_eq_visible());
        if let Some(root) = std::env::var_os("KOUPHONIC_EQ_GRAPH_SNAPSHOT_ROOT") {
            use std::io::Write;
            let image = view.window().take_snapshot().unwrap();
            let root = std::path::PathBuf::from(root);
            let name = format!("plot-{width:.0}-font{font:.0}");
            let mut raw = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(root.join(format!("{name}.rgba")))
                .unwrap();
            raw.write_all(image.as_bytes()).unwrap();
            std::fs::write(
                root.join(format!("{name}-size.txt")),
                format!("{} {}", image.width(), image.height()),
            )
            .unwrap();
        }
    }
    assert_eq!(
        binding.graph_counters().0.evaluations,
        cold.0.evaluations,
        "resizing and selection cannot resample response"
    );
    view.hide().unwrap();
}

library_fixture_tests! {
#[test]
fn eq_deferred_binding_retains_independent_applied_curve_gain_and_disabled_saved_preview() {
    use kouphonic::{eq_contract::*, pcm::Precision};
    let view = tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        panic!("status never saves")
    });
    let old = eq_graph::tests::publication(&[(1000., 6., 1.)], Precision::F32, 48000, true);
    let (mut owner, old) = graph_receipt_fixture(old, 1);
    let mut p = eq_graph::tests::publication(&[(1000., -3., 1.)], Precision::F32, 48000, false);
    p.disabled_preview =
        eq_graph::tests::publication(&[(1000., -3., 1.)], Precision::F32, 48000, true)
            .saved_or_draft;
    p.applied = old.applied;
    let mut profile = owner.saved.profiles.as_slice()[0].clone();
    profile.enabled = false;
    profile.points = p.intent.shape.points.clone();
    profile.revision = ProfileRevision::new(2).unwrap();
    owner.saved.revision = DocumentRevision::new(2).unwrap();
    owner.saved.profiles = BoundedVec::new(vec![profile.clone()]).unwrap();
    let mut d = DeferredEqStatus {
        document: owner.saved.revision,
        profile: profile.id,
        profile_revision: profile.revision,
        target: profile.target_loudness,
        reason: LiveDeferralReason::ResourceLimit,
        last_admitted: None,
        start: DeferredStartState::AwaitingNewPlayback,
    };
    owner.deferred = Some(d);
    let receipt = graph_processing_pair(&owner);
    binding.publish(owner.clone(), None);
    binding.publish_processing_graph_status(true, Some(receipt.clone()), None, None);
    binding.set_preview_tuple(48000, Precision::F32);
    view.invoke_eq_open();
    binding.inject_processing_graph(p, &receipt).unwrap();
    binding.finish_graph_test();
    let (main, dashed, actual) = (
        view.get_eq_composite_path(),
        view.get_eq_disabled_preview_path(),
        view.get_eq_actual_path(),
    );
    assert!(!main.is_empty() && !dashed.is_empty() && !actual.is_empty());
    assert_ne!(main, dashed);
    assert_ne!(main, actual);
    let gain = view.get_eq_gain_status();
    assert!(
        gain.contains("gain details await"),
        "a coefficient receipt supplies no source-specific numeric gain facts: {gain}"
    );
    let formats = binding.gain_formats();
    let counters = binding.graph_counters();
    let intent = IntentStamp {
        revision: DspRevision::new(3).unwrap(),
        document: d.document,
        profile: d.profile,
        profile_revision: d.profile_revision,
        target: d.target,
    };
    for state in [
        DeferredStartState::StartupPending(intent),
        DeferredStartState::StartupFailed {
            intent,
            reason: DspReason::ResourceLimit,
        },
    ] {
        d.start = state;
        owner.deferred = Some(d);
        binding.publish(owner.clone(), None);
        assert_eq!(view.get_eq_composite_path(), main);
        assert_eq!(view.get_eq_disabled_preview_path(), dashed);
        assert_eq!(view.get_eq_actual_path(), actual);
        assert_eq!(view.get_eq_gain_status(), gain);
        assert_eq!(binding.gain_formats(), formats);
        assert_eq!(binding.graph_counters(), counters);
        assert!(!view.get_eq_enabled());
        assert!(
            view.get_eq_graph_status()
                .contains("disabled saved EQ response is flat")
        );
        assert!(view.get_eq_status().contains("Saved profile:"));
        assert!(view.get_eq_processing_status().contains("Actual processing: EQ and scalar processing"));
        assert!(view.get_eq_processing_status().contains("document 1"));
        assert!((view.get_eq_applied_frames().as_str() == "16"));
    }
}
}

#[test]
fn eq_graph_pending_preview_rebinds_provenance_without_redesign_or_losing_completion() {
    use kouphonic::pcm::Precision;
    let view = tests::isolated_component();
    for retained_source in [true, false] {
        for enabled in [true, false] {
            for (draft, fallback) in [(false, true), (true, false), (false, false)] {
                let mut p = eq_graph::tests::publication(
                    &[(1000., 6., 1.)],
                    Precision::F32,
                    48000,
                    enabled,
                );
                p.intent.draft = true;
                p.intent.fallback = true;
                p.saved_or_draft = None;
                p.preview_current = false;
                p.display_only = true;
                let mut graph = eq_graph_ui::GraphUi::new(&view);
                assert!(graph.sync(p.intent.clone(), None));
                if retained_source {
                    graph.inject(p.clone(), None).unwrap();
                }
                graph.request_preview(&p.intent).unwrap();
                graph.start();
                graph.wait_idle(); // Park the sole completion without collecting it.
                assert!(graph.result.is_none() && !graph.pending());
                let completed = graph.counters();
                assert_eq!(completed.preview_compiles, if enabled { 1 } else { 2 });
                assert!(completed.evaluations > 0);
                let mut current = p.clone();
                current.intent.draft = draft;
                current.intent.fallback = fallback;
                assert!(
                    !graph.sync(current.intent.clone(), None),
                    "a cosmetic transition must preserve dispatched work"
                );
                if retained_source {
                    graph.inject(current.clone(), None).unwrap();
                }
                graph.collect();
                assert!(
                    graph.result.is_some(),
                    "sole completion lost: source={retained_source}, enabled={enabled}, draft={draft}, fallback={fallback}"
                );
                assert_eq!(graph.result.as_ref().unwrap().intent, current.intent);
                assert!(!graph.pending());
                assert_eq!(graph.counters(), completed);
                let projection = graph.projection(None);
                assert!(!projection.main.is_empty() && projection.actual.is_empty());
                assert_eq!(!projection.disabled_preview.is_empty(), !enabled);
                assert_eq!(projection.status.contains("Draft composite"), draft);
                assert_eq!(
                    projection.status.contains("Saved EQ preview composite"),
                    !draft
                );
                assert_eq!(
                    projection.status.contains("actual output may differ"),
                    fallback
                );
                let path_builds = graph.main_path_builds;
                for _ in 0..3 {
                    assert!(!graph.sync(current.intent.clone(), None));
                    graph.inject(current.clone(), None).unwrap();
                    graph.start();
                    graph.collect();
                }
                assert_eq!(graph.main_path_builds, path_builds);
                assert_eq!(graph.counters(), completed);
                graph.hide();
                let hidden = graph.counters();
                assert_eq!(
                    graph.request_preview(&current.intent),
                    Err(eq_graph::GraphError::Canceled)
                );
                graph.start();
                graph.collect();
                assert_eq!(graph.counters(), hidden);
            }
        }
    }
}

#[test]
fn eq_graph_pending_preview_queued_callback_uses_latest_provenance_before_dispatch() {
    use kouphonic::{eq_contract::*, pcm::Precision};
    let view = tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        panic!("graph hydration must not save or select")
    });
    let requests = Rc::new(RefCell::new(Vec::new()));
    let calls = requests.clone();
    let weak = Rc::downgrade(&binding);
    binding.on_graph_request(move |intent| {
        calls.borrow_mut().push(intent.clone());
        weak.upgrade().unwrap().request_graph_preview(intent);
    });
    let geometry = eq_graph::tests::publication(&[(1000., 6., 1.)], Precision::F32, 48000, true);
    let (mut owner, mut p) = graph_receipt_fixture(geometry, 1);
    owner.applied = None;
    p.applied = None;
    p.saved_or_draft = None;
    p.preview_current = false;
    p.display_only = true;
    binding.publish(owner, None);
    view.invoke_eq_open();
    assert!(binding.graph_intent().unwrap().fallback);
    binding.inject_graph(p).unwrap();
    binding.set_preview_tuple(48000, Precision::F32); // Only fallback changes.
    assert!(requests.borrow().is_empty());
    binding.finish_graph_test();
    assert_eq!(requests.borrow().len(), 1);
    assert!(!requests.borrow()[0].fallback);
    assert_eq!(binding.graph_counters().0.preview_compiles, 1);
    assert!(!view.get_eq_composite_path().is_empty());
    assert!(view.get_eq_actual_path().is_empty());
    assert!(!view
        .get_eq_graph_status()
        .contains("actual output may differ"));
    let completed = binding.graph_counters();
    binding.finish_graph_test();
    assert_eq!(requests.borrow().len(), 1);
    assert_eq!(binding.graph_counters(), completed);
}

#[test]
fn eq_graph_pending_preview_geometry_and_retirement_fences_reject_parked_reply() {
    use kouphonic::{eq_contract::*, pcm::Precision, processing::eq::DspError};
    let view = tests::isolated_component();
    let mut p = eq_graph::tests::publication(
        &[(1000., 6., 1.), (1000., 3., 2.)],
        Precision::F32,
        48000,
        true,
    );
    p.saved_or_draft = None;
    p.preview_current = false;
    p.display_only = true;
    let mut changes = Vec::new();
    for field in 0..9 {
        let mut next = p.intent.clone();
        let mut points = next.shape.points.as_slice().to_vec();
        match field {
            0 => next.shape.profile = ProfileId::new(2).unwrap(),
            1 => points[0].id = PointId::new(3).unwrap(),
            2 => points[0].frequency_hz = FrequencyHz::new(900.).unwrap(),
            3 => points[0].gain_db = PointGainDb::new(7.).unwrap(),
            4 => points[0].q = QualityFactor::new(3.).unwrap(),
            // Equal-frequency order is stable in P and the editor, so reversing
            // this pair is another valid complete geometry, not unsorted input.
            5 => points.reverse(),
            6 => next.shape.enabled = false,
            7 => next.rate = 44100,
            8 => next.precision = Precision::F64,
            _ => unreachable!(),
        }
        next.shape.points = BoundedVec::new(points).unwrap();
        changes.push(next);
    }
    for next in changes {
        let mut graph = eq_graph_ui::GraphUi::new(&view);
        assert!(graph.sync(p.intent.clone(), None));
        graph.inject(p.clone(), None).unwrap();
        graph.request_preview(&p.intent).unwrap();
        graph.start();
        graph.wait_idle();
        let old = graph.counters();
        assert!(graph.sync(next.clone(), None));
        assert_eq!(
            graph.inject(p.clone(), None),
            Err(eq_graph::GraphError::Identity)
        );
        graph.collect();
        assert!(graph.result.is_none() && graph.projection(None).main.is_empty());
        assert_eq!(
            graph.request_preview(&p.intent),
            Err(eq_graph::GraphError::Identity)
        );
        graph.request_preview(&next).unwrap();
        graph.start();
        graph.wait_idle();
        graph.collect();
        let status = graph.projection(None).status;
        assert!(
            graph.result.is_some(),
            "replacement missing: {next:?}: {status}"
        );
        assert_eq!(graph.result.as_ref().unwrap().intent, next);
        assert!(graph.counters().preview_compiles > old.preview_compiles);
        assert!(!graph.projection(None).main.is_empty());
    }
    for hide in [true, false] {
        let mut graph = eq_graph_ui::GraphUi::new(&view);
        graph.sync(p.intent.clone(), None);
        graph.inject(p.clone(), None).unwrap();
        graph.request_preview(&p.intent).unwrap();
        graph.start();
        graph.wait_idle();
        if hide {
            graph.hide();
        } else {
            graph
                .unavailable(&p.intent, DspError::RoundoffBoundUnavailable)
                .unwrap();
        }
        let retired = graph.counters();
        graph.collect();
        graph.start();
        assert!(graph.result.is_none() && !graph.pending());
        assert!(graph.projection(None).main.is_empty());
        assert_eq!(graph.counters(), retired);
        if !hide {
            assert!(graph
                .projection(None)
                .status
                .contains("RoundoffBoundUnavailable"));
        }
    }
}

#[test]
fn eq_graph_visible_requests_coalesce_drafts_and_cancel_hidden_work_without_scalar_requests() {
    use kouphonic::{eq_contract::*, pcm::Precision};
    let view = tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        eq_editor::Admission::Accepted
    });
    let requests = Rc::new(RefCell::new(Vec::new()));
    let calls = requests.clone();
    binding.on_graph_request(move |i| calls.borrow_mut().push(i));
    let visibility = Rc::new(RefCell::new(Vec::new()));
    let observations = visibility.clone();
    binding.on_graph_visibility(move |v| observations.borrow_mut().push(v));
    let p = eq_graph::tests::publication(&[(1000., 6., 1.)], Precision::F32, 48000, true);
    let (mut owner, _) = graph_receipt_fixture(p, 1);
    owner.applied = None;
    binding.publish(owner.clone(), None);
    view.invoke_eq_open();
    assert_eq!(*visibility.borrow(), [false, true]);
    assert!(
        requests.borrow().is_empty(),
        "request waits for the shared display-frame dispatch"
    );
    let token = view.invoke_eq_begin("1".into(), 3);
    for gain in ["7", "8", "9"] {
        view.invoke_eq_edit(token.clone(), gain.into());
    }
    assert!(requests.borrow().is_empty());
    view.invoke_eq_graph_start();
    assert_eq!(requests.borrow().len(), 1);
    let latest = requests.borrow()[0].clone();
    assert!(latest.draft && latest.fallback);
    assert_eq!(latest.shape.points.as_slice()[0].gain_db.get(), 9.);
    view.invoke_eq_cancel(token);
    view.invoke_eq_graph_start();
    assert_eq!(requests.borrow().len(), 2);
    let scalar = view.invoke_eq_begin("".into(), 0);
    view.invoke_eq_edit(scalar.clone(), "1.23456789123".into());
    assert!(
        !view.get_eq_graph_draft(),
        "scalar drafts are outside the EQ-only response"
    );
    view.invoke_eq_graph_start();
    assert_eq!(requests.borrow().len(), 2);
    view.invoke_eq_cancel(scalar);
    binding.set_preview_tuple(44100, Precision::F64);
    view.invoke_eq_graph_start();
    assert_eq!(requests.borrow().len(), 3);
    let tuple = requests.borrow()[2].clone();
    assert!(!tuple.fallback);
    assert_eq!((tuple.rate, tuple.precision), (44100, Precision::F64));
    view.invoke_eq_select_point("1".into(), true);
    view.window().set_size(slint::PhysicalSize::new(900, 700));
    view.invoke_eq_graph_start();
    assert_eq!(requests.borrow().len(), 3);
    let token = view.invoke_eq_begin("1".into(), 3);
    view.invoke_eq_edit(token.clone(), "10".into());
    view.invoke_eq_cancel(token);
    view.invoke_eq_close();
    assert_eq!(*visibility.borrow(), [false, true, false]);
    let hidden = binding.graph_counters();
    view.invoke_eq_graph_start();
    assert_eq!(requests.borrow().len(), 3);
    owner.saved.revision = DocumentRevision::new(2).unwrap();
    binding.publish(owner, None);
    assert_eq!(binding.graph_counters(), hidden);
    view.invoke_eq_open();
    view.invoke_eq_graph_start();
    assert_eq!(requests.borrow().len(), 4);
    assert_eq!(*visibility.borrow(), [false, true, false, true]);
    assert_eq!(requests.borrow()[3].rate, 44100);
    view.hide().unwrap();
    drop(binding);
    drop(view);
    assert_eq!(
        visibility.borrow().last(),
        Some(&false),
        "last UI owner retires preview work even when the popup was open"
    );
}

#[test]
fn eq_graph_disabled_actual_flat_and_dashed_saved_preview_are_distinct_and_cache_scalar_changes() {
    use kouphonic::{eq_contract::*, pcm::Precision};
    let view = tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        eq_editor::Admission::Accepted
    });
    let mut p = eq_graph::tests::publication(
        &[(1000., 6., 1.), (15000., 12., 2.)],
        Precision::F64,
        24000,
        false,
    );
    p.disabled_preview = eq_graph::tests::publication(
        &[(1000., 6., 1.), (15000., 12., 2.)],
        Precision::F64,
        24000,
        true,
    )
    .saved_or_draft;
    let (mut owner, _) = graph_receipt_fixture(p.clone(), 1);
    owner.applied = None;
    binding.publish(owner, None);
    binding.set_preview_tuple(24000, Precision::F64);
    view.invoke_eq_open();
    binding.inject_graph(p.clone()).unwrap();
    binding.finish_graph_test();
    let flat = view.get_eq_composite_path();
    let dashed = view.get_eq_disabled_preview_path();
    assert!(!flat.is_empty() && !dashed.is_empty());
    assert_ne!(flat, dashed);
    assert!(dashed.matches('M').count() > 1);
    assert!(view
        .get_eq_graph_status()
        .contains("dashed Saved EQ (disabled) preview"));
    let cold = binding.graph_counters();
    let token = view.invoke_eq_begin("".into(), 0);
    view.invoke_eq_edit(token.clone(), "2.123456789123".into());
    assert!(!view.get_eq_graph_draft());
    assert_eq!(view.get_eq_composite_path(), flat);
    assert_eq!(view.get_eq_disabled_preview_path(), dashed);
    assert_eq!(binding.graph_counters(), cold);
    view.invoke_eq_cancel(token);
    view.invoke_eq_select_point("2".into(), true);
    assert!(view.get_eq_selected_path().is_empty());
    assert!(view
        .get_eq_graph_status()
        .contains("Selected band response inactive or unavailable"));
    p.saved_or_draft = None;
    binding.inject_graph(p).unwrap();
    binding.finish_graph_test();
    assert!(
        view.get_eq_composite_path().is_empty(),
        "enabled preview cannot masquerade as disabled flat response"
    );
    assert!(!view.get_eq_disabled_preview_path().is_empty());
    assert!(view
        .get_eq_graph_status()
        .contains("disabled saved response unavailable"));
}

// Synthetic owner facts only; no Application, source file or output endpoint.
pub(super) fn graph_receipt_fixture(
    mut publication: eq_graph::Publication,
    revision: u64,
) -> (eq_editor::EditorViewModel, eq_graph::Publication) {
    use kouphonic::{eq_contract::*, metadata::technical, pcm};
    use std::num::NonZeroU64;
    let mut saved = EqDocument::default();
    let mut profile = saved.profiles.as_slice()[0].clone();
    profile.revision = ProfileRevision::new(revision).unwrap();
    profile.enabled = publication.intent.shape.enabled;
    profile.points = publication.intent.shape.points.clone();
    profile.preamp_applied_db = PreampDb::new(revision as f64 / 10.).unwrap();
    profile.target_loudness = TargetLoudness::Minus23Lufs;
    profile.rg_mode = ReplayGainMode::Track;
    profile.suppress_boosts = true;
    saved.revision = DocumentRevision::new(revision).unwrap();
    saved.next_point_id = PointId::new(profile.points.as_slice().len() as u64 + 1).unwrap();
    saved.profiles = BoundedVec::new(vec![profile.clone()]).unwrap();
    let facts = technical::Facts {
        format_revision: technical::FORMAT_REVISION,
        object_key: vec![revision as u8; 40],
        file_bytes: 1000,
        modified_ns: revision as i64,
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
            native: technical::Native::Integer {
                signed: true,
                container_bits: 16,
                valid_bits: 16,
            },
            total_kind: technical::TotalKind::Exact,
            total_frames: Some(100),
            trim: technical::Trim::None,
            timebase_num: 1,
            timebase_den: 48000,
            capability_revision: 1,
            spec_revision: 1,
        },
    };
    let key = DspKey {
        token: OperationToken::new(revision).unwrap(),
        document_revision: saved.revision,
        profile_id: profile.id,
        profile_revision: profile.revision,
        dsp_revision: DspRevision::new(revision).unwrap(),
        identity: pcm::Identity {
            source: u128::from(revision),
            stream: 0,
            source_generation: revision,
            session: 1,
            spec_revision: 1,
            output_epoch: revision,
            device_generation: 1,
            settings_revision: revision,
            segment: 1,
            handoff_ticket: 1,
        },
        source: SourceVersion::from_facts(&facts).unwrap(),
        metadata_revision: NonZeroU64::new(revision),
        header_policy: None,
        rate: publication.intent.rate,
        layout: pcm::Conventional::Stereo.layout(),
        precision: publication.intent.precision,
    };
    publication.applied = Some((key.clone(), publication.saved_or_draft.clone().unwrap()));
    let applied = AppliedProfileSnapshot {
        profile,
        key,
        accepted_span: AcceptedOutputSpan {
            output_epoch: NonZeroU64::new(revision).unwrap(),
            span: pcm::FrameSpan {
                start: 0,
                frames: 16,
            },
        },
    };
    (
        eq_editor::EditorViewModel {
            saved,
            dsp: None,
            applied: Some(applied),
            deferred: None,
            effective_status: "Synthetic accepted output receipt for graph seam test.".into(),
        },
        publication,
    )
}

library_fixture_tests! {
// Synthetic UI receipt data only. This constructs no worker, DSP admission or
// native-write permit; actual production observations remain render-owned.
fn graph_processing_pair(
    owner: &eq_editor::EditorViewModel,
) -> (kouphonic::eq_contract::ProcessingWriteObservation, Arc<kouphonic::eq_contract::DspKey>) {
    use kouphonic::eq_contract::*;
    use std::num::NonZeroU64;
    let applied = owner.applied.as_ref().unwrap();
    let key = Arc::new(applied.key.clone());
    let mut original = owner.saved.clone();
    original.revision = key.document_revision;
    original.active_profile_id = applied.profile.id;
    original.profiles = BoundedVec::new(vec![applied.profile.clone()]).unwrap();
    let intent = ProcessingIntent::capture(&original, key.dsp_revision).unwrap();
    let span = applied.accepted_span.span;
    let transaction = NativeTransactionId::new(
        NonZeroU64::new(key.identity.output_epoch).unwrap(),
        NonZeroU64::new(key.identity.device_generation).unwrap(),
        NonZeroU64::new(1).unwrap(),
    );
    let extent = NativeTransactionExtent::new(transaction, span).unwrap();
    let content = ContentWriteSpan::new(extent, key.identity, span, span).unwrap();
    let actual = ProcessingWriteObservation::new(
        content, intent,
        RepresentationIncarnation::new(NonZeroU64::new(key.identity.source_generation).unwrap()),
        SourceBindingSerial::new(key.identity.source_generation).unwrap(),
        ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Filtered),
    ).unwrap();
    (actual, key)
}

#[test]
fn eq_graph_binding_receipt_refresh_preserves_geometry_and_refuses_stale_applied() {
    use kouphonic::{eq_contract::*, pcm::Precision};
    let view = tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        eq_editor::Admission::Accepted
    });
    let requests = Rc::new(RefCell::new(Vec::new()));
    let received = requests.clone();
    binding.on_graph_request(move |intent| received.borrow_mut().push(intent));
    let geometry = eq_graph::tests::publication(
        &[(300., 6., 2.), (1000., 12., 20.)],
        Precision::F32,
        48000,
        true,
    );
    let (owner1, p1) = graph_receipt_fixture(geometry.clone(), 1);
    binding.set_preview_tuple(48000, Precision::F32);
    let receipt1 = graph_processing_pair(&owner1);
    binding.publish(owner1, None);
    binding.publish_processing_graph_status(true, Some(receipt1.clone()), None, None);
    view.invoke_eq_open();
    view.invoke_eq_graph_start();
    binding.inject_processing_graph(p1.clone(), &receipt1).unwrap();
    binding.finish_graph_test();
    view.invoke_eq_select_point("2".into(), true);
    let cold = binding.graph_counters();
    let main = view.get_eq_composite_path();
    let selected = view.get_eq_selected_path();
    let actual = view.get_eq_actual_path();
    assert!(!main.is_empty() && !selected.is_empty() && !actual.is_empty());
    assert!(
        view.get_eq_graph_status()
            .contains("Actual applied static response")
    );
    let requests_before = requests.borrow().len();

    // Scalar, document/profile/DSP revisions, token, source/metadata/output
    // receipt fences all change. Exact EQ parameters and rounded bits do not.
    let (owner2, p2) = graph_receipt_fixture(geometry, 2);
    let receipt2 = graph_processing_pair(&owner2);
    binding.publish(owner2, None);
    binding.publish_processing_graph_status(true, Some(receipt2.clone()), None, None);
    view.invoke_eq_graph_start();
    assert_eq!(requests.borrow().len(), requests_before + 1);
    assert_eq!(
        view.get_eq_composite_path(),
        main,
        "saved curve stays visible"
    );
    assert_eq!(view.get_eq_selected_path(), selected);
    assert!(
        view.get_eq_actual_path().is_empty(),
        "old receipt overlay withheld"
    );
    assert!(
        view.get_eq_graph_status()
            .contains("No confirmed applied response")
    );
    assert_eq!(binding.graph_counters(), cold);
    assert_eq!(
        binding.inject_processing_graph(p1, &receipt1),
        Err(eq_graph::GraphError::Identity)
    );
    assert!(view.get_eq_actual_path().is_empty());
    assert_eq!(view.get_eq_composite_path(), main);
    assert_eq!(binding.graph_counters(), cold);

    binding.inject_processing_graph(p2.clone(), &receipt2).unwrap();
    binding.finish_graph_test();
    assert_eq!(view.get_eq_composite_path(), main);
    assert_eq!(view.get_eq_selected_path(), selected);
    assert_eq!(view.get_eq_actual_path(), actual);
    assert!(
        view.get_eq_graph_status()
            .contains("Actual applied static response")
    );
    assert_eq!(
        binding.graph_counters(),
        cold,
        "new valid receipt reuses geometry and paths"
    );
    let mut retained = p2.clone();
    retained.preview_current = false;
    retained.preview_error = Some(kouphonic::processing::eq::DspError::RoundoffBoundUnavailable);
    binding.inject_processing_graph(retained, &receipt2).unwrap();
    binding.finish_graph_test();
    assert_eq!(view.get_eq_composite_path(), main);
    assert_eq!(view.get_eq_actual_path(), actual);
    assert!(
        view.get_eq_graph_status()
            .contains("retained coefficient preview")
    );
    assert!(
        view.get_eq_graph_status()
            .contains("RoundoffBoundUnavailable")
    );
    assert_eq!(
        binding.graph_counters(),
        cold,
        "candidate availability is not geometry"
    );
    binding.inject_processing_graph(p2.clone(), &receipt2).unwrap();
    let mut invalid = p2;
    invalid.applied.as_mut().unwrap().0.metadata_revision = std::num::NonZeroU64::new(99);
    assert_eq!(
        binding.inject_processing_graph(invalid, &receipt2),
        Err(eq_graph::GraphError::Identity)
    );
    assert_eq!(
        view.get_eq_actual_path(),
        actual,
        "invalid publication cannot replace valid facts"
    );
    assert_eq!(binding.graph_counters(), cold);
    println!(
        "receipt K1->K2: before={cold:?}, after={:?}; paths preserved, stale key refused",
        binding.graph_counters()
    );
}

#[test]
fn eq_graph_binding_real_coefficient_rate_precision_changes_invalidate_geometry() {
    use kouphonic::{eq_contract::*, pcm::Precision};
    let view = tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        eq_editor::Admission::Accepted
    });
    let cases = [
        (6., 48000, Precision::F32),
        (9., 48000, Precision::F32), // real rounded coefficient change
        (9., 44100, Precision::F32), // actual output rate change
        (9., 44100, Precision::F64), // actual sample precision change
    ];
    let mut previous: Option<(eq_graph::Counters, u64, u64)> = None;
    for (index, (gain, rate, precision)) in cases.into_iter().enumerate() {
        let p = eq_graph::tests::publication(&[(300., gain, 2.)], precision, rate, true);
        let (owner, p) = graph_receipt_fixture(p, index as u64 + 1);
        binding.set_preview_tuple(rate, precision);
        let receipt = graph_processing_pair(&owner);
        binding.publish(owner, None);
        binding.publish_processing_graph_status(true, Some(receipt.clone()), None, None);
        if index == 0 {
            view.invoke_eq_open();
        }
        assert!(view.get_eq_composite_path().is_empty());
        assert!(view.get_eq_actual_path().is_empty());
        binding.inject_processing_graph(p, &receipt).unwrap();
        binding.finish_graph_test();
        assert!(!view.get_eq_composite_path().is_empty());
        assert!(!view.get_eq_actual_path().is_empty());
        let counters = binding.graph_counters();
        if let Some((old, main_builds, _)) = previous {
            assert!(counters.0.evaluations > old.evaluations);
            assert!(counters.0.band_builds > old.band_builds);
            assert!(counters.0.composite_builds > old.composite_builds);
            assert_eq!(counters.1, main_builds + 1);
        }
        println!(
            "real geometry control {index}, {rate}Hz/{precision:?}, gain {gain}: {counters:?}"
        );
        previous = Some(counters);
    }
}

#[test]
fn eq_graph_binding_unavailable_new_profile_keeps_distinct_validated_deleted_applied() {
    use kouphonic::{eq_contract::*, pcm::Precision, processing::eq::DspError};
    let view = tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        eq_editor::Admission::Accepted
    });
    let actual = eq_graph::tests::publication(&[(300., 6., 2.)], Precision::F32, 48000, true);
    let (mut owner, mut p) = graph_receipt_fixture(actual, 1);
    let mut candidate =
        eq_graph::tests::publication(&[(1000., 9., 3.)], Precision::F32, 48000, true);
    let mut new_profile = owner.saved.profiles.as_slice()[0].clone();
    new_profile.id = ProfileId::new(2).unwrap();
    new_profile.name = ProfileName::new("Replacement").unwrap();
    new_profile.points = candidate.intent.shape.points.clone();
    owner.saved.revision = DocumentRevision::new(2).unwrap();
    owner.saved.active_profile_id = new_profile.id;
    owner.saved.next_profile_id = ProfileId::new(3).unwrap();
    owner.saved.profiles = BoundedVec::new(vec![new_profile.clone()]).unwrap();
    candidate.intent.shape.profile = new_profile.id;
    p.intent = candidate.intent.clone();
    p.saved_or_draft = None;
    p.preview_current = false;
    p.preview_error = Some(DspError::RoundoffBoundUnavailable);
    binding.set_preview_tuple(48000, Precision::F32);
    let receipt = graph_processing_pair(&owner);
    binding.publish(owner, None);
    binding.publish_processing_graph_status(true, Some(receipt.clone()), None, None);
    view.invoke_eq_open();
    binding.inject_processing_graph(p.clone(), &receipt).unwrap();
    binding.finish_graph_test();
    assert!(
        view.get_eq_composite_path().is_empty(),
        "no invented flat/old saved preview"
    );
    assert!(view.get_eq_selected_path().is_empty());
    assert!(
        !view.get_eq_actual_path().is_empty(),
        "independent old accepted response remains"
    );
    assert!(view.get_eq_status().contains("Saved profile: Replacement"));
    assert!(view.get_eq_processing_status().contains("Actual processing: EQ and scalar processing"));
    assert!(view.get_eq_processing_status().contains("document 1"),
        "actual receipt remains bound to the prior document, separately from Replacement");
    assert!(
        view.get_eq_graph_status()
            .contains("RoundoffBoundUnavailable")
    );
    assert!(
        view.get_eq_graph_status()
            .contains("Actual applied static response")
    );
    assert_eq!(binding.graph_counters().0.band_builds, 0);
    assert_eq!(binding.graph_counters().0.composite_builds, 1);
    let actual_only = binding.graph_counters();
    p.preview_error = None;
    p.saved_or_draft = candidate.saved_or_draft;
    p.preview_current = true;
    binding.inject_processing_graph(p, &receipt).unwrap();
    binding.finish_graph_test();
    assert!(!view.get_eq_composite_path().is_empty());
    assert!(!view.get_eq_actual_path().is_empty());
    assert!(view.get_eq_graph_status().contains("Saved EQ preview"));
    assert!(
        !view
            .get_eq_graph_status()
            .contains("RoundoffBoundUnavailable")
    );
    assert_eq!(binding.graph_counters().0.composite_builds, 2);
    println!(
        "actual-only={actual_only:?}, actual plus distinct preview={:?}",
        binding.graph_counters()
    );
}

#[test]
fn eq_graph_binding_legacy_publication_cannot_supply_an_actual_curve_even_with_current_receipt() {
    use kouphonic::{eq_contract::*, pcm::Precision};
    let view = tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        panic!("graph publication cannot save")
    });
    let geometry = eq_graph::tests::publication(&[(1000., 6., 1.)], Precision::F32, 48000, true);
    let (owner, publication) = graph_receipt_fixture(geometry, 1);
    let receipt = graph_processing_pair(&owner);
    binding.publish(owner, None);
    binding.publish_processing_graph_status(true, Some(receipt.clone()), None, None);
    binding.set_preview_tuple(48000, Precision::F32);
    view.invoke_eq_open();
    assert_eq!(binding.inject_graph(publication.clone()), Err(eq_graph::GraphError::Identity));
    assert!(view.get_eq_actual_path().is_empty());
    binding.inject_processing_graph(publication, &receipt).unwrap();
    binding.finish_graph_test();
    assert!(!view.get_eq_actual_path().is_empty());
}
}

#[test]
fn eq_graph_binding_injection_selection_resize_scalar_cache_and_hidden_work() {
    use kouphonic::eq_contract::*;
    use slint::Model;
    let view = tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        eq_editor::Admission::Accepted
    });
    let requests = Rc::new(RefCell::new(Vec::new()));
    let received = requests.clone();
    binding.on_graph_request(move |intent| received.borrow_mut().push(intent));
    let p = eq_graph::tests::publication(
        &[(300., 6., 2.), (1000., 12., 20.)],
        kouphonic::pcm::Precision::F32,
        48000,
        true,
    );
    let mut saved = EqDocument::default();
    let mut profile = saved.profiles.as_slice()[0].clone();
    profile.enabled = true;
    profile.points = p.intent.shape.points.clone();
    saved.profiles = BoundedVec::new(vec![profile]).unwrap();
    saved.next_point_id = PointId::new(3).unwrap();
    binding.publish(
        eq_editor::EditorViewModel {
            saved: saved.clone(),
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: "Graph test; no Applied receipt.".into(),
        },
        None,
    );
    view.invoke_eq_open();
    view.invoke_eq_graph_start();
    assert_eq!(requests.borrow().len(), 1);
    assert!(binding.graph_intent().unwrap().fallback);
    assert!(view.get_eq_graph_status().contains("EQ-only response"));
    binding.inject_graph(p.clone()).unwrap();
    binding.finish_graph_test();
    assert!(!view.get_eq_composite_path().is_empty());
    assert!(view.get_eq_actual_path().is_empty());
    assert_eq!(view.get_eq_points().row_count(), 2);
    let cold = binding.graph_counters();
    let main = view.get_eq_composite_path();
    for _ in 0..50 {
        binding.inject_graph(p.clone()).unwrap();
    }
    binding.finish_graph_test();
    assert_eq!(
        binding.graph_counters(),
        cold,
        "equivalent coefficient publications must not rebuild paths or response"
    );
    view.invoke_eq_select_point("2".into(), true);
    assert!(!view.get_eq_selected_path().is_empty());
    for width in [624., 1280., 900.] {
        view.window().set_size(slint::LogicalSize::new(width, 700.));
    }
    let token = view.invoke_eq_begin("".into(), 0);
    view.invoke_eq_edit(token.clone(), "1.123456789".into());
    assert_eq!(binding.graph_counters().0.evaluations, cold.0.evaluations);
    assert_eq!(binding.graph_counters().1, cold.1);
    assert_eq!(view.get_eq_composite_path(), main);
    view.invoke_eq_cancel(token);
    view.invoke_eq_close();
    let hidden = binding.graph_counters();
    binding.inject_graph(p.clone()).unwrap();
    binding.finish_graph_test();
    assert_eq!(binding.graph_counters().0, hidden.0);
    view.invoke_eq_open();
    binding.finish_graph_test();
    assert_eq!(binding.graph_counters().0.evaluations, cold.0.evaluations);
    let mut stale = p;
    stale.intent.rate = 44100;
    assert_eq!(
        binding.inject_graph(stale),
        Err(eq_graph::GraphError::Identity)
    );
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    view.window().set_size(slint::LogicalSize::new(1000., 900.));
    view.show().unwrap();
    view.invoke_reveal_eq_graph();
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    let image = view.window().take_snapshot().unwrap();
    assert!(image.width() > 0 && image.height() > 0);
    if let Some(root) = std::env::var_os("KOUPHONIC_EQ_GRAPH_SNAPSHOT_ROOT") {
        use std::io::Write;
        let root = std::path::PathBuf::from(root);
        assert!(root.is_absolute());
        let mut pixels = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("headless-graph.rgba"))
            .unwrap();
        pixels.write_all(image.as_bytes()).unwrap();
        let mut size = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("headless-graph-size.txt"))
            .unwrap();
        write!(size, "{} {}", image.width(), image.height()).unwrap();
    }
    println!(
        "binding cold={cold:?}, hidden={hidden:?}, reopened={:?}",
        binding.graph_counters()
    );
    let intent = binding.graph_intent().unwrap();
    let before = binding.graph_counters().0;
    binding
        .graph_unavailable(
            &intent,
            kouphonic::processing::eq::DspError::RoundoffBoundUnavailable,
        )
        .unwrap();
    assert!(view
        .get_eq_graph_status()
        .contains("RoundoffBoundUnavailable"));
    assert!(view.get_eq_composite_path().is_empty());
    assert_eq!(binding.graph_counters().0, before);
}
