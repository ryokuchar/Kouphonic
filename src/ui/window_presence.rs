//! Window visibility is independent of Application close and transport intent.
use super::{MainWindow, notification_root, notifications::Owner};
use kouphonic::{
    tray::{Action, MenuState, Tray},
    window,
};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

struct Opening {
    timer: Rc<slint::Timer>,
    effect: Rc<RefCell<Option<window::OpeningEffect>>>,
}
impl Opening {
    fn new() -> Self {
        Self {
            timer: Rc::new(slint::Timer::default()),
            effect: Rc::new(RefCell::new(None)),
        }
    }
    fn finish(&self, view: &MainWindow) {
        self.timer.stop();
        if let Some(mut effect) = self.effect.borrow_mut().take()
            && let Err(error) = effect.finish()
        {
            notification_root::report(view, Owner::WindowLifecycle, error);
        }
        view.set_window_opening(false);
    }
    fn start(&self, view: &MainWindow) {
        self.finish(view);
        let speed = view.get_motion_speed_index();
        if view.get_closing() || speed == 3 || !window::animations_enabled()
        {
            return;
        }
        let effect = match window::OpeningEffect::prepare(view.window()) {
            Ok(effect) => effect,
            Err(error) => {
                notification_root::report(view, Owner::WindowLifecycle, error);
                return;
            }
        };
        *self.effect.borrow_mut() = Some(effect);
        view.set_window_opening(true);
        let began = Instant::now();
        let weak = view.as_weak();
        let state = self.effect.clone();
        let timer = Rc::downgrade(&self.timer);
        self.timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                let Some(view) = weak.upgrade() else {
                    state.borrow_mut().take();
                    if let Some(timer) = timer.upgrade() {
                        timer.stop();
                    }
                    return;
                };
                let duration = match speed {
                    0 => 260.,
                    1 => 182.,
                    2 => 117.,
                    _ => 0.,
                };
                let p = if duration == 0. {
                    1.
                } else {
                    (began.elapsed().as_secs_f32() * 1000. / duration).min(1.)
                };
                let allowed = !view.get_closing()
                    && view.get_motion_speed_index() == speed
                    && view.window().is_visible()
                    && !window::is_minimized(view.window())
                    && window::animations_enabled();
                let mut state = state.borrow_mut();
                let stepped = allowed
                    && state
                        .as_mut()
                        .is_some_and(|effect| effect.step(1. - (1. - p).powi(3)));
                if p >= 1. || !stepped {
                    if let Some(mut effect) = state.take()
                        && let Err(error) = effect.finish()
                    {
                        notification_root::report(&view, Owner::WindowLifecycle, error);
                    }
                    view.set_window_opening(false);
                    if let Some(timer) = timer.upgrade() {
                        timer.stop();
                    }
                    view.window().request_redraw();
                }
            },
        );
    }
}
impl Drop for Opening {
    fn drop(&mut self) {
        self.timer.stop();
        self.effect.borrow_mut().take();
    }
}

fn restore_geometry(
    view: &MainWindow,
    mut sample_minimum: impl FnMut() -> Option<(f32, f32)>,
    mut recover: impl FnMut() -> Result<bool, &'static str>,
    mut synchronize: impl FnMut(),
) -> Result<(), &'static str> {
    let mut minimum = sample_minimum();
    // Initial fit, destination update, then one final settling attempt. A
    // continually changing display cannot keep the UI in a resize loop.
    for _ in 0..3 {
        let Some((width, height)) = minimum else {
            synchronize();
            return Err("Restored window constraints could not be read.");
        };
        let scale = view.window().scale_factor().to_bits();
        view.set_minimum_client_width(width);
        view.set_minimum_client_height(height);
        // This explicit restore intent also synchronously publishes Window
        // properties. Ordinary min-width/height setters defer that publication;
        // Winit's Windows constraint update can resize at equal dimensions.
        view.window().set_minimized(false);
        let result = recover();
        // A native fit can change bounds and subsequently fail. Sample the
        // actual client even on error, before deciding whether opening is safe.
        synchronize();
        result?;
        let destination = sample_minimum();
        if destination == minimum && view.window().scale_factor().to_bits() == scale {
            return Ok(());
        }
        // A native move/DPI correction can change the constraint calculation.
        // Publish and validate that destination in the next bounded attempt,
        // even when its logical minimum is equal but its app scale changed.
        minimum = destination;
    }
    // The last sample may itself have published a newly observed native scale
    // and physical minimum. Preserve its actual client before reporting failure.
    synchronize();
    Err("Restored window DPI or work-area constraints did not settle.")
}

