// GPL-3.0-only. Appended to the derived exact MainWindow isolation harness.
mod wheel_reflow_geometry {
    use super::super::*;
    use kouphonic::eq_contract::*;
    use slint::platform::{
        WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    };
    use slint::private_unstable_api::re_exports::{
        AccessibleStringProperty, ItemRc, SupportedAccessibilityAction, WindowInner,
    };
    use slint::{ComponentHandle, Model};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::Duration,
    };

    struct Platform(Rc<Cell<Duration>>);
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> Duration {
            self.0.get()
        }
    }
    #[derive(Clone, Copy, Debug, serde::Serialize)]
    struct Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    }
    fn rect(item: &ItemRc) -> Rect {
        let g = item.geometry();
        let p = item.map_to_window(g.origin);
        Rect {
            x: p.x,
            y: p.y,
            width: g.size.width,
            height: g.size.height,
        }
    }
    fn items(item: ItemRc, found: &mut Vec<ItemRc>) {
        found.push(item.clone());
        let mut child = item.first_child();
        while let Some(item) = child {
            items(item.clone(), found);
            child = item.next_sibling();
        }
    }
    fn all(view: &MainWindow) -> Vec<ItemRc> {
        let mut found = Vec::new();
        items(
            ItemRc::new_root(WindowInner::from_pub(view.window()).component()),
            &mut found,
        );
        found
    }
    fn slider(view: &MainWindow) -> ItemRc {
        all(view)
            .into_iter()
            .find(|i| {
                i.accessible_string_property(AccessibleStringProperty::Label)
                    .as_deref()
                    == Some("Frequency (Hz)")
                    && i.supported_accessibility_actions()
                        .contains(SupportedAccessibilityAction::Increment)
            })
            .expect("actual frequency slider item")
    }
    fn slider_path(item: ItemRc, path: &mut Vec<ItemRc>) -> bool {
        path.push(item.clone());
        if item
            .accessible_string_property(AccessibleStringProperty::Label)
            .as_deref()
            == Some("Frequency (Hz)")
            && item
                .supported_accessibility_actions()
                .contains(SupportedAccessibilityAction::Increment)
        {
            return true;
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            if slider_path(item.clone(), path) {
                return true;
            }
            child = item.next_sibling();
        }
        path.pop();
        false
    }
    fn render(view: &MainWindow) {
        let _ = view.window().take_snapshot().unwrap();
    }
    fn scroll(view: &MainWindow, position: slint::LogicalPosition, amount: f32) {
        view.window().dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.,
            delta_y: amount,
        });
        slint::platform::update_timers_and_animations();
        render(view);
    }
    fn publish(saved: EqDocument, effective: &str) -> eq_editor::EditorViewModel {
        eq_editor::EditorViewModel {
            saved,
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: effective.into(),
        }
    }
    fn document(name: &str, value: f64) -> EqDocument {
        let mut d = EqDocument::default();
        let mut p = d.profiles.as_slice()[0].clone();
        p.name = ProfileName::new(name).unwrap();
        p.enabled = true;
        p.rg_mode = ReplayGainMode::Disabled;
        p.preamp_applied_db = PreampDb::new(-6.).unwrap();
        p.preamp_without_db = PreampDb::new(-6.).unwrap();
        p.points = BoundedVec::new(
            (1..=32)
                .map(|id| EqPoint {
                    id: PointId::new(id).unwrap(),
                    frequency_hz: FrequencyHz::new(if id == 32 {
                        value
                    } else {
                        30. * 500_f64.powf((id - 1) as f64 / 31.)
                    })
                    .unwrap(),
                    gain_db: PointGainDb::new(if id % 3 == 1 { 0. } else { -0.25 }).unwrap(),
                    q: QualityFactor::new(0.7).unwrap(),
                })
                .collect(),
        )
        .unwrap();
        d.profiles = BoundedVec::new(vec![p]).unwrap();
        d.next_point_id = PointId::new(33).unwrap();
        d
    }
    fn sample(view: &MainWindow, stage: &str) -> serde_json::Value {
        render(view);
        let target = slider(view);
        let mut path = Vec::new();
        assert!(slider_path(
            ItemRc::new_root(WindowInner::from_pub(view.window()).component()),
            &mut path
        ));
        let mut ancestors = Vec::new();
        for item in path {
            let g = item.geometry();
            ancestors.push(serde_json::json!({"local_y":g.origin.y,"local_height":g.size.height,"window":rect(&item)}));
        }
        let labels = [
            view.get_eq_effective_status(),
            view.get_eq_gain_status(),
            view.get_eq_status(),
            view.get_eq_graph_status(),
        ];
        let rows: Vec<_> = all(view)
            .into_iter()
            .filter_map(|item| {
                let label = item.accessible_string_property(AccessibleStringProperty::Label)?;
                if !label.is_empty()
                    && (labels.iter().any(|s| s == &label)
                        || label == "Draft"
                        || label == "Selected point"
                        || label.starts_with("EQ response"))
                {
                    Some(serde_json::json!({"label":label.as_str(),"rect":rect(&item)}))
                } else {
                    None
                }
            })
            .collect();
        let result = serde_json::json!({"stage":stage,"target":rect(&target),"plot_y":view.get_eq_plot_y(),"content_height":view.get_eq_content_height(),"draft":view.get_eq_draft(),"pending":view.get_eq_pending(),"saved_revision":view.get_eq_saved_revision().as_str(),"rows":rows,"ancestors":ancestors});
        println!(
            "reflow {stage}: {:?}; draft={} pending={}",
            rect(&target),
            view.get_eq_draft(),
            view.get_eq_pending()
        );
        result
    }
    fn setup(
        font: f32,
        width: u32,
        value: f64,
        name: &str,
    ) -> (
        MainWindow,
        Rc<eq_binding::Binding>,
        Rc<RefCell<Vec<ProfileOperation>>>,
        EqDocument,
    ) {
        let view = MainWindow::new().unwrap();
        view.set_motion_speed_index(3);
        view.set_song_font_size(font);
        view.window()
            .set_size(slint::PhysicalSize::new(width, 1000));
        let received = Rc::new(RefCell::new(Vec::new()));
        let calls = received.clone();
        let binding =
            eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), move |op| {
                calls.borrow_mut().push(op);
                eq_editor::Admission::Accepted
            });
        let weak = Rc::downgrade(&binding);
        binding.on_graph_request(move |intent| {
            if let Some(binding) = weak.upgrade() {
                binding.request_graph_preview(intent);
            }
        });
        let d = document(name, value);
        binding.publish(publish(d.clone(), ""), None);
        view.show().unwrap();
        view.invoke_eq_open();
        view.invoke_eq_select_point("32".into(), true);
        binding.finish_graph_test();
        view.invoke_reveal_eq_graph();
        render(&view);
        let r = rect(&slider(&view));
        let desired = view.get_eq_panel_y() + view.get_eq_panel_height() * 0.48;
        scroll(
            &view,
            slint::LogicalPosition::new(view.get_eq_panel_x() + 18., view.get_eq_panel_y() + 24.),
            desired - r.y,
        );
        let r = rect(&slider(&view));
        assert!(
            r.y >= view.get_eq_panel_y()
                && r.y + r.height <= view.get_eq_panel_y() + view.get_eq_panel_height(),
            "target must be visible beforebegin: {r:?}"
        );
        (view, binding, received, d)
    }
    fn acknowledge(
        view: &MainWindow,
        binding: &eq_binding::Binding,
        mut d: EqDocument,
        operation: &ProfileOperation,
        value: f64,
    ) -> EqDocument {
        let mut p = d.profiles.as_slice()[0].clone();
        let mut points = p.points.clone().into_vec();
        points[31].frequency_hz = FrequencyHz::new(value).unwrap();
        p.points = BoundedVec::new(points).unwrap();
        p.revision = ProfileRevision::new(2).unwrap();
        d.profiles = BoundedVec::new(vec![p]).unwrap();
        d.revision = DocumentRevision::new(2).unwrap();
        binding.publish(
            publish(
                d.clone(),
                "Saved; no admitted output/capture is available for DSP preparation.",
            ),
            Some(&SaveResult {
                token: operation.token,
                document_revision: d.revision,
                disposition: SaveDisposition::Durable,
            }),
        );
        render(view);
        d
    }
    fn retain(name: &str, samples: &[serde_json::Value]) {
        if let Some(root) = std::env::var_os("KOUPHONIC_EQ_GRAPH_SNAPSHOT_ROOT") {
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(
                std::path::Path::new(&root).join(name),
                serde_json::to_vec_pretty(samples).unwrap(),
            )
            .unwrap();
        }
    }
    #[test]
    fn eq_wheel_geometry_publication_stages_have_a_stable_target_before_any_scroll_input() {
        let clock = Rc::new(Cell::new(Duration::ZERO));
        slint::platform::set_platform(Box::new(Platform(clock.clone()))).unwrap();
        let (view, binding, received, d) = setup(36., 1280, 15000., "UI verification profile");
        clock.set(Duration::from_secs(5));
        slint::platform::update_timers_and_animations();
        let mut samples = vec![sample(&view, "beforebegin")];
        let token = view.invoke_eq_begin("32".into(), 2);
        samples.push(sample(&view, "cleanbegin"));
        for (i, at) in [0, 35, 94, 162, 222].into_iter().enumerate() {
            clock.set(Duration::from_millis(5000 + at));
            slint::platform::update_timers_and_animations();
            view.invoke_eq_wheel(token.clone(), 1);
            samples.push(sample(&view, &format!("step{}-publication", i + 1)));
            binding.finish_graph_test();
            samples.push(sample(&view, &format!("step{}-graph", i + 1)));
        }
        clock.set(Duration::from_millis(5371));
        slint::platform::update_timers_and_animations();
        assert!(received.borrow().is_empty());
        clock.set(Duration::from_millis(5372));
        slint::platform::update_timers_and_animations();
        assert_eq!(received.borrow().len(), 1);
        samples.push(sample(&view, "pending"));
        binding.publish(publish(d.clone(), "Saving profile…"), None);
        samples.push(sample(&view, "saving-status"));
        let op = received.borrow()[0].clone();
        assert!(matches!(
            op.action,
            ProfileAction::SetPoint { value: 15005., .. }
        ));
        let d = acknowledge(&view, &binding, d, &op, 15005.);
        samples.push(sample(&view, "durable-ack"));
        binding.finish_graph_test();
        samples.push(sample(&view, "saved-graph"));
        clock.set(Duration::from_secs(6));
        slint::platform::update_timers_and_animations();
        binding.publish(
            publish(
                d,
                "Saved; no admitted output/capture is available for DSP preparation.",
            ),
            None,
        );
        samples.push(sample(&view, "settled"));
        retain("publication-stages.json", &samples);
        let baseline = &samples[0]["target"];
        let moved: Vec<_> = samples
            .iter()
            .filter(|s| &s["target"] != baseline)
            .map(|s| &s["stage"])
            .collect();
        view.hide().unwrap();
        assert!(
            moved.is_empty(),
            "routine publication moved the target before any scroll event: {moved:?}"
        );
    }
    #[test]
    fn eq_wheel_fixed_pointer_matrix_coalesces_and_leaves_manual_scroll_and_errors_available() {
        let clock = Rc::new(Cell::new(Duration::ZERO));
        slint::platform::set_platform(Box::new(Platform(clock.clone()))).unwrap();
        let mut failures = Vec::new();
        for (case, (font, width)) in [(36., 1280), (14., 1280), (36., 640)]
            .into_iter()
            .enumerate()
        {
            let base = case as u64 * 10000;
            clock.set(Duration::from_millis(base));
            let name = if width == 640 {
                "音楽".repeat(31) + "QA"
            } else {
                "UI verification profile".into()
            };
            let original = if font == 14. { 15000.125 } else { 15000. };
            let expected = original + 5.;
            let (view, binding, received, d) = setup(font, width, original, &name);
            clock.set(Duration::from_millis(base + 5000));
            slint::platform::update_timers_and_animations();
            let start = rect(&slider(&view));
            let position = slint::LogicalPosition::new(
                start.x + start.width * 0.5,
                start.y + start.height * 0.5,
            );
            let mut samples = vec![sample(&view, "fixed-pointer-before")];
            for (i, offset) in [0, 35, 94, 162, 222].into_iter().enumerate() {
                clock.set(Duration::from_millis(base + 5000 + offset));
                slint::platform::update_timers_and_animations();
                scroll(&view, position, 60.);
                samples.push(sample(&view, &format!("fixed-pointer-event{}", i + 1)));
                binding.finish_graph_test();
                samples.push(sample(&view, &format!("fixed-pointer-graph{}", i + 1)));
            }
            retain(
                &format!("pointer-events-font{font:.0}-width{width}.json"),
                &samples,
            );
            clock.set(Duration::from_millis(base + 5371));
            slint::platform::update_timers_and_animations();
            assert!(
                received.borrow().is_empty(),
                "must wait150ms after the last hit"
            );
            clock.set(Duration::from_millis(base + 5372));
            slint::platform::update_timers_and_animations();
            assert_eq!(received.borrow().len(), 1, "one coalesced save");
            let op = received.borrow()[0].clone();
            let value = match op.action {
                ProfileAction::SetPoint {
                    point,
                    field: PointField::Frequency,
                    value,
                    ..
                } if point.get() == 32 => value,
                _ => panic!("unexpected operation: {:?}", op.action),
            };
            if value != expected {
                failures.push(format!(
                    "{font}px/{width}: fixed pointer produced{value}, expected{expected}"
                ));
            }
            samples.push(sample(&view, "fixed-pointer-pending"));
            binding.publish(publish(d.clone(), "Saving profile…"), None);
            samples.push(sample(&view, "fixed-pointer-saving"));
            let saved = acknowledge(&view, &binding, d, &op, value);
            samples.push(sample(&view, "fixed-pointer-ack"));
            binding.finish_graph_test();
            samples.push(sample(&view, "fixed-pointer-saved-graph"));
            clock.set(Duration::from_millis(base + 6000));
            slint::platform::update_timers_and_animations();
            samples.push(sample(&view, "fixed-pointer-settled"));
            assert_eq!(received.borrow().len(), 1);
            assert_eq!(view.get_eq_saved_revision().as_str(), "2");
            assert!(
                view.get_eq_status()
                    .contains("No confirmed applied EQ snapshot")
            );
            assert!(view.get_eq_actual_path().is_empty());
            assert_eq!(
                saved.profiles.as_slice()[0].points.as_slice()[31]
                    .frequency_hz
                    .get(),
                value
            );
            if font == 14. {
                assert_ne!(
                    value,
                    value.round(),
                    "finer imported precision must survive"
                );
            }
            let baseline = &samples[0]["target"];
            for stage in &samples {
                if &stage["target"] != baseline {
                    failures.push(format!(
                        "{font}px/{width}: target moved at{}",
                        stage["stage"]
                    ));
                }
            }
            let safe = slint::LogicalPosition::new(
                view.get_eq_panel_x() + 18.,
                view.get_eq_panel_y() + 24.,
            );
            let before = rect(&slider(&view)).y;
            scroll(&view, safe, -50.);
            let manual = rect(&slider(&view)).y;
            assert!(
                (manual - before).abs() > 1.,
                "manual scrolling afterACK must remain available"
            );
            clock.set(Duration::from_millis(base + 7000));
            slint::platform::update_timers_and_animations();
            render(&view);
            assert_eq!(
                rect(&slider(&view)).y,
                manual,
                "no continuous scroll correction afterACK"
            );
            let token = view.invoke_eq_begin("32".into(), 2);
            view.invoke_eq_wheel(token.clone(), 1);
            view.invoke_eq_cancel(token);
            binding.finish_graph_test();
            let before = rect(&slider(&view)).y;
            scroll(&view, safe, 50.);
            let manual = rect(&slider(&view)).y;
            assert!(
                (manual - before).abs() > 1.,
                "manual scrolling aftercancel must remain available"
            );
            clock.set(Duration::from_millis(base + 8000));
            slint::platform::update_timers_and_animations();
            render(&view);
            assert_eq!(
                rect(&slider(&view)).y,
                manual,
                "cancel releases all correction"
            );
            assert_eq!(received.borrow().len(), 1, "cancel/late timer cannot save");
            let displayed = view.get_eq_scalars().row_data(2).unwrap().text;
            assert!(
                displayed
                    .split_once('.')
                    .is_none_or(|(_, fraction)| fraction.len() <= 2)
            );
            let error = "Readback required; existing profile was preserved. ".repeat(8);
            binding.publish(publish(saved, &error), None);
            render(&view);
            assert_eq!(view.get_eq_effective_status().as_str(), error);
            assert_eq!(rect(&slider(&view)).y, manual, "owner status preserves the editor position");
            samples.push(sample(&view, "long-owner-status-projection"));
            retain(
                &format!("pointer-font{font:.0}-width{width}.json"),
                &samples,
            );
            view.hide().unwrap();
        }
        assert!(
            failures.is_empty(),
            "fixed-pointer/layout failures: {failures:?}"
        );
    }
    fn slider_pixels(view: &MainWindow) -> Vec<[u8; 3]> {
        let r = rect(&slider(view));
        let picture = view.window().take_snapshot().unwrap();
        let width = picture.width() as usize;
        let pixels = picture.as_slice();
        // This left-hand rail/background never intersects the high-frequency
        // thumb. A pending-only opacity/style change alters these real pixels.
        let mut result = Vec::new();
        for y in 4..32 {
            for x in 3..28 {
                let pixel = pixels[(r.y.round() as usize + y) * width + r.x.round() as usize + x];
                result.push([pixel.r, pixel.g, pixel.b]);
            }
        }
        result
    }
    #[test]
    fn eq_scalar_pending_keeps_fixed_pointer_pixels_live_and_coalesces_the_next_gesture() {
        let clock = Rc::new(Cell::new(Duration::ZERO));
        slint::platform::set_platform(Box::new(Platform(clock.clone()))).unwrap();
        let mut evidence = Vec::new();
        for (case, (font, width)) in [(36., 1280), (14., 1280), (36., 640)]
            .into_iter()
            .enumerate()
        {
            let base = case as u64 * 10000;
            clock.set(Duration::from_millis(base));
            let (view, binding, received, d) =
                setup(font, width, 15000., "UI verification profile");
            clock.set(Duration::from_millis(base + 5000));
            slint::platform::update_timers_and_animations();
            let start = rect(&slider(&view));
            let position = slint::LogicalPosition::new(
                start.x + start.width * 0.5,
                start.y + start.height * 0.5,
            );
            scroll(&view, position, 60.);
            binding.finish_graph_test();
            let pixels = slider_pixels(&view);
            let mut stages = vec![sample(&view, "scalar-draft")];
            clock.set(Duration::from_millis(base + 5150));
            slint::platform::update_timers_and_animations();
            stages.push(sample(&view, "scalar-first-pending"));
            assert!(view.get_eq_pending());
            assert!(view.get_eq_scalars().row_data(2).unwrap().interactive);
            assert_eq!(
                pixels,
                slider_pixels(&view),
                "pending must not dim the slider"
            );
            assert_eq!(received.borrow().len(), 1);
            let first = received.borrow()[0].clone();
            for at in [5200, 5235, 5294, 5362, 5422] {
                clock.set(Duration::from_millis(base + at));
                slint::platform::update_timers_and_animations();
                scroll(&view, position, 60.);
                binding.finish_graph_test();
                assert!(view.get_eq_pending());
                assert!(view.get_eq_notice().contains("Saving"));
                assert!(view.get_eq_scalars().row_data(2).unwrap().interactive);
                stages.push(sample(&view, "scalar-followup-wheel"));
            }
            assert_eq!(view.get_eq_scalars().row_data(2).unwrap().scalar, 15006.);
            clock.set(Duration::from_millis(base + 5572));
            slint::platform::update_timers_and_animations();
            assert_eq!(
                received.borrow().len(),
                1,
                "one original operation until its ACK"
            );
            let mut saved = acknowledge(&view, &binding, d, &first, 15001.);
            assert_eq!(received.borrow().len(), 2, "exactly one completed followup");
            assert!(view.get_eq_pending());
            assert_eq!(view.get_eq_saved_revision().as_str(), "2");
            let followup = received.borrow()[1].clone();
            assert_eq!(followup.base_document_revision.get(), 2);
            assert_ne!(followup.token, first.token);
            assert!(matches!(
                followup.action,
                ProfileAction::SetPoint { value: 15006., .. }
            ));
            stages.push(sample(&view, "scalar-own-ack-followup-pending"));
            assert_eq!(
                pixels,
                slider_pixels(&view),
                "followup must not dim the rail"
            );
            let mut p = saved.profiles.as_slice()[0].clone();
            let mut points = p.points.clone().into_vec();
            points[31].frequency_hz = FrequencyHz::new(15006.).unwrap();
            p.points = BoundedVec::new(points).unwrap();
            p.revision = ProfileRevision::new(3).unwrap();
            saved.profiles = BoundedVec::new(vec![p]).unwrap();
            saved.revision = DocumentRevision::new(3).unwrap();
            binding.publish(
                publish(
                    saved,
                    "Saved; no admitted output/capture is available for DSP preparation.",
                ),
                Some(&SaveResult {
                    token: followup.token,
                    document_revision: DocumentRevision::new(3).unwrap(),
                    disposition: SaveDisposition::Durable,
                }),
            );
            binding.finish_graph_test();
            stages.push(sample(&view, "scalar-final-ack"));
            assert!(!view.get_eq_pending());
            assert_eq!(received.borrow().len(), 2);
            assert_eq!(
                pixels,
                slider_pixels(&view),
                "ACK must not change slider styling"
            );
            assert!(view.get_eq_status().contains("No confirmed applied"));
            for stage in &stages {
                assert_eq!(
                    stage["target"], stages[0]["target"],
                    "stable pointer target: {stage}"
                );
            }
            evidence.push(
                serde_json::json!({"font":font,"width":width,"stages":stages,"rail_pixels":pixels}),
            );
            view.hide().unwrap();
        }
        retain("scalar-pending-style-transitions.json", &evidence);
    }
}

