// GPL-3.0-only. Real router/software UI, deterministic clock and weak post queue.
use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
type Event = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Posts {
    events: Mutex<std::collections::VecDeque<Event>>,
    count: AtomicU64,
    delivered: AtomicU64,
    absent_view: AtomicU64,
}
impl Posts {
    fn deliver(&self) {
        let events: Vec<_> = self.events.lock().unwrap().drain(..).collect();
        assert!(events.len() <= 1, "Notification coalescing bound");
        for event in events {
            event();
        }
    }
}
struct ClockPlatform {
    window: Rc<MinimalSoftwareWindow>,
    ms: Arc<AtomicU64>,
}
impl Platform for ClockPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(self.ms.load(Ordering::SeqCst))
    }
}
struct Fixture {
    owner: Rc<Coordinator>,
    view: MainWindow,
    model: Rc<ContinuousModel>,
    app: Rc<Application>,
    window: Rc<MinimalSoftwareWindow>,
    clock: Arc<AtomicU64>,
    posts: Arc<Posts>,
    stamp: CollectionStamp,
    _root: crate::test_support::Sandbox,
}
impl Fixture {
    fn new() -> Self {
        let root = crate::test_support::Sandbox::new("collection-continuation");
        let db = crate::database::Database::open(root.paths.clone()).unwrap();
        crate::database::tests::seed(&db, 390).unwrap();
        let mut stamp = db
            .create_playlist(CollectionName::new("Generated paging").unwrap())
            .unwrap();
        for id in 1..=390 {
            stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
        }
        for id in [2, 3, 129, 260] {
            stamp = db.remove_member(stamp, TrackId::new(id).unwrap()).unwrap();
        }
        db.close().unwrap();
        let clock = Arc::new(AtomicU64::new(0));
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(ClockPlatform {
            window: window.clone(),
            ms: clock.clone(),
        }))
        .unwrap();
        let view = MainWindow::new().unwrap();
        view.window()
            .set_size(slint::LogicalSize::new(1150.0, 800.0));
        view.set_shown_scene(view.get_target_scene());
        view.set_motion_speed_index(3);
        view.show().unwrap();
        let app = Rc::new(Application::start_at(root.paths.clone()).unwrap());
        let model = Rc::new(ContinuousModel::new());
        view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
        view.set_song_data(ModelRc::from(model.clone()));
        let posts = Arc::new(Posts::default());
        let queue = posts.clone();
        let weak = view.as_weak();
        CONTINUATION_TEST_POST.with(|replacement| {
            *replacement.borrow_mut() = Some(Box::new(move |delivery| {
                let weak = weak.clone();
                let observed = queue.clone();
                queue.count.fetch_add(1, Ordering::SeqCst);
                queue.events.lock().unwrap().push_back(Box::new(move || {
                    observed.delivered.fetch_add(1, Ordering::SeqCst);
                    if let Some(view) = weak.upgrade() {
                        if delivery.delivered() {
                            view.invoke_collection_continuation_ready();
                        }
                    } else {
                        observed.absent_view.fetch_add(1, Ordering::SeqCst);
                        delivery.discard();
                    }
                }));
                true
            }))
        });
        let owner = Coordinator::attach(&view, app.clone(), model.clone());
        let mut fixture = Self {
            owner,
            view,
            model,
            app,
            window,
            clock,
            posts,
            stamp,
            _root: root,
        };
        fixture
            .until(|f| f.owner.table.live.get().is_some() && f.owner.pending.borrow().is_empty());
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            fixture.posts.deliver();
            fixture.advance(16);
            fixture.normal();
            if fixture.owner.pending.borrow().is_empty()
                && fixture.posts.events.lock().unwrap().is_empty()
                && !fixture.owner.continuation_scheduled.get()
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Startup notification owners must settle"
            );
        }
        fixture
    }
    fn advance(&self, ms: u64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
        slint::platform::update_timers_and_animations();
    }
    fn normal(&self) {
        self.advance(1);
        turn(&self.owner, &self.view, &self.model, &self.window);
    }
    fn until(&mut self, condition: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !condition(self) {
            assert!(
                Instant::now() < deadline,
                "Continuation fixture timeout: {:?}",
                self.owner.error_message()
            );
            self.normal();
        }
    }
    fn hint(&mut self) {
        self.hint_ready(true);
    }
    fn hint_ready(&mut self, wait_for_post: bool) {
        assert!(self.owner.pending.borrow().is_empty());
        self.owner.queue_display.bind(Some(self.stamp), None);
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let (local, request) = self.owner.queue_display.next().unwrap();
            let eligible = matches!(
                request,
                w::Request::Count(_)
                    | w::Request::BeginCount(_)
                    | w::Request::BeginRank { .. }
                    | w::Request::Scan(_)
                    | w::Request::Members { .. }
                    | w::Request::RichMembers { .. }
            );
            assert!(
                self.owner
                    .enqueue(Client::QueueDisplay, Route::QueueDisplay(local), request)
            );
            loop {
                self.owner.dispatch();
                if eligible {
                    // A queued affine event may predate this request while
                    // fallback has already consumed its work bit. Wait for an
                    // actual pending edge, not merely that retained transport.
                    if !wait_for_post
                        || (!self.posts.events.lock().unwrap().is_empty()
                            && self
                                .owner
                                .continuation
                                .borrow()
                                .as_ref()
                                .is_some_and(|wake| wake.pending()))
                    {
                        return;
                    }
                } else if let Some(completion) = self.app.take_collection_completion() {
                    self.owner.completion(&self.view, completion);
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        }
    }
    fn finish(mut self) {
        self.owner.begin_close(&self.view);
        self.until(|f| f.owner.close_ready());
        self.app.request_close();
        self.until(|f| f.app.is_finished());
        self.model.clear_pages();
        self.view.set_rows(ModelRc::default());
        self.view.set_song_data(ModelRc::default());
        self.view.hide().unwrap();
        drop(self.view);
        assert!(self.owner.finish_renderer_retirement());
        drop(self.owner);
        drop(self.model);
        Rc::try_unwrap(self.app)
            .ok()
            .expect("Original app")
            .join()
            .unwrap();
        self.posts.deliver(); // late weak callback after the real view/owner drop
    }
}
fn fixture(test: impl FnOnce(&mut Fixture)) {
    let mut f = Fixture::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&mut f)));
    f.finish();
    if let Err(error) = result {
        std::panic::resume_unwind(error)
    }
}

