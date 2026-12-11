//! GPL-3.0-only. One finite UI-owned scene transition, no idle animation work.
use super::*;
use std::time::Instant;

fn publish_scene(view: &MainWindow, scene: WorkspaceScene) {
    if view.get_shown_scene() != scene {
        view.invoke_cancel_table_geometry();
        view.invoke_retire_table_presses();
        view.set_shown_scene(scene);
    }
}
fn blend_rect(a: &CardRect, b: &CardRect, t: f32) -> CardRect {
    let blend = |x: f32, y: f32| x + (y - x) * t;
    CardRect {
        x: blend(a.x, b.x),
        y: blend(a.y, b.y),
        width: blend(a.width, b.width),
        height: blend(a.height, b.height),
    }
}
fn blend_scene(a: &WorkspaceScene, b: &WorkspaceScene, card: f32, rail: f32) -> WorkspaceScene {
    WorkspaceScene {
        library: blend_rect(&a.library, &b.library, card),
        lyrics: blend_rect(&a.lyrics, &b.lyrics, card),
        artwork: blend_rect(&a.artwork, &b.artwork, card),
        information: blend_rect(&a.information, &b.information, card),
        queue: blend_rect(&a.queue, &b.queue, card),
        rail: a.rail + (b.rail - a.rail) * rail,
    }
}
fn progress(elapsed: Duration, duration: Duration) -> f32 {
    if duration.is_zero() {
        return 1.0;
    }
    let p = (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
    1.0 - (1.0 - p).powi(3)
}
fn durations(index: i32, resize: bool) -> (Duration, Duration) {
    let (card, rail, cap) = match index {
        0 => (260, 180, 90),
        1 => (182, 126, 63),
        2 => (117, 81, 41),
        _ => (0, 0, 0),
    };
    (
        Duration::from_millis(if resize { cap } else { card }),
        Duration::from_millis(if resize { cap } else { rail }),
    )
}
#[derive(Default)]
struct MotionState {
    start: WorkspaceScene,
    target: WorkspaceScene,
    started: Option<Instant>,
    card: Duration,
    rail: Duration,
    size: (u32, u32),
    speed: i32,
}
impl MotionState {
    fn shown(&self, now: Instant) -> WorkspaceScene {
        let Some(started) = self.started else {
            return self.target.clone();
        };
        let elapsed = now.saturating_duration_since(started);
        blend_scene(
            &self.start,
            &self.target,
            progress(elapsed, self.card),
            progress(elapsed, self.rail),
        )
    }
    fn finished(&self, now: Instant) -> bool {
        self.started
            .is_none_or(|start| now.saturating_duration_since(start) >= self.card.max(self.rail))
    }
}

pub(super) struct Movement {
    _timer: Rc<slint::Timer>,
}

// OS preference is refreshed only at requests and active ticks. There is no
// setting poll/timer at idle. Minimizing finishes the latest geometry.
fn effective_motion(view: &MainWindow) -> bool {
    view.get_motion_ready()
        && !view.get_window_opening()
        && !view.get_divider_dragging()
        && !view.get_closing()
        && view.get_motion_speed_index() != 3
        && view.window().is_visible()
        && kouphonic::window::animations_enabled()
        && !kouphonic::window::is_minimized(view.window())
}
pub(super) fn register(view: &MainWindow) -> Movement {
    register_with_policy(view, Rc::new(effective_motion))
}
fn register_with_policy(view: &MainWindow, policy: Rc<dyn Fn(&MainWindow) -> bool>) -> Movement {
    register_with_clock(view, policy, Instant::now)
}
fn register_with_clock(
    view: &MainWindow,
    policy: Rc<dyn Fn(&MainWindow) -> bool>,
    clock: impl Fn() -> Instant + Clone + 'static,
) -> Movement {
    let timer = Rc::new(slint::Timer::default());
    let size = view.window().size();
    let state = Rc::new(RefCell::new(MotionState {
        start: view.get_target_scene(),
        target: view.get_target_scene(),
        size: (size.width, size.height),
        speed: view.get_motion_speed_index(),
        ..MotionState::default()
    }));
    let weak = view.as_weak();
    let request_timer = timer.clone();
    let request_state = state.clone();
    view.on_motion_requested(move || {
        let Some(view) = weak.upgrade() else {
            request_timer.stop();
            return;
        };
        let now = clock();
        let target = view.get_target_scene();
        let size = view.window().size();
        let mut state = request_state.borrow_mut();
        let resize = state.size != (size.width, size.height);
        state.size = (size.width, size.height);
        let immediate = !policy(&view);
        let speed = view.get_motion_speed_index();
        if state.target == target && !immediate && state.started.is_some() && state.speed == speed {
            return;
        }
        state.speed = speed;
        if state.started.is_some() {
            publish_scene(&view, state.shown(now));
        }
        // Retarget from the displayed, immediately clamped rectangles, not
        // oversized latent rectangles after a window shrink.
        let start = view.get_displayed_scene();
        state.target = target;
        if immediate || start == state.target {
            publish_scene(&view, state.target.clone());
            state.started = None;
            view.set_motion_active(false);
            request_timer.stop();
            return;
        }
        (state.card, state.rail) = durations(view.get_motion_speed_index(), resize);
        state.start = start;
        state.started = Some(now);
        publish_scene(&view, state.start.clone());
        view.set_motion_active(true);
        drop(state);
        let tick_view = view.as_weak();
        let tick_state = request_state.clone();
        let tick_timer = Rc::downgrade(&request_timer);
        let tick_policy = policy.clone();
        let tick_clock = clock.clone();
        request_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                let Some(view) = tick_view.upgrade() else {
                    if let Some(timer) = tick_timer.upgrade() {
                        timer.stop();
                    }
                    return;
                };
                let now = tick_clock();
                let mut state = tick_state.borrow_mut();
                if !tick_policy(&view) || state.finished(now) {
                    publish_scene(&view, state.target.clone());
                    state.started = None;
                    view.set_motion_active(false);
                    if let Some(timer) = tick_timer.upgrade() {
                        timer.stop();
                    }
                } else {
                    publish_scene(&view, state.shown(now));
                }
                view.set_motion_ticks(view.get_motion_ticks().saturating_add(1));
            },
        );
    });
    Movement { _timer: timer }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interruption_is_continuous_latest_target_settles_and_duration_choices_are_bounded() {
        let rect = |x| CardRect {
            x,
            y: 12.0,
            width: 200.0,
            height: 180.0,
        };
        let scene = |x| WorkspaceScene {
            artwork: rect(x),
            rail: x,
            ..WorkspaceScene::default()
        };
        let now = Instant::now();
        let mut state = MotionState {
            start: scene(0.0),
            target: scene(100.0),
            started: Some(now),
            card: Duration::from_millis(260),
            rail: Duration::from_millis(180),
            ..MotionState::default()
        };
        let interrupted = now + Duration::from_millis(70);
        let current = state.shown(interrupted);
        assert!(current.artwork.x > 0.0 && current.artwork.x < 100.0);
        state.start = current.clone();
        state.target = scene(5.0);
        state.started = Some(interrupted);
        assert_eq!(state.shown(interrupted), current);
        assert_eq!(
            state.shown(interrupted + Duration::from_millis(260)),
            state.target
        );
        assert!(state.finished(interrupted + Duration::from_millis(260)));
        for (i, card, rail, cap) in [
            (0, 260, 180, 90),
            (1, 182, 126, 63),
            (2, 117, 81, 41),
            (3, 0, 0, 0),
        ] {
            assert_eq!(
                durations(i, false),
                (Duration::from_millis(card), Duration::from_millis(rail))
            );
            assert_eq!(
                durations(i, true),
                (Duration::from_millis(cap), Duration::from_millis(cap))
            );
        }
    }
    #[test]
    fn finite_timer_stops_after_completion_disabled_and_hidden_window() {
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        view.show().unwrap();
        view.window().set_size(slint::LogicalSize::new(1000., 700.));
        // motion-ready is a post-layout production milestone. Resolve the
        // software window's actual card bounds before declaring that milestone.
        let _ = view.window().take_snapshot().unwrap();
        assert!(view.get_workspace_library_width() > 0.);
        assert!(view.get_workspace_library_height() > 0.);
        let _movement = register_with_policy(
            &view,
            Rc::new(|v| {
                v.get_motion_ready()
                    && v.get_motion_speed_index() != 3
                    && !v.get_closing()
                    && v.window().is_visible()
            }),
        );
        view.set_motion_ready(true);
        for speed in [0, 1, 2] {
            view.set_motion_speed_index(speed);
            view.invoke_toggle_artwork();
            slint::platform::update_timers_and_animations();
            assert!(
                view.get_motion_active(),
                "speed={speed} ready={} visible={} lyrics={} target={:?} shown={:?}",
                view.get_motion_ready(),
                view.window().is_visible(),
                view.get_lyrics_visible(),
                view.get_target_scene(),
                view.get_shown_scene(),
            );
            assert!(!view.get_divider_input_enabled());
            for _ in 0..25 {
                std::thread::sleep(Duration::from_millis(16));
                slint::platform::update_timers_and_animations();
            }
            assert!(!view.get_motion_active());
            assert!(view.get_divider_input_enabled());
            assert_eq!(view.get_shown_scene(), view.get_target_scene());
            let ticks = view.get_motion_ticks();
            std::thread::sleep(Duration::from_millis(35));
            slint::platform::update_timers_and_animations();
            assert_eq!(view.get_motion_ticks(), ticks, "No idle animation timer");
        }
        view.set_motion_speed_index(0);
        view.invoke_toggle_artwork();
        slint::platform::update_timers_and_animations();
        assert!(view.get_motion_active());
        view.set_motion_speed_index(3);
        slint::platform::update_timers_and_animations();
        assert!(!view.get_motion_active());
        assert_eq!(view.get_shown_scene(), view.get_target_scene());
        view.set_motion_speed_index(0);
        view.invoke_toggle_artwork();
        slint::platform::update_timers_and_animations();
        assert!(view.get_motion_active());
        view.hide().unwrap();
        std::thread::sleep(Duration::from_millis(25));
        slint::platform::update_timers_and_animations();
        assert!(!view.get_motion_active());
    }
    #[test]
    fn repeated_interruption_coalesces_shrink_rail_and_focus_without_idle_work() {
        let view = super::super::tests::isolated_component();
        view.show().unwrap();
        view.window().set_size(slint::LogicalSize::new(1000., 700.));
        let allowed = Rc::new(Cell::new(true));
        let policy = allowed.clone();
        let _movement = register_with_policy(
            &view,
            Rc::new(move |v| {
                policy.get() && v.get_motion_ready() && v.get_motion_speed_index() != 3
            }),
        );
        view.set_motion_ready(true);
        for i in 0..30 {
            view.window().set_size(slint::LogicalSize::new(
                if i % 2 == 0 { 1600. } else { 624. },
                if i % 2 == 0 { 900. } else { 441. },
            ));
            view.set_rail_choice(i % 2);
            view.invoke_toggle_artwork();
            std::thread::sleep(Duration::from_millis(5));
            slint::platform::update_timers_and_animations();
            assert!(view.get_workspace_library_width() >= 0.);
            assert!(view.get_workspace_library_height() >= 0.);
        }
        allowed.set(false); // Injected reduced-motion change during active movement.
        std::thread::sleep(Duration::from_millis(20));
        slint::platform::update_timers_and_animations();
        assert!(!view.get_motion_active());
        assert_eq!(view.get_shown_scene(), view.get_target_scene());
        assert_eq!(
            view.get_motion_speed_index(),
            0,
            "Effective override does not rewrite saved preference"
        );
        let ticks = view.get_motion_ticks();
        std::thread::sleep(Duration::from_millis(35));
        slint::platform::update_timers_and_animations();
        assert_eq!(view.get_motion_ticks(), ticks);
        view.hide().unwrap();
    }

    #[test]
    fn sidebar_animates_on_every_page_and_settles_without_idle_ticks() {
        let view = super::super::tests::isolated_component();
        view.show().unwrap();
        view.window().set_size(slint::LogicalSize::new(1000., 700.));
        let clock = Rc::new(Cell::new(Instant::now()));
        let motion_clock = clock.clone();
        let _movement = register_with_clock(
            &view,
            Rc::new(|v| {
                v.get_motion_ready() && v.get_motion_speed_index() != 3 && !v.get_closing()
            }),
            move || motion_clock.get(),
        );
        let advance = |ms| {
            clock.set(clock.get() + Duration::from_millis(ms));
            let ticks = view.get_motion_ticks();
            let deadline = Instant::now() + Duration::from_secs(5);
            while view.get_motion_ticks() == ticks {
                slint::platform::update_timers_and_animations();
                assert!(Instant::now() < deadline, "Motion timer did not fire");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        view.set_motion_ready(true);
        for (width, height) in [(1000., 700.), (1400., 900.), (1800., 700.)] {
            view.window()
                .set_size(slint::LogicalSize::new(width, height));
            for (section, category, artwork) in [
                (0, 0, false),
                (0, 0, true),
                (2, 0, false),
                (2, 1, false),
                (2, 2, false),
                (2, 3, false),
                (2, 4, false),
                (2, 5, false),
                (3, 0, false),
            ] {
                view.set_section(section);
                view.set_settings_category(category);
                view.set_artwork_focus(artwork);
                view.set_rail_choice(0);
                view.set_motion_speed_index(3);
                slint::platform::update_timers_and_animations();
                let _ = view.window().take_snapshot().unwrap();
                view.set_motion_speed_index(0);
                let collapsed = view.get_shown_scene().rail;
                view.set_rail_choice(1);
                slint::platform::update_timers_and_animations();
                let _ = view.get_target_scene();
                assert!(view.get_motion_active(), "Page {section} must animate");
                assert_eq!(view.get_shown_scene().rail, collapsed);
                let expanded = view.get_target_scene().rail;
                advance(35);
                assert!(view.get_shown_scene().rail > collapsed);
                assert!(view.get_shown_scene().rail < expanded);
                // Repeated reversals retain the displayed position and latest target.
                for choice in [0, 1, 0, 1, 0] {
                    let before = view.get_shown_scene().rail;
                    view.set_rail_choice(choice);
                    slint::platform::update_timers_and_animations();
                    assert!(view.get_motion_active());
                    assert_eq!(view.get_shown_scene().rail, before);
                    advance(20);
                    assert!(view.get_shown_scene().rail > collapsed);
                    assert!(view.get_shown_scene().rail < expanded);
                }
                advance(300);
                assert!(!view.get_motion_active());
                assert_eq!(view.get_shown_scene(), view.get_target_scene());
                let ticks = view.get_motion_ticks();
                std::thread::sleep(Duration::from_millis(35));
                slint::platform::update_timers_and_animations();
                assert_eq!(view.get_motion_ticks(), ticks);
                println!(
                    "SIDEBAR_MOTION client={width}x{height} section={section} category={category} artwork={artwork} settled=true idle_ticks=0"
                );
            }
        }
        view.hide().unwrap();
    }
}
