// GPL-3.0-only. Synthetic metadata and actual production table/dock paint regression.
#[path = "../../src/ui/text_fallback.rs"]
mod text_fallback;
use super::*;
use kouphonic::{import_source, library_fields::FieldReadOutcome, metadata::text};
use std::sync::atomic::AtomicBool;

fn fixture(root: &std::path::Path) -> String {
    let title = "爱丽丝";
    let mut bytes = b"fLaC\0\0\0\x22".to_vec();
    let mut stream = [0u8; 34];
    stream[..4].copy_from_slice(&[0, 16, 0, 16]);
    stream[10..18].copy_from_slice(&((44100u64 << 44) | (15 << 36) | 16).to_be_bytes());
    bytes.extend(stream);
    let value = format!("TITLE={title}");
    let mut comment = 0u32.to_le_bytes().to_vec();
    comment.extend(1u32.to_le_bytes());
    comment.extend((value.len() as u32).to_le_bytes());
    comment.extend(value.as_bytes());
    bytes.push(0x84);
    bytes.extend(&(comment.len() as u32).to_be_bytes()[1..]);
    bytes.extend(comment);
    let path = root.join("synthetic-title.flac");
    {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap()
            .write_all(&bytes)
            .unwrap();
    }
    let source = import_source::identify(&path).unwrap();
    let result = text::read_fields(&source, &FieldRegistry::default(), &AtomicBool::new(false));
    let FieldReadOutcome::Complete { snapshot, .. } = result else {
        panic!("{result:?}")
    };
    let value = &snapshot
        .fields
        .iter()
        .find(|f| f.id == FieldId::TITLE)
        .unwrap()
        .values[0]
        .text;
    assert_eq!(value, title);
    assert_eq!(
        std::fs::read(path).unwrap(),
        bytes,
        "Metadata reads preserve fixture bytes"
    );
    value.clone()
}
fn set_title(view: &MainWindow, title: &str) {
    view.set_playing_label(title.into());
    view.set_field_data(ModelRc::new(slint::VecModel::from(vec![FieldTableRow {
        values: ModelRc::new(slint::VecModel::from(vec![title.into()])),
        segments: ModelRc::new(slint::VecModel::from(vec![FieldCell {
            values: ModelRc::new(slint::VecModel::from(vec![title.into()])),
            ..Default::default()
        }])),
        accessible_name: title.into(),
    }])));
}
fn capture(
    view: &MainWindow,
    root: &std::path::Path,
    name: &str,
) -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    let pixels = view.window().take_snapshot().unwrap();
    let path = root.join(name);
    assert!(!path.exists(), "Preserve earlier captures");
    image::save_buffer(
        path,
        pixels.as_bytes(),
        pixels.width(),
        pixels.height(),
        image::ColorType::Rgba8,
    )
    .unwrap();
    pixels
}
#[test]
fn unicode_title_metadata_and_both_production_surfaces() {
    std::thread::Builder::new()
        .stack_size(env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap())
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}
fn run() {
    let private = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("local-private/verification");
    let root = std::env::var_os("KOUPHONIC_UNICODE_TITLE_CAPTURE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            private.join(format!(
                "unicode-title-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ))
        });
    assert!(root.is_absolute() && root.starts_with(&private));
    std::fs::create_dir_all(&root).unwrap();
    let title = fixture(&root);
    platform();
    let view = MainWindow::new().unwrap();
    let controls = ["Alice", "音楽", "한글", "العربية"];
    let before: Vec<_> = controls
        .iter()
        .map(|text| shape(view.window(), text))
        .collect();
    text_fallback::install(view.window());
    text_fallback::install(view.window()); // Repeated installation must preserve the chain.
    for (text, original) in controls.iter().zip(before) {
        assert_eq!(
            shape(view.window(), text),
            original,
            "Preserve existing {text} fonts and glyphs"
        );
    }
    for text in ["爱丽丝", "Alice / 爱丽丝 / 音楽"] {
        let runs = shape(view.window(), text);
        assert!(!runs.is_empty());
        assert!(
            runs.iter().flat_map(|run| &run.2).all(|glyph| *glyph != 0),
            "Missing glyph in {text}"
        );
    }
    view.set_ready(true);
    view.set_fields_available(true);
    view.set_field_table_mode(true);
    view.set_motion_speed_index(3);
    view.set_table_scope("synthetic-title-scope".into());
    view.set_table_display("synthetic-title-display".into());
    view.set_field_columns(ModelRc::new(slint::VecModel::from(vec![
        FieldTableColumn {
            token: "1".into(),
            label: "Title".into(),
            left: 0.,
            width: 220.,
            linked: false,
        },
    ])));
    view.set_rows(ModelRc::new(slint::VecModel::from(vec![
        slint::StandardListViewItem::from(title.as_str()),
    ])));
    view.set_song_cells(ModelRc::new(slint::VecModel::from(vec![SongCell {
        identity: "synthetic:1".into(),
        ready: true,
        ..Default::default()
    }])));
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1280., 800.));
    view.set_shown_scene(view.get_target_scene());
    set_title(&view, "");
    let blank = capture(&view, &root, "blank.png");
    set_title(&view, &title);
    assert_eq!(view.get_playing_label(), title);
    assert_eq!(
        view.get_field_data()
            .row_data(0)
            .unwrap()
            .values
            .row_data(0)
            .unwrap(),
        title
    );
    let actual = capture(&view, &root, "chinese.png");
    assert_surfaces(&blank, &actual, "Chinese");
    for (text, name) in [
        ("Alice", "latin.png"),
        ("音楽", "japanese.png"),
        ("Alice / 爱丽丝 / 音楽", "mixed.png"),
    ] {
        set_title(&view, text);
        assert_surfaces(&blank, &capture(&view, &root, name), text);
    }
    view.hide().unwrap();
}

