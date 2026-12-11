//! Repair native surface loss without changing item state or input delivery.
use slint::private_unstable_api::re_exports::{LogicalRect, WindowInner};
use slint::winit_030::winit::event::WindowEvent;

pub(super) fn native_event(window: &slint::Window, event: &WindowEvent) {
    let size = match event {
        WindowEvent::Resized(size) => slint::PhysicalSize::new(size.width, size.height),
        WindowEvent::Occluded(false) => window.size(),
        _ => return,
    };
    if size.width == 0 || size.height == 0 {
        return;
    }
    // Windows can discard the HWND's pixels while softbuffer retains its age-1
    // backing buffer. A same-size restore leaves Slint's items clean; requesting
    // redraw alone then presents only changed (e.g. hovered) controls. Invalidate
    // the restored client explicitly, including resize/exposure sequences where
    // a minimized redraw has already consumed the backend's occlusion repair.
    // Use the event's destination size: Winit has not published it to Slint yet.
    let scale = window.scale_factor();
    let rect = LogicalRect::from_size([
        size.width as f32 / scale,
        size.height as f32 / scale,
    ].into());
    let adapter = WindowInner::from_pub(window).window_adapter();
    adapter.renderer().mark_dirty_region(rect.into());
    window.request_redraw();
}