#[test]
fn continuation_ui_single_shot_no_debounce_idle_and_duplicate_hint() {
    fixture(|f| {
        f.hint();
        f.posts.deliver();
        assert!(f.owner.continuation_scheduled.get());
        let start = f.owner.continuation_work.get();
        f.view.invoke_collection_continuation_ready(); // duplicate cannot debounce
        f.advance(15);
        assert_eq!(f.owner.continuation_work.get().fires, start.fires);
        f.advance(1);
        assert_eq!(f.owner.continuation_work.get().fires, start.fires + 1);
        assert_eq!(f.owner.continuation_work.get().services, start.services + 1);
        assert!(!f.owner.continuation_scheduled.get());
        f.until(|f| f.owner.pending.borrow().is_empty());
        let idle = f.owner.continuation_work.get();
        let posts = f.posts.count.load(Ordering::SeqCst);
        for _ in 0..100 {
            f.advance(100);
            f.normal();
        }
        assert_eq!(f.owner.continuation_work.get(), idle);
        assert_eq!(f.posts.count.load(Ordering::SeqCst), posts);
        println!(
            "CONTINUATION_UI: exact16ms one-shot, duplicate no-debounce,100idle ticks zero added work"
        );
    });
}
#[test]
fn settings_library_integration_queue_continuation_is_admitted_while_playlist_detail_is_pending() {
    fixture(|f| {
        f.view.invoke_navigate(4);
        f.until(|f| f.owner.section.get() == 4 && f.owner.pending.borrow().is_empty());
        f.view.set_sort_pending(true);
        f.view.set_detail_available(false);
        f.owner.detail_refresh.set(true);
        let snapshot = loop {
            if let Some(snapshot) = f.app.snapshot() {
                break snapshot;
            }
            std::thread::yield_now();
        };
        assert!(f.view.get_metadata_card_visible());
        assert!(f.owner.continuation_admitted(&f.view, &snapshot));
        let before = f.owner.continuation_work.get().services;
        f.hint();
        f.posts.deliver();
        f.advance(16);
        assert!(f.owner.continuation_work.get().services > before);
        assert!(
            f.owner.table.live.get().is_none(),
            "support continuation does not hydrate an unavailable detail table"
        );
    });
}

