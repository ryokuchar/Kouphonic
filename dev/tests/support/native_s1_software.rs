// GPL-3.0-only. Real MainWindow/Application/SQLite; software event loop only.
use std::sync::{
    Mutex as S1Mutex,
    atomic::{AtomicU64 as S1Atomic, Ordering as S1Ordering},
};
type S1Event = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct S1Queue {
    events: S1Mutex<std::collections::VecDeque<S1Event>>,
    posted: S1Atomic,
    delivered: S1Atomic,
}
struct S1Proxy(Arc<S1Queue>);
impl slint::platform::EventLoopProxy for S1Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: S1Event) -> Result<(), slint::EventLoopError> {
        self.0.posted.fetch_add(1, S1Ordering::SeqCst);
        self.0.events.lock().unwrap().push_back(event);
        Ok(())
    }
}
struct S1Platform {
    window: Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
    queue: Arc<S1Queue>,
    start: Instant,
}
impl slint::platform::Platform for S1Platform {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn slint::platform::EventLoopProxy>> {
        Some(Box::new(S1Proxy(self.queue.clone())))
    }
}
struct S1 {
    view: MainWindow,
    owner: Rc<Coordinator>,
    app: Rc<Application>,
    queue: Arc<S1Queue>,
    fallback: slint::Timer,
    turns: Rc<std::cell::Cell<u64>>,
    _sandbox: crate::test_support::Sandbox,
}
impl S1 {
    fn new() -> Self {
        let (sandbox, db) = fixture(260, true);
        db.close().unwrap();
        let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
        // Native S1's checkbox gestures followed completed startup/import. This
        // focused host does not install lifecycle's legacy-model startup path.
        // Do not advertise Ready while that omitted path can still be selected.
        let startup = Instant::now();
        while !app.snapshot().is_some_and(|s| s.state == crate::application::ApplicationState::Ready && s.fields.ready()) {
            assert!(startup.elapsed() < Duration::from_secs(20), "Application ready field-table baseline");
            std::thread::sleep(Duration::from_millis(1));
        }
        crate::ui::s1_trace("STARTUP_BASELINE", "Application Ready; field registry Ready before frontend attach".into());
        let queue = Arc::new(S1Queue::default());
        let window = slint::platform::software_renderer::MinimalSoftwareWindow::new(
            slint::platform::software_renderer::RepaintBufferType::ReusedBuffer,
        );
        slint::platform::set_platform(Box::new(S1Platform {
            window,
            queue: queue.clone(),
            start: Instant::now(),
        }))
        .unwrap();
        let view = MainWindow::new().unwrap();
        view.window().set_size(slint::PhysicalSize::new(1250, 875));
        view.set_ready(true);
        view.set_section(0);
        view.set_motion_speed_index(3);
        view.set_shown_scene(view.get_target_scene());
        view.show().unwrap();
        view.window()
            .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
        let owner = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
        // Existing diagnostic callback, unassigned in this non-feature build.
        // It observes events; the production begin/consume/intent callbacks stay intact.
        view.set_row_input_diagnostics_enabled(true);
        view.on_row_input_event(|kind, p, _, _, _, _, _, _| {
            crate::ui::s1_trace(
                "RAW",
                format!(
                    "kind={kind} action={} valid={} checked={} capture={}",
                    p.action, p.valid, p.checked, p.capture
                ),
            )
        });
        let turns = Rc::new(std::cell::Cell::new(0));
        let ticks = turns.clone();
        let weak = Rc::downgrade(&owner);
        let weak_view = view.as_weak();
        let application = app.clone();
        let fallback = slint::Timer::default();
        fallback.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                if let (Some(owner), Some(view), Some(snapshot)) =
                    (weak.upgrade(), weak_view.upgrade(), application.snapshot())
                {
                    ticks.set(ticks.get() + 1);
                    owner.present(&view, &snapshot);
                }
            },
        );
        let result = Self {
            view,
            owner,
            app,
            queue,
            fallback,
            turns,
            _sandbox: sandbox,
        };
        result.wait("initial settled Songs", |f| {
            f.view.get_fields_available()
                && f.owner.table.live.get().is_some()
                && f.owner.table.visible.borrow().len() >= 3
                && f.owner.table.summary_current.get()
                && !f.owner.table.unsettled()
                && f.owner.pending.borrow().is_empty()
        });
        result.view.set_shown_scene(result.view.get_target_scene());
        checkbox_r4_render(&result.view);
        crate::ui::s1_trace("BASELINE", result.state());
        result
    }
    fn turn(&self) {
        let events: Vec<_> = self.queue.events.lock().unwrap().drain(..).collect();
        assert!(events.len() <= 16, "Bounded posted UI event queue");
        for event in events {
            self.queue.delivered.fetch_add(1, S1Ordering::SeqCst);
            event();
        }
        slint::platform::update_timers_and_animations();
        std::thread::sleep(Duration::from_millis(1));
    }
    fn state(&self) -> String {
        format!(
            "turns={} posted={} delivered={} section={} checked={} footer={} pending={} table={} root-pending={:?} error={:?} fields={} viewport={} live={} ready={}",
            self.turns.get(),
            self.queue.posted.load(S1Ordering::SeqCst),
            self.queue.delivered.load(S1Ordering::SeqCst),
            self.view.get_section(),
            self.owner.checked.get(),
            self.view.get_table_footer(),
            self.view.get_table_selection_pending(),
            self.owner.table.s1_state(),
            self.owner
                .pending
                .borrow()
                .iter()
                .map(|p| (p.client, p.local, p.route, p.request.is_some()))
                .collect::<Vec<_>>(),
            self.owner.error_message(),
            self.view.get_fields_available(),
            self.view.get_track_viewport_active(),
            self.owner.table.live.get().is_some(),
            self.view.get_ready()
        )
    }
    fn wait(&self, label: &str, predicate: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        let mut last = String::new();
        while !predicate(self) {
            self.turn();
            let state = self.state();
            if state != last {
                crate::ui::s1_trace("STATE", state.clone());
                last = state;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "S1 {label} watchdog; {}\n{}",
                self.state(),
                crate::ui::s1_dump()
            );
        }
    }
    fn all(&self) {
        let h = self.view.get_song_row_height();
        let x = self.view.get_song_viewport_x() + self.view.get_song_scroll_x() + h / 2.0;
        let y = self.view.get_song_viewport_y() - h / 2.0;
        let before = crate::ui::s1_input_count();
        checkbox_r4_click(&self.view, x, y);
        assert_eq!(
            crate::ui::s1_input_count(),
            before + 1,
            "Header release admission\n{}",
            crate::ui::s1_dump()
        );
    }
    fn settled(&self, count: u64) {
        self.wait("authoritative All/Summary settlement", |f| {
            f.owner.checked.get() == count
                && f.owner.table.summary_current.get()
                && !f.owner.table.unsettled()
                && f.owner.pending.borrow().is_empty()
        });
        assert!(!self.view.get_table_selection_pending());
        crate::ui::s1_trace("SETTLED", self.state());
    }
    fn finish(self) {
        assert!(self.app.snapshot().unwrap().selected.is_none(), "Checkboxes must not start playback");
        assert!(crate::ui::s1_table_count() <= 64, "Derived Table protocol-step budget\n{}", crate::ui::s1_dump());
        assert!(self.queue.posted.load(S1Ordering::SeqCst) > 0, "Real EventLoopProxy must carry normal Coordinator posts");
        self.view.set_closing(true);
        self.owner.begin_close(&self.view);
        self.wait("original Coordinator Close", |f| f.owner.close_ready());
        self.app.request_close();
        self.wait("original Application Close", |f| f.app.is_finished());
        self.owner.stop_continuation();
        self.fallback.stop();
        drop(self.fallback);
        self.view.hide().unwrap();
        let budget = self.owner.fields.budget.clone();
        drop(self.view);
        assert!(self.owner.finish_renderer_retirement());
        drop(self.owner);
        assert_eq!(budget.used_bytes(), 0);
        Rc::try_unwrap(self.app).ok().unwrap().join().unwrap();
        eprintln!("S1_TRACE_BEGIN\n{}\nS1_TRACE_END", crate::ui::s1_dump());
    }
}
#[test]
fn s1_autonomous_260_all_completion_and_two_header_releases() {
    let f = S1::new();
    f.all();
    f.settled(260);
    assert!(
        crate::ui::s1_dump().contains("applied: 128")
            && crate::ui::s1_dump().contains("applied: 256"),
        "128-row batch receipts"
    );
    f.all();
    f.settled(0);
    let before = crate::ui::s1_input_count();
    f.all();
    f.all();
    assert_eq!(crate::ui::s1_input_count(), before + 2);
    f.settled(0);
    assert!(crate::ui::s1_dump().contains("|RAW|kind=5 action=10"), "Slint must classify the distinct rapid header releases as double-click input");
    assert_eq!(crate::ui::s1_input_count(), 4);
    f.finish();
}
fn s1_reverse(prefix: Option<u64>) {
    let f = S1::new();
    f.all();
    f.wait("original All reversal edge", |f| match prefix {
        None => f.owner.s1_begin_accepted(),
        Some(n) => f
            .owner
            .table
            .actions
            .borrow()
            .all_progress()
            .is_some_and(|p| p.applied >= n),
    });
    crate::ui::s1_trace("REVERSE", f.state());
    f.all();
    assert_eq!(crate::ui::s1_input_count(), 2);
    f.settled(0);
    f.finish();
}
#[test]
fn s1_autonomous_260_reverse_accepted_begin() {
    s1_reverse(None);
}
#[test]
fn s1_autonomous_260_reverse_prefix128() {
    s1_reverse(Some(128));
}
#[test]
fn s1_autonomous_260_reverse_prefix256() {
    s1_reverse(Some(256));
}
#[test]
fn s1_autonomous_260_artist_after_prefix128() {
    let f = S1::new();
    f.all();
    f.wait("acknowledged128 prefix", |f| {
        f.owner
            .table
            .actions
            .borrow()
            .all_progress()
            .is_some_and(|p| p.applied >= 128)
    });
    f.view.invoke_group_field(
        "2".into(),
        f.view.get_group_scope(),
        f.view.get_group_display(),
    );
    f.wait("new Artist receipt and original table drain", |f| {
        f.owner.groups.borrow().ready()
            && f.owner.table.actions.borrow().capture_drained()
            && f.owner.pending.borrow().is_empty()
    });
    assert_eq!(f.view.get_section(), 5);
    assert!(!f.view.get_group_loading());
    assert!(f.owner.groups.borrow().proof().is_some());
    f.finish();
}