#[test]
fn eq_profile_accessible_value_requests_one_stable_id_and_waits_for_saved_ack() {
    use super::*;
    use kouphonic::eq_contract::*;
    // Test-only traversal of the pinned Slint generated accessibility tree.
    // Invoke the actual control action used by AccessKit's ValuePattern route.
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction, AccessibleStringProperty, ItemRc, SupportedAccessibilityAction,
        WindowInner,
    };
    fn find(item: ItemRc, label: &str) -> Option<ItemRc> {
        if item
            .accessible_string_property(AccessibleStringProperty::Label)
            .as_deref()
            == Some(label)
        {
            return Some(item);
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            if let Some(found) = find(item.clone(), label) {
                return Some(found);
            }
            child = item.next_sibling();
        }
        None
    }
    let view = tests::isolated_component();
    let received = Rc::new(RefCell::new(Vec::new()));
    let calls = received.clone();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), move |op| {
        calls.borrow_mut().push(op);
        eq_editor::Admission::Accepted
    });
    let mut saved = EqDocument::default();
    saved.profiles = BoundedVec::new(
        [(1, "QA Flat"), (2, "QA Unicode 音楽"), (3, "QA profile 3")]
            .into_iter()
            .map(|(id, name)| {
                EqProfile::flat(ProfileId::new(id).unwrap(), ProfileName::new(name).unwrap())
            })
            .collect(),
    )
    .unwrap();
    saved.active_profile_id = ProfileId::new(2).unwrap();
    saved.next_profile_id = ProfileId::new(4).unwrap();
    let publish = |saved| eq_editor::EditorViewModel {
        saved,
        dsp: None,
        applied: None,
        deferred: None,
        effective_status: String::new(),
    };
    binding.publish(publish(saved.clone()), None);
    view.show().unwrap();
    view.invoke_eq_open();
    slint::platform::update_timers_and_animations();
    let profile = find(
        ItemRc::new_root(WindowInner::from_pub(view.window()).component()),
        "EQ profile",
    )
    .unwrap();
    let set = |name: &str| {
        profile.accessible_action(&AccessibilityAction::SetValue(name.into()));
        slint::platform::update_timers_and_animations();
    };
    assert!(
        received.borrow().is_empty(),
        "initialization cannot select/save"
    );
    set("QA Unicode 音楽");
    set("unknown profile");
    assert!(received.borrow().is_empty(), "same/unknown name is a no-op");
    set("QA profile 3");
    assert_eq!(
        received.borrow().len(),
        1,
        "accessible value change must request selection"
    );
    assert!(
        profile
            .supported_accessibility_actions()
            .contains(SupportedAccessibilityAction::SetValue)
    );
    let operation = received.borrow()[0].clone();
    assert!(matches!(operation.action, ProfileAction::Select {profile} if profile.get() == 3));
    assert_eq!(operation.base_document_revision, saved.revision);
    assert!(view.get_eq_pending());
    assert_eq!(
        view.get_eq_profile_control_index(),
        1,
        "durable saved selection remains visible until ACK"
    );
    assert_eq!(view.get_eq_profile_control_value(), "QA Unicode 音楽");
    set("QA profile 3");
    set("QA Flat");
    assert_eq!(
        received.borrow().len(),
        1,
        "pending requests must not queue more saves"
    );
    saved.revision = DocumentRevision::new(2).unwrap();
    saved.active_profile_id = ProfileId::new(3).unwrap();
    binding.publish(
        publish(saved.clone()),
        Some(&SaveResult {
            token: operation.token,
            document_revision: saved.revision,
            disposition: SaveDisposition::Durable,
        }),
    );
    slint::platform::update_timers_and_animations();
    assert!(!view.get_eq_pending());
    assert_eq!(view.get_eq_profile_control_index(), 2);
    assert_eq!(view.get_eq_profile_control_value(), "QA profile 3");
    set("QA profile 3");
    assert_eq!(
        received.borrow().len(),
        1,
        "reselect must not create an operation/revision"
    );
    assert!((view.get_eq_saved_revision().as_str() == "2"));
    view.hide().unwrap();
}

