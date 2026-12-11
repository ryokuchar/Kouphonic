//! Actual software-rendered production card/popup; generated metadata only.
#[allow(dead_code)]
#[path = "../../src/ui/field_settings.rs"]
mod field_settings;
#[allow(dead_code)]
#[path = "../../src/ui/information.rs"]
mod information_ui;
#[allow(dead_code)]
#[path = "../../src/ui/eq_popup_motion.rs"]
mod popup_motion;
use kouphonic::library_fields::{
    FieldId, FieldRegistry,
    information::{Budget, Information, Value},
};
use slint::{ComponentHandle, Model, ModelRc};
#[path = "playback_ui_review.rs"]
mod playback_ui_review;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};
slint::slint! {
    export {PopupPolicy,MainWindow,InformationRow,InformationValue,FieldTableColumn,FieldTableRow,FieldCell,SongCell} from "../../src/main_window.slint";
    import {MetadataDetailsCard,InformationRow} from "../../src/metadata_details.slint";
    import {ValueIntent} from "../../src/metadata_value.slint";
    export component CardProbe inherits Window {
        width:260px;height:280px;default-font-size:root.font-size * 1px;
        in property <float> font-size:16;
        in property <[InformationRow]> rows;
        in property <length> card-width:root.width;
        in property <length> card-height:root.height;
        out property <length> viewport-height:card.item-viewport-height;
        callback value(ValueIntent);
        card:=MetadataDetailsCard {rect:{x:0px,y:0px,width:root.card-width,height:root.card-height};container-width:root.width;container-height:root.height;
            rows:root.rows;token:"reference";has-target:true;available:true;value(intent)=>{root.value(intent);}
        }
    }
}
fn platform() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Fixed;
    impl slint::platform::Platform for Fixed {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
    }
    slint::platform::set_platform(Box::new(Fixed)).unwrap();
}
fn sample() -> Information {
    let rows = [
        (FieldId::ALBUM, "BOOTLEG"),
        (FieldId::ALBUM_ARTIST, "Kenshi Yonezu"),
        (FieldId::TRACK_NUMBER, "2"),
        (FieldId::TRACK_TOTAL, "14"),
        (FieldId::DISC_NUMBER, "1"),
        (FieldId::DISC_TOTAL, "1"),
        (FieldId::GENRE, "J-Pop"),
        (FieldId::COMPOSER, "Kenshi Yonezu"),
        (FieldId::COMPOSER, "Koichi Tsutaya"),
    ];
    Information {
        admission: Budget::default().reserve().unwrap(),
        track: kouphonic::query::TrackId::new(1).unwrap(),
        revision: 1,
        database: 1,
        source: kouphonic::metadata::artwork::SourceObservation {
            object_key: vec![1],
            size: 1,
            mtime_ns: 1,
        },
        roles: Default::default(),
        values: rows
            .into_iter()
            .enumerate()
            .map(|(index, (field, text))| Value::project(field, if index == 8 { 1 } else { 0 }, text))
            .collect(),
    }
}
fn snapshot(view: &impl ComponentHandle, name: &str) {
    slint::platform::update_timers_and_animations();
    let pixels = view.window().take_snapshot().unwrap();
    static RUN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let root = RUN.get_or_init(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("local-private/verification/information-card")
            .join(format!(
                "render-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs()
            ))
    });
    std::fs::create_dir_all(root).unwrap();
    let bytes = pixels
        .as_slice()
        .iter()
        .flat_map(|p| [p.r, p.g, p.b, p.a])
        .collect::<Vec<_>>();
    image::save_buffer(
        root.join(name),
        &bytes,
        pixels.width(),
        pixels.height(),
        image::ColorType::Rgba8,
    )
    .unwrap();
}
fn accessible(
    view: &impl ComponentHandle,
    label: &str,
) -> slint::private_unstable_api::re_exports::ItemRc {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    let mut stack = vec![ItemRc::new_root(
        WindowInner::from_pub(view.window()).component(),
    )];
    while let Some(item) = stack.pop() {
        if item.is_visible()
            && item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some(label)
        {
            return item;
        }
        let mut child = item.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            stack.push(next);
        }
    }
    panic!("Visible control missing: {label}");
}