#[test]
fn continuation_ui_old_songs_model_rejects_actual_query_revision_until_reconciled() {
    fixture(|f| {
        f.hint();
        let scope = f.owner.table.live.get();
        let old = f.owner.scope_spec.borrow().unwrap().0;
        f.app
            .try_command(kouphonic::application::Command::Query(
                Query::new("never-generated", Direction::Ascending).unwrap(),
            ))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if f.app
                .snapshot()
                .is_some_and(|snapshot| snapshot.query_generation != old)
            {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(f.owner.scope_spec.borrow().unwrap().0, old);
        let changed = latest_snapshot(&f.app);
        assert!(!f.owner.continuation_admitted(&f.view, &changed));
        let work = f.owner.continuation_work.get();
        f.posts.deliver();
        f.advance(16);
        assert_eq!(f.owner.continuation_work.get().services, work.services);
        assert_eq!(f.owner.continuation_work.get().fires, work.fires + 1);
        assert_eq!(f.owner.table.live.get(), scope);
        assert_eq!(
            f.owner.pending.borrow().len(),
            1,
            "Original reply still owned for fallback"
        );
        assert!(!f.owner.continuation_scheduled.get());
        f.until(|f| {
            f.owner.pending.borrow().is_empty()
                && f.owner.table.live.get().is_some()
                && f.owner.table.live.get() != scope
        });
        assert_ne!(f.owner.scope_spec.borrow().unwrap().0, old);
        let mut changed = latest_snapshot(&f.app);
        assert!(f.owner.continuation_admitted(&f.view, &changed));
        changed.database_generation += 1;
        assert!(!f.owner.continuation_admitted(&f.view, &changed));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let before = f.owner.continuation_work.get();
            f.hint();
            f.posts.deliver();
            f.advance(16);
            let after = f.owner.continuation_work.get();
            assert_eq!(after.fires, before.fires + 1);
            if after.services == before.services + 1 {
                assert_eq!(after.services, work.services + 1);
                break;
            }
            // The timer reads the live snapshot with try_lock. On contention
            // it rejects once and leaves the SQL reply for fallback service.
            assert_eq!(after.services, before.services);
            assert_eq!(after.rejected, before.rejected);
            assert!(!f.owner.continuation_scheduled.get());
            assert!(Instant::now() < deadline, "A fresh hint never used the reconciled scope");
            f.until(|f| f.owner.pending.borrow().is_empty());
        }
        println!(
            "CONTINUATION_R1: real query publication with old Songs model rejected; original lease retained; real normal model update permits later hint; database stamp mismatch also rejected"
        );
    });
}

#[test]
fn continuation_ui_sort_section_readiness_snapshot_and_reentrancy_blocks_do_not_rearm() {
    fixture(|f| {
        for guard in 0..4 {
            f.until(|f| f.owner.pending.borrow().is_empty());
            f.hint();
            let work = f.owner.continuation_work.get();
            match guard {
                0 => f.view.set_sort_pending(true),
                1 => f.view.set_ready(false),
                2 => f.view.invoke_navigate(1),
                _ => f.owner.presenting.set(true),
            }
            f.posts.deliver();
            f.advance(16);
            assert_eq!(f.owner.continuation_work.get().services, work.services);
            assert!(!f.owner.continuation_scheduled.get());
            f.advance(100);
            assert_eq!(f.owner.continuation_work.get().fires, work.fires + 1);
            f.owner.presenting.set(false);
            f.view.set_sort_pending(false);
            f.view.invoke_navigate(0);
            f.until(|f| f.owner.pending.borrow().is_empty() && f.owner.table.live.get().is_some());
        }
        f.hint();
        f.posts.deliver();
        let work = f.owner.continuation_work.get();
        let app = f.app.clone();
        app.with_collection_snapshot_held(|| f.advance(16));
        assert_eq!(f.owner.continuation_work.get().services, work.services);
        assert!(!f.owner.continuation_scheduled.get());
        f.advance(100);
        assert_eq!(f.owner.continuation_work.get().fires, work.fires + 1);
        println!(
            "CONTINUATION_BLOCKS: pending sort, UI not Ready, section change, reentrancy and actual snapshot contention stop without self-rearm"
        );
    });
}

#[test]
fn continuation_ui_close_retains_armed_timer_for_terminal_service() {
    fixture(|f| {
        f.hint();
        f.posts.deliver();
        assert!(f.owner.continuation_scheduled.get());
        let before = f.owner.continuation_work.get();
        f.owner.begin_close(&f.view);
        f.view.set_ready(false);
        f.view.set_sort_pending(true);
        let callbacks = Rc::new(Cell::new(0));
        let seen = callbacks.clone();
        let weak = Rc::downgrade(&f.owner);
        let view = f.view.as_weak();
        let app = f.app.clone();
        let stop = Cell::new(false);
        f.owner.on_close_progress(move || {
            seen.set(seen.get() + 1);
            if let (Some(owner), Some(view)) = (weak.upgrade(), view.upgrade()) {
                super::super::super::lifecycle::wake_composed_close(&view, &app, &owner, &stop);
            }
        });
        f.advance(100);
        assert_eq!(
            f.owner.continuation_work.get().services,
            before.services + 1
        );
        assert_eq!(callbacks.get(), 1);
        assert!(!f.owner.continuation.borrow().as_ref().unwrap().pending());
        assert!(!f.owner.continuation_scheduled.get());
        println!(
            "CONTINUATION_CLOSE: original armed timer services terminal ownership despite non-Ready/sort; same-turn lifecycle callback"
        );
    });
}