type ShapedRuns = Vec<(u64, u32, Vec<u32>)>;
fn shape(window: &slint::Window, text: &str) -> ShapedRuns {
    use i_slint_core::{textlayout::sharedparley::parley, window::WindowInner};
    let mut fonts = WindowInner::from_pub(window)
        .context()
        .font_context()
        .borrow_mut();
    let mut layouts = parley::LayoutContext::<()>::new();
    let mut builder = layouts.ranged_builder(&mut fonts, text, 1., false);
    builder.push_default(parley::StyleProperty::FontSize(20.));
    builder.push_default(parley::StyleProperty::FontFamily(
        parley::style::FontFamily::Single(parley::style::FontFamilyName::named("Segoe UI")),
    ));
    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    let mut result = Vec::new();
    for line in layout.lines() {
        for item in line.items() {
            if let parley::PositionedLayoutItem::GlyphRun(run) = item {
                result.push((
                    run.run().font().data.id(),
                    run.run().font().index,
                    run.positioned_glyphs().map(|g| g.id).collect(),
                ));
            }
        }
    }
    result
}
fn assert_surfaces(
    blank: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
    actual: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
    title: &str,
) {
    assert_eq!(
        (blank.width(), blank.height()),
        (actual.width(), actual.height())
    );
    let mut table = 0;
    let mut dock = 0;
    for (i, (a, b)) in blank.as_slice().iter().zip(actual.as_slice()).enumerate() {
        if a != b {
            let x = i % actual.width() as usize;
            let y = i / actual.width() as usize;
            // Fixed 1280x800 production composition: table title and bottom title lanes only.
            if (140..350).contains(&x) && (110..155).contains(&y) {
                table += 1;
            }
            if (12..535).contains(&x) && (715..760).contains(&y) {
                dock += 1;
            }
        }
    }
    eprintln!("{title} changed title pixels: table={table}, dock={dock}");
    assert!(table > 60, "Table title must paint pixels for {title}");
    assert!(dock > 60, "Bottom title must paint pixels for {title}");
}
