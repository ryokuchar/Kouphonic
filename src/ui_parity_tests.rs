use super::tests::{assert_rendered_song_contained, isolated_component, key};
use super::*;
use kouphonic::page::PageBudget;

slint::slint! {
    import { SongTable } from "song_table.slint";
    export component RowActionProbe inherits Window {
        width: 460px; height: 240px;
        in property <[StandardListViewItem]> rows;
        in property <bool> list-enabled: true;
        in-out property <int> selected-index: -1;
        out property <int> first-row: list.first-row;
        out property <int> visible-count: list.visible-count;
        out property <int> focus-index: list.focus-item;
        out property <int> focus-slot: list.accessible-focus-slot;
        out property <bool> list-focused: list.has-focus;
        out property <bool> other-focused: other.has-focus;
        out property <length> scroll-y: list.content-y;
        callback selected(int);
        callback activated(int);
        public function focus-other() { other.focus(); }
        public function focus-list() { list.request-focus(); }
        public function select-index(index: int) { list.select-row(index); }
        public function activate-index(index: int) { list.activate(index); }
        list := SongTable {
            height: 200px; width: parent.width;
            enabled: root.list-enabled;
            model: root.rows;
            title-width: 110px; artist-width: 110px;
            album-width: 110px; date-width: 110px;
            current-item <=> root.selected-index;
            current-item-changed(index) => { root.selected(index); }
            activated(index) => { root.activated(index); }
        }
        other := FocusScope { y: 220px; width: 20px; height: 20px; }
    }
}

#[test]
fn row_action_capture_shared_actions_check_bounds_enabled_and_first_focus() {
    // Reuse the existing software-only platform; no desktop window or UIA.
    drop(isolated_component());
    let view = RowActionProbe::new().unwrap();
    view.set_rows(ModelRc::new(slint::VecModel::from(
        (0..32)
            .map(|index| {
                let mut row = slint::language::StandardListViewItem::default();
                row.text = format!("Row {index}").into();
                row
            })
            .collect::<Vec<_>>(),
    )));
    let selected = Rc::new(RefCell::new(Vec::new()));
    let observed = selected.clone();
    view.on_selected(move |index| observed.borrow_mut().push(index));
    let activated = Rc::new(RefCell::new(Vec::new()));
    let observed = activated.clone();
    view.on_activated(move |index| observed.borrow_mut().push(index));
    view.show().unwrap();
    view.invoke_focus_other();
    view.invoke_focus_list();
    assert_eq!(
        &*selected.borrow(),
        &[0],
        "ordinary first focus selects row zero"
    );
    selected.borrow_mut().clear();
    view.invoke_focus_other();
    view.set_selected_index(31);
    // Accessibility's default action and pointer click share select-row.
    view.invoke_select_index(3);
    assert_eq!(&*selected.borrow(), &[3]);
    assert_eq!(view.get_selected_index(), 3);
    view.invoke_focus_other();
    view.invoke_activate_index(4);
    assert_eq!(&*selected.borrow(), &[3]);
    assert_eq!(&*activated.borrow(), &[4]);
    assert_eq!(view.get_selected_index(), 4);
    assert!(view.get_first_row() <= 4);
    assert!(4 < view.get_first_row() + view.get_visible_count());
    for index in [-1, 32] {
        view.invoke_select_index(index);
        view.invoke_activate_index(index);
    }
    view.set_list_enabled(false);
    view.invoke_select_index(7);
    view.invoke_activate_index(7);
    assert_eq!(view.get_selected_index(), 4);
    assert_eq!(&*selected.borrow(), &[3]);
    assert_eq!(&*activated.borrow(), &[4]);
    view.hide().unwrap();
}

#[test]
fn row_action_capture_pointer_selects_original_row_without_focus_selection() {
    row_action_pointer(false, -1);
}

#[test]
fn row_action_capture_pointer_selection_does_not_follow_offscreen_selection() {
    row_action_pointer(false, 700);
}