#[test]
fn information_viewport_gap_matches_card_insets() {
    platform();
    let card = CardProbe::new().unwrap();
    card.show().unwrap();
    for (width, height, scale, inset) in [
        (260., 143., 1., 8.),
        (260., 157., 1., 8.),
        (72., 144., 1.5, 2.),
    ] {
        card.window().dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        card.window().set_size(slint::LogicalSize::new(260., 280.));
        card.set_card_width(width);
        card.set_card_height(height);
        card.window().take_snapshot().unwrap();
        let details = accessible(&card, "Details");
        let button = details.geometry();
        let origin = details.map_to_window(button.origin);
        let gap = origin.y - (inset + card.get_viewport_height());
        let bottom_inset = height - (origin.y + button.size.height);
        assert!((origin.x - inset).abs() < 0.1, "Button left inset: {}", origin.x);
        assert!((gap - inset).abs() < 0.1, "Viewport gap: {gap}");
        assert!((bottom_inset - inset).abs() < 0.1, "Button bottom inset: {bottom_inset}");
    }
    card.hide().unwrap();
}

#[test]
fn pending_field_mirror_keeps_search_settings_and_playing_metadata_visible() {
    let reserve = env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap();
    std::thread::Builder::new()
        .stack_size(reserve)
        .spawn(|| {
            use kouphonic::application::{ApplicationSnapshot, FieldApplyPhase, FieldDocumentSync};
            use kouphonic::library_fields::projection::RegistryStamp;
            use kouphonic::metadata::artwork::DisplayTarget;
            use slint::private_unstable_api::re_exports::{
                AccessibilityAction, AccessibleStringProperty,
            };
            use std::sync::Arc;

            platform();
            let mut info = sample();
            info.values
                .push(Value::project(FieldId::ARTIST, 0, "演奏者"));
            let mut snapshot = ApplicationSnapshot::default();
            snapshot.database_generation = info.database;
            snapshot.fields.phase = FieldApplyPhase::Ready;
            snapshot.fields.stamp = Some(RegistryStamp {
                incarnation: 1,
                presentation_revision: 1,
                extraction_revision: 1,
            });
            snapshot.fields.registry = Some(Arc::new(FieldRegistry::default()));
            snapshot.fields.registry_document = Some(b"previously acknowledged".as_slice().into());
            snapshot.fields.document_sync = FieldDocumentSync::Pending { serial: 2 };
            snapshot.artwork_target = Some(Arc::new(DisplayTarget {
                track: info.track,
                source: info.source.clone(),
                database: info.database,
                incarnation: 1,
            }));
            snapshot.metadata.information = Some(Arc::new(info));
            assert!(!snapshot.fields.actions_current());

            let view = MainWindow::new().unwrap();
            view.set_ready(true);
            view.set_fields_available(true);
            view.set_field_table_mode(true);
            view.set_field_search_context("search-visit".into());
            view.set_information_message("Unexpected placeholder".into());
            view.window().set_size(slint::LogicalSize::new(1280., 800.));
            view.set_shown_scene(view.get_target_scene());
            view.show().unwrap();
            let calls = Rc::new(RefCell::new(Vec::new()));
            let sink = calls.clone();
            view.on_search_settings_requested(move |context| sink.borrow_mut().push(context));

            assert!(information_ui::project(&view, &snapshot).is_some());
            assert!(information_ui::token(&snapshot, view.get_information_visit()).is_empty());
            slint::platform::update_timers_and_animations();
            view.window().take_snapshot().unwrap();
            accessible(&view, "BOOTLEG");
            accessible(&view, "演奏者");
            let settings = accessible(&view, "Search settings");
            assert_eq!(
                settings.accessible_string_property(AccessibleStringProperty::Enabled).as_deref(),
                Some("true")
            );
            settings.accessible_action(&AccessibilityAction::Default);
            assert_eq!(&*calls.borrow(), &["search-visit"]);
            view.hide().unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn information_reference_projection_popup_focus_state_and_finite_motion() {
    let reserve = env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap();
    std::thread::Builder::new()
        .name("information-ui-render".into())
        .stack_size(reserve)
        .spawn(render_reference_and_popup)
        .unwrap()
        .join()
        .unwrap();
}
#[inline(never)]
fn render_reference_and_popup() {
    platform();
    let info = sample();
    let registry = FieldRegistry::default();
    let rows = information_ui::rows(&info, &registry, "reference").unwrap();
    assert_eq!(rows.row_count(), 5);
    let pairs = rows.row_data(2).unwrap();
    assert_eq!(pairs.values.row_data(0).unwrap().text, "2");
    assert!(!rows.row_data(1).unwrap().values.row_data(0).unwrap().linked);
    let composers = rows.row_data(4).unwrap().values;
    assert_eq!(composers.row_count(), 2);
    assert!(composers.row_data(1).unwrap().linked);
    let card = CardProbe::new().unwrap();
    card.set_rows(rows.clone());
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let sink = clicked.clone();
    card.on_value(move |intent| {
        sink.borrow_mut()
            .push((intent.field.to_string(), intent.ordinal))
    });
    card.window().set_size(slint::LogicalSize::new(260., 280.));
    card.show().unwrap();
    snapshot(&card, "reference-card.png");
    eprintln!("INFORMATION_STAGE reference rendered");
    use slint::private_unstable_api::re_exports::AccessibilityAction;
    accessible(&card, "Koichi Tsutaya").accessible_action(&AccessibilityAction::Default);
    assert_eq!(&*clicked.borrow(), &[("11".into(), 1)]);
    card.hide().unwrap();
    let mut multi = sample();
    multi.roles.fields[1] = Some(FieldId::ARTIST);
    multi.values.extend([
        Value::project(FieldId::ALBUM, 1, "Second album"),
        Value::project(FieldId::ARTIST, 0, "Artist one"),
        Value::project(FieldId::ARTIST, 1, "Artist two"),
        Value::project(FieldId::GENRE, 1, "Second genre"),
    ]);
    let multi_rows=information_ui::rows(&multi,&registry,"multivalue-reference").unwrap();
    assert_eq!(multi_rows.row_data(0).unwrap().values.row_count(),2);
    assert_eq!(multi_rows.row_data(1).unwrap().values.row_count(),2);
    card.set_rows(multi_rows); card.window().set_size(slint::LogicalSize::new(500.,600.)); card.show().unwrap();
    snapshot(&card,"multivalue-card.png");
    let first=accessible(&card,"Artist one"); let second=accessible(&card,"Artist two");
    let first_pos=first.map_to_window(first.geometry().origin); let second_pos=second.map_to_window(second.geometry().origin);
    assert!((first_pos.x-second_pos.x).abs()<0.1,"Value text starts must align");
    assert!(second_pos.y>first_pos.y,"Independent values need separate lines");
    second.accessible_action(&AccessibilityAction::Default);
    assert_eq!(clicked.borrow().last(),Some(&("2".into(),1)));
    card.hide().unwrap();
    eprintln!("INFORMATION_STAGE before MainWindow construction");
    let view = MainWindow::new().unwrap();
    eprintln!("INFORMATION_STAGE MainWindow constructed");
    let _motion = popup_motion::PopupMotion::attach(&view);
    view.set_ready(true);
    view.set_motion_speed_index(3);
    view.set_information_rows(rows);
    view.set_information_has_target(true);
    let pages = Rc::new(Cell::new(0));
    let sink = pages.clone();
    view.on_metadata_page(move |_| sink.set(sink.get() + 1));
    view.set_metadata_details_body(ModelRc::new(slint::VecModel::from(vec![slint::SharedString::from("Generated metadata provenance\nComposer [1]: Kenshi Yonezu\nComposer [2]: Koichi Tsutaya")] )));
    view.set_metadata_details_next(true);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1280., 800.));
    view.set_fields_available(true);
    view.set_field_table_mode(true);
    view.set_table_scope("generated-scope".into());
    view.set_table_display("display-one".into());
    view.set_field_columns(ModelRc::new(slint::VecModel::from(vec![
        FieldTableColumn {
            token: "1".into(),
            label: "Title".into(),
            left: 0.,
            width: 200.,
            linked: false,
        },
        FieldTableColumn {
            token: "2".into(),
            label: "Artist".into(),
            left: 200.,
            width: 300.,
            linked: true,
        },
    ])));
    view.set_rows(ModelRc::new(slint::VecModel::from(vec![
        slint::StandardListViewItem::from("Generated song"),
    ])));
    view.set_song_cells(ModelRc::new(slint::VecModel::from(vec![SongCell {
        identity: "t:1".into(),
        ready: true,
        ..Default::default()
    }])));
    view.set_field_data(ModelRc::new(slint::VecModel::from(vec![FieldTableRow {
        values: ModelRc::new(slint::VecModel::from(vec![
            "Generated song".into(),
            "Literal; name, Second name".into(),
        ])),
        segments: ModelRc::new(slint::VecModel::from(vec![
            FieldCell {
                trailing_marker: false,
                values: ModelRc::new(slint::VecModel::from(vec!["Generated song".into()])),
            },
            FieldCell {
                trailing_marker: false,
                values: ModelRc::new(slint::VecModel::from(vec![
                    "Literal; name".into(),
                    "Second name".into(),
                ])),
            },
        ])),
        accessible_name: "Generated song, Literal; name, Second name".into(),
    }])));
    let links = Rc::new(RefCell::new(Vec::new()));
    let sink = links.clone();
    view.on_metadata_value(move |intent| {
        sink.borrow_mut().push((
            intent.field.to_string(),
            intent.ordinal,
            intent.display.to_string(),
        ))
    });
    view.set_shown_scene(view.get_target_scene());
    snapshot(&view, "table-links.png");
    let link = accessible(&view, "Second name");
    link.accessible_action(&AccessibilityAction::Default);
    assert_eq!(&*links.borrow(), &[("2".into(), 1, "display-one".into())]);
    let geometry = link.geometry();
    let origin = link.map_to_window(geometry.origin);
    let position = slint::LogicalPosition::new(
        origin.x + geometry.size.width / 2.,
        origin.y + geometry.size.height / 2.,
    );
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position,
            button: slint::platform::PointerEventButton::Left,
        });
    view.set_table_display("display-two".into());
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position,
            button: slint::platform::PointerEventButton::Left,
        });
    assert_eq!(
        links.borrow().len(),
        1,
        "A held link cannot acquire a replacement display stamp"
    );
    for (w, h, font, scale) in [
        (624., 441., 14., 1.),
        (1280., 800., 14., 1.),
        (1600., 900., 14., 1.),
        (624., 441., 40., 1.),
        (1600., 900., 40., 1.),
        (1280., 800., 14., 1.5),
    ] {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        view.set_song_font_size(font);
        view.window().set_size(slint::LogicalSize::new(w, h));
        view.set_shown_scene(view.get_target_scene());
        view.set_selected_index(0);
        let section = view.get_section();
        let scroll = view.get_song_scroll_y();
        view.invoke_show_information_popup();
        snapshot(
            &view,
            &format!(
                "popup-{}x{}-font{}-scale{}.png",
                w as u32, h as u32, font as u32, scale
            ),
        );
        assert!(view.get_collection_modal());
        assert!(view.get_table_modal_blocked());
        assert_eq!(view.get_active_card(), 0);
        assert_eq!(view.get_information_progress(), 1.);
        if font == 14. && scale == 1. {
            let close = accessible(&view, "Close details").geometry();
            assert!(close.size.width >= 279. && close.size.width < 460.);
            if w == 1280. {
                let body = view.get_metadata_details_body();
                let long_value: slint::SharedString = "Generated metadata provenance 雪 ".repeat(20).into();
                view.set_metadata_details_body(ModelRc::new(slint::VecModel::from(vec![long_value])));
                slint::platform::update_timers_and_animations();
                let _ = view.window().take_snapshot().unwrap();
                let updated = accessible(&view, "Close details").geometry();
                assert_eq!(updated.size.width, close.size.width,
                    "a later Details page retains the first page's width");
                assert_eq!(updated.origin.y, close.origin.y);
                view.set_metadata_details_body(body);
            }
        }
        for _ in 0..3 {
            for key in [slint::platform::Key::Tab, slint::platform::Key::Return] {
                let text = slint::SharedString::from(key);
                view.window()
                    .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                        text: text.clone(),
                    });
                view.window()
                    .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
            }
        }
        assert!(!view.get_information_popup());
        assert_eq!(view.get_section(), section);
        assert_eq!(view.get_selected_index(), 0);
        assert_eq!(view.get_song_scroll_y(), scroll);
    }
    assert_eq!(pages.get(), 12);
    assert!(!view.get_eq_motion_active());
    view.hide().unwrap();
}

