// GPL-3.0-only. Finite timer ownership, including removal during its own tick.
use super::*;

fn platform() -> Rc<Cell<Duration>> {
    struct Clock(Rc<Cell<Duration>>);
    impl slint::platform::Platform for Clock {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(
                slint::platform::software_renderer::MinimalSoftwareWindow::new(
                    slint::platform::software_renderer::RepaintBufferType::ReusedBuffer,
                ),
            )
        }
        fn duration_since_start(&self) -> Duration {
            self.0.get()
        }
    }
    let time = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Clock(time.clone()))).unwrap();
    time
}

#[test]
fn popup_motion_idle_releases_its_registered_callback_and_rearms_once() {
    let time = platform();
    let owner = Rc::new(MotionOwner {
        timer: RefCell::new(slint::Timer::default()),
        retired: Cell::new(false),
    });
    let calls = Rc::new(Cell::new(0));
    for turn in 1..=2 {
        let lease = Rc::new(());
        let retired_capture = Rc::downgrade(&lease);
        let weak = Rc::downgrade(&owner);
        let tick_calls = calls.clone();
        owner.timer.borrow().start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                let _original_capture = &lease;
                tick_calls.set(tick_calls.get() + 1);
                weak.upgrade().unwrap().release_timer();
            },
        );
        assert!(retired_capture.upgrade().is_some());
        time.set(time.get() + Duration::from_millis(20));
        slint::platform::update_timers_and_animations();
        assert!(
            retired_capture.upgrade().is_none(),
            "idle callback capture {turn}"
        );
        assert_eq!(owner.timer.borrow().interval(), Duration::ZERO);
        assert!(!owner.timer.borrow().running());
        assert_eq!(calls.get(), turn);
        time.set(time.get() + Duration::from_secs(1));
        slint::platform::update_timers_and_animations();
        assert_eq!(calls.get(), turn, "no idle tick");
    }
}

#[test]
fn popup_motion_retirement_releases_original_owner_with_window_still_alive() {
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            platform();
            let view = MainWindow::new().unwrap();
            let motion = PopupMotion::attach(&view);
            let original = Rc::downgrade(&motion.owner);
            assert_eq!(
                Rc::strong_count(&motion.owner),
                1,
                "registered handlers are weak"
            );
            drop(motion);
            assert!(original.upgrade().is_none());
            view.global::<PopupPolicy>().set_speed(19);
            view.global::<PopupPolicy>().invoke_requested();
            view.global::<PopupPolicy>().invoke_activity_changed();
            view.invoke_eq_motion_requested();
            assert_eq!(view.global::<PopupPolicy>().get_speed(), 19);
            assert!(!view.get_eq_motion_active());
        })
        .unwrap()
        .join()
        .unwrap();
}