#[test]
fn row_action_capture_pointer_activation_keeps_original_row() {
    row_action_pointer(true, -1);
}

#[test]
fn row_action_capture_pointer_activation_does_not_follow_offscreen_selection() {
    row_action_pointer(true, 700);
}

fn row_action_pointer(activate: bool, previous: i32) {
    let view = isolated_component();
    configure_window_palette(&view);
    let model = Rc::new(ContinuousModel::new());
    let budget = PageBudget::new();
    let stamp = PageStamp {
        query_generation: 7,
        db_generation: 3,
    };
    model
        .update(
            1000,
            stamp,
            &sources(&budget, 1000, [0, 128], stamp),
            [0, 128],
        )
        .unwrap();
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
    view.set_song_data(ModelRc::from(model.clone()));
    view.set_ready(true);
    view.window().set_size(slint::LogicalSize::new(1000., 900.));
    view.show().unwrap();
    let selections = Rc::new(RefCell::new(Vec::new()));
    let observed = selections.clone();
    let identities = model.clone();
    view.on_choose_row(move |index| {
        observed
            .borrow_mut()
            .push((index, identities.identity(index)))
    });
    let activations = Rc::new(RefCell::new(Vec::new()));
    let observed = activations.clone();
    let identities = model.clone();
    view.on_activate_row(move |index| {
        observed
            .borrow_mut()
            .push((index, identities.identity(index)))
    });
    // An existing offscreen selection and first-focus initialization are both
    // allowed to scroll. The row action must retain its original realized row.
    view.invoke_focus_sort(0);
    view.set_selected_index(previous);
    view.invoke_scroll_songs(0.);
    let _ = view.window().take_snapshot().unwrap();
    selections.borrow_mut().clear();
    activations.borrow_mut().clear();
    let target = 3;
    let position = slint::LogicalPosition::new(
        view.get_song_viewport_x() + 60.,
        view.get_song_viewport_y() + (target as f32 + 0.5) * view.get_song_row_height(),
    );
    for _ in 0..if activate { 2 } else { 1 } {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::PointerPressed {
                position,
                button: slint::platform::PointerEventButton::Left,
            });
        view.window()
            .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                position,
                button: slint::platform::PointerEventButton::Left,
            });
    }
    let expected = (target, Some((TrackId::new(4).unwrap(), stamp)));
    assert_eq!(&*selections.borrow(), &[expected]);
    assert_eq!(view.get_selected_index(), target);
    if activate {
        assert_eq!(&*activations.borrow(), &[expected]);
    } else {
        assert!(activations.borrow().is_empty());
    }
    assert_rendered_song_contained(&view);
    view.hide().unwrap();
}

#[test]
fn parity_table_independent_pixels_last_stretch_scroll_sync_and_font_metrics() {
    let view = isolated_component();
    configure_window_palette(&view);
    let m = Rc::new(ContinuousModel::new());
    let b = PageBudget::new();
    m.update(
        1000,
        PageStamp::default(),
        &sources(&b, 1000, [0, 128], PageStamp::default()),
        [0, 128],
    )
    .unwrap();
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(m.clone()))));
    view.set_song_data(ModelRc::from(m));
    view.set_ready(true);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    slint::platform::update_timers_and_animations();
    let first_date = view.get_song_date_width();
    let first_library_width = view.get_workspace_library_width();
    assert!(first_date >= 110.);
    view.window().set_size(slint::LogicalSize::new(1200., 700.));
    slint::platform::update_timers_and_animations();
    let library_growth = view.get_workspace_library_width() - first_library_width;
    assert!((view.get_song_date_width() - first_date - library_growth).abs() < 1.);
    assert_eq!(
        [
            view.get_title_pixels(),
            view.get_artist_pixels(),
            view.get_album_pixels()
        ],
        [126., 80., 80.]
    );
    view.set_title_pixels(180.);
    assert_eq!(
        [view.get_artist_pixels(), view.get_album_pixels()],
        [80., 80.]
    );
    assert!((view.get_song_date_width() - first_date - library_growth + 54.).abs() < 1.);
    view.set_title_pixels(1000.);
    view.invoke_scroll_songs_x(100.);
    assert_eq!(view.get_song_scroll_x(), -100.);
    assert_eq!(view.get_song_header_offset(), view.get_song_scroll_x());
    // The wide workspace deliberately allocates a bounded Songs column.
    // Content that fits that column must still retire horizontal scrolling.
    view.set_title_pixels(48.);
    view.window().set_size(slint::LogicalSize::new(1600., 700.));
    slint::platform::update_timers_and_animations();
    assert_eq!(view.get_song_scroll_x(), 0.);
    let ordinary = view.get_song_row_height();
    assert!((28. ..48.).contains(&ordinary));
    view.set_song_font_size(28.);
    assert!(view.get_song_row_height() >= ordinary * 1.8);
    assert!(view.get_song_date_width() >= 110.);
    view.invoke_jump_song(999);
    assert!(view.get_song_rendered_slots() <= 128);
    assert_eq!(
        viewport_offsets(view.get_song_scroll_y(), view.get_song_row_height()),
        [896, 1024]
    );
    view.hide().unwrap();
}

