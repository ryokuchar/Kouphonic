// GPL-3.0-only. Real display timer/worker; no native window or audio device.
use super::*;

fn fixture() -> (MainWindow, Rc<Binding>, Rc<Cell<Duration>>) {
    let (view, binding, clock, _) = fixture_with_submissions();
    (view, binding, clock)
}

fn fixture_with_submissions() -> (
    MainWindow,
    Rc<Binding>,
    Rc<Cell<Duration>>,
    Rc<RefCell<Vec<ProfileOperation>>>,
) {
    struct Clock(Rc<Cell<Duration>>);
    impl slint::platform::Platform for Clock {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(slint::platform::software_renderer::MinimalSoftwareWindow::new(
                slint::platform::software_renderer::RepaintBufferType::ReusedBuffer,
            ))
        }
        fn duration_since_start(&self) -> Duration {
            self.0.get()
        }
    }
    let clock = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Clock(clock.clone()))).unwrap();
    let view = MainWindow::new().unwrap();
    view.set_motion_speed_index(3);
    view.show().unwrap();
    let submitted = Rc::new(RefCell::new(Vec::new()));
    let calls = submitted.clone();
    let binding = Binding::attach(&view, OperationToken::new(1).unwrap(), move |operation| {
        calls.borrow_mut().push(operation);
        Admission::Accepted
    });
    let weak = Rc::downgrade(&binding);
    binding.on_graph_request(move |intent| {
        if let Some(binding) = weak.upgrade() {
            binding.request_graph_preview(intent);
        }
    });
    binding.publish(
        EditorViewModel {
            saved: EqDocument::default(),
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: String::new(),
        },
        None,
    );
    view.invoke_eq_open();
    (view, binding, clock, submitted)
}

#[test]
fn hidden_eq_cancels_pending_timer_and_restores_latest_tuple_without_reopening_editor() {
    let (view, binding, clock) = fixture();
    assert!(binding.graph_timer.running());
    assert!(binding.graph_exposed());
    let visible = view.get_eq_visible();
    binding.set_window_active(false);
    view.hide().unwrap();
    assert!(!binding.graph_timer.running());
    assert!(!binding.graph_scheduled.get());
    assert!(binding.graph_request_pending.borrow().is_none());
    assert!(!binding.graph.borrow().visible);
    assert_eq!(view.get_eq_visible(), visible, "editor retains its open state");
    let before = binding.graph_counters();
    // Late queued starts and owner updates cannot rearm display work.
    view.invoke_eq_graph_start();
    binding.set_preview_tuple(44100, kouphonic::pcm::Precision::F64);
    clock.set(Duration::from_secs(5));
    slint::platform::update_timers_and_animations();
    view.invoke_eq_graph_ready();
    assert!(!binding.graph_timer.running());
    assert!(!binding.graph.borrow().visible);
    assert_eq!(binding.graph_counters(), before);
    view.show().unwrap();
    binding.set_window_active(true);
    assert!(binding.graph_exposed());
    let intent = binding.graph_intent().unwrap();
    assert_eq!(intent.rate, 44100);
    assert_eq!(intent.precision, kouphonic::pcm::Precision::F64);
    assert!(binding.graph_timer.running());
    binding.finish_graph_test();
    assert!(binding.graph_counters().0.evaluations > before.0.evaluations);
    assert_eq!(view.get_eq_visible(), visible);
    view.hide().unwrap();
}

#[test]
fn hidden_eq_fences_started_sampler_and_keeps_draft_and_transaction_completion() {
    let (view, binding, clock) = fixture();
    view.invoke_eq_graph_start();
    binding.set_window_active(false);
    let stopped = binding.graph_counters();
    assert!(!binding.graph.borrow().pending());
    view.invoke_eq_graph_ready();
    clock.set(Duration::from_secs(2));
    slint::platform::update_timers_and_animations();
    assert_eq!(binding.graph_counters(), stopped, "original sampler is fenced");
    // A hidden wheel deadline owns a real editor commit, not animation work.
    let token = view.invoke_eq_begin("".into(), 0);
    assert!(!token.is_empty());
    view.invoke_eq_wheel(token, 1);
    assert!(binding.wheel_timer.running());
    assert!(!binding.graph_timer.running());
    clock.set(Duration::from_secs(3));
    slint::platform::update_timers_and_animations();
    assert!(binding.editor.borrow().transaction.is_none());
    assert!(binding.editor.borrow().pending(), "original admitted save survives hide");
    assert!(!binding.graph_timer.running());
    assert!(view.get_eq_visible());
    binding.set_window_active(true);
    assert!(view.get_eq_visible());
    assert!(binding.editor.borrow().pending());
    view.hide().unwrap();
}

