//! Software pixels/damage, not a native desktop or buffer-age observation.
use super::window_redraw;
use slint::{ComponentHandle, Rgb8Pixel};
use slint::platform::{Platform, WindowAdapter};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::winit_030::winit::{dpi::PhysicalSize, event::WindowEvent};
use std::{cell::RefCell, rc::Rc};

slint::slint! {
    export component SurfaceFixture inherits Window {
        background: #263749;
        Rectangle { x: 13px; y: 17px; width: 91px; height: 53px; background: #d24837; }
        Rectangle { x: parent.width - 43px; y: parent.height - 39px;
                    width: 37px; height: 31px; background: #31ae72; }
    }
}

fn run(test: impl FnOnce(SurfaceFixture, Rc<MinimalSoftwareWindow>) + Send + 'static) {
    std::thread::spawn(move || {
        struct Software(Rc<RefCell<Option<Rc<MinimalSoftwareWindow>>>>);
        impl Platform for Software {
            fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
                let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
                *self.0.borrow_mut() = Some(window.clone());
                Ok(window)
            }
        }
        let slot = Rc::new(RefCell::new(None));
        slint::platform::set_platform(Box::new(Software(slot.clone()))).unwrap();
        let view = SurfaceFixture::new().unwrap();
        view.show().unwrap();
        let window = slot.borrow_mut().take().unwrap();
        test(view, window);
    }).join().unwrap();
}

#[test]
fn same_size_restore_repairs_lost_pixels_after_minimized_redraw_at_each_scale() {
    run(|view, window| {
        for scale in [1., 1.25, 1.5, 2.] {
            view.window().dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
            view.window().set_size(slint::PhysicalSize::new(400, 300));
            let mut pixels = vec![Rgb8Pixel::default(); 400 * 300];
            view.window().request_redraw();
            assert!(window.draw_if_needed(|renderer| { renderer.render(&mut pixels, 400); }));
            let expected = pixels.clone();
            assert!(expected.iter().any(|p| p.r != 0));
            for _ in 0..3 {
                window_redraw::native_event(view.window(), &WindowEvent::Resized(PhysicalSize::new(0, 0)));
                // The native backend clears its cache on minimize. A redraw
                // while still minimized can consume that one-time invalidation.
                view.window().request_redraw();
                window.draw_if_needed(|renderer| {
                    renderer.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
                    renderer.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
                    renderer.render(&mut pixels, 400);
                });
                pixels.fill(Rgb8Pixel::default()); // lost native client contents
                view.window().request_redraw();
                window.draw_if_needed(|renderer| {
                    let damage = renderer.render(&mut pixels, 400);
                    assert_eq!(damage.bounding_box_size(), slint::PhysicalSize::default());
                });
                assert_ne!(pixels, expected, "request_redraw alone cannot repair lost pixels");
                window_redraw::native_event(view.window(), &WindowEvent::Resized(PhysicalSize::new(400, 300)));
                assert!(window.draw_if_needed(|renderer| {
                    let damage = renderer.render(&mut pixels, 400);
                    assert_eq!(damage.bounding_box_origin(), slint::PhysicalPosition::default());
                    assert_eq!(damage.bounding_box_size(), slint::PhysicalSize::new(400, 300));
                }));
                assert_eq!(pixels, expected, "full repaint restores every client pixel");
                assert!(!window.draw_if_needed(|_| panic!("repair must not create an idle repaint loop")));
            }
        }
        view.hide().unwrap();
    });
}

#[test]
fn exposure_repairs_surface_but_zero_sizes_and_unrelated_events_do_not_schedule_paint() {
    run(|view, window| {
        view.window().set_size(slint::PhysicalSize::new(400, 300));
        let mut pixels = vec![Rgb8Pixel::default(); 400 * 300];
        window.draw_if_needed(|renderer| { renderer.render(&mut pixels, 400); });
        let expected = pixels.clone();
        for event in [WindowEvent::Focused(true), WindowEvent::Occluded(true),
            WindowEvent::Resized(PhysicalSize::new(0, 300)),
            WindowEvent::Resized(PhysicalSize::new(400, 0))] {
            window_redraw::native_event(view.window(), &event);
            assert!(!window.draw_if_needed(|_| panic!("no eligible exposure")));
        }
        pixels.fill(Rgb8Pixel::default());
        window_redraw::native_event(view.window(), &WindowEvent::Occluded(false));
        assert!(window.draw_if_needed(|renderer| { renderer.render(&mut pixels, 400); }));
        assert_eq!(pixels, expected);
        assert!(!window.draw_if_needed(|_| panic!("exposure must remain finite")));
        view.hide().unwrap();
    });
}
