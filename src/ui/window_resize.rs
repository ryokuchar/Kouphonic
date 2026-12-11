//! Native modal sizing keeps timers alive without republishing equal geometry.
use super::MainWindow;
use slint::ComponentHandle;

pub(super) fn callback(view: &MainWindow) -> impl FnMut(u32, u32, bool) + 'static {
    let weak = view.as_weak();
    let mut previous = None;
    move |width, height, first| {
        let Some(view) = weak.upgrade() else { return };
        let scale = view.window().scale_factor();
        let sample = (width, height, scale.to_bits());
        if first || previous != Some(sample) {
            // Entry retires authority even after an equal-size prior drag.
            // DPI is part of identity even when physical client bounds match.
            previous = Some(sample);
            view.invoke_retire_table_presses();
            view.window()
                .dispatch_event(slint::platform::WindowEvent::Resized {
                    size: slint::LogicalSize::new(width as f32 / scale, height as f32 / scale),
                });
            view.invoke_update_rail(width as f32 / scale);
            view.invoke_motion_requested();
            view.window().request_redraw();
        }
        // Winit's outer timer dispatch is suspended during the native modal
        // loop. Finite motion and original owner completions must still run.
        slint::platform::update_timers_and_animations();
    }
}