#[test]
fn information_displays_committed_role_values_and_preserves_layout() {
    let mut info = sample();
    let mut registry = FieldRegistry::default();
    info.values[2].text = "Side A / 14 雪".into();
    info.values[3].text = "-1.25".into();
    let rows = information_ui::rows(&info, &registry, "reference").unwrap();
    let pairs = rows.row_data(2).unwrap();
    assert_eq!(pairs.values.row_data(0).unwrap().text, "Side A / 14 雪");
    assert_eq!(pairs.values.row_data(1).unwrap().text, "-1.25");
    
    registry
        .fields
        .iter_mut()
        .find(|f| f.id == FieldId::TRACK_NUMBER)
        .unwrap()
        .icon = kouphonic::library_fields::FieldIcon::Composer;
    assert_eq!(
        information_ui::rows(&info, &registry, "reference").unwrap()
            .row_data(2)
            .unwrap()
            .track_icon,
        8
    );
    info.roles.fields[0] = Some(FieldId::COMPOSER);
    info.roles.fields[7] = None;
    registry
        .fields
        .iter_mut()
        .find(|f| f.id == FieldId::COMPOSER)
        .unwrap()
        .sidebar = false;
    let rows = information_ui::rows(&info, &registry, "reference").unwrap();
    assert_eq!(rows.row_count(), 4);
    let album = rows.row_data(0).unwrap().values;
    assert_eq!(album.row_count(), 2);
    assert_eq!(album.row_data(0).unwrap().text, "Kenshi Yonezu");
    assert_eq!(album.row_data(1).unwrap().text, "Koichi Tsutaya");
    assert_eq!(album.row_data(1).unwrap().ordinal, 1);
    assert!(!album.row_data(0).unwrap().linked);
}