#[test]
fn parity_table_rail_auto_expansion_is_sticky_and_manual_choice_survives_resize() {
    let view = isolated_component();
    assert!(!view.get_rail_expanded());
    view.invoke_update_rail(760.);
    assert!(view.get_rail_expanded());
    view.invoke_update_rail(759.);
    assert!(view.get_rail_expanded());
    view.set_rail_choice(0);
    view.invoke_update_rail(760.);
    assert!(!view.get_rail_expanded());
    view.set_rail_choice(1);
    view.invoke_update_rail(759.);
    assert!(view.get_rail_expanded());
}

#[test]
fn parity_table_date_header_sorts_by_keyboard_and_reveals_horizontal_overflow() {
    let view = isolated_component();
    let m = Rc::new(ContinuousModel::new());
    m.update(1000, PageStamp::default(), &[], [0, 128]).unwrap();
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(m))));
    view.set_ready(true);
    view.set_title_pixels(900.);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(640., 480.));
    let clicked = Rc::new(Cell::new(-1));
    let result = clicked.clone();
    view.on_sort(move |column| result.set(column));
    view.invoke_focus_sort(3);
    key(&view, slint::platform::Key::Return);
    assert_eq!(clicked.get(), 3);
    assert!(view.get_song_scroll_x() < 0.);
    assert_eq!(view.get_song_header_offset(), view.get_song_scroll_x());
    view.set_sort_pending(true);
    clicked.set(-1);
    key(&view, slint::platform::Key::Return);
    assert_eq!(clicked.get(), -1);
    view.hide().unwrap();
}
fn sources(
    budget: &PageBudget,
    count: usize,
    offsets: [u64; 2],
    stamp: PageStamp,
) -> Vec<Arc<Page>> {
    offsets
        .into_iter()
        .map(|offset| {
            let mut b = budget.reserve().unwrap();
            for row in offset as usize..(offset as usize + 128).min(count) {
                b.push_projection_with_date(
                    TrackId::new(row as i64 + 1).unwrap(),
                    &format!("QA {row:06} 音楽"),
                    "Artist",
                    "Album",
                    "2026-10-10",
                )
                .unwrap();
            }
            b.finish_at(stamp, offset)
        })
        .collect()
}
#[test]
fn parity_continuous_1k_100k_global_navigation_jumps_and_bounded_retention() {
    let view = isolated_component();
    configure_window_palette(&view);
    for count in [1000usize, 100_000] {
        let model = Rc::new(ContinuousModel::new());
        let budget = PageBudget::new();
        let stamp = PageStamp {
            query_generation: 1,
            db_generation: 17,
        };
        view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
        view.set_song_data(ModelRc::from(model.clone()));
        view.set_ready(true);
        model
            .update(
                count as u64,
                stamp,
                &sources(&budget, count, [0, 128], stamp),
                [0, 128],
            )
            .unwrap();
        view.window().set_size(slint::LogicalSize::new(1000., 700.));
        view.show().unwrap();
        view.invoke_focus_songs();
        for index in [0, 127, 128, 129, 255, 256, 999, count - 1, count / 2, 1] {
            view.invoke_jump_song(index as i32);
            let offsets = viewport_offsets(view.get_song_scroll_y(), view.get_song_row_height());
            model
                .update(
                    count as u64,
                    stamp,
                    &sources(&budget, count, offsets, stamp),
                    offsets,
                )
                .unwrap();
            assert_eq!(view.get_selected_index(), index as i32);
            assert_eq!(
                model.identity(index as i32).unwrap().0.get(),
                index as i64 + 1
            );
            assert_rendered_song_contained(&view);
            let first =
                ((-view.get_song_scroll_y()).max(0.) / view.get_song_row_height()).floor() as i32;
            assert_eq!(view.get_song_accessible_focus_slot(), index as i32 - first);
            assert!(view.get_song_accessible_focus_slot() >= 0);
            assert!(view.get_song_accessible_focus_slot() < view.get_song_rendered_slots());
            assert!(view.get_song_rendered_slots() <= 128);
            assert!(model.pages.borrow().len() <= 2);
        }
        view.invoke_jump_song(127);
        model
            .update(
                count as u64,
                stamp,
                &sources(&budget, count, [0, 128], stamp),
                [0, 128],
            )
            .unwrap();
        for index in 128..=260 {
            key(&view, slint::platform::Key::DownArrow);
            let offsets = viewport_offsets(view.get_song_scroll_y(), view.get_song_row_height());
            model
                .update(
                    count as u64,
                    stamp,
                    &sources(&budget, count, offsets, stamp),
                    offsets,
                )
                .unwrap();
            assert_eq!(view.get_selected_index(), index);
        }
        key(&view, slint::platform::Key::Home);
        assert_eq!(view.get_selected_index(), 0);
        key(&view, slint::platform::Key::End);
        assert_eq!(view.get_selected_index(), count as i32 - 1);
        // Fast thumb jumps only allocate the two latest projected pages.
        for step in 0..64 {
            let row = (step * 1543) % count;
            view.invoke_scroll_songs(row as f32 * view.get_song_row_height());
            let offsets = viewport_offsets(view.get_song_scroll_y(), view.get_song_row_height());
            model
                .update(
                    count as u64,
                    stamp,
                    &sources(&budget, count, offsets, stamp),
                    offsets,
                )
                .unwrap();
            assert!(model.pages.borrow().len() <= 2);
            assert!(view.get_song_rendered_slots() <= 128);
        }
        let retained: usize = model
            .pages
            .borrow()
            .iter()
            .map(|(_, p)| p.payload_bytes.get())
            .sum();
        assert!(retained <= 2 * PAGE_RESERVED_BYTES);
        assert!(budget.metrics().high_used_slots <= 2);
        assert_eq!(budget.metrics().used_slots, 0);
        println!(
            "PARITY_RETENTION {{\"total_rows\":{count},\"cached_pages\":{},\"projected_reserved_bytes\":{retained},\"backend_high_slots\":{},\"rendered_slots\":{}}}",
            model.pages.borrow().len(),
            budget.metrics().high_used_slots,
            view.get_song_rendered_slots()
        );
        view.hide().unwrap();
    }
}
#[test]
fn parity_missing_evicted_and_changed_generation_rows_have_no_activatable_identity() {
    let budget = PageBudget::new();
    let m = ContinuousModel::new();
    let stamp = PageStamp {
        query_generation: 3,
        db_generation: 8,
    };
    m.update(
        100_000,
        stamp,
        &sources(&budget, 100_000, [0, 128], stamp),
        [0, 128],
    )
    .unwrap();
    assert!(m.identity(127).is_some());
    assert!(m.identity(99999).is_none());
    assert_eq!(m.row_data(99999).unwrap().title, "Loading…");
    m.update(
        100_000,
        stamp,
        &sources(&budget, 100_000, [99840, 99968], stamp),
        [99840, 99968],
    )
    .unwrap();
    assert!(m.identity(127).is_none());
    assert_eq!(m.identity(99999).unwrap().0.get(), 100000);
    let fresh = PageStamp {
        query_generation: 4,
        db_generation: 9,
    };
    m.update(
        1000,
        fresh,
        &sources(&budget, 100_000, [0, 128], stamp),
        [0, 128],
    )
    .unwrap();
    assert_eq!(m.row_count(), 1000);
    assert!(m.identity(0).is_none());
    assert!(m.row_data(1000).is_none());
    assert!(m.pages.borrow().is_empty());
}
#[test]
fn parity_resize_keeps_keyboard_row_contained_and_columns_bounded() {
    let view = isolated_component();
    configure_window_palette(&view);
    let m = Rc::new(ContinuousModel::new());
    let b = PageBudget::new();
    let stamp = PageStamp::default();
    m.update(1000, stamp, &sources(&b, 1000, [0, 128], stamp), [0, 128])
        .unwrap();
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(m.clone()))));
    view.set_song_data(ModelRc::from(m));
    view.set_ready(true);
    view.show().unwrap();
    view.invoke_focus_songs();
    for (w, h) in [(1000., 700.), (640., 480.), (1280., 820.)] {
        view.window().set_size(slint::LogicalSize::new(w, h));
        view.invoke_jump_song(15);
        assert_rendered_song_contained(&view);
    }
    view.window().set_size(slint::LogicalSize::new(640., 480.));
    assert_rendered_song_contained(&view);
    view.set_title_pixels(2000.);
    view.set_artist_pixels(40.);
    view.set_album_pixels(40.);
    let _ = view.window().take_snapshot().unwrap();
    assert!(view.get_song_visible_width() > 330.);
    view.hide().unwrap();
}