pub(super) struct Presence {
    tray: RefCell<Option<Tray>>,
    opening: Opening,
    restore_reveal: RefCell<Option<window::StartupReveal>>,
    hidden: Cell<bool>,
    session:Rc<kouphonic::session_end::SessionEnd>,
}
impl Presence {
    pub fn attach(view: &MainWindow) -> Self {
        let session=Rc::new(kouphonic::session_end::SessionEnd::default());
        let result = (|| -> Result<Tray, Box<dyn std::error::Error>> {
            let image = view
                .get_tray_icon()
                .to_rgba8()
                .ok_or("Tray icon could not be rendered.")?;
            // Keep the application's gradient and straight alpha. The native
            // tray owner performs the required premultiplied BGRA conversion.
            Ok(Tray::new(image.as_bytes(), image.width(), image.height(),session.clone())?)
        })();
        let tray = match result {
            Ok(tray) => Some(tray),
            Err(error) => {
                notification_root::report(
                    view,
                    Owner::WindowLifecycle,
                    format!("Tray unavailable: {error}. The window will remain accessible."),
                );
                None
            }
        };
        Self {
            tray: RefCell::new(tray),
            opening: Opening::new(),
            restore_reveal: RefCell::new(None),
            hidden: Cell::new(false),
            session,
        }
    }
    pub fn begin_opening(&self, view: &MainWindow) {
        self.opening.start(view);
    }
    pub fn finish_opening(&self, view: &MainWindow) {
        self.opening.finish(view);
        if let Err(error) = self.release_restore_reveal() {
            if view.get_closing() {
                notification_root::shutdown(view, error, false);
            } else {
                notification_root::report(view, Owner::WindowLifecycle, error);
            }
        }
    }
    fn release_restore_reveal(&self) -> Result<(), &'static str> {
        super::close_reveal::release(&self.restore_reveal, |guard| guard.reveal())
    }
    pub fn hidden(&self) -> bool {
        self.hidden.get()
    }
    pub fn session_owner(&self)->Rc<kouphonic::session_end::SessionEnd>{self.session.clone()}
    pub fn hide(&self, view: &MainWindow) -> bool {
        if view.get_closing() {
            return false;
        }
        if !self
            .tray
            .borrow()
            .as_ref()
            .is_some_and(|tray| tray.ensure_registered())
        {
            notification_root::report(
                view,
                Owner::WindowLifecycle,
                "Kouphonic could not register its tray icon. The window was kept open; use Exit to close the application.",
            );
            return false;
        }
        self.opening.finish(view);
        super::window_input::retire(view);
        match view.hide() {
            Ok(()) => {
                self.hidden.set(true);
                view.invoke_motion_requested();
                view.invoke_eq_motion_requested();
                true
            }
            Err(error) => {
                notification_root::report(view, Owner::WindowLifecycle, error.to_string());
                false
            }
        }
    }
    pub fn restore(&self, view: &MainWindow, animate: bool) -> bool {
        let was_hidden = self.hidden.get() || !view.window().is_visible();
        self.opening.finish(view);
        // Prepare while hidden so no full-size frame flashes before opening.
        if was_hidden && self.restore_reveal.borrow().is_none() {
            match window::StartupReveal::prepare(view.window()) {
                Ok(guard) => *self.restore_reveal.borrow_mut() = Some(guard),
                Err(error) => {
                    notification_root::report(view, Owner::WindowLifecycle, error);
                }
            }
        }
        if let Err(error) = view.show() {
            notification_root::report(view, Owner::WindowLifecycle, error.to_string());
            return false;
        }
        window::restore_minimized(view.window());
        // Refresh constraints at the restored HWND's current DPI/work area
        // before fitting bounds; the hidden window may have lost its monitor.
        let geometry = restore_geometry(
            view,
            || window::restore_client_minimum(view.window()),
            || window::recover_visible_bounds(view.window()),
            || {
                super::window_input::retire(view);
                window::synchronize_client(view.window());
            },
        );
        if let Err(error) = geometry {
            notification_root::report(view, Owner::WindowLifecycle, error);
        }
        if geometry.is_ok() && was_hidden && animate && self.restore_reveal.borrow().is_some() {
            self.opening.start(view);
        }
        if let Err(error) = self.release_restore_reveal() {
            // A later Show or Exit retries this same cloak. Do not discard its
            // only owner or claim a successful restore/focus while it is held.
            self.opening.finish(view);
            self.hidden.set(true);
            notification_root::report(view, Owner::WindowLifecycle, error);
            return false;
        }
        self.hidden.set(false);
        let _ = window::request_foreground_once(view.window());
        geometry.is_ok()
    }
    pub fn publish_menu(&self, view: &MainWindow) {
        if let Some(tray) = self.tray.borrow().as_ref() {
            tray.set_menu(MenuState {
                can_play: view.get_can_play(),
                stoppable: view.get_transport_stoppable(),
                blocked: view.get_transport_blocked(),
                closing: view.get_closing(),
                acknowledge_exit: view.get_shutdown_failed(),
            });
        }
    }
    pub fn take_action(&self) -> Option<Action> {
        self.tray.borrow().as_ref().and_then(Tray::take_action)
    }
    pub fn recover_failure(&self, view: &MainWindow) {
        let failed = self.tray.borrow().as_ref().is_some_and(Tray::take_failure);
        if failed {
            let restored = self.restore(view, false);
            notification_root::report(
                view,
                Owner::WindowLifecycle,
                if restored {
                    "The tray operation failed. Kouphonic restored its window so it remains accessible."
                } else {
                    "The tray operation failed and Kouphonic could not restore its window. Choose Show Kouphonic to retry."
                },
            );
        }
    }
    pub fn close(&self, view: &MainWindow) -> Result<(), Box<dyn std::error::Error>> {
        self.opening.finish(view);
        let reveal = self.release_restore_reveal();
        self.session.clear();
        if let Some(mut tray) = self.tray.borrow_mut().take() {
            tray.close()?;
        }
        reveal?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;
    use slint::platform::{LayoutConstraints, Platform, Renderer, WindowAdapter, WindowProperties};
    use slint::platform::software_renderer::SoftwareRenderer;
    use std::rc::Weak;

    #[derive(Default)]
    struct Observation {
        constraints: Cell<Option<LayoutConstraints>>,
        native_updates: Cell<usize>,
        minimized: Cell<bool>,
        visible: Cell<bool>,
    }
    struct Adapter {
        window: slint::Window,
        renderer: SoftwareRenderer,
        observation: Rc<Observation>,
    }
    impl WindowAdapter for Adapter {
        fn window(&self) -> &slint::Window { &self.window }
        fn renderer(&self) -> &dyn Renderer { &self.renderer }
        fn size(&self) -> slint::PhysicalSize { slint::PhysicalSize::new(1000, 700) }
        fn set_visible(&self, visible: bool) -> Result<(), slint::PlatformError> {
            self.observation.visible.set(visible);
            Ok(())
        }
        fn update_window_properties(&self, properties: WindowProperties<'_>) {
            self.observation.minimized.set(properties.is_minimized());
            // Match Winit's actual constraint equality fence, rather than
            // treating every deferred property callback as another resize.
            let constraints = properties.layout_constraints();
            if self.observation.constraints.replace(Some(constraints)) != Some(constraints) {
                self.observation.native_updates.set(self.observation.native_updates.get() + 1);
            }
        }
    }
    struct Software(Rc<Observation>);
    impl Platform for Software {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            Ok(Rc::new_cyclic(|weak: &Weak<Adapter>| Adapter {
                window: slint::Window::new(weak.clone()),
                renderer: SoftwareRenderer::new(),
                observation: self.0.clone(),
            }))
        }
    }
    fn run(test: impl FnOnce(MainWindow, Rc<Observation>) + Send + 'static) {
        std::thread::Builder::new().stack_size(4 * 1024 * 1024).spawn(move || {
            let observation = Rc::new(Observation::default());
            slint::platform::set_platform(Box::new(Software(observation.clone()))).unwrap();
            let view = MainWindow::new().unwrap();
            view.show().unwrap();
            test(view, observation);
        }).unwrap().join().unwrap();
    }

    #[test]
    fn restore_publishes_deferred_constraints_before_native_fit_and_opening() {
        run(|view, observation| {
            let previous = observation.native_updates.get();
            view.set_minimum_client_width(900.);
            view.set_minimum_client_height(650.);
            assert_eq!(observation.native_updates.get(), previous, "ordinary setters defer publication");
            let synchronized = Cell::new(false);
            restore_geometry(&view, || Some((900., 650.)), || {
                let min = observation.constraints.get().unwrap().min.unwrap();
                assert!(min.width >= 900. && min.height >= 650.);
                assert!(!observation.minimized.get());
                assert!(observation.native_updates.get() > previous);
                Ok(false)
            }, || synchronized.set(true)).unwrap();
            assert!(synchronized.get());
            let opening_boundary = observation.native_updates.get();
            slint::platform::update_timers_and_animations();
            assert_eq!(observation.native_updates.get(), opening_boundary,
                "queued publication cannot issue a constraint resize after opening starts");
            view.hide().unwrap();
        });
    }

    #[test]
    fn destination_dpi_constraints_settle_before_opening_and_later_lifecycle_sample() {
        run(|view, observation| {
            let native_dpi = Cell::new(96);
            let fits = Cell::new(0);
            let projected_scale = Cell::new(0.);
            let mut sample = || {
                let native_scale = native_dpi.get() as f32 / 96.;
                if view.window().scale_factor() != native_scale {
                    // Model native DPI changing synchronously during the fit,
                    // before Winit delivers its buffered Slint scale event.
                    view.window().dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                        scale_factor: native_scale,
                    });
                }
                Some(((640. * native_scale - 16.) / native_scale,
                    (480. * native_scale - 39.) / native_scale))
            };
            restore_geometry(&view, &mut sample, || {
                fits.set(fits.get() + 1);
                if fits.get() == 1 {
                    assert_eq!(view.window().scale_factor(), 1.);
                    native_dpi.set(144);
                    Ok(true)
                } else {
                    assert_eq!(view.window().scale_factor(), 1.5);
                    let minimum = observation.constraints.get().unwrap().min.unwrap();
                    assert!((minimum.width - (960. - 16.) / 1.5).abs() < 0.01);
                    assert!((minimum.height - (720. - 39.) / 1.5).abs() < 0.01);
                    Ok(false)
                }
            }, || projected_scale.set(view.window().scale_factor())).unwrap();
            assert_eq!(fits.get(), 2, "destination constraints need a new validated fit");
            assert_eq!(projected_scale.get(), 1.5);
            let opening_boundary = observation.native_updates.get();
            let (width, height) = sample().unwrap();
            // The later lifecycle query and buffered duplicate scale event must
            // encounter the destination already published before opening.
            view.set_minimum_client_width(width);
            view.set_minimum_client_height(height);
            view.window().dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: 1.5,
            });
            slint::platform::update_timers_and_animations();
            assert_eq!(observation.native_updates.get(), opening_boundary);
            view.hide().unwrap();
        });
    }

    #[test]
    fn destination_scale_change_revalidates_even_when_logical_minimum_is_equal() {
        run(|view, _| {
            let fits = Cell::new(0);
            restore_geometry(&view, || Some((624., 441.)), || {
                fits.set(fits.get() + 1);
                if fits.get() == 1 {
                    view.window().dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                        scale_factor: 1.5,
                    });
                }
                Ok(fits.get() == 1)
            }, || {}).unwrap();
            assert_eq!(fits.get(), 2);
            view.hide().unwrap();
        });
    }

    #[test]
    fn continuously_changing_destination_dpi_stops_at_three_fits_and_retains_failure() {
        run(|view, _| {
            let fits = Cell::new(0);
            let synchronizations = Cell::new(0);
            let result = restore_geometry(&view, || Some((624., 441.)), || {
                fits.set(fits.get() + 1);
                view.window().dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                    scale_factor: 1. + fits.get() as f32 * 0.25,
                });
                Ok(true)
            }, || synchronizations.set(synchronizations.get() + 1));
            assert_eq!(fits.get(), 3);
            assert_eq!(synchronizations.get(), 4);
            assert_eq!(result, Err("Restored window DPI or work-area constraints did not settle."));
            view.hide().unwrap();
        });
    }

    #[test]
    fn failed_native_fit_still_synchronizes_partial_geometry_and_retains_error() {
        run(|view, _| {
            let native_width = Cell::new(1000);
            let projected_width = Cell::new(1000);
            let result = restore_geometry(&view, || Some((624., 441.)), || {
                native_width.set(800); // First native correction succeeded.
                Err("Injected destination readback failure")
            }, || projected_width.set(native_width.get()));
            assert_eq!(projected_width.get(), 800);
            assert_eq!(result, Err("Injected destination readback failure"));
            view.hide().unwrap();
        });
    }

    #[test]
    fn restore_failure_reveals_error_window_without_success_or_opening() {
        run(|view, observation| {
            view.hide().unwrap();
            let presence = Presence {
                tray: RefCell::new(None), opening: Opening::new(),
                restore_reveal: RefCell::new(None), hidden: Cell::new(true),
                session: Rc::new(kouphonic::session_end::SessionEnd::default()),
            };
            // This adapter deliberately has no HWND: exercise the real caller's
            // native-error branch without creating a tray or player window.
            assert!(!presence.restore(&view, true));
            assert!(observation.visible.get());
            assert!(!presence.hidden());
            assert!(!view.get_window_opening());
            assert!(view.get_notification_rows().row_count() > 0);
            view.hide().unwrap();
        });
    }
}