slint::slint! {
    import { EqNumber } from "../../src/eq_controls.slint";
    import { CheckBox } from "std-widgets.slint";
    export component EqRestoreHarness inherits Window {
        width: 360px; height: 180px;
        in property <string> value;
        in property <bool> invalid;
        out property <string> displayed: number.displayed-text;
        out property <string> error: number.validation;
        public function focus-number() { number.focus(); }
        public function focus-checkbox() { checkbox.focus(); }
        callback begin() -> string;
        callback edit(string,string);
        callback finish(string,bool);
        number := EqNumber {
            x: 8px; y: 8px; width: parent.width - 16px;
            value: root.value; invalid: root.invalid;
            label: "Preamp when ReplayGain is applied (dB)";
            range-label: "-24 to 24";
            begin => { root.begin() }
            edit(token,text) => { root.edit(token,text); }
            finish(token,blur) => { root.finish(token,blur); }
        }
        checkbox := CheckBox { x: 8px; y: 120px; text: "Suppress boosts (best effort)"; }
    }
}

#[test]
fn eq_number_invalid_draft_survives_checkbox_focus_and_close_restores_without_saving() {
    use super::*;
    use kouphonic::eq_contract::*;
    use slint::{Model, platform::WindowEvent};
    let view = tests::isolated_component();
    let received = Rc::new(RefCell::new(Vec::new()));
    let calls = received.clone();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), move |op| {
        calls.borrow_mut().push(op);
        eq_editor::Admission::Accepted
    });
    let mut saved = EqDocument::default();
    let mut profile = saved.profiles.as_slice()[0].clone();
    profile.preamp_applied_db = PreampDb::new(2.).unwrap();
    saved.profiles = BoundedVec::new(vec![profile]).unwrap();
    binding.publish(
        eq_editor::EditorViewModel {
            saved: saved.clone(),
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: String::new(),
        },
        None,
    );
    view.invoke_eq_open();
    let field = EqRestoreHarness::new().unwrap();
    let project = {
        let view = view.as_weak();
        let field = field.as_weak();
        Rc::new(move || {
            let view = view.upgrade().unwrap();
            let field = field.upgrade().unwrap();
            let scalar = view.get_eq_scalars().row_data(0).unwrap();
            field.set_value(scalar.text);
            field.set_invalid(scalar.invalid);
        })
    };
    {
        let view = view.as_weak();
        field.on_begin(move || view.upgrade().unwrap().invoke_eq_begin("".into(), 0));
    }
    {
        let view = view.as_weak();
        let project = project.clone();
        field.on_edit(move |token, text| {
            view.upgrade().unwrap().invoke_eq_edit(token, text);
            project();
        });
    }
    {
        let view = view.as_weak();
        let project = project.clone();
        field.on_finish(move |token, blur| {
            view.upgrade().unwrap().invoke_eq_finish(token, blur);
            project();
        });
    }
    project();
    field.show().unwrap();
    field
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    field.invoke_focus_number();
    let key = |text: slint::SharedString| {
        field
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        field
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    };
    // Replace the one-character saved value through the real LineEdit input.
    key(slint::platform::Key::Home.into());
    key(slint::platform::Key::Delete.into());
    key("NaN".into());
    slint::platform::update_timers_and_animations();
    assert_eq!(field.get_displayed(), "NaN");
    assert!(field.get_error().contains("Invalid value"));
    assert!(view.get_eq_draft());
    key(slint::platform::Key::Return.into());
    assert_eq!(
        field.get_displayed(),
        "NaN",
        "Enter retains invalid correction draft"
    );
    assert!(received.borrow().is_empty());
    field.invoke_focus_checkbox();
    slint::platform::update_timers_and_animations();
    assert!(
        view.get_eq_draft(),
        "focus movement retains unconfirmed text"
    );
    assert_eq!(field.get_displayed(), "NaN");
    assert!(field.get_error().contains("Invalid value"));
    assert!(received.borrow().is_empty());
    view.invoke_eq_close();
    assert!(!view.get_eq_visible());
    view.invoke_eq_open();
    project();
    // Deliver EqNumber's changed-value notification before reading the separate
    // widget. Ordinary focus above still retains the unconfirmed draft.
    slint::platform::update_timers_and_animations();
    assert!(!view.get_eq_draft());
    assert_eq!(field.get_error(), "");
    assert_eq!(view.get_eq_scalars().row_data(0).unwrap().text, "2");
    assert_eq!(
        field.get_displayed(),
        "2",
        "actual LineEdit must restore last-good text"
    );
    assert!(view.get_eq_notice().is_empty());
    assert!((view.get_eq_saved_revision().as_str() == "1"));
    assert!(
        received.borrow().is_empty(),
        "invalid edit/focus must not submit a save"
    );
    let exact = 0.123456789123_f64;
    let mut profile = saved.profiles.as_slice()[0].clone();
    profile.preamp_applied_db = PreampDb::new(exact).unwrap();
    saved.profiles = BoundedVec::new(vec![profile]).unwrap();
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
    project();
    slint::platform::update_timers_and_animations();
    assert_eq!(field.get_displayed().as_str(), "0.12");
    field.invoke_focus_number();
    field.invoke_focus_checkbox();
    slint::platform::update_timers_and_animations();
    assert_eq!(field.get_displayed().as_str(), "0.12");
    assert!(
        received.borrow().is_empty(),
        "hydration and unchanged focus must not save or quantize"
    );
    field.hide().unwrap();
}

