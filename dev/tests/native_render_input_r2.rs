// GPL-3.0-only. Retained software pixels and actual WindowEvent input, no desktop/audio.
use super::*;
use slint::platform::{
    Platform, PointerEventButton, WindowAdapter, WindowEvent,
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
};
use slint::{Rgb8Pixel, SharedPixelBuffer};

slint::slint! {
    export component TextCachePressure inherits Window {
        width:1000px; height:700px; background:#282828;
        in property <[string]> pressure;
        in-out property <string> elapsed:"0:48";
        in-out property <string> status:"Playing";
        in-out property <length> progress;
        // Match fixed geometry elapsed/status: a content edit need not relayout.
        Text { x:12px; y:650px; width:100px; height:28px; text:root.elapsed; color:white; }
        Text { x:12px; y:678px; width:100px; height:22px; text:root.status; color:white; }
        Rectangle { x:120px; y:650px; width:root.progress; height:20px; background:#55cfff; }
        for text[index] in root.pressure: Text {
            x:(index - floor(index / 12) * 12) * 80px; y:floor(index / 12) * 6px;
            width:78px; height:20px; text:text; color:#cccccc;
        }
    }
}

struct RetainedPlatform(Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>);
impl Platform for RetainedPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        self.0.borrow_mut().push(window.clone());
        Ok(window)
    }
    fn duration_since_start(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

fn retained_platform() -> Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>> {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(RetainedPlatform(windows.clone()))).unwrap();
    windows
}

fn paint_pending(
    window: &MinimalSoftwareWindow,
    buffer: &mut SharedPixelBuffer<Rgb8Pixel>,
) -> usize {
    let mut frames = 0;
    for _ in 0..4 {
        slint::platform::update_timers_and_animations();
        let stride = buffer.width() as usize;
        if window.draw_if_needed(|renderer| {
            renderer.render(buffer.make_mut_slice(), stride);
        }) {
            frames += 1;
        }
    }
    frames
}

fn save_retained(name: &str, buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    if let Some(folder) = std::env::var_os("KOUPHONIC_ROOT_RENDER_ROOT") {
        let folder = std::path::PathBuf::from(folder);
        assert!(
            folder.is_absolute()
                && folder.starts_with(std::env::current_dir().unwrap().join("dev/artifacts"))
        );
        let path = folder.join(format!("{name}.png"));
        assert!(!path.exists(), "Fresh render required");
        image::save_buffer(
            path,
            buffer.as_bytes(),
            buffer.width(),
            buffer.height(),
            image::ColorType::Rgb8,
        )
        .unwrap();
    }
}

fn footer_state(view: &MainWindow, seconds: i32, state: &str) {
    view.set_ready(true);
    view.set_motion_speed_index(3);
    view.set_shown_scene(view.get_target_scene());
    view.set_duration(180.);
    view.set_duration_label("3:00".into());
    view.set_elapsed_label(format!("{}:{:02}", seconds / 60, seconds % 60).into());
    view.set_position(seconds as f32);
    view.set_playing_label("Generated Alpha".into());
    view.set_status(state.into());
    view.set_transport_stoppable(state == "Playing");
}

