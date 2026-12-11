//! Actual production window close callback and Application settings control,
//! software backend only. No native window, tray registration or audio device.
use slint::ComponentHandle;
use std::{cell::Cell, rc::Rc};
slint::slint! {export {MainWindow, FocusPolicy} from "../../src/main_window.slint";}
use kouphonic::session_end;
#[allow(dead_code)]
#[path = "../../src/platform/tray.rs"]
mod tray;
#[path = "../../src/ui/window_close.rs"]
mod window_close;
#[path = "../../src/ui/window_resize.rs"]
mod window_resize;
#[path = "../../src/ui/window_redraw.rs"]
mod window_redraw;
#[path = "window_redraw.rs"]
mod redraw_tests;
#[path = "../../src/ui/window_input.rs"]
mod window_input;
#[path = "ui_pointer_retirement.rs"]
mod pointer_retirement;
#[path = "ui_event_correctness.rs"]
mod ui_events;
#[path = "window_restore_review.rs"]
mod restore_review;
fn run(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(move || {
            use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
            struct Software;
            impl slint::platform::Platform for Software {
                fn create_window_adapter(
                    &self,
                ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
                {
                    Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
                }
            }
            slint::platform::set_platform(Box::new(Software)).unwrap();
            test();
        })
        .unwrap()
        .join()
        .unwrap();
}
#[test]
fn close_requested_hides_without_exit_or_transport_and_closing_never_hides() {
    run(|| {
        let view = MainWindow::new().unwrap();
        view.set_ready(true);
        view.set_transport_stoppable(true);
        view.show().unwrap();
        let hides = Rc::new(Cell::new(0));
        let exits = Rc::new(Cell::new(0));
        let transport = Rc::new(Cell::new(0));
        let h = hides.clone();
        let e = exits.clone();
        let t = transport.clone();
        view.on_pause(move || t.set(t.get() + 1));
        window_close::register(
            &view,
            |_| false,
            move |v| {
                h.set(h.get() + 1);
                v.hide().unwrap();
            },
            move |_| e.set(e.get() + 1),
        );
        for _ in 0..3 {
            view.window()
                .dispatch_event(slint::platform::WindowEvent::CloseRequested);
            assert!(!view.window().is_visible());
            assert!(!view.get_closing());
            assert!(view.get_ready());
            assert!(view.get_transport_stoppable());
            view.show().unwrap();
        }
        assert_eq!((hides.get(), exits.get(), transport.get()), (3, 0, 0));
        view.set_close_to_tray(false);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        view.set_close_to_tray(true);
        view.set_closing(true);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        assert_eq!((hides.get(), exits.get(), transport.get()), (3, 2, 0));
        view.hide().unwrap();
    });
}
#[test]
fn application_close_setting_keyboard_changes_and_survives_category_switch() {
    run(|| {
        let view = MainWindow::new().unwrap();
        view.set_ready(true);
        view.set_section(2);
        view.set_settings_category(4);
        view.window().set_size(slint::PhysicalSize::new(1144,700));
        view.show().unwrap();
        assert!(view.get_close_to_tray());
        let _ = view.window().take_snapshot().unwrap();
        view.invoke_focus_settings_field(0);
        slint::platform::update_timers_and_animations();
        assert_eq!(view.get_settings_focused_field(), 0);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Space.into(),
            });
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Space.into(),
            });
        assert!(!view.get_close_to_tray());
        view.invoke_choose_settings_category(1);
        view.invoke_choose_settings_category(4);
        assert!(!view.get_close_to_tray());
        view.hide().unwrap();
    });
}

#[test]
fn native_sizing_coalesces_equal_samples_and_services_timers_and_dpi_changes() {
    run(|| {
        let view = MainWindow::new().unwrap();
        view.show().unwrap();
        let retirements = Rc::new(Cell::new(0));
        let requests = Rc::new(Cell::new(0));
        let retired = retirements.clone();
        let requested = requests.clone();
        view.on_table_press_retired(move || {
            retired.set(retired.get() + 1);
            retired.get().to_string().into()
        });
        view.on_motion_requested(move || requested.set(requested.get() + 1));
        let mut resize = window_resize::callback(&view);
        resize(1000, 700, true);
        let first = (retirements.get(), requests.get());
        assert!(first.0 > 0 && first.1 > 0);
        let fired = Rc::new(Cell::new(false));
        let ticked = fired.clone();
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::ZERO,
            move || ticked.set(true),
        );
        for _ in 0..80 {
            resize(1000, 700, false);
        }
        assert!(
            fired.get(),
            "equal sizing samples must continue timer dispatch"
        );
        assert_eq!((retirements.get(), requests.get()), first);
        resize(1001, 700, false);
        let changed = (retirements.get(), requests.get());
        assert!(changed.0 > first.0 && changed.1 > first.1);
        resize(1001, 700, false);
        assert_eq!((retirements.get(), requests.get()), changed);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
        let before_dpi_sample = (retirements.get(), requests.get());
        resize(1001, 700, false);
        assert!(retirements.get() > before_dpi_sample.0 && requests.get() > before_dpi_sample.1);
        let dpi = (retirements.get(), requests.get());
        resize(1001, 700, false);
        assert_eq!((retirements.get(), requests.get()), dpi);
        resize(1001, 700, true);
        assert!(
            retirements.get() > dpi.0 && requests.get() > dpi.1,
            "a new native sizing session retires pointer authority at equal geometry"
        );
        view.hide().unwrap();
        drop(view);
        resize(1100, 800, false); // A delayed native callback retains no component.
    });
}