#[test]
fn eq_profile_selection_first_popup_hydrates_nonzero_saved_active_without_an_operation() {
    use super::*;
    use kouphonic::eq_contract::*;
    let view = tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1000, 900));
    view.show().unwrap();
    let operations = Rc::new(RefCell::new(Vec::new()));
    let received = operations.clone();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), move |op| {
        received.borrow_mut().push(op);
        eq_editor::Admission::Accepted
    });
    let mut saved = EqDocument::default();
    let flat = EqProfile::flat(
        ProfileId::new(1).unwrap(),
        ProfileName::new("QA Flat").unwrap(),
    );
    let unicode = EqProfile::flat(
        ProfileId::new(2).unwrap(),
        ProfileName::new("QA Unicode 音楽").unwrap(),
    );
    let third = EqProfile::flat(
        ProfileId::new(3).unwrap(),
        ProfileName::new("QA Third").unwrap(),
    );
    saved.active_profile_id = unicode.id;
    saved.next_profile_id = ProfileId::new(4).unwrap();
    saved.profiles = BoundedVec::new(vec![flat, unicode, third]).unwrap();
    let publish = |saved| eq_editor::EditorViewModel {
        saved,
        dsp: None,
        applied: None,
        deferred: None,
        effective_status: "Profile hydration fixture; no Applied receipt.".into(),
    };
    binding.publish(publish(saved.clone()), None);
    assert!(!view.get_eq_visible());
    view.invoke_eq_open();
    slint::platform::update_timers_and_animations();
    let image = view.window().take_snapshot().unwrap();
    assert_eq!(view.get_eq_profile_index(), 1);
    assert_eq!(view.get_eq_profile_control_index(), 1);
    assert_eq!(view.get_eq_profile_control_value(), "QA Unicode 音楽");
    if let Some(root) = std::env::var_os("KOUPHONIC_EQ_GRAPH_SNAPSHOT_ROOT") {
        use std::io::Write;
        let root = std::path::PathBuf::from(root);
        let mut raw = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("first-popup.rgba"))
            .unwrap();
        raw.write_all(image.as_bytes()).unwrap();
        std::fs::write(
            root.join("first-popup-size.txt"),
            format!("{} {}", image.width(), image.height()),
        )
        .unwrap();
    }
    assert!(
        operations.borrow().is_empty(),
        "hydration must not submit Select"
    );
    binding.publish(publish(saved.clone()), None);
    view.invoke_eq_close();
    view.invoke_eq_open();
    slint::platform::update_timers_and_animations();
    assert_eq!(view.get_eq_profile_control_index(), 1);
    assert_eq!(view.get_eq_profile_control_value(), "QA Unicode 音楽");
    assert!(operations.borrow().is_empty());
    assert!((view.get_eq_saved_revision().as_str() == "1"));
    view.invoke_eq_action(0, "3".into());
    assert_eq!(operations.borrow().len(), 1);
    assert!(view.get_eq_pending());
    assert_eq!(
        view.get_eq_profile_index(),
        1,
        "Saved remains authoritative until ACK"
    );
    let operation = operations.borrow()[0].clone();
    saved.revision = DocumentRevision::new(2).unwrap();
    saved.active_profile_id = ProfileId::new(3).unwrap();
    binding.publish(
        publish(saved.clone()),
        Some(&SaveResult {
            token: operation.token,
            document_revision: DocumentRevision::new(2).unwrap(),
            disposition: SaveDisposition::Durable,
        }),
    );
    slint::platform::update_timers_and_animations();
    assert_eq!(view.get_eq_profile_control_index(), 2);
    assert_eq!(view.get_eq_profile_control_value(), "QA Third");
    assert_eq!(operations.borrow().len(), 1);
    let mut profiles = saved.profiles.into_vec();
    profiles[1].name = ProfileName::new("QA Third").unwrap();
    saved.profiles = BoundedVec::new(profiles).unwrap();
    saved.active_profile_id = ProfileId::new(2).unwrap();
    saved.revision = DocumentRevision::new(3).unwrap();
    binding.publish(publish(saved), None);
    slint::platform::update_timers_and_animations();
    assert_eq!(
        view.get_eq_profile_control_index(),
        1,
        "equal names must preserve saved ID/index"
    );
    assert_eq!(view.get_eq_profile_control_value(), "QA Third");
    assert_eq!(
        operations.borrow().len(),
        1,
        "equal-name hydration cannot submit a selection"
    );
}