#[test]
fn information_long_scalar_pairs_keep_both_values_visible_and_actionable() {
    use slint::private_unstable_api::re_exports::AccessibilityAction;
    platform();
    let mut info = sample();
    let mut registry = FieldRegistry::default();
    for (offset, field) in [FieldId::TRACK_NUMBER, FieldId::TRACK_TOTAL,
        FieldId::DISC_NUMBER, FieldId::DISC_TOTAL].into_iter().enumerate() {
        registry.fields.iter_mut().find(|f| f.id == field).unwrap().sidebar = true;
        info.values[offset + 2].text = format!("{}{}", ["Track ", "Total tracks ", "Disc ", "Total discs "][offset], "雪".repeat(80));
    }
    let card = CardProbe::new().unwrap();
    card.set_rows(information_ui::rows(&info, &registry, "long-pairs").unwrap());
    let clicks = Rc::new(RefCell::new(Vec::new()));
    { let clicks = clicks.clone(); card.on_value(move |intent| clicks.borrow_mut().push((intent.field.to_string(), intent.ordinal))); }
    card.show().unwrap();
    for (width, font, scale) in [(260., 16., 1.), (260., 32., 1.5), (624., 32., 2.)] {
        card.window().dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: scale });
        card.set_font_size(font);
        card.window().set_size(slint::LogicalSize::new(width, 700.));
        slint::platform::update_timers_and_animations();
        card.window().take_snapshot().unwrap();
        for value in &info.values[2..6] {
            let control = accessible(&card, &value.text);
            let geometry = control.geometry();
            let origin = control.map_to_window(geometry.origin);
            assert!(geometry.size.width >= font, "Both pair values need readable width: {:?}", geometry);
            assert!(origin.x >= 0. && origin.x + geometry.size.width <= width, "Pair escapes card: {:?}", geometry);
            control.accessible_action(&AccessibilityAction::Default);
            assert_eq!(clicks.borrow().last(), Some(&(value.field.get().to_string(), value.ordinal as i32)));
        }
    }
    card.hide().unwrap();
}