fn focus_reconcile_rows(count: usize) -> Vec<slint::language::StandardListViewItem> {
    (0..count)
        .map(|index| {
            let mut row = slint::language::StandardListViewItem::default();
            row.text = format!("Row {index}").into();
            row
        })
        .collect()
}
fn focus_reconcile_settle(view: &RowActionProbe) {
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
    }
}
fn focus_reconcile_key(view: &RowActionProbe, key: slint::platform::Key) {
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key.into() });
}
fn focus_reconcile_ctrl_end(view: &RowActionProbe) {
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    focus_reconcile_key(view, slint::platform::Key::End);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    focus_reconcile_settle(view);
}
#[test]
fn focus_reconcile_shrink_empty_regrow_preserves_selection_and_only_enter_activates() {
    drop(isolated_component());
    let view = RowActionProbe::new().unwrap();
    let rows = Rc::new(slint::VecModel::from(focus_reconcile_rows(0)));
    view.set_rows(ModelRc::from(rows.clone()));
    view.set_selected_index(2);
    let selected = Rc::new(RefCell::new(Vec::new()));
    let observed = selected.clone();
    view.on_selected(move |index| observed.borrow_mut().push(index));
    let activated = Rc::new(RefCell::new(Vec::new()));
    let observed = activated.clone();
    view.on_activated(move |index| observed.borrow_mut().push(index));
    view.show().unwrap();
    view.window()
        .set_size(slint::LogicalSize::new(460.0, 240.0));
    focus_reconcile_settle(&view);
    assert_eq!(view.get_focus_index(), -1);
    assert_eq!(view.get_focus_slot(), -1);
    view.invoke_focus_list();
    focus_reconcile_key(&view, slint::platform::Key::Return);
    assert_eq!(view.get_focus_index(), -1);
    assert_eq!(view.get_selected_index(), 2);
    assert!(selected.borrow().is_empty());
    assert!(activated.borrow().is_empty());
    rows.set_vec(focus_reconcile_rows(1000));
    focus_reconcile_settle(&view);
    assert_eq!(view.get_focus_index(), 0);
    assert_eq!(view.get_selected_index(), 2);
    assert!(selected.borrow().is_empty());
    assert!(activated.borrow().is_empty());
    focus_reconcile_ctrl_end(&view);
    assert_eq!(view.get_focus_index(), 999);
    assert_eq!(view.get_selected_index(), 2);
    let visible = view.get_visible_count();
    rows.set_vec(focus_reconcile_rows(100));
    focus_reconcile_settle(&view);
    assert_eq!(view.get_visible_count(), visible); // Same geometry and scrollbars.
    assert_eq!(view.get_focus_index(), 99);
    assert!(view.get_list_focused());
    assert!(view.get_focus_slot() >= 0);
    assert!(view.get_focus_slot() < view.get_visible_count());
    assert_eq!(view.get_selected_index(), 2);
    assert!(selected.borrow().is_empty());
    assert!(activated.borrow().is_empty());
    focus_reconcile_key(&view, slint::platform::Key::Return);
    assert_eq!(&*activated.borrow(), &[99]);
    assert_eq!(view.get_selected_index(), 99);
    activated.borrow_mut().clear();
    view.set_selected_index(2);
    rows.set_vec(focus_reconcile_rows(0));
    focus_reconcile_settle(&view);
    assert_eq!(view.get_focus_index(), -1);
    assert_eq!(view.get_focus_slot(), -1);
    focus_reconcile_key(&view, slint::platform::Key::Return);
    assert!(activated.borrow().is_empty());
    rows.set_vec(focus_reconcile_rows(100));
    focus_reconcile_settle(&view);
    assert_eq!(view.get_focus_index(), 0);
    assert_eq!(view.get_selected_index(), 2);
    assert!(selected.borrow().is_empty());
    assert!(activated.borrow().is_empty());
    focus_reconcile_key(&view, slint::platform::Key::Return);
    assert_eq!(&*activated.borrow(), &[0]);
    assert_eq!(view.get_selected_index(), 0);
    view.hide().unwrap();
}
#[test]
fn focus_reconcile_inactive_and_pointer_scrolled_lists_do_not_steal_focus_or_reveal() {
    drop(isolated_component());
    let view = RowActionProbe::new().unwrap();
    let rows = Rc::new(slint::VecModel::from(focus_reconcile_rows(1000)));
    view.set_rows(ModelRc::from(rows.clone()));
    view.set_selected_index(2);
    view.show().unwrap();
    view.window()
        .set_size(slint::LogicalSize::new(460.0, 240.0));
    view.invoke_focus_list();
    focus_reconcile_ctrl_end(&view);
    view.invoke_focus_other();
    rows.set_vec(focus_reconcile_rows(100));
    focus_reconcile_settle(&view);
    assert_eq!(view.get_focus_index(), 99);
    assert!(view.get_other_focused());
    assert!(!view.get_list_focused());
    assert_eq!(view.get_selected_index(), 2);
    rows.set_vec(focus_reconcile_rows(1000));
    view.invoke_focus_list();
    focus_reconcile_ctrl_end(&view);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(60.0, 50.0),
            delta_x: 0.0,
            delta_y: 100_000.0,
        });
    focus_reconcile_settle(&view);
    assert_eq!(view.get_first_row(), 0);
    let scroll = view.get_scroll_y();
    rows.set_vec(focus_reconcile_rows(100));
    focus_reconcile_settle(&view);
    assert_eq!(view.get_focus_index(), 99);
    assert_eq!(view.get_scroll_y(), scroll);
    assert_eq!(view.get_focus_slot(), -1); // Pointer viewport stays at the top.
    assert!(view.get_list_focused());
    assert_eq!(view.get_selected_index(), 2);
    view.hide().unwrap();
}