#[test]
fn eq_binding_generated_callbacks_project_checked_ids_and_never_fake_saved_or_applied() {
    use super::*;
    use kouphonic::eq_contract::*;
    use slint::Model;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::Duration,
    };
    struct TestPlatform {
        window: Rc<MinimalSoftwareWindow>,
        time: Rc<Cell<Duration>>,
    }
    impl slint::platform::Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.window.clone())
        }
        fn duration_since_start(&self) -> Duration {
            self.time.get()
        }
    }
    let clock = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(TestPlatform {
        window: MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer),
        time: clock.clone(),
    }))
    .unwrap();
    let view = MainWindow::new().unwrap();
    let operations = Rc::new(RefCell::new(Vec::new()));
    let received = operations.clone();
    let binding = eq_binding::Binding::attach(
        &view,
        OperationToken::new(9007199254740993).unwrap(),
        move |op| {
            received.borrow_mut().push(op);
            eq_editor::Admission::Accepted
        },
    );
    view.invoke_eq_open();
    assert!(!view.get_eq_available());
    assert!(view.get_eq_status().contains("no saved or applied"));
    let mut document = EqDocument::default();
    let mut p = document.profiles.as_slice()[0].clone();
    p.points
        .try_push(EqPoint {
            id: PointId::new(9007199254740993).unwrap(),
            frequency_hz: FrequencyHz::new(1000.123456789123).unwrap(),
            gain_db: PointGainDb::new(0.).unwrap(),
            q: QualityFactor::new(1.).unwrap(),
        })
        .unwrap();
    document.profiles = BoundedVec::new(vec![p]).unwrap();
    binding.publish(
        eq_editor::EditorViewModel {
            saved: document.clone(),
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: "No render publication.".into(),
        },
        None,
    );
    assert!(view.get_eq_available());
    assert_eq!(view.get_eq_profile_ids().row_data(0).unwrap().as_str(), "1");
    assert_eq!(view.get_eq_points().row_count(), 1);
    let id = "9007199254740993".into();
    let token = view.invoke_eq_begin(id, 2);
    assert_eq!(token.as_str(), "9007199254740993");
    assert_eq!(view.get_eq_selected_id().as_str(), "9007199254740993");
    assert_eq!(
        view.get_eq_scalars().row_data(2).unwrap().text.as_str(),
        "1000.12"
    );
    view.invoke_eq_finish(token.clone(), false);
    view.invoke_eq_finish(token.clone(), true);
    assert!(operations.borrow().is_empty());
    let token = view.invoke_eq_begin("9007199254740993".into(), 2);
    view.invoke_eq_edit(token.clone(), "1234.56789123".into());
    view.invoke_eq_finish(token.clone(), false);
    view.invoke_eq_finish(token.clone(), true);
    assert_eq!(operations.borrow().len(), 1);
    assert!(view.get_eq_pending());
    assert!((view.get_eq_saved_revision().as_str() == "1"));
    assert!(view.get_eq_status().contains("No confirmed applied"));
    let operation = operations.borrow()[0].clone();
    assert_eq!(operation.token.get(), 9007199254740994);
    assert!(
        matches!(operation.action,ProfileAction::SetPoint{point,..} if point.get()==9007199254740993)
    );
    document.revision = DocumentRevision::new(2).unwrap();
    let result = SaveResult {
        token: operation.token,
        document_revision: document.revision,
        disposition: SaveDisposition::Durable,
    };
    binding.publish(
        eq_editor::EditorViewModel {
            saved: document,
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: "No render publication.".into(),
        },
        Some(&result),
    );
    assert!(!view.get_eq_pending());
    assert!((view.get_eq_saved_revision().as_str() == "2"));
    assert!(view.get_eq_status().contains("No confirmed applied"));
    let token = view.invoke_eq_begin("".into(), 0);
    view.invoke_eq_wheel(token.clone(), 1);
    clock.set(Duration::from_millis(100));
    slint::platform::update_timers_and_animations();
    view.invoke_eq_wheel(token.clone(), 1);
    clock.set(Duration::from_millis(249));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        operations.borrow().len(),
        1,
        "wheel must wait 150 ms since latest input"
    );
    clock.set(Duration::from_millis(250));
    slint::platform::update_timers_and_animations();
    assert_eq!(operations.borrow().len(), 2);
    view.invoke_eq_finish(token, true);
    clock.set(Duration::from_millis(500));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        operations.borrow().len(),
        2,
        "late blur/timer must not duplicate"
    );
}

#[test]
fn eq_binding_late_row_32_publishes_local_invalid_fields_and_retains_exact_value_on_rejection() {
    use super::*;
    use kouphonic::eq_contract::*;
    use slint::Model;
    let view = tests::isolated_component();
    let received = Rc::new(RefCell::new(Vec::new()));
    let calls = received.clone();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), move |op| {
        calls.borrow_mut().push(op);
        eq_editor::Admission::Accepted
    });
    let mut document = EqDocument::default();
    let mut profile = document.profiles.as_slice()[0].clone();
    for id in 1..=32 {
        profile
            .points
            .try_push(EqPoint {
                id: PointId::new(id).unwrap(),
                frequency_hz: FrequencyHz::new(1000.123456789123).unwrap(),
                gain_db: PointGainDb::new(0.).unwrap(),
                q: QualityFactor::new(1.).unwrap(),
            })
            .unwrap();
    }
    document.profiles = BoundedVec::new(vec![profile]).unwrap();
    document.next_point_id = PointId::new(33).unwrap();
    binding.publish(
        eq_editor::EditorViewModel {
            saved: document,
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: String::new(),
        },
        None,
    );
    view.invoke_eq_open();
    for (index, text) in [(2, "NaN"), (3, "25"), (4, "0")] {
        let token = view.invoke_eq_begin("32".into(), index);
        view.invoke_eq_edit(token.clone(), text.into());
        view.invoke_eq_finish(token.clone(), false);
        let row = view.get_eq_points().row_data(31).unwrap();
        assert_eq!(row.id.as_str(), "32");
        assert_eq!(
            (row.frequency_invalid, row.gain_invalid, row.q_invalid),
            (index == 2, index == 3, index == 4)
        );
        assert!(
            view.get_eq_scalars()
                .row_data(index as usize)
                .unwrap()
                .invalid
        );
        view.invoke_eq_finish(token.clone(), true);
        let row = view.get_eq_points().row_data(31).unwrap();
        assert!(row.frequency_invalid || row.gain_invalid || row.q_invalid);
        view.invoke_eq_cancel(token);
        let row = view.get_eq_points().row_data(31).unwrap();
        assert!(!row.frequency_invalid && !row.gain_invalid && !row.q_invalid);
        assert_eq!(row.frequency.as_str(), "1000.12");
    }
    assert!(received.borrow().is_empty());
    assert_eq!(view.get_eq_points().row_count(), 32);
}