#[test]
fn field_editor_blocks_retained_background_accessibility_actions() {
    std::thread::Builder::new()
        .stack_size(env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap())
        .spawn(|| {
            use slint::private_unstable_api::re_exports::AccessibilityAction;
            platform();
            let view = MainWindow::new().unwrap();
            view.set_ready(true);
            view.set_section(2);
            view.set_settings_category(0);
            view.set_motion_speed_index(3);
            view.window().set_size(slint::LogicalSize::new(1200., 900.));
            view.show().unwrap();
            slint::platform::update_timers_and_animations();
            view.window().take_snapshot().unwrap();
            let add_files = accessible(&view, "Add files");
            let calls = Rc::new(Cell::new(0));
            { let calls = calls.clone(); view.on_pick_file(move || calls.set(calls.get() + 1)); }
            view.set_field_name("Owned field".into());
            view.set_field_popup(true);
            slint::platform::update_timers_and_animations();
            view.window().take_snapshot().unwrap();
            add_files.accessible_action(&AccessibilityAction::Default);
            assert_eq!(calls.get(), 0, "An editor modal must fence cached background actions");
            let edits = Rc::new(Cell::new(0));
            { let edits = edits.clone(); view.on_field_name_edited(move |_| edits.set(edits.get() + 1)); }
            accessible(&view, "Field display name").accessible_action(&AccessibilityAction::SetValue("Edited field".into()));
            assert_eq!(edits.get(), 1, "The editor itself remains interactive");
            view.set_field_popup(false);
            slint::platform::update_timers_and_animations();
            add_files.accessible_action(&AccessibilityAction::Default);
            assert_eq!(calls.get(), 1);
            view.hide().unwrap();
        }).unwrap().join().unwrap();
}