#[test]
fn continuation_ui_delayed_delivery_fallback_and_unobservable_loss_are_bounded() {
    fixture(|f| {
        let start = f.owner.continuation_work.get();
        let posts = f.posts.count.load(Ordering::SeqCst);
        for index in 0..100 {
            if index == 0 {
                f.hint();
            } else {
                f.hint_ready(false);
            }
            f.until(|f| f.owner.pending.borrow().is_empty());
            assert_eq!(f.posts.events.lock().unwrap().len(), 1);
            assert_eq!(f.posts.count.load(Ordering::SeqCst), posts + 1);
        }
        // Consume any final post-publish work edge using ordinary fallback.
        f.normal();
        let scope = f.owner.table.live.get();
        let visible: Vec<_> = f
            .owner
            .table
            .visible
            .borrow()
            .iter()
            .map(|v| (v.index, v.track, v.checked))
            .collect();
        let model_stamp = f.model.stamp.get();
        let before = f.owner.continuation_work.get();
        f.posts.deliver(); // the one original event, still retained after100 steps
        f.advance(100);
        let after = f.owner.continuation_work.get();
        assert!(after.fires <= before.fires + 1);
        assert!(after.services <= before.services + 1);
        assert_eq!(f.posts.count.load(Ordering::SeqCst), posts + 1);
        assert_eq!(f.owner.table.live.get(), scope);
        assert_eq!(
            f.owner
                .table
                .visible
                .borrow()
                .iter()
                .map(|v| (v.index, v.track, v.checked))
                .collect::<Vec<_>>(),
            visible
        );
        assert_eq!(f.model.stamp.get(), model_stamp);
        assert_eq!(before, start); // fallback alone progressed, no fast turns
        f.hint();
        f.posts.deliver();
        f.view.invoke_collection_continuation_ready(); // duplicate cannot debounce
        f.advance(15);
        assert_eq!(f.owner.continuation_work.get().services, after.services);
        f.advance(1);
        assert_eq!(f.owner.continuation_work.get().services, after.services + 1);
        f.until(|f| f.owner.pending.borrow().is_empty());
        f.hint();
        // Simulate unobservable loss of a successful post. No transport retry
        // permission follows: fallback progresses without new fast events.
        f.posts.events.lock().unwrap().clear();
        let lost_posts = f.posts.count.load(Ordering::SeqCst);
        f.until(|f| f.owner.pending.borrow().is_empty());
        for _ in 0..3 {
            f.hint_ready(false);
            f.until(|f| f.owner.pending.borrow().is_empty());
        }
        assert_eq!(f.posts.count.load(Ordering::SeqCst), lost_posts);
        assert!(f.posts.events.lock().unwrap().is_empty());
        println!(
            "B1_UI:100 real eligible steps consumed by fallback retain1event; late delivery at most1trailing turn with no model change; subsequent exact16ms service; unobservable loss keeps fallback progress without extra posts"
        );
    });
}

#[test]
fn continuation_ui_close_with_retained_event_delivers_after_actual_weak_drop() {
    let mut observed = None;
    fixture(|f| {
        f.hint();
        observed = Some(f.posts.clone());
        f.owner.begin_close(&f.view);
        let before = f.owner.continuation_work.get();
        f.advance(100);
        assert_eq!(f.owner.continuation_work.get(), before);
        assert_eq!(f.posts.events.lock().unwrap().len(), 1);
        assert!(!f.owner.continuation_scheduled.get());
    }); // normal original joins, then the retained callback is really delivered
    let posts = observed.unwrap();
    assert_eq!(posts.absent_view.load(Ordering::SeqCst), 1);
    assert!(posts.delivered.load(Ordering::SeqCst) >= 1);
    assert!(posts.events.lock().unwrap().is_empty());
    println!(
        "B1_CLOSE: original retained event delivered after actual owner/view drop; weak view absent, transport discarded without service"
    );
}