#[test]
fn eq_binding_nyquist_reason_tracks_draft_invalid_fallback_and_cancel_without_receipts() {
    use super::*;
    use kouphonic::{eq_contract::*, pcm::Precision};
    use slint::Model;
    let view = tests::isolated_component();
    let received = Rc::new(RefCell::new(Vec::new()));
    let calls = received.clone();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), move |op| {
        calls.borrow_mut().push(op);
        eq_editor::Admission::Accepted
    });
    let mut saved = EqDocument::default();
    let mut profile = saved.profiles.as_slice()[0].clone();
    profile.points = BoundedVec::new(
        [10000., 12000., 13000.]
            .into_iter()
            .enumerate()
            .map(|(index, frequency)| EqPoint {
                id: PointId::new(index as u64 + 1).unwrap(),
                frequency_hz: FrequencyHz::new(frequency).unwrap(),
                gain_db: PointGainDb::new(0.).unwrap(),
                q: QualityFactor::new(1.).unwrap(),
            })
            .collect(),
    )
    .unwrap();
    saved.profiles = BoundedVec::new(vec![profile]).unwrap();
    saved.next_point_id = PointId::new(4).unwrap();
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
    // Display tuple only: this does not admit a 24 kHz playback route.
    binding.set_preview_tuple(24000, Precision::F64);
    view.invoke_eq_open();
    let rows = || {
        let model = view.get_eq_points();
        (0..model.row_count())
            .map(|index| model.row_data(index).unwrap())
            .collect::<Vec<_>>()
    };
    let inactive = "Inactive: at or above preview Nyquist frequency";
    assert_eq!(
        rows()
            .iter()
            .map(|row| row.reason.as_str())
            .collect::<Vec<_>>(),
        ["", inactive, inactive]
    );
    for (id, draft, expected_inactive) in [
        ("1", "13000", true),
        ("3", "10000", false),
        ("1", "12000", true),
        ("2", "11999", false),
    ] {
        let mut original = rows()
            .into_iter()
            .find(|row| row.id.as_str() == id)
            .unwrap();
        original.selected = true;
        let token = view.invoke_eq_begin(id.into(), 2);
        assert!(!token.is_empty());
        view.invoke_eq_edit(token.clone(), draft.into());
        let current = rows();
        assert_eq!(
            current
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["1", "2", "3"],
            "draft frequency must not reorder committed rows"
        );
        let row = current.iter().find(|row| row.id.as_str() == id).unwrap();
        assert_eq!(row.frequency.as_str(), draft);
        assert_eq!(
            row.reason.as_str(),
            if expected_inactive { inactive } else { "" }
        );
        let frequency = draft.parse::<f64>().unwrap();
        assert_eq!(
            row.x,
            ((frequency / 20.).ln() / (20000_f64 / 20.).ln()) as f32
        );
        let intent = binding.graph_intent().unwrap();
        assert_eq!(
            intent
                .shape
                .points
                .as_slice()
                .iter()
                .find(|point| point.id.get().to_string() == id)
                .unwrap()
                .frequency_hz
                .get(),
            frequency
        );
        view.invoke_eq_edit(token.clone(), "NaN".into());
        let row = rows()
            .into_iter()
            .find(|row| row.id.as_str() == id)
            .unwrap();
        assert!(row.frequency_invalid);
        assert_eq!(row.frequency.as_str(), "NaN");
        assert_eq!(row.x, original.x);
        assert_eq!(row.reason, original.reason);
        view.invoke_eq_cancel(token);
        assert_eq!(
            rows()
                .into_iter()
                .find(|row| row.id.as_str() == id)
                .unwrap(),
            original
        );
        assert!(!view.get_eq_pending());
        assert!((view.get_eq_saved_revision().as_str() == "1"));
        assert!(
            view.get_eq_status()
                .contains("No confirmed applied EQ snapshot")
        );
        assert!(view.get_eq_actual_path().is_empty());
    }
    assert!(
        received.borrow().is_empty(),
        "drafts must not fabricate a save"
    );
}

#[test]
fn eq_binding_overlap_32_points_preserves_exact_draft_inflight_and_selection_projection() {
    use super::*;
    use kouphonic::eq_contract::*;
    use slint::Model;
    let view = tests::isolated_component();
    let received = Rc::new(RefCell::new(Vec::new()));
    let calls = received.clone();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), move |op| {
        calls.borrow_mut().push(op);
        eq_editor::Admission::Accepted
    });
    let requests = Rc::new(RefCell::new(Vec::new()));
    let calls = requests.clone();
    binding.on_graph_request(move |intent| calls.borrow_mut().push(intent));
    let mut saved = EqDocument::default();
    let mut profile = saved.profiles.as_slice()[0].clone();
    profile.points = BoundedVec::new(
        (1..=32)
            .map(|id| EqPoint {
                id: PointId::new(id).unwrap(),
                frequency_hz: FrequencyHz::new(1000.).unwrap(),
                gain_db: PointGainDb::new(0.).unwrap(),
                q: QualityFactor::new(1.).unwrap(),
            })
            .collect(),
    )
    .unwrap();
    saved.profiles = BoundedVec::new(vec![profile]).unwrap();
    saved.next_point_id = PointId::new(33).unwrap();
    let owner = eq_editor::EditorViewModel {
        saved,
        dsp: None,
        applied: None,
        deferred: None,
        effective_status: String::new(),
    };
    binding.publish(owner.clone(), None);
    view.invoke_eq_open();
    let rows = || {
        let model = view.get_eq_points();
        (0..model.row_count())
            .map(|index| model.row_data(index).unwrap())
            .collect::<Vec<_>>()
    };
    let original = rows();
    assert_eq!(original.len(), 32);
    assert!(original.iter().all(|row| row.overlap == 32));
    assert_eq!(
        original
            .iter()
            .map(|row| row.id.to_string())
            .collect::<Vec<_>>(),
        (1..=32).map(|id| id.to_string()).collect::<Vec<_>>()
    );
    view.invoke_eq_graph_start();
    let cold = binding.graph_counters();
    let main_path = view.get_eq_composite_path();
    let request_count = requests.borrow().len();
    for (index, id) in ["32", "1", "17"].into_iter().enumerate() {
        view.invoke_eq_select_point(id.into(), true);
        view.invoke_eq_graph_start();
        let current = rows();
        assert_eq!(current.iter().filter(|row| row.selected).count(), 1);
        assert!(
            current
                .iter()
                .find(|row| row.id.as_str() == id)
                .unwrap()
                .selected
        );
        assert!(current.iter().all(|row| row.overlap == 32));
        assert_eq!(requests.borrow().len(), request_count);
        let counters = binding.graph_counters();
        assert_eq!(counters.0, cold.0, "selection must not sample responses");
        assert_eq!(
            counters.1, cold.1,
            "selection must not rebuild the main path"
        );
        assert_eq!(view.get_eq_composite_path(), main_path);
        assert_eq!(
            counters.2,
            cold.2 + index as u64 + 1,
            "each distinct selection updates only the selected overlay"
        );
    }
    for (field, draft) in [(3, "1"), (3, "0.0000000000000001"), (2, "500")] {
        let token = view.invoke_eq_begin("32".into(), field);
        assert!(!token.is_empty());
        view.invoke_eq_edit(token.clone(), draft.into());
        let current = rows();
        for (index, row) in current.iter().enumerate() {
            assert_eq!(row.id, original[index].id);
            assert_eq!(row.overlap, if index == 31 { 1 } else { 31 });
        }
        assert_eq!(
            if field == 2 {
                current[31].frequency.as_str()
            } else {
                current[31].gain.as_str()
            },
            draft
        );
        view.invoke_eq_edit(token.clone(), "NaN".into());
        let invalid = rows();
        assert!(invalid.iter().all(|row| row.overlap == 32));
        assert_eq!(
            (invalid[31].x, invalid[31].y),
            (original[31].x, original[31].y)
        );
        view.invoke_eq_cancel(token);
        assert!(rows().iter().all(|row| row.overlap == 32));
    }
    // Admission preserves the draft geometry while Saved is still revision 1.
    let token = view.invoke_eq_begin("32".into(), 2);
    view.invoke_eq_edit(token.clone(), "2000".into());
    let draft = rows();
    view.invoke_eq_finish(token, false);
    assert!(view.get_eq_pending());
    assert!(draft.iter().all(|row| {
        row.frequency_edit_available == (row.id == "32")
            && !row.gain_edit_available
            && !row.q_edit_available
    }));
    // Geometry/value/selection remain exact. Submission releases the one local
    // draft slot, so each canonical field may now begin a newer bounded draft.
    let mut in_flight = draft.clone();
    for row in &mut in_flight {
        row.frequency_edit_available = true;
        row.gain_edit_available = true;
        row.q_edit_available = true;
    }
    assert_eq!(rows(), in_flight);
    assert!((view.get_eq_saved_revision().as_str() == "1"));
    assert!(
        view.get_eq_status()
            .contains("No confirmed applied EQ snapshot")
    );
    assert!(view.get_eq_actual_path().is_empty());
    let operation = received.borrow()[0].clone();
    assert_eq!(received.borrow().len(), 1);
    assert!(
        matches!(operation.action, ProfileAction::SetPoint { point, field: PointField::Frequency, value, .. } if point.get() == 32 && value == 2000.)
    );
    binding.publish(
        owner,
        Some(&SaveResult {
            token: operation.token,
            document_revision: DocumentRevision::new(1).unwrap(),
            disposition: SaveDisposition::Rejected(SaveFailure::Invalid),
        }),
    );
    assert!(!view.get_eq_pending());
    assert_eq!(rows(), draft, "rejection retains exact correction geometry");
    let correction = view.invoke_eq_begin("32".into(), 2);
    assert_ne!(correction.as_str(), operation.token.get().to_string());
    view.invoke_eq_cancel(correction);
    assert!(rows().iter().all(|row| row.overlap == 32));
    assert_eq!(
        received.borrow().len(),
        1,
        "rejection must not retry saving"
    );
    assert!((view.get_eq_saved_revision().as_str() == "1"));
    assert!(view.get_eq_actual_path().is_empty());
}