#[test]
fn hidden_eq_retires_an_entered_sampler_and_joins_the_original_worker() {
    let (view, binding, clock) = fixture();
    let probe = binding.graph.borrow().resource_probe();
    let hold = probe.hold_next();
    view.invoke_eq_graph_start();
    assert!(probe.wait_entered(), "the original worker entered this job");
    let entered = probe.snapshot();
    assert!(entered.active && entered.visible);
    assert_eq!(entered.started, 1);
    assert_eq!(entered.finished, 0);
    let local = entered.local_publication.unwrap();
    assert!(local.upgrade().is_some());
    let releasing = probe.clone();
    let release = std::thread::spawn(move || {
        assert!(releasing.wait_hiding_after(entered.hiding));
        // The actual Binding hide has reached the original owner while its
        // sampler remains held. No sleeps or scheduler-luck start assumption.
        let hiding = releasing.snapshot();
        assert!(hiding.active && !hiding.visible);
        assert!(!hiding.pending && !hiding.reply);
        assert_eq!(hiding.finished, 0);
        hold.release();
    });
    binding.set_window_active(false);
    view.hide().unwrap();
    release.join().unwrap();
    assert!(probe.wait_idle(), "original loop retired its local job owners");
    let hidden = probe.snapshot();
    assert!(!hidden.active && !hidden.visible && !hidden.pending && !hidden.reply);
    assert_eq!((hidden.started, hidden.finished), (1, 1));
    assert!(!hidden.gate_timeout);
    assert!(local.upgrade().is_none());
    let counters = binding.graph_counters();
    view.invoke_eq_graph_ready();
    view.invoke_eq_graph_start();
    clock.set(Duration::from_secs(5));
    slint::platform::update_timers_and_animations();
    assert_eq!(binding.graph_counters(), counters);
    assert!(!binding.graph_timer.running());
    drop(view);
    drop(binding);
    assert_eq!(probe.join_outcome(), (1, Some(true)));
    assert!(probe.shared_released());
}

#[test]
fn hidden_eq_acknowledges_a_pre_hide_save_without_replay_or_graph_work() {
    let (view, binding, clock, submitted) = fixture_with_submissions();
    let token = view.invoke_eq_begin("".into(), 0);
    assert!(!token.is_empty());
    view.invoke_eq_edit(token.clone(), "1.25".into());
    view.invoke_eq_finish(token.clone(), false);
    assert_eq!(submitted.borrow().len(), 1);
    let operation = submitted.borrow()[0].clone();
    assert_eq!(operation.token.get().to_string(), token.as_str());
    assert_eq!(operation.base_document_revision.get(), 1);
    assert!(binding.editor.borrow().pending());
    assert!(view.get_eq_pending());
    binding.set_window_active(false);
    view.hide().unwrap();
    let counters = binding.graph_counters();
    let mut saved = binding.editor.borrow().view().unwrap().saved.clone();
    let mut profile = saved.profiles.as_slice()[0].clone();
    match &operation.action {
        ProfileAction::SetPreamp { profile: target, branch: PreampBranch::Applied, value } => {
            assert_eq!(*target, profile.id);
            assert_eq!(value.get(), 1.25);
            profile.preamp_applied_db = *value;
        }
        _ => panic!("expected the exact submitted preamp save"),
    }
    profile.revision = ProfileRevision::new(2).unwrap();
    saved.profiles = BoundedVec::new(vec![profile]).unwrap();
    saved.revision = DocumentRevision::new(2).unwrap();
    let projection = || EditorViewModel {
        saved: saved.clone(),
        dsp: None,
        applied: None,
        deferred: None,
        effective_status: "Saved while hidden.".into(),
    };
    // A newer document alone cannot consume the original operation's ACK.
    binding.publish(projection(), None);
    assert!(binding.editor.borrow().pending());
    assert!(view.get_eq_pending());
    binding.publish(projection(), Some(&SaveResult {
        token: operation.token,
        document_revision: saved.revision,
        disposition: SaveDisposition::Durable,
    }));
    assert!(!binding.editor.borrow().pending());
    assert!(!view.get_eq_pending());
    assert!(binding.editor.borrow().transaction.is_none());
    assert_eq!(binding.editor.borrow().view().unwrap().saved, saved);
    assert_eq!(view.get_eq_saved_revision().as_str(), "2");
    assert_eq!(binding.editor.borrow().scalar(Field::Preamp(PreampBranch::Applied)), Some(1.25));
    assert_eq!(submitted.borrow().len(), 1);
    clock.set(Duration::from_secs(5));
    slint::platform::update_timers_and_animations();
    assert!(!binding.graph_timer.running());
    assert!(!binding.graph.borrow().visible);
    assert_eq!(binding.graph_counters(), counters);
    view.show().unwrap();
    binding.set_window_active(true);
    assert!(view.get_eq_visible());
    assert!(!view.get_eq_pending());
    assert_eq!(binding.editor.borrow().view().unwrap().saved, saved);
    assert_eq!(submitted.borrow().len(), 1, "restore never resubmits the save");
    binding.finish_graph_test();
    view.hide().unwrap();
}
