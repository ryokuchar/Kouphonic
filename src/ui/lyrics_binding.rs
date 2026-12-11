// GPL-3.0-only. Resident lyric panel; one monotonic clock and finite single-shot wake.
use super::{LyricPanelRow, MainWindow};
use kouphonic::{
    application::{Application, ApplicationSnapshot, LyricDocument, LyricLease},
    lyrics::{
        model::ResidentRows,
        presentation::{Preferences, Presenter, Status},
    },
    lyrics_contract::DocumentIdentity,
};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
#[derive(Default)]
struct State {
    presenter: Presenter,
    identity: Option<DocumentIdentity>,
    payload: Option<Arc<LyricDocument>>,
    message: String,
}
pub(super) struct Binding {
    state: RefCell<State>,
    rows: ResidentRows<LyricPanelRow>,
    timer: slint::Timer,
    origin: Instant,
    view: slint::Weak<MainWindow>,
    closed: Cell<bool>,
    window_active: Cell<bool>,
    lease: RefCell<Option<Arc<LyricLease>>>,
    reports: RefCell<Vec<(String, usize, f64)>>,
    geometry: Cell<Option<(f64, f64)>>,
    #[cfg(test)]
    projections: Cell<usize>,
    #[cfg(test)]
    test_now: Cell<Option<u64>>,
}
impl Binding {
    fn now(&self) -> u64 {
        #[cfg(test)]
        if let Some(now) = self.test_now.get() {
            return now;
        }
        self.origin.elapsed().as_millis().min(u64::MAX as u128) as u64
    }
    fn wake(self: &Rc<Self>, delay: u64) {
        if self.closed.get()
            || !self.window_active.get()
            || !self
                .view
                .upgrade()
                .is_some_and(|v| v.get_lyrics_visible() && !v.get_closing())
        {
            return;
        }
        let weak = Rc::downgrade(self);
        self.timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(delay.max(1)),
            move || {
                if let Some(owner) = weak.upgrade() {
                    owner.render();
                }
            },
        );
    }
    pub(super) fn register(view: &MainWindow, app: &Rc<Application>) -> Rc<Self> {
        let owner = Rc::new(Self {
            state: RefCell::new(State::default()),
            rows: ResidentRows::default(),
            timer: slint::Timer::default(),
            origin: Instant::now(),
            view: view.as_weak(),
            closed: Cell::new(false),
            window_active: Cell::new(true),
            lease: RefCell::new(None),
            reports: RefCell::new(Vec::with_capacity(112)),
            geometry: Cell::new(None),
            #[cfg(test)]
            projections: Cell::new(0),
            #[cfg(test)]
            test_now: Cell::new(None),
        });
        Self::register_presentation(&owner, view);
        let weak = Rc::downgrade(&owner);
        let app = Rc::downgrade(app);
        view.on_lyric_activated(move |token| {
            let (Some(o), Some(app)) = (weak.upgrade(), app.upgrade()) else {
                return;
            };
            if o.closed.get() {
                return;
            }
            let action = o.state.borrow().presenter.activate(&token);
            if let Some(action) = action
                && let Err(e) = app.try_lyric_seek(action)
                && let Some(v) = o.view.upgrade()
            {
                super::notification_root::report(
                    &v,
                    super::notifications::Owner::Lyrics,
                    format!("Lyric seek was not admitted: {e:?}. Select the current line again."),
                );
            }
            o.wake(1);
        });
        owner
    }
    fn register_presentation(owner: &Rc<Self>, view: &MainWindow) {
        view.set_lyric_rows(owner.rows.model());
        macro_rules! cb {($method:ident,|$o:ident $(,$arg:ident)*|$body:block)=>{{let weak=Rc::downgrade(&owner);view.$method(move|$($arg),*|{let Some($o)=weak.upgrade()else{return};if $o.closed.get(){return}$body});}}}
        cb!(on_lyric_visibility_changed, |o, visible| {
            o.state
                .borrow_mut()
                .presenter
                .set_visible(visible && o.window_active.get(), o.now());
            if visible && o.window_active.get() {
                o.wake(1);
            } else {
                o.timer.stop();
            }
        });
        cb!(on_lyric_retire, |o| {
            o.close();
        });
        cb!(on_lyric_geometry_changed, |o, width, height| {
            o.admit_viewport(width, height);
        });
        cb!(on_lyric_measured, |o, token, index, height| {
            if !o.view.upgrade().is_some_and(|v| !v.get_closing()) {
                return;
            }
            if index >= 0 && token.len() <= 128 {
                if !o
                    .state
                    .borrow()
                    .presenter
                    .retains_geometry_report(token.as_str(), index as usize)
                {
                    return;
                }
                let mut reports = o.reports.borrow_mut();
                if let Some(old) = reports.iter_mut().find(|(_, i, _)| *i == index as usize) {
                    if old.0.as_str() == token.as_str() && old.2 == height as f64 {
                        return;
                    }
                    *old = (token.to_string(), index as usize, height as f64);
                } else if reports.len() < 112 {
                    reports.push((token.to_string(), index as usize, height as f64));
                }
                drop(reports);
                o.wake(1);
            }
        });
        cb!(on_lyric_manual_scroll, |o, delta| {
            if !o.window_active.get() {
                return;
            }
            o.state
                .borrow_mut()
                .presenter
                .manual_by(delta as f64, o.now());
            o.wake(1);
        });
        cb!(on_lyric_manual_position, |o, position| {
            if !o.window_active.get() {
                return;
            }
            o.state
                .borrow_mut()
                .presenter
                .manual_to(position as f64, o.now());
            o.wake(1);
        });
        cb!(on_lyric_focus_line, |o, index| {
            if !o.window_active.get() {
                return;
            }
            if index >= 0 {
                o.state
                    .borrow_mut()
                    .presenter
                    .reveal(index as usize, o.now());
                o.wake(1);
            }
        });
    }
    fn admit_viewport(self: &Rc<Self>, width: f32, height: f32) {
        if self.closed.get() || !self.view.upgrade().is_some_and(|v| !v.get_closing()) {
            return;
        }
        self.geometry.set(Some((width as f64, height as f64)));
        self.wake(1);
    }
    pub(super) fn present(self: &Rc<Self>, view: &MainWindow, s: &ApplicationSnapshot) {
        if self.closed.get() {
            return;
        }
        if self.lease.borrow().is_none() {
            let Some(lease) = s.lyrics.budget.reserve(4 * 1024 * 1024) else {
                view.set_lyric_message(
                    "Lyrics are waiting for their previous projection to retire.".into(),
                );
                return;
            };
            *self.lease.borrow_mut() = Some(lease);
        }
        let now = self.now();
        let mut state = self.state.borrow_mut();
        let p = &s.lyrics;
        let document_changed = state.identity != p.identity;
        if document_changed {
            state.payload = None;
            state.identity = p.identity;
            match p.identity {
                Some(id) => {
                    state.presenter.begin_document(id);
                }
                None => state.presenter.clear(Status::Empty),
            }
        }
        if let (Some(id), Some(payload)) = (p.identity, &p.payload) {
            if state.payload.is_none() {
                state
                    .presenter
                    .publish_document(id, payload.document.clone(), p.qualified);
                state.payload = Some(payload.clone());
            }
        } else if let Some(id) = p.identity
            && !p.loading
        {
            state.presenter.fail_document(id);
        }
        if state.message != p.message.as_ref() {
            state.message = p.message.to_string();
            state.presenter.invalidate_projection();
        }
        state.presenter.set_preferences(
            Preferences {
                current_size: view.get_current_lyric_size() as f64,
                other_size: view.get_other_lyrics_size() as f64,
                active_opacity: view.get_lyric_active_opacity() as u8,
                inactive_opacity: view.get_lyric_inactive_opacity() as u8,
                follow_seconds: view.get_lyric_follow_seconds() as u8,
                motion_speed: view.get_motion_speed_index() as u8,
                motion_allowed: view.get_collection_motion(),
            },
            now,
        );
        let visible = self.window_active.get() && view.get_lyrics_visible() && !view.get_closing();
        state.presenter.set_visible(visible, now);
        state
            .presenter
            .set_actionable(p.actionable && !view.get_closing());
        if let Some(transport) = p.transport {
            state.presenter.admit_transport(transport, p.mode);
        }
        if let Some(clock) = p.clock {
            state.presenter.observe_clock(clock);
        }
        if let Some(ack) = p.position_ack {
            state.presenter.observe_ack(ack);
        }
        drop(state);
        if document_changed {
            self.reports.borrow_mut().clear();
            // When suspended, there is no render to replace the old rows.
            if !visible {
                self.rows.update(Vec::new());
            }
        }
        self.render();
    }
    /// Window presence suspends presentation only. Keep the admitted document,
    /// latest transport observations, resident rows and their original lease.
    pub(super) fn set_window_active(self: &Rc<Self>, active: bool) {
        if self.closed.get() || self.window_active.replace(active) == active {
            return;
        }
        if active {
            if let Some(view) = self.view.upgrade() {
                self.state
                    .borrow_mut()
                    .presenter
                    .set_visible(view.get_lyrics_visible() && !view.get_closing(), self.now());
            }
            self.wake(1);
        } else {
            self.timer.stop();
            // Delegates remain resident: retain their already admitted pending
            // measurements and latest bounded viewport for the next reveal.
            self.state
                .borrow_mut()
                .presenter
                .set_visible(false, self.now());
        }
    }
    fn render(self: &Rc<Self>) {
        if self.closed.get() || !self.window_active.get() {
            return;
        }
        let Some(view) = self.view.upgrade() else {
            return;
        };
        // Keep the bounded delegates attached while the card is covered.
        // Publishing an empty hidden projection would destroy and recreate
        // them, including their text and renderer state, on each toggle.
        if !view.get_lyrics_visible() || view.get_closing() {
            return;
        }
        let now = self.now();
        let mut state = self.state.borrow_mut();
        if let Some((w, h)) = self.geometry.take() {
            state.presenter.resize(w, h, now);
        }
        state
            .presenter
            .measure_batch(&self.reports.borrow_mut(), now);
        self.reports.borrow_mut().clear();
        let Some(projection) = state.presenter.project_if_changed(now) else {
            let wake = state.presenter.next_wake_ms(now);
            drop(state);
            self.schedule(wake, now);
            return;
        };
        #[cfg(test)]
        self.projections.set(self.projections.get() + 1);
        let bytes = projection.retained_capacity_bytes()
            + state.presenter.retained_capacity_bytes()
            + self.rows.inline_capacity_bytes()
            + projection
                .rows
                .iter()
                .map(|r| r.text.len() * 3 + r.token.len() * 3 + r.geometry_key.len() * 3 + 256)
                .sum::<usize>();
        if bytes > 4 * 1024 * 1024 {
            state.presenter.clear(Status::GeometryLimit);
            drop(state);
            self.rows.update(Vec::new());
            view.set_lyric_message("Lyrics exceeded the bounded presentation capacity.".into());
            self.timer.stop();
            return;
        }
        let message = if projection.message.is_empty() {
            String::new()
        } else if !state.message.is_empty() {
            state.message.clone()
        } else {
            projection.message.into()
        };
        let wake = state.presenter.next_wake_ms(now);
        drop(state);
        view.set_lyric_layout_token(projection.layout_token.into());
        view.set_lyric_total_rows(projection.total_rows as i32);
        view.set_lyric_synchronized(projection.synchronized);
        view.set_lyric_qualified(projection.qualified);
        view.set_lyric_message(message.into());
        view.set_lyric_scroll_y(projection.scroll_y as f32);
        view.set_lyric_content_height(projection.content_height as f32);
        self.rows.update(
            projection
                .rows
                .into_iter()
                .map(|r| LyricPanelRow {
                    index: r.index as i32,
                    text: r.text.into(),
                    token: r.token.into(),
                    top: r.y as f32,
                    height: r.height as f32,
                    active: r.active,
                    seekable: r.seekable,
                    paint_size: r.paint_size as f32,
                    paint_weight: r.paint_weight,
                    paint_width: r.paint_width as f32,
                    paint_opacity: r.paint_opacity as f32,
                    paint_ready: r.paint_ready,
                    probe_size: r.probe_size as f32,
                    probe_weight: r.probe_weight,
                    geometry_key: r.geometry_key.into(),
                })
                .collect(),
        );
        self.schedule(wake, now);
    }
    fn schedule(self: &Rc<Self>, wake: Option<u64>, now: u64) {
        if !self.reports.borrow().is_empty() || self.geometry.get().is_some() {
            self.wake(1);
        } else if let Some(wake) = wake {
            self.wake(wake.saturating_sub(now));
        } else {
            self.timer.stop();
        }
    }
    #[cfg(test)]
    pub(super) fn timer_running(&self) -> bool {
        self.timer.running()
    }
    pub(super) fn close(&self) {
        self.closed.set(true);
        self.timer.stop();
        self.reports.borrow_mut().clear();
        let mut state = self.state.borrow_mut();
        state.presenter.clear(Status::Empty);
        state.payload = None;
        drop(state);
        self.rows.update(Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kouphonic::{
        lyrics::{
            parse,
            state::{AckKind, Mode, PositionAck, Transport},
        },
        query::TrackId,
    };
    use slint::Model;

    fn continuity_fixture() -> (MainWindow, Rc<Binding>, Rc<Cell<Duration>>) {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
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
        let clock = Rc::new(Cell::new(Duration::ZERO));
        slint::platform::set_platform(Box::new(Platform(clock.clone()))).unwrap();
        let view = MainWindow::new().unwrap();
        view.set_section(0);
        view.set_artwork_focus(true);
        let id = DocumentIdentity {
            track: TrackId::new(1).unwrap(),
            source_session: 1,
            incarnation: 1,
        };
        let transport = Transport {
            document: id,
            generation: 1,
            output_epoch: 1,
            request_id: 1,
        };
        let mut state = State::default();
        state.presenter.begin_document(id);
        state.presenter.publish_document(
            id,
            Arc::new(parse("[00:00]First\n[00:10]Second\n[00:20]Third").unwrap()),
            false,
        );
        state.presenter.resize(400.0, 200.0, 0);
        state
            .presenter
            .admit_transport(transport, Mode::Paused(AckKind::Pause));
        state.presenter.observe_ack(PositionAck {
            transport,
            kind: AckKind::Pause,
            frames: 10000,
            source_sample_rate: 1000,
        });
        let owner = Rc::new(Binding {
            state: RefCell::new(state),
            rows: ResidentRows::default(),
            timer: slint::Timer::default(),
            origin: Instant::now(),
            view: view.as_weak(),
            closed: Cell::new(false),
            window_active: Cell::new(true),
            lease: RefCell::new(None),
            reports: RefCell::new(Vec::with_capacity(112)),
            geometry: Cell::new(None),
            projections: Cell::new(0),
            test_now: Cell::new(Some(0)),
        });
        Binding::register_presentation(&owner, &view);
        // Hold one admitted viewport constant. Only the real measured callback,
        // Binding::render and its actual Slint timer are under this discriminator.
        view.on_lyric_geometry_changed(|_, _| {});
        owner.render();
        (view, owner, clock)
    }
    fn continuity_tick(owner: &Rc<Binding>, clock: &Cell<Duration>, now: u64) {
        owner.test_now.set(Some(now));
        clock.set(Duration::from_millis(now));
        slint::platform::update_timers_and_animations();
    }
    #[test]
    fn lifecycle_lyrics_hidden_stops_timer_keeps_lease_and_resumes_current_transport() {
        let (view, owner, clock) = continuity_fixture();
        let id = DocumentIdentity {
            track: TrackId::new(1).unwrap(),
            source_session: 1,
            incarnation: 1,
        };
        let transport = Transport {
            document: id,
            generation: 1,
            output_epoch: 1,
            request_id: 1,
        };
        owner.state.borrow_mut().identity = Some(id);
        let mut snapshot = ApplicationSnapshot::default();
        snapshot.lyrics.identity = Some(id);
        snapshot.lyrics.loading = true; // Keep the fixture's already admitted document.
        snapshot.lyrics.transport = Some(transport);
        snapshot.lyrics.mode = Mode::Paused(AckKind::Pause);
        snapshot.lyrics.position_ack = Some(PositionAck {
            transport,
            kind: AckKind::Pause,
            frames: 10000,
            source_sample_rate: 1000,
        });
        snapshot.lyrics.actionable = true;
        snapshot.lyrics.message = "".into();
        view.set_collection_motion(true);
        for row in 0..view.get_lyric_rows().row_count() {
            let row = view.get_lyric_rows().row_data(row).unwrap();
            view.invoke_lyric_measured(row.geometry_key, row.index, 40.0);
        }
        continuity_tick(&owner, &clock, 1);
        view.set_current_lyric_size(64);
        owner.present(&view, &snapshot);
        assert!(
            owner.timer_running(),
            "visible font settling uses a finite timer"
        );
        let held = view.get_lyric_rows();
        let token = held.row_data(1).unwrap().token;
        assert!(owner.state.borrow().presenter.activate(&token).is_some());
        let lease = owner.lease.borrow().as_ref().unwrap().clone();
        assert_eq!(snapshot.lyrics.budget.used(), 4 * 1024 * 1024);

        // This fixture normally freezes geometry. Restore the real production
        // callbacks before testing coalesced hidden viewport notifications.
        Binding::register_presentation(&owner, &view);
        owner.set_window_active(false);
        let projections = owner.projections.get();
        assert!(!owner.timer_running());
        assert!(owner.state.borrow().presenter.activate(&token).is_none());
        view.invoke_lyric_visibility_changed(true);
        let row = held.row_data(1).unwrap();
        view.invoke_lyric_measured(row.geometry_key, row.index, 123.0);
        view.invoke_lyric_geometry_changed(900.0, 500.0);
        view.invoke_lyric_manual_scroll(100.0);
        view.invoke_lyric_manual_position(400.0);
        view.invoke_lyric_focus_line(2);
        assert_eq!(
            owner.reports.borrow().len(),
            1,
            "matching hidden font responses stay bounded and deferred"
        );
        assert_eq!(owner.geometry.get(), Some((900.0, 500.0)));
        let newer_transport = Transport {
            generation: 2,
            request_id: 2,
            ..transport
        };
        snapshot.lyrics.transport = Some(newer_transport);
        snapshot.lyrics.position_ack = Some(PositionAck {
            transport: newer_transport,
            kind: AckKind::Pause,
            frames: 20000,
            source_sample_rate: 1000,
        });
        for _ in 0..8 {
            owner.present(&view, &snapshot);
            owner.set_window_active(false);
        }
        continuity_tick(&owner, &clock, 6000);
        assert!(!owner.timer_running());
        assert_eq!(owner.projections.get(), projections);
        assert_eq!(
            held.row_count(),
            3,
            "hidden presentation retains its resident rows"
        );
        assert_eq!(held.row_data(1).unwrap().token, token);
        assert!(Arc::ptr_eq(&lease, owner.lease.borrow().as_ref().unwrap()));
        assert_eq!(snapshot.lyrics.budget.used(), 4 * 1024 * 1024);

        owner.set_window_active(true);
        assert!(owner.timer_running());
        owner.present(&view, &snapshot);
        assert!(
            held.row_data(2).unwrap().active,
            "restore follows the latest admitted position"
        );
        assert!(!held.row_data(1).unwrap().active);
        assert!(owner.state.borrow().presenter.activate(&token).is_none());
        let current = held.row_data(2).unwrap().token;
        assert!(owner.state.borrow().presenter.activate(&current).is_some());
        assert!(Arc::ptr_eq(&lease, owner.lease.borrow().as_ref().unwrap()));
        owner.close();
        assert_eq!(held.row_count(), 0);
        assert!(!owner.timer_running());
        owner.set_window_active(true);
        assert!(
            !owner.timer_running(),
            "close cannot be reversed by a presence update"
        );
    }
    #[test]
    fn lifecycle_lyrics_hide_retains_pending_measurement_for_unchanged_resident_row() {
        let (view, owner, clock) = continuity_fixture();
        let row = view.get_lyric_rows().row_data(1).unwrap();
        assert!(!row.paint_ready);
        view.invoke_lyric_measured(row.geometry_key, row.index, 40.0);
        assert_eq!(owner.reports.borrow().len(), 1);
        owner.set_window_active(false);
        view.invoke_lyric_visibility_changed(true);
        continuity_tick(&owner, &clock, 5000);
        assert!(!owner.timer_running());
        assert_eq!(owner.reports.borrow().len(), 1);
        owner.set_window_active(true);
        continuity_tick(&owner, &clock, 5001);
        let painted = view.get_lyric_rows().row_data(1).unwrap();
        assert!(
            painted.paint_ready,
            "restore must consume the retained original report"
        );
        assert_eq!(painted.height, 40.0);
        assert!(owner.reports.borrow().is_empty());
        owner.close();
    }
    #[test]
    fn lyrics_geometry_changes_while_hidden_apply_on_reopen() {
        let (view, owner, clock) = continuity_fixture();
        let weak = Rc::downgrade(&owner);
        view.on_lyric_geometry_changed(move |width, height| {
            if let Some(owner) = weak.upgrade() {
                owner.admit_viewport(width, height);
            }
        });
        view.invoke_lyric_geometry_changed(330.0, 180.0);
        view.set_artwork_focus(false);
        assert!(!view.get_lyrics_visible());
        view.invoke_lyric_visibility_changed(false);
        assert_eq!(owner.geometry.get(), Some((330.0, 180.0)));
        view.invoke_lyric_geometry_changed(250.0, 160.0);
        assert_eq!(owner.geometry.get(), Some((250.0, 160.0)));
        assert!(!owner.timer_running());

        view.set_artwork_focus(true);
        view.invoke_lyric_visibility_changed(true);
        continuity_tick(&owner, &clock, 1);
        let projection = owner.state.borrow_mut().presenter.project(1);
        assert_eq!(projection.viewport_height, 160.0);
        let row = view.get_lyric_rows().row_data(0).unwrap();
        view.invoke_lyric_measured(row.geometry_key, row.index, 40.0);
        continuity_tick(&owner, &clock, 2);
        assert_eq!(
            view.get_lyric_rows().row_data(0).unwrap().paint_width,
            226.0
        );
        owner.close();
    }
    #[test]
    fn hidden_report_after_window_suspension_is_committed_on_restore() {
        report_after_suspension(true);
    }
    #[test]
    fn hidden_report_after_panel_suspension_is_committed_on_restore() {
        report_after_suspension(false);
    }
    fn report_after_suspension(native_window: bool) {
        let (view, owner, clock) = continuity_fixture();
        owner.reports.borrow_mut().clear();
        let row = view.get_lyric_rows().row_data(1).unwrap();
        assert!(!row.paint_ready);
        if native_window {
            owner.set_window_active(false);
        } else {
            view.set_artwork_focus(false);
            assert!(!view.get_lyrics_visible());
            view.invoke_lyric_visibility_changed(false);
        }
        // The first and only response arrives after suspension, never before it.
        view.invoke_lyric_measured(row.geometry_key.clone(), row.index, 40.0);
        assert_eq!(owner.reports.borrow().len(), 1);
        // A stale response cannot replace the retained exact-sample response.
        view.invoke_lyric_measured("obsolete-geometry".into(), row.index, 999.0);
        view.invoke_lyric_measured(row.geometry_key.clone(), 9999, 999.0);
        assert_eq!(owner.reports.borrow()[0].0, row.geometry_key.as_str());
        assert_eq!(owner.reports.borrow()[0].2, 40.0);
        assert_eq!(owner.reports.borrow().len(), 1);
        if !native_window {
            view.invoke_lyric_visibility_changed(false);
        }
        // Periodic snapshots can reach render while only the panel is hidden.
        // They must neither discard this response nor schedule a polling loop.
        owner.render();
        assert_eq!(owner.reports.borrow().len(), 1);
        let projections = owner.projections.get();
        assert!(!owner.timer_running());
        continuity_tick(&owner, &clock, 5000);
        assert!(!owner.timer_running());
        assert_eq!(owner.projections.get(), projections);
        assert!(!view.get_lyric_rows().row_data(1).unwrap().paint_ready);
        if native_window {
            owner.set_window_active(true);
        } else {
            view.set_artwork_focus(true);
            view.invoke_lyric_visibility_changed(true);
        }
        continuity_tick(&owner, &clock, 5001);
        let restored = view.get_lyric_rows().row_data(1).unwrap();
        assert_eq!(restored.geometry_key, row.geometry_key);
        assert!(
            restored.paint_ready,
            "restore must consume the sole response without requiring the delegate to report twice"
        );
        assert_eq!(restored.height, 40.0);
        assert!(owner.reports.borrow().is_empty());
        owner.close();
        view.invoke_lyric_measured(row.geometry_key, row.index, 41.0);
        assert!(owner.reports.borrow().is_empty());
        assert!(!owner.timer_running());
    }
    #[test]
    fn repeated_card_cover_keeps_rows_until_the_document_changes() {
        let (view, owner, clock) = continuity_fixture();
        let mut snapshot = ApplicationSnapshot::default();
        snapshot.lyrics.identity = Some(DocumentIdentity {
            track: TrackId::new(1).unwrap(),
            source_session: 1,
            incarnation: 1,
        });
        snapshot.lyrics.loading = true;
        owner.state.borrow_mut().identity = snapshot.lyrics.identity;
        let rows = view.get_lyric_rows();
        continuity_tick(&owner, &clock, 0);
        for _ in 0..32 {
            let projections = owner.projections.get();
            view.invoke_toggle_artwork();
            continuity_tick(&owner, &clock, 0);
            assert!(!view.get_lyrics_visible());
            owner.present(&view, &snapshot);
            assert!(!owner.timer_running());
            assert_eq!(owner.projections.get(), projections);
            assert_eq!(rows.row_count(), 3);

            view.invoke_toggle_artwork();
            continuity_tick(&owner, &clock, 0);
            assert!(view.get_lyrics_visible());
            owner.present(&view, &snapshot);
            assert_eq!(rows.row_count(), 3);
        }

        view.invoke_toggle_artwork();
        continuity_tick(&owner, &clock, 0);
        snapshot.lyrics.identity = None;
        owner.present(&view, &snapshot);
        assert_eq!(rows.row_count(), 0);
        assert!(!owner.timer_running());
        owner.close();
    }
    #[test]
    fn continuity_binding_valid_then_stale_report_keeps_first_geometry_commit() {
        let (view, owner, clock) = continuity_fixture();
        let row = view.get_lyric_rows().row_data(1).unwrap();
        assert!(!row.paint_ready);
        owner.reports.borrow_mut().clear();
        view.invoke_lyric_measured(row.geometry_key.clone(), row.index, 40.0);
        view.invoke_lyric_measured("obsolete-geometry".into(), row.index, 999.0);
        assert_eq!(
            owner.reports.borrow()[0].0,
            row.geometry_key.as_str(),
            "stale report must not replace a valid queued sample"
        );
        continuity_tick(&owner, &clock, 1);
        let painted = view.get_lyric_rows().row_data(1).unwrap();
        assert!(
            painted.paint_ready,
            "the valid first sample must make settled text paintable"
        );
        assert_eq!(painted.height, 40.0);
        view.invoke_lyric_measured("obsolete-geometry".into(), row.index, 999.0);
        assert!(owner.reports.borrow().is_empty());
        owner.close();
    }
    #[test]
    fn continuity_binding_fast_measurement_ack_does_not_create_one_ms_animation_feedback() {
        let (view, owner, clock) = continuity_fixture();
        let mut sent = std::collections::BTreeMap::<i32, String>::new();
        let acknowledge = |sent: &mut std::collections::BTreeMap<i32, String>| {
            let rows = view.get_lyric_rows();
            let mut count = 0;
            for i in 0..rows.row_count() {
                let row = rows.row_data(i).unwrap();
                if sent
                    .get(&row.index)
                    .is_some_and(|key| key == row.geometry_key.as_str())
                {
                    continue;
                }
                sent.insert(row.index, row.geometry_key.to_string());
                // Fast deterministic font-response control, not a font/wrap oracle.
                view.invoke_lyric_measured(
                    row.geometry_key,
                    row.index,
                    (row.probe_size * 1.25 + 12.0).max(28.0),
                );
                count += 1;
            }
            count
        };
        for now in 0..40 {
            continuity_tick(&owner, &clock, now);
            acknowledge(&mut sent);
        }
        assert!(view.get_lyric_rows().row_data(1).unwrap().paint_ready);
        let mut prefs = Preferences::default();
        prefs.current_size = 64.0;
        prefs.other_size = 12.0;
        owner.test_now.set(Some(100));
        clock.set(Duration::from_millis(100));
        {
            let mut state = owner.state.borrow_mut();
            state.presenter.manual_to(0.0, 100);
            state.presenter.set_preferences(prefs, 100);
        }
        owner.render();
        let mut events = Vec::new();
        let mut previous = None;
        let mut reports = 0;
        for now in 100..1000 {
            continuity_tick(&owner, &clock, now);
            let row = view.get_lyric_rows().row_data(1).unwrap();
            if previous != Some(row.probe_size) {
                events.push((now, row.probe_size));
                previous = Some(row.probe_size);
            }
            reports += acknowledge(&mut sent);
        }
        let min_gap = events
            .windows(2)
            .map(|pair| pair[1].0 - pair[0].0)
            .min()
            .unwrap();
        eprintln!(
            "BINDING_CADENCE samples={} reports={reports} min_gap_ms={min_gap} events={events:?}",
            events.len()
        );
        assert!(
            events.len() <= 21,
            "1ms measurement ACKs must not mint 1ms animation samples"
        );
        for pair in events.windows(2) {
            assert!(
                pair[1].0 - pair[0].0 >= 16 || pair[1].0 == 400,
                "early font sample: {pair:?}"
            );
        }
        assert_eq!(events.last().unwrap().1, 64.0);
        assert_eq!(
            owner.state.borrow().presenter.next_wake_ms(1000),
            Some(5100),
            "geometry must preserve the original manual inactivity deadline"
        );
        for now in 5100..5600 {
            continuity_tick(&owner, &clock, now);
            acknowledge(&mut sent);
        }
        assert!(owner.reports.borrow().is_empty());
        assert!(
            !owner.timer.running(),
            "finite style, scroll and follow service must settle"
        );
        owner.test_now.set(Some(5600));
        clock.set(Duration::from_millis(5600));
        prefs.current_size = 48.0;
        owner
            .state
            .borrow_mut()
            .presenter
            .set_preferences(prefs, 5600);
        owner.render();
        assert!(owner.timer.running());
        view.set_artwork_focus(false);
        continuity_tick(&owner, &clock, 5601);
        assert!(!owner.timer.running());
        let row = view.get_lyric_rows().row_data(1).unwrap();
        view.invoke_lyric_measured(row.geometry_key, row.index, 40.0);
        assert_eq!(owner.reports.borrow().len(), 1);
        assert!(!owner.timer.running());
        owner.close();
    }

    #[test]
    fn improvement_binding_reuses_paused_rows_and_publishes_state_and_error_changes() {
        // Actual root properties/binding; synthetic already-admitted document, no app/audio owner.
        let view = super::super::tests::isolated_component();
        view.set_section(0);
        view.set_artwork_focus(true);
        view.set_collection_motion(false);
        view.set_motion_speed_index(3);
        let id = DocumentIdentity {
            track: TrackId::new(1).unwrap(),
            source_session: 1,
            incarnation: 1,
        };
        let transport = Transport {
            document: id,
            generation: 1,
            output_epoch: 1,
            request_id: 1,
        };
        let mut state = State {
            identity: Some(id),
            ..Default::default()
        };
        state.presenter.begin_document(id);
        state.presenter.publish_document(
            id,
            Arc::new(parse("[00:00]First\n[00:10]Second\n[00:20]Third").unwrap()),
            false,
        );
        let binding = Rc::new(Binding {
            state: RefCell::new(state),
            rows: ResidentRows::default(),
            timer: slint::Timer::default(),
            origin: Instant::now(),
            view: view.as_weak(),
            closed: Cell::new(false),
            window_active: Cell::new(true),
            lease: RefCell::new(None),
            reports: RefCell::new(Vec::new()),
            geometry: Cell::new(Some((400.0, 200.0))),
            projections: Cell::new(0),
            #[cfg(test)]
            test_now: Cell::new(None),
        });
        view.set_lyric_rows(binding.rows.model());
        let mut snapshot = ApplicationSnapshot::default();
        snapshot.lyrics.identity = Some(id);
        snapshot.lyrics.transport = Some(transport);
        snapshot.lyrics.mode = Mode::Paused(AckKind::Pause);
        snapshot.lyrics.position_ack = Some(PositionAck {
            transport,
            kind: AckKind::Pause,
            frames: 10000,
            source_sample_rate: 1000,
        });
        snapshot.lyrics.actionable = true;
        snapshot.lyrics.message = "".into();
        binding.present(&view, &snapshot);
        assert_eq!(binding.projections.get(), 1);
        let rows = view.get_lyric_rows();
        assert_eq!(rows.row_count(), 3);
        let held = rows.row_data(1).unwrap().token;
        assert!(rows.row_data(1).unwrap().active);
        for _ in 0..100 {
            binding.present(&view, &snapshot);
        }
        assert_eq!(binding.projections.get(), 1);
        assert!(!binding.timer.running());
        assert!(binding.state.borrow().presenter.activate(&held).is_some());
        snapshot.lyrics.mode = Mode::PendingSeek;
        snapshot.lyrics.position_ack = None;
        binding.present(&view, &snapshot);
        assert!(rows.row_data(1).unwrap().active);
        assert!(binding.state.borrow().presenter.activate(&held).is_none());
        assert!(!rows.row_data(1).unwrap().seekable);
        view.set_current_lyric_size(28);
        view.set_other_lyrics_size(20);
        binding.present(&view, &snapshot);
        let after_style = binding.projections.get();
        assert!(after_style >= 3);
        binding.geometry.set(Some((450.0, 150.0)));
        binding.present(&view, &snapshot);
        assert_eq!(binding.projections.get(), after_style + 1);
        view.set_artwork_focus(false);
        binding.present(&view, &snapshot);
        assert_eq!(rows.row_count(), 3);
        assert_eq!(binding.projections.get(), after_style + 1);
        view.set_artwork_focus(true);
        binding.present(&view, &snapshot);
        assert_eq!(rows.row_count(), 3);
        let failed = DocumentIdentity {
            incarnation: 2,
            ..id
        };
        {
            let mut state = binding.state.borrow_mut();
            state.identity = Some(failed);
            state.presenter.begin_document(failed);
        }
        snapshot.lyrics.identity = Some(failed);
        snapshot.lyrics.transport = None;
        snapshot.lyrics.actionable = false;
        snapshot.lyrics.message = "First diagnosed read failure".into();
        binding.present(&view, &snapshot);
        assert_eq!(view.get_lyric_message(), "First diagnosed read failure");
        let first_error = binding.projections.get();
        snapshot.lyrics.message = "Second diagnosed read failure".into();
        binding.present(&view, &snapshot);
        assert_eq!(binding.projections.get(), first_error + 1);
        assert_eq!(view.get_lyric_message(), "Second diagnosed read failure");
        binding.present(&view, &snapshot);
        assert_eq!(binding.projections.get(), first_error + 1);
        binding.close();
        assert_eq!(rows.row_count(), 0);
        assert!(!binding.timer.running());
    }
}