#[test]
fn eq_popup_pointer_surfaces_child_layers_and_pending_ack_preserve_the_editor() {
    use super::*;
    use kouphonic::eq_contract::*;
    use slint::platform::{PointerEventButton, WindowEvent};
    let view = tests::isolated_component();
    view.set_ready(true);
    view.set_motion_speed_index(3);
    let operations = Rc::new(RefCell::new(Vec::new()));
    let received = operations.clone();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), move |op| {
        received.borrow_mut().push(op);
        eq_editor::Admission::Accepted
    });
    let mut saved = EqDocument::default();
    binding.publish(
        eq_editor::EditorViewModel {
            saved: saved.clone(),
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: "Pointer containment witness".into(),
        },
        None,
    );
    view.window().set_size(slint::LogicalSize::new(1000., 800.));
    view.show().unwrap();
    view.invoke_eq_open();
    let render = || {
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
    };
    let pointer = |pressed: bool, x: f32, y: f32| {
        let position = slint::LogicalPosition::new(x, y);
        view.window().dispatch_event(if pressed {
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            }
        } else {
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            }
        });
    };
    let click = |x, y| {
        pointer(true, x, y);
        pointer(false, x, y);
        render();
    };
    render();
    let inside = (view.get_eq_panel_x() + 4., view.get_eq_panel_y() + 100.);
    for (x, y) in [
        inside,
        (view.get_eq_panel_x() + 60., view.get_eq_panel_y() + 28.),
    ] {
        click(x, y);
        assert!(
            view.get_eq_visible(),
            "passive title/padding must not dismiss"
        );
    }
    pointer(true, inside.0, inside.1);
    pointer(false, 2., 2.);
    assert!(view.get_eq_visible(), "inside press/outside release");
    pointer(true, 2., 2.);
    pointer(false, inside.0, inside.1);
    assert!(view.get_eq_visible(), "outside press/inside release");
    view.invoke_eq_action(3, "".into());
    render();
    assert_eq!(view.get_eq_dialog(), 3);
    let child_width = view.get_eq_profile_dialog_width();
    assert!((280. ..=540.).contains(&child_width), "New profile dialog width: {child_width}");
    assert!(view.get_eq_dialog_name_focused());
    for _ in 0..4 {
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Tab.into(),
        });
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: slint::platform::Key::Tab.into(),
        });
    }
    assert!(
        view.get_eq_dialog_name_focused(),
        "Tab wraps inside the child instead of escaping to the background"
    );
    view.window().dispatch_event(WindowEvent::KeyPressed {
        text: slint::platform::Key::Shift.into(),
    });
    for _ in 0..2 {
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Tab.into(),
        });
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: slint::platform::Key::Tab.into(),
        });
    }
    view.window().dispatch_event(WindowEvent::KeyReleased {
        text: slint::platform::Key::Shift.into(),
    });
    assert!(
        view.get_eq_dialog_cancel_focused(),
        "reverse Tab wraps through Create to the Close action"
    );
    click(
        view.get_eq_profile_dialog_x() + 30.,
        view.get_eq_profile_dialog_y() + 25.,
    );
    assert_eq!(view.get_eq_dialog(), 3, "child heading is contained");
    click(view.get_eq_panel_x() + 4., view.get_eq_panel_y() + 80.);
    assert_eq!(view.get_eq_dialog(), 0, "outside closes only the child");
    assert!(view.get_eq_visible());
    assert_eq!(view.get_eq_profile_action_focused(), 3);
    view.invoke_eq_action(3, "".into());
    view.invoke_eq_name_edited("Created after ACK".into());
    view.invoke_eq_dialog_create();
    assert!(view.get_eq_pending() && view.get_eq_dialog() == 0);
    let creation = operations.borrow().last().unwrap().clone();
    saved = saved.apply_operation(&creation).unwrap();
    binding.publish(
        eq_editor::EditorViewModel {
            saved: saved.clone(),
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: String::new(),
        },
        Some(&SaveResult {
            token: creation.token,
            document_revision: saved.revision,
            disposition: SaveDisposition::Durable,
        }),
    );
    render();
    assert_eq!(
        view.get_eq_profile_action_focused(),
        3,
        "return to invoking icon after durable ACK re-enables it"
    );
    let token = view.invoke_eq_begin("".into(), 0);
    view.invoke_eq_edit(token.clone(), "1.234567891".into());
    view.invoke_eq_finish(token, false);
    assert!(view.get_eq_pending());
    click(inside.0, inside.1);
    assert!(view.get_eq_visible());
    let operation = operations.borrow().last().unwrap().clone();
    saved = saved.apply_operation(&operation).unwrap();
    let result = SaveResult {
        token: operation.token,
        document_revision: saved.revision,
        disposition: SaveDisposition::Durable,
    };
    binding.publish(
        eq_editor::EditorViewModel {
            saved,
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: "Pointer containment witness".into(),
        },
        Some(&result),
    );
    assert!(
        view.get_eq_visible(),
        "interior pending click cannot queue a deferred Close"
    );
    click(2., 2.);
    assert!(
        !view.get_eq_visible(),
        "true outside press/release still closes"
    );
    view.hide().unwrap();
}

slint::slint! {
    import { EqNumber, EqGestureSlider } from "../../src/eq_controls.slint";
    export component EqCrossFieldHarness inherits Window {
        width: 400px; height: 260px;
        in property <string> a-value;
        in property <string> b-value;
        in property <string> c-value;
        in property <bool> a-admitted: true;
        in property <bool> b-admitted: true;
        in property <bool> c-admitted: true;
        out property <string> a-text: a.displayed-text;
        out property <string> b-text: b.displayed-text;
        out property <string> c-text: c.displayed-text;
        out property <bool> c-focused: c.has-input-focus;
        public function focus-a() { a.focus(); }
        public function focus-b() { b.focus(); }
        public function focus-c() { c.focus(); }
        callback begin(int) -> string;
        callback edit(string,string);
        callback finish(string,bool);
        callback move(string,float);
        callback wheel(string,int);
        callback increment(string,int);
        a := EqNumber { x: 8px; y: 8px; width: 168px; label: "A frequency"; value: root.a-value; edit-available: root.a-admitted; begin => { root.begin(2) } edit(t,v) => { root.edit(t,v); } finish(t,b) => { root.finish(t,b); } }
        b := EqNumber { x: 8px; y: 64px; width: 168px; label: "B gain"; value: root.b-value; edit-available: root.b-admitted; begin => { root.begin(3) } edit(t,v) => { root.edit(t,v); } finish(t,b) => { root.finish(t,b); } }
        c := EqNumber { x: 8px; y: 120px; width: 168px; label: "C Q"; value: root.c-value; edit-available: root.c-admitted; begin => { root.begin(4) } edit(t,v) => { root.edit(t,v); } finish(t,b) => { root.finish(t,b); } }
        EqGestureSlider { x: 8px; y: 192px; width: 320px; label: "C Q slider"; scalar: 0.7; position: 0.5; minimum: 0.1; maximum: 20; edit-available: root.c-admitted; begin => { root.begin(4) } move(t,v) => { root.move(t,v); } wheel(t,v) => { root.wheel(t,v); } increment(t,v) => { root.increment(t,v); } finish(t,b) => { root.finish(t,b); } }
    }
}