#[test]
fn information_declared_ui_stack_constructs_window() {
    std::thread::Builder::new()
        .name("information-ui-stack-control".into())
        .stack_size(
            std::env::var("KOUPHONIC_INFORMATION_STACK_CONTROL")
                .unwrap_or_else(|_| env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").into())
                .parse()
                .unwrap(),
        )
        .spawn(|| {
            platform();
            eprintln!("STACK_CONTROL before construct");
            let view = MainWindow::new().unwrap();
            eprintln!("STACK_CONTROL constructed");
            view.window().set_size(slint::LogicalSize::new(1000., 700.));
            view.show().unwrap();
            eprintln!("STACK_CONTROL shown");
            slint::platform::update_timers_and_animations();
            view.window().take_snapshot().unwrap();
            eprintln!("STACK_CONTROL rendered");
            view.hide().unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn split_display_numeric_values_keep_independent_ordinals_without_invented_pairs() {
    let mut info=sample();
    info.values.push(Value::project(FieldId::TRACK_NUMBER, 1, "3"));
    let registry=FieldRegistry::default();
    let rows=information_ui::rows(&info,&registry,"independent-numeric-values").unwrap();
    let number_row=(0..rows.row_count()).filter_map(|i|rows.row_data(i)).find(|row|row.kind==10).unwrap();
    assert_eq!(number_row.values.row_count(),2);
    assert_eq!(number_row.values.row_data(1).unwrap().ordinal,1);
    assert_eq!(number_row.values.row_data(1).unwrap().text,"3");
    let disc=(0..rows.row_count()).filter_map(|i|rows.row_data(i)).find(|row|row.kind==2).unwrap();
    assert!(!disc.track && disc.disc);
}

#[test]
fn information_multivalue_role_keeps_the_other_single_value_pair() {
    let registry = FieldRegistry::default();
    for (role, field, track_pair) in [(2, FieldId::ARTIST, false), (4, FieldId::GENRE, true)] {
        let mut info = sample();
        info.roles.fields[role] = Some(field);
        info.values.retain(|v| v.field != field);
        info.values.extend([Value::project(field, 0, "Side A"), Value::project(field, 1, "Side B")]);
        let rows = information_ui::rows(&info, &registry, "independent-pair-layout").unwrap();
        let pair = (0..rows.row_count()).filter_map(|i| rows.row_data(i))
            .find(|r| r.kind == 2).expect("The unaffected single-valued pair keeps its pair layout");
        assert_eq!(pair.track, track_pair);
        assert_eq!(pair.disc, !track_pair);
        let offset = if track_pair { 0 } else { 2 };
        assert_eq!(pair.values.row_data(offset).unwrap().text, if track_pair { "2" } else { "1" });
        for hidden in if track_pair { 2..4 } else { 0..2 } {
            let entry = pair.values.row_data(hidden).unwrap();
            assert!(entry.text.is_empty() && entry.field.is_empty() && entry.scope.is_empty() && !entry.linked,
                "An undisplayed pair must not retain values or action credentials");
        }
        let independent = (0..rows.row_count()).filter_map(|i| rows.row_data(i))
            .find(|r| r.kind == 8 + role as i32).unwrap();
        assert_eq!(independent.values.row_count(), 2);
        assert_eq!(independent.values.row_data(1).unwrap().ordinal, 1);
    }
}

#[test]
fn information_roles_sharing_a_field_reuse_one_value_model() {
    let mut info = sample();
    info.roles.fields = [Some(FieldId::COMPOSER); 8];
    let rows = information_ui::rows(&info, &FieldRegistry::default(), "shared-role-values").unwrap();
    assert_eq!(rows.row_count(), 8);
    let shared = rows.row_data(0).unwrap().values;
    for index in 1..rows.row_count() {
        assert!(rows.row_data(index).unwrap().values == shared);
    }
    assert_eq!(shared.row_data(1).unwrap().field, FieldId::COMPOSER.get().to_string());
    assert_eq!(shared.row_data(1).unwrap().ordinal, 1);
}

#[path = "unicode_title.rs"]
mod unicode_title;