fn footer_lyrics(view: &MainWindow, seconds: i32) {
    view.set_artwork_focus(true);
    view.set_shown_scene(view.get_target_scene());
    view.set_lyric_synchronized(true);
    view.set_lyric_message("".into());
    view.set_lyric_layout_token("generated-document".into());
    view.set_lyric_total_rows(45);
    view.set_lyric_content_height(1800.);
    let cue = (seconds / 4).min(44);
    view.set_lyric_scroll_y((cue * 40 - 180).max(0) as f32);
    view.set_lyric_rows(ModelRc::new(slint::VecModel::from(
        (cue.saturating_sub(4)..(cue + 8).min(45))
            .map(|index| LyricPanelRow {
                index,
                text: format!("Generated Cue {}", index + 1).into(),
                token: format!("cue-{index}").into(),
                top: (index * 40) as f32,
                height: 40.,
                active: index == cue,
                seekable: true,
                // An empty geometry key keeps this retained-pixel fixture on
                // the original line's font/width rendering path.
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
}

#[test]
fn native_r2_footer_retained_pixels_follow_publication_without_resize_or_full_redraw() {
    let windows = retained_platform();
    let view = MainWindow::new().unwrap();
    configure_window_palette(&view);
    view.window().set_size(slint::PhysicalSize::new(1000, 700));
    footer_state(&view, 48, "Playing");
    footer_lyrics(&view, 48);
    view.show().unwrap();
    let window = windows.borrow()[0].clone();
    let mut actual = SharedPixelBuffer::<Rgb8Pixel>::new(1000, 700);
    paint_pending(&window, &mut actual);
    let oracle_view = MainWindow::new().unwrap();
    configure_window_palette(&oracle_view);
    oracle_view
        .window()
        .set_size(slint::PhysicalSize::new(1000, 700));
    footer_state(&oracle_view, 48, "Playing");
    footer_lyrics(&oracle_view, 48);
    oracle_view.show().unwrap();
    // Repainting unrelated slider/cue areas must not be necessary for text invalidation.
    // Compare retained pixels with a full-render oracle; snapshots alone hide this defect.
    for (index, (seconds, state)) in [
        (49, "Playing"),
        (98, "Playing"),
        (98, "Paused"),
        (125, "Playing"),
        (180, "Ended"),
    ]
    .into_iter()
    .enumerate()
    {
        for tick in 0..8 {
            view.set_position(view.get_position() + 0.1);
            view.set_lyric_scroll_y(view.get_lyric_scroll_y() + tick as f32);
            paint_pending(&window, &mut actual);
        }
        footer_state(&view, seconds, state);
        footer_lyrics(&view, seconds);
        paint_pending(&window, &mut actual);
        save_retained(&format!("footer-{index}-retained"), &actual);
        footer_state(&oracle_view, seconds, state);
        footer_lyrics(&oracle_view, seconds);
        slint::platform::update_timers_and_animations();
        let expected = oracle_view.window().take_snapshot().unwrap();
        let mut oracle = SharedPixelBuffer::<Rgb8Pixel>::new(expected.width(), expected.height());
        for (dst, src) in oracle.make_mut_slice().iter_mut().zip(expected.as_slice()) {
            *dst = Rgb8Pixel::new(src.r, src.g, src.b);
        }
        save_retained(&format!("footer-{index}-full"), &oracle);
        let differences = text_pixel_differences(&actual, &oracle);
        assert_eq!(
            differences, 0,
            "Footer retained pixels stale at {seconds}s/{state}"
        );
    }
    oracle_view.hide().unwrap();
    view.hide().unwrap();
}

fn text_pixel_differences(
    actual: &SharedPixelBuffer<Rgb8Pixel>,
    oracle: &SharedPixelBuffer<Rgb8Pixel>,
) -> usize {
    // Only text lanes: stock widgets can depend on the active window.
    [(10, 590, 55, 25), (10, 625, 310, 30), (10, 670, 310, 25)]
        .into_iter()
        .map(|(x, y, w, h)| {
            (y..y + h)
                .map(|row| {
                    let start = row * actual.width() as usize + x;
                    actual.as_slice()[start..start + w]
                        .iter()
                        .zip(&oracle.as_slice()[start..start + w])
                        .filter(|(a, b)| a != b)
                        .count()
                })
                .sum::<usize>()
        })
        .sum()
}

#[test]
fn native_r2_text_cache_eviction_preserves_retained_text_invalidation() {
    let windows = retained_platform();
    let view = TextCachePressure::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(1000, 700));
    view.show().unwrap();
    let window = windows.borrow()[0].clone();
    let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(1000, 700);
    paint_pending(&window, &mut pixels);
    assert!(
        pixels.as_slice()[650 * 1000..678 * 1000]
            .iter()
            .any(|p| p.r > 100)
    );
    for (cycle, (elapsed, status)) in [("1:38", "Paused"), ("3:00", "Ended")]
        .into_iter()
        .enumerate()
    {
        for pass in 0..4 {
            view.set_pressure(ModelRc::new(slint::VecModel::from(
                (0..1100)
                    .map(|index| format!("{cycle}/{pass}:{index}").into())
                    .collect::<Vec<slint::SharedString>>(),
            )));
            paint_pending(&window, &mut pixels);
        }
        view.set_elapsed(elapsed.into());
        view.set_status(status.into());
        // First cycle matches continued slider work; second tests text-only wakeup.
        if cycle == 0 {
            view.set_progress(500.);
        }
        assert!(
            paint_pending(&window, &mut pixels) > 0,
            "Published text must schedule a frame"
        );
        save_retained(&format!("eviction-{cycle}-retained"), &pixels);
        let expected = view.window().take_snapshot().unwrap();
        let mut oracle = SharedPixelBuffer::<Rgb8Pixel>::new(expected.width(), expected.height());
        for (dst, src) in oracle.make_mut_slice().iter_mut().zip(expected.as_slice()) {
            *dst = Rgb8Pixel::new(src.r, src.g, src.b);
        }
        save_retained(&format!("eviction-{cycle}-full"), &oracle);
        let start = 650 * 1000;
        let differences = pixels.as_slice()[start..]
            .iter()
            .zip(&expected.as_slice()[start..])
            .filter(|(a, b)| (a.r, a.g, a.b) != (b.r, b.g, b.b))
            .count();
        eprintln!("Eviction cycle {cycle} text pixel difference: {differences}");
        assert_eq!(
            differences, 0,
            "Evicting shaped text detached the retained render dependency"
        );
    }
    paint_pending(&window, &mut pixels);
    assert_eq!(
        paint_pending(&window, &mut pixels),
        0,
        "No redraw polling at idle"
    );
    view.hide().unwrap();
}

fn rail_pointer(view: &MainWindow, x: f32, y: f32, down: bool) {
    let position = slint::LogicalPosition::new(x, y);
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(if down {
        WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        }
    } else {
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        }
    });
}

#[test]
fn native_r2_inner_rail_real_pointer_custom_canonical_and_stale_press_fences() {
    let windows = retained_platform();
    let view = MainWindow::new().unwrap();
    configure_window_palette(&view);
    view.window().set_size(slint::PhysicalSize::new(1000, 700));
    view.set_motion_speed_index(3);
    view.set_shown_scene(view.get_target_scene());
    view.set_ready(true);
    view.set_fields_available(true);
    view.set_section(5);
    view.set_group_scope("scope-1".into());
    view.set_group_display("display-1".into());
    let fields = Rc::new(slint::VecModel::from(vec![
        GroupFieldRow {
            token: "1".into(),
            label: "Title".into(),
            ..Default::default()
        },
        GroupFieldRow {
            token: "2".into(),
            label: "Artist".into(),
            ..Default::default()
        },
        GroupFieldRow {
            token: "100".into(),
            label: "Mood Validation".into(),
            ..Default::default()
        },
    ]));
    view.set_group_fields(ModelRc::from(fields.clone()));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let sink = calls.clone();
    view.on_group_field(move |id, scope, display| {
        sink.borrow_mut()
            .push((id.to_string(), scope.to_string(), display.to_string()))
    });
    view.show().unwrap();
    let window = windows.borrow()[0].clone();
    let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(1000, 700);
    paint_pending(&window, &mut pixels);
    save_retained("rail-before", &pixels);
    let x = view.get_shown_scene().rail / 2.;
    let height = view.get_sidebar_row_height();
    let artist = view.get_sidebar_field_y() + height / 2.;
    let custom = artist + height + 2.;
    rail_pointer(&view, x, custom, true);
    rail_pointer(&view, x, custom, false);
    assert_eq!(
        &*calls.borrow(),
        &[(
            "100".to_string(),
            "scope-1".to_string(),
            "display-1".to_string()
        )]
    );
    rail_pointer(&view, x, artist, true);
    rail_pointer(&view, x, artist, false);
    assert_eq!(calls.borrow().last().unwrap().0, "2");
    let count = calls.borrow().len();
    // Each original authority axis and availability must retire a held gesture.
    rail_pointer(&view, x, custom, true);
    view.set_group_display("display-2".into());
    paint_pending(&window, &mut pixels);
    rail_pointer(&view, x, custom, false);
    assert_eq!(calls.borrow().len(), count);
    rail_pointer(&view, x, custom, true);
    view.set_group_scope("scope-2".into());
    paint_pending(&window, &mut pixels);
    rail_pointer(&view, x, custom, false);
    assert_eq!(calls.borrow().len(), count);
    rail_pointer(&view, x, custom, true);
    let mut replacement = fields.row_data(2).unwrap();
    replacement.token = "101".into();
    fields.set_row_data(2, replacement);
    paint_pending(&window, &mut pixels);
    rail_pointer(&view, x, custom, false);
    assert_eq!(calls.borrow().len(), count);
    rail_pointer(&view, x, custom, true);
    view.set_fields_available(false);
    paint_pending(&window, &mut pixels);
    rail_pointer(&view, x, custom, false);
    view.set_fields_available(true);
    paint_pending(&window, &mut pixels);
    assert_eq!(calls.borrow().len(), count);
    rail_pointer(&view, x, custom, true);
    rail_pointer(&view, x + 300., custom, false);
    assert_eq!(calls.borrow().len(), count);
    rail_pointer(&view, x, custom, true);
    rail_pointer(&view, x, custom, false);
    assert_eq!(calls.borrow().len(), count + 1);
    assert_eq!(
        calls.borrow().last().unwrap(),
        &(
            "101".to_string(),
            "scope-2".to_string(),
            "display-2".to_string()
        )
    );
    view.window().dispatch_event(WindowEvent::KeyPressed {
        text: slint::platform::Key::Return.into(),
    });
    view.window().dispatch_event(WindowEvent::KeyReleased {
        text: slint::platform::Key::Return.into(),
    });
    assert_eq!(calls.borrow().len(), count + 2);
    assert_eq!(calls.borrow().last().unwrap().0, "101");
    view.hide().unwrap();
}
