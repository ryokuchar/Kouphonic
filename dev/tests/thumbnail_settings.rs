//! Synthetic source, real artwork worker, and software Settings controls only.
#[path = "thumbnail_readiness.rs"]
mod readiness;
use slint::ComponentHandle;
use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
macro_rules! library_fixture_tests {
    ($($item:item)*) => {};
}
#[allow(dead_code)]
#[path = "../../src/ui/table_artwork.rs"]
mod artwork_worker;
#[allow(dead_code)]
#[path = "../../src/ui/preferences_ui.rs"]
mod preferences;
slint::slint! {
    export { MainWindow,Palette } from "../../src/main_window.slint";
    import { ThumbnailSettings } from "../../src/thumbnail_settings.slint";
    export component Probe inherits Window {
        preferred-width:624px;preferred-height:900px;min-width:0px;min-height:0px;
        default-font-family:"Segoe UI";in-out property <length> font:14px;default-font-size:root.font;
        in-out property <bool> allowed:true;in-out property <bool> cache:true;in-out property <int> edge:256;
        in-out property <bool> busy;
        out property <int> focused:panel.focused-index;
        out property <length> bottom:panel.y+panel.height;
        out property <bool> contained:panel.label-contained;
        callback cleared;
        panel:=ThumbnailSettings {
            width:root.width;available:root.allowed;cache-enabled:root.cache;maximum-edge:root.edge;busy:root.busy;
            cache-size:"123.45 MiB (129446707 bytes)";message:"Synthetic cache status message 音楽";
            caching(value)=>{root.cache=value;}resolution(value)=>{root.edge=value;}clear=>{root.cleared();}
        }
    }
}
fn platform() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct P;
    impl slint::platform::Platform for P {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> Duration {
            Duration::ZERO
        }
    }
    slint::platform::set_platform(Box::new(P)).unwrap();
}
fn render(view: &impl ComponentHandle) {
    view.show().unwrap();
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        view.window().take_snapshot().unwrap();
    }
}
fn key(view: &impl ComponentHandle, key: slint::platform::Key) {
    let text: slint::SharedString = key.into();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
}
#[test]
fn thumbnail_controls_keyboard_focus_scaling_and_disabled_actions() {
    platform();
    let probe = Probe::new().unwrap();
    let clears = Rc::new(Cell::new(0));
    let count = clears.clone();
    probe.on_cleared(move || count.set(count.get() + 1));
    for width in [320., 624.] {
        for font in [14., 40.] {
            probe
                .window()
                .set_size(slint::LogicalSize::new(width, 1600.));
            probe.set_font(font);
            render(&probe);
            assert!(probe.get_bottom() <= 1600.);
            assert!(probe.get_contained());
            use slint::private_unstable_api::re_exports::{ItemRc, WindowInner, AccessibleStringProperty as Property};
            let mut pending = vec![ItemRc::new_root(WindowInner::from_pub(probe.window()).component())];
            let mut left = None;
            while let Some(item) = pending.pop() {
                if item.is_accessible() && item.is_visible()
                    && item.accessible_string_property(Property::Label).as_deref() == Some("Delete cached thumbnails")
                {
                    left = Some(item.map_to_window(item.geometry().origin).x);
                }
                let mut child = item.first_child();
                while let Some(item) = child {
                    child = item.next_sibling();
                    pending.push(item);
                }
            }
            assert!(left.is_some_and(|x| x.abs() < 0.1), "left-aligned erase button: {left:?}");
        }
    }
    probe.set_font(14.);
    probe.window().set_size(slint::LogicalSize::new(624., 900.));
    render(&probe);
    let mut focused = std::collections::BTreeSet::new();
    for _ in 0..16 {
        key(&probe, slint::platform::Key::Tab);
        render(&probe);
        focused.insert(probe.get_focused());
        if probe.get_focused() == 0 {
            let old = probe.get_cache();
            key(&probe, slint::platform::Key::Space);
            assert_ne!(old, probe.get_cache());
        }
        if probe.get_focused() == 2 {
            key(&probe, slint::platform::Key::Return);
        }
    }
    assert!(
        focused.contains(&0) && focused.contains(&1) && focused.contains(&2),
        "{focused:?}"
    );
    assert!(clears.get() > 0);
    probe.set_allowed(false);
    let before = clears.get();
    for _ in 0..6 {
        key(&probe, slint::platform::Key::Tab);
        key(&probe, slint::platform::Key::Return);
    }
    assert_eq!(clears.get(), before);
    probe.set_allowed(true);
    probe.set_busy(true);
    render(&probe);
    let before = clears.get();
    for _ in 0..6 {
        key(&probe, slint::platform::Key::Tab);
        key(&probe, slint::platform::Key::Return);
    }
    assert_eq!(clears.get(), before);
}
#[test]
fn cache_preferences_round_trip_through_real_presentation_projection() {
    // Match the documented production/Settings construction reserve. Default
    // test threads are smaller and cannot construct the composed debug window.
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            platform();
            let view = MainWindow::new().unwrap();
            let mut settings = kouphonic::settings::PresentationSettings::default();
            settings.thumbnails.enabled = false;
            settings.thumbnails.maximum_edge = 64;
            settings.artwork.maximum_edge = 768;
            preferences::project_presentation(&view, settings);
            assert_eq!(preferences::read_presentation(&view), settings);
            view.set_thumbnail_cache_enabled(true);
            view.set_thumbnail_cache_edge(32);
            view.set_artwork_card_edge(128);
            let sampled = preferences::read_presentation(&view);
            assert!(sampled.thumbnails.enabled);
            assert_eq!(sampled.thumbnails.maximum_edge, 32);
            assert_eq!(sampled.artwork.maximum_edge, 128);
            sampled.validate().unwrap();
            view.set_ready(true);
            view.set_section(2);
            view.set_song_font_size(40.);
            view.window().set_size(slint::LogicalSize::new(624., 700.));
            render(&view);
            for index in 20..24 {
                view.invoke_focus_settings_field(index);
                render(&view);
                assert_eq!(view.get_settings_focused_owner(), 0);
                assert_eq!(view.get_settings_focused_field(), index);
            }
            assert!(
                view.get_settings_scroll_y() < 0.,
                "offscreen thumbnail controls reveal within Settings"
            );
            view.invoke_focus_settings_field(20);
            assert!(view.invoke_settings_tab(false));
            assert_eq!(view.get_settings_focused_field(), 21);
            assert!(view.invoke_settings_tab(false));
            assert_eq!(view.get_settings_focused_field(), 22);
            assert!(view.invoke_settings_tab(false));
            assert_eq!(view.get_settings_focused_field(), 23);
            assert!(view.invoke_settings_tab(true));
            assert_eq!(view.get_settings_focused_field(), 22);
            view.invoke_focus_settings_last();
            assert_eq!(view.get_settings_focused_field(), 23);
            key(&view, slint::platform::Key::UpArrow);
            assert_eq!(view.get_artwork_card_edge(), 129, "real keyboard edit reaches owner");
            key(&view, slint::platform::Key::DownArrow);
            key(&view, slint::platform::Key::DownArrow);
            assert_eq!(view.get_artwork_card_edge(), 128, "minimum is enforced");
        })
        .unwrap()
        .join()
        .unwrap();
}
#[test]
fn card_sampling_reserves_shared_table_and_retirement_headroom() {
    use kouphonic::metadata::artwork::{MAX_CARD_EDGE, RETAINED_BYTES, disk_cache::METADATA_BYTES};
    for metadata in [0, METADATA_BYTES + 512] {
        for maximum in [128, 512, 1024] {
            let edge = artwork_worker::card_sampling_edge(maximum, metadata);
            assert_eq!(edge, maximum, "configured card edge is attainable without pressure");
            assert!(edge <= MAX_CARD_EDGE && edge >= 128);
            let card = artwork_worker::card_retained_bytes(edge, edge).unwrap();
            assert!(card + metadata + 65536 < RETAINED_BYTES);
            assert!(artwork_worker::sampling_edge_retiring(1, artwork_worker::MAX_VISIBLE,
                0, card + metadata + 65536).is_some());
        }
    }
}
struct Authority(kouphonic::import_source::IdentifiedSource);
impl artwork_worker::SourceAuthority for Authority {
    fn resolve(
        &mut self,
        _: kouphonic::metadata::artwork::DemandStamp,
        cancel: &kouphonic::worker::artwork_authority::Cancellation,
    ) -> artwork_worker::AuthorityResult {
        if cancel.flag().load(std::sync::atomic::Ordering::Acquire) {
            artwork_worker::AuthorityResult::Cancelled
        } else {
            artwork_worker::AuthorityResult::Current(self.0.clone())
        }
    }
}
fn wait<T>(mut poll: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = poll() {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
}
#[test]
fn deletion_retires_held_completion_and_acknowledges_original_worker_before_seal() {
    use artwork_worker::*;
    use image::ImageEncoder;
    use kouphonic::metadata::artwork::{self, disk_cache};
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("dev/tmp")
        .join(format!("thumbnail-worker-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let exe = root.join("Kouphonic.exe");
    std::fs::write(&exe, b"synthetic").unwrap();
    let paths = kouphonic::storage::AppPaths::from_executable(&exe).unwrap();
    paths.ensure_directories().unwrap();
    std::fs::write(paths.database_path(), b"synthetic DB identity only").unwrap();
    let guard = Arc::new(kouphonic::ownership::InstallationGuard::acquire(&paths).unwrap());
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &[40, 80, 120, 255].repeat(64 * 32),
            64,
            32,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    let mut picture = 3u32.to_be_bytes().to_vec();
    picture.extend(9u32.to_be_bytes());
    picture.extend(b"image/png");
    picture.extend(0u32.to_be_bytes());
    for n in [64, 32, 32, 0, png.len() as u32] {
        picture.extend(n.to_be_bytes());
    }
    picture.extend(png);
    let mut flac = b"fLaC".to_vec();
    flac.extend([0, 0, 0, 34]);
    flac.extend([0; 34]);
    flac.push(134);
    flac.extend(&(picture.len() as u32).to_be_bytes()[1..]);
    flac.extend(picture);
    let source = root.join("synthetic.flac");
    std::fs::write(&source, flac).unwrap();
    let source = kouphonic::import_source::identify(&source).unwrap();
    let mut prepared = artwork::Core::presentations();
    prepared.attach_disk_cache(
        paths.clone(),
        disk_cache::Preferences::default(),
        0,
        guard.clone(),
    );
    assert_eq!(prepared.usage().retained, disk_cache::METADATA_BYTES + 512);
    let worker = ArtworkWorker::start_prepared(Authority(source.clone()), prepared).unwrap();
    let view = ViewStamp {
        library_revision: 1,
        content_revision: 0,
        table_scope: 1,
        demand_epoch: 1,
    };
    worker
        .demand(Demand {
            view,
            tracks: vec![kouphonic::query::TrackId::new(1).unwrap()],
            edge: 64,
        })
        .unwrap();
    let held = wait(|| worker.poll(view));
    assert_eq!(worker.cache_status().writes, 1);
    worker.clear_cache(7);
    wait(|| (worker.cache_status().clear_completed == 7).then_some(()));
    assert_eq!(worker.cache_status().entries, 0);
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(&source.path)
            .is_err(),
        "old source pin remains owned through held result"
    );
    drop(held);
    let mut shutdown = worker.shutdown();
    assert_eq!(shutdown.usage.jobs, 0);
    assert_eq!(shutdown.usage.retained, disk_cache::METADATA_BYTES + 512);
    let cache = shutdown.disk_cache.take().unwrap();
    cache.seal(0).unwrap();
    drop(guard);
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(&source.path)
            .is_ok()
    );
    let cache = disk_cache::Cache::open(paths, disk_cache::Preferences::default(), 0);
    assert_eq!(cache.status().entries, 0);
    drop(cache);
    let root = std::fs::canonicalize(root).unwrap();
    let base =
        std::fs::canonicalize(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev/tmp"))
            .unwrap();
    assert!(root.starts_with(&base) && root != base);
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(artwork::ARTWORK_FORMAT_POLICY, 6);
}