#[test]
fn eq_scalar_crossfield_tab_pointer_and_slider_refuse_c_before_native_input_and_preserve_b() {
    use super::*;
    use kouphonic::eq_contract::*;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::{
        ComponentHandle, Model,
        platform::{PointerEventButton, WindowEvent},
    };
    struct Platform;
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
    }
    slint::platform::set_platform(Box::new(Platform)).unwrap();
    let view = MainWindow::new().unwrap();
    let received = Rc::new(RefCell::new(Vec::new()));
    let calls = received.clone();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), move |op| {
        calls.borrow_mut().push(op);
        eq_editor::Admission::Accepted
    });
    let mut saved = EqDocument::default();
    let mut p = saved.profiles.as_slice()[0].clone();
    p.points = BoundedVec::new(vec![EqPoint {
        id: PointId::new(1).unwrap(),
        frequency_hz: FrequencyHz::new(15000.).unwrap(),
        gain_db: PointGainDb::new(0.).unwrap(),
        q: QualityFactor::new(0.7).unwrap(),
    }])
    .unwrap();
    saved.profiles = BoundedVec::new(vec![p]).unwrap();
    saved.next_point_id = PointId::new(2).unwrap();
    let publication = |saved| eq_editor::EditorViewModel {
        saved,
        dsp: None,
        applied: None,
        deferred: None,
        effective_status: String::new(),
    };
    binding.publish(publication(saved.clone()), None);
    view.invoke_eq_open();
    view.invoke_eq_select_point("1".into(), true);
    let fields = EqCrossFieldHarness::new().unwrap();
    fields.window().set_size(slint::PhysicalSize::new(400, 260));
    let project = {
        let view = view.as_weak();
        let fields = fields.as_weak();
        Rc::new(move || {
            let view = view.upgrade().unwrap();
            let fields = fields.upgrade().unwrap();
            let model = view.get_eq_scalars();
            let a = model.row_data(2).unwrap();
            let b = model.row_data(3).unwrap();
            let c = model.row_data(4).unwrap();
            fields.set_a_value(a.text);
            fields.set_b_value(b.text);
            fields.set_c_value(c.text);
            fields.set_a_admitted(a.edit_available);
            fields.set_b_admitted(b.edit_available);
            fields.set_c_admitted(c.edit_available);
        })
    };
    {
        let view = view.as_weak();
        let project = project.clone();
        fields.on_begin(move |index| {
            let token = view.upgrade().unwrap().invoke_eq_begin("1".into(), index);
            project();
            token
        });
    }
    {
        let view = view.as_weak();
        let project = project.clone();
        fields.on_edit(move |token, text| {
            assert!(!token.is_empty(), "native edit must have admission");
            view.upgrade().unwrap().invoke_eq_edit(token, text);
            project();
        });
    }
    {
        let view = view.as_weak();
        let project = project.clone();
        fields.on_finish(move |token, blur| {
            assert!(!token.is_empty(), "finish must have admission");
            view.upgrade().unwrap().invoke_eq_finish(token, blur);
            project();
        });
    }
    fields.on_move(|token, _| {
        assert!(!token.is_empty());
        panic!("denied C pointer must not move");
    });
    fields.on_wheel(|token, _| {
        assert!(!token.is_empty());
        panic!("denied C wheel must not mutate");
    });
    fields.on_increment(|token, _| {
        assert!(!token.is_empty());
        panic!("denied C key must not mutate");
    });
    project();
    fields.show().unwrap();
    fields
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let key = |text: slint::SharedString| {
        fields
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        fields
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        slint::platform::update_timers_and_animations();
    };
    let replace = |text: &str| {
        key(slint::platform::Key::Home.into());
        for _ in 0..24 {
            key(slint::platform::Key::Delete.into());
        }
        key(text.into());
    };
    let c_pixels = || {
        let snapshot = fields.window().take_snapshot().unwrap();
        let width = snapshot.width() as usize;
        let pixels = snapshot.as_slice();
        (122..152)
            .flat_map(|y| {
                (10..170).map(move |x| {
                    let p = pixels[y * width + x];
                    [p.r, p.g, p.b, p.a]
                })
            })
            .collect::<Vec<_>>()
    };
    fields.invoke_focus_a();
    replace("15001");
    key(slint::platform::Key::Return.into());
    assert_eq!(received.borrow().len(), 1);
    assert_eq!(fields.get_a_text(), "15001");
    let c_before = c_pixels();
    fields.invoke_focus_b();
    replace("2.125");
    key(slint::platform::Key::Return.into());
    assert_eq!(received.borrow().len(), 1);
    assert_eq!(fields.get_b_text(), "2.125");
    assert!(!fields.get_c_admitted());
    assert_eq!(
        c_before,
        c_pixels(),
        "read-only admission must not dim the unfocused C field"
    );
    key(slint::platform::Key::Tab.into());
    assert!(
        fields.get_c_focused(),
        "real Tab must reach C without losing B"
    );
    key("9".into());
    assert_eq!(
        fields.get_c_text(),
        "0.7",
        "read-only must stop native typing, not merely ignore edit callbacks"
    );
    let click = |x, y| {
        let position = slint::LogicalPosition::new(x, y);
        fields.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        fields
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
    };
    click(80., 138.);
    key("8".into());
    assert_eq!(fields.get_c_text(), "0.7");
    // Fluent's accessibility SetValue writes text even for read-only fields.
    // Exercise the actual action and require synchronous authoritative restore.
    {
        use slint::private_unstable_api::re_exports::{
            AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
        };
        fn find(item: ItemRc) -> Option<ItemRc> {
            if item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some("C Q")
            {
                return Some(item);
            }
            let mut child = item.first_child();
            while let Some(item) = child {
                if let Some(found) = find(item.clone()) {
                    return Some(found);
                }
                child = item.next_sibling();
            }
            None
        }
        let c = find(ItemRc::new_root(
            WindowInner::from_pub(fields.window()).component(),
        ))
        .unwrap();
        c.accessible_action(&AccessibilityAction::SetValue("9".into()));
        assert_eq!(
            fields.get_c_text(),
            "0.7",
            "read-only accessibility writes must restore C synchronously"
        );
    }

    click(48., 210.);
    fields
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(48., 210.),
            delta_x: 0.,
            delta_y: 60.,
        });
    key(slint::platform::Key::RightArrow.into());
    assert_eq!(received.borrow().len(), 1);
    assert_eq!(fields.get_b_text(), "2.125");
    let a = received.borrow()[0].clone();
    let mut p = saved.profiles.as_slice()[0].clone();
    let mut points = p.points.clone().into_vec();
    points[0].frequency_hz = FrequencyHz::new(15001.).unwrap();
    p.points = BoundedVec::new(points).unwrap();
    p.revision = ProfileRevision::new(p.revision.get() + 1).unwrap();
    saved.profiles = BoundedVec::new(vec![p]).unwrap();
    saved.revision = DocumentRevision::new(2).unwrap();
    binding.publish(
        publication(saved.clone()),
        Some(&SaveResult {
            token: a.token,
            document_revision: saved.revision,
            disposition: SaveDisposition::Durable,
        }),
    );
    project();
    assert_eq!(
        received.borrow().len(),
        2,
        "B completes only after A exact ACK"
    );
    let b = received.borrow()[1].clone();
    assert!(matches!(
        b.action,
        ProfileAction::SetPoint {
            field: PointField::Gain,
            value: 2.125,
            ..
        }
    ));
    assert_eq!(b.base_document_revision.get(), 2);
    let mut p = saved.profiles.as_slice()[0].clone();
    let mut points = p.points.clone().into_vec();
    points[0].gain_db = PointGainDb::new(2.125).unwrap();
    p.points = BoundedVec::new(points).unwrap();
    p.revision = ProfileRevision::new(p.revision.get() + 1).unwrap();
    saved.profiles = BoundedVec::new(vec![p]).unwrap();
    saved.revision = DocumentRevision::new(3).unwrap();
    binding.publish(
        publication(saved),
        Some(&SaveResult {
            token: b.token,
            document_revision: DocumentRevision::new(3).unwrap(),
            disposition: SaveDisposition::Durable,
        }),
    );
    project();
    assert!(!view.get_eq_pending());
    assert_eq!(view.get_eq_points().row_data(0).unwrap().gain, "2.12");
    fields.invoke_focus_c();
    replace("1.25");
    key(slint::platform::Key::Return.into());
    assert_eq!(
        received.borrow().len(),
        3,
        "C accepts actual input after capacity is available"
    );
    assert!(matches!(
        received.borrow()[2].action,
        ProfileAction::SetPoint {
            field: PointField::Q,
            value: 1.25,
            ..
        }
    ));
    fields.hide().unwrap();
}
