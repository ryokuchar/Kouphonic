// GPL-3.0-only. Exact component geometry/pixels; no application or audio imports.
use slint::ComponentHandle;
use std::{cell::Cell, rc::Rc, time::Duration};

slint::slint! {
    export { Palette } from "std-widgets.slint";
    export { FocusPolicy } from "../../src/focus_policy.slint";
    import { Button } from "std-widgets.slint";
    import { SharedSongTable, SongArtwork, SongCell, SongRow } from "../../src/song_table.slint";
    import { SongPress } from "../../src/song_press.slint";
    import { ValueIntent } from "../../src/metadata_value.slint";
    import { QueueTrackEntry } from "../../src/queue_panel.slint";
    import { RepeatButton, QueueRepeat } from "../../src/repeat_button.slint";
    import { UiColors } from "../../src/workspace.slint";
    export component TableHarness inherits Window {
        preferred-width: 640px; preferred-height: 500px; default-font-family: "Segoe UI";
        min-width: 0px; min-height: 0px; max-width: 10000px; max-height: 10000px;
        in-out property <float> font-size: 14; default-font-size: root.font-size * 1px;
        in-out property <bool> detail;
        in-out property <bool> dynamic;
        in-out property <bool> linked-values;
        in-out property <int> selected:-1;
        in-out property <int> playing:-1;
        out property <float> leading:table.leading-width/1px;
        in-out property <bool> checked;
        in-out property <bool> retry;
        in-out property <bool> all-checked;
        in-out property <bool> selection-partial;
        in-out property <bool> selection-ready;
        in-out property <bool> selection-pending;
        in-out property <bool> checks-ready:true;
        in-out property <string> first-identity:"track-a";
        in-out property <string> scope: "scope-a";
        out property <float> row-height: table.row-height / 1px;
        out property <float> artwork-height: table.artwork-height / 1px;
        out property <float> artwork-width:table.artwork-box-width / 1px;
        out property <float> check-size:table.checkbox-face-size / 1px;
        out property <float> title-x:table.title-text-x / 1px;
        out property <float> title-header-x:table.title-header-text-x / 1px;
        out property <float> all-x:(table.select-all-rect.x + table.select-all-rect.width / 2) / 1px;
        out property <float> all-y:(table.select-all-rect.y + table.select-all-rect.height / 2) / 1px;
        in-out property <length> horizontal-offset;
        out property <length> vertical-offset: table.scroll-y;
        out property <float> body-height: table.visible-height / 1px;
        out property <float> footer-y: table.footer-rect.y / 1px;
        out property <float> footer-height: table.footer-rect.height / 1px;
        out property <string> footer-label: table.footer-label;
        callback begin(SongPress) -> string;
        callback consume(string,SongPress) -> SongPress;
        callback validate(SongPress) -> SongPress;
        callback retired() -> string;
        callback intent(SongPress);
        callback metadata-value(ValueIntent);
        callback retried;
        public function focus-all() { table.focus-select-all(); }
        public function invoke-all() { table.immediate-all(); }
        public function focus-first-row() { table.move-focus(0,false); table.focus-table(); }
        public function scroll-to(y:length) { table.scroll-to(y); }
        public function invoke-row-menu() { table.immediate-row(0,1,false); }
        table := SharedSongTable {
            width: parent.width; height: parent.height; detail: root.detail;
            current-item <=> root.selected;playing-index:root.playing;
            dynamic-fields:root.dynamic;
            field-columns:[{token:"title",label:"Title",left:0,width:120},{token:"artist",label:"Artist",left:120,width:120,linked:root.linked-values},{token:"album",label:"Album",left:240,width:120},{token:"custom",label:"Custom",left:360,width:120}];
            field-data:[{values:["Title","Artist","Album","Custom"],segments:[{}, {values:["A long synthetic artist name"]}],accessible-name:"Synthetic"},{values:["Second","Artist","Album","Custom"],accessible-name:"Second"}];
            model: [{text:"Synthetic 音楽"},{text:"Second"}];
            data: [{title:"Synthetic 音楽",artist:"Artist",album:"Album",date:"2026",accessible-name:"Synthetic 音楽"},{title:"Second",artist:"Artist",album:"Album",date:"2026",accessible-name:"Second"}];
            cells: [{identity:root.first-identity,ready:root.checks-ready,checked:root.checked},{identity:"track-b",ready:true}];
            scope: root.scope; display: "publication-a";
            content-x <=> root.horizontal-offset;
            has-checked: root.checked; footer-text: "1 checked";
            all-checked:root.all-checked; selection-partial:root.selection-partial; selection-ready:root.selection-ready; selection-pending:root.selection-pending;
            retry-visible: root.retry; retry-enabled: true;
            retry-requested => { root.retried(); }
            press-begin(intent) => { return root.begin(intent); }
            press-consume(ticket,intent) => { return root.consume(ticket,intent); }
            press-validate(intent) => { return root.validate(intent); }
            press-retired => { return root.retired(); }
            intent(intent,x,y) => { root.intent(intent); }
            metadata-value(intent) => { root.metadata-value(intent); }
        }
    }
    export component QueueHarness inherits Window {
        width: 240px; height: 400px; default-font-family: "Segoe UI";
        background: UiColors.surface;
        in-out property <float> font-size: 14; default-font-size: root.font-size * 1px;
        in-out property <bool> show-number: true;
        out property <float> row-height: first.height / 1px;
        out property <float> next-y: second.y / 1px;
        out property <float> line-height: metric.preferred-height / 1px;
        out property <float> number-width: first.number-rect.width / 1px;
        out property <float> number-natural-width: number-metric.preferred-width / 1px;
        out property <float> title-x: first.title-rect.x / 1px;
        out property <float> title-width: first.title-rect.width / 1px;
        out property <float> title-right: (first.title-rect.x + first.title-rect.width) / 1px;
        metric := Text { visible: false; text:"Ag"; }
        number-metric := Text { visible:false; text:"-888"; }
        first := QueueTrackEntry { x:0px; y:0px; width: parent.width; show-number: root.show-number; row-data:{token:"a",title:"Synthetic 音楽",relative-number:"-888",current:true}; }
        second := QueueTrackEntry { x:0px; y: first.height; width: parent.width; show-number: root.show-number; row-data:{token:"b",title:"Second",relative-number:"1"}; }
    }
    export component HeaderFocusHarness inherits Window {
        preferred-width:360px; preferred-height:400px; default-font-family:"Segoe UI";
        in-out property <float> font-size:14;
        default-font-size:root.font-size * 1px;
        in-out property <bool> detail;
        in-out property <bool> shown:true;
        in-out property <length> title-width:180px;
        in-out property <bool> enabled:true;
        in-out property <bool> ready:true;
        in-out property <bool> pending;
        in-out property <bool> all-checked;
        in-out property <bool> partial;
        in property <[StandardListViewItem]> items;
        in property <[SongRow]> rows;
        in property <[SongCell]> cells;
        in-out property <length> horizontal-offset;
        out property <float> all-left:table.select-all-rect.x / 1px;
        out property <float> all-right:(table.select-all-rect.x + table.select-all-rect.width) / 1px;
        out property <float> scroll-y:table.scroll-y / 1px;
        out property <int> focused-header:table.focused-header;
        out property <bool> header-visible:table.focused-header-visible;
        out property <float> title-x:table.title-text-x / 1px;
        out property <float> title-header-x:table.title-header-text-x / 1px;
        out property <float> leading-width:table.leading-width / 1px;
        out property <float> content-width:table.content-width / 1px;
        out property <float> visible-width:table.visible-width / 1px;
        callback validate(SongPress) -> SongPress;
        callback intent(SongPress);
        public function focus-header(index:int) { table.focus-header(index); }
        public function focus-all() { table.focus-select-all(); }
        public function scroll-to(y:float) { table.scroll-to(y * 1px); }
        public function invoke-all() { table.immediate-all(); }
        table := SharedSongTable {
            width:parent.width; height:parent.height;
            visible:root.shown;
            title-width:root.title-width;
            model:root.items; data:root.rows; cells:root.cells;
            detail:root.detail; enabled:root.enabled; scope:"scope-a"; display:"display-a";
            selection-ready:root.ready; selection-pending:root.pending;
            all-checked:root.all-checked; selection-partial:root.partial;
            content-x <=> root.horizontal-offset;
            press-validate(intent) => { return root.validate(intent); }
            intent(intent,x,y) => { root.intent(intent); }
        }
    }
    export component ArtworkHarness inherits Window {
        width: 100px; height: 100px; background: UiColors.surface;
        in-out property <image> artwork;
        out property <bool> fallback: art.fallback;
        art := SongArtwork { x:10px; y:10px; width:80px; height:80px; artwork:root.artwork; }
    }
    export component ControlHarness inherits Window {
        width: 200px; height: 80px;
        in-out property <bool> enabled: true;
        in-out property <QueueRepeat> mode;
        callback requested(QueueRepeat);
        public function focus-repeat() { repeat.focus-button(); }
        eq := Button { x:10px; y:10px; width:40px; height:40px; enabled:root.enabled; }
        repeat := RepeatButton { x:70px; y:10px; width:40px; height:40px; enabled:root.enabled; mode:root.mode; requested(mode) => { root.requested(mode); } }
    }
}

#[test]
fn continuity_table_hover_is_one_metadata_cell_and_pointer_keeps_logical_selection_without_frame() {
    use slint::platform::{Key, WindowEvent};
    platform();
    let view = TableHarness::new().unwrap();
    view.on_begin(|_| "ticket".into());
    view.on_consume(|_, intent| intent);
    view.on_validate(|intent| intent);
    view.on_retired(|| "boundary".into());
    let selected = view.as_weak();
    let calls = Rc::new(Cell::new(0));
    let seen = calls.clone();
    view.on_intent(move |intent| {
        seen.set(seen.get() + 1);
        if intent.action == 2 {
            selected.upgrade().unwrap().set_selected(intent.index);
        }
    });
    for dynamic in [false, true] {
        view.set_dynamic(dynamic);
        view.set_selected(-1);
        view.set_playing(0);
        show(&view, 900, 500);
        // Begin both presentations in pointer modality, including the reused view.
        let modality = view.global::<FocusPolicy>();
        modality.set_keyboard_focus_visible(false);
        view.invoke_focus_first_row();
        pointer(
            &view,
            view.get_leading() + 20.0,
            view.get_row_height() * 1.5,
            true,
        );
        pointer(
            &view,
            view.get_leading() + 20.0,
            view.get_row_height() * 1.5,
            false,
        );
        view.set_selected(-1);
        view.window().dispatch_event(WindowEvent::PointerExited);
        render(&view);
        let baseline = view.window().take_snapshot().unwrap();
        let row = view.get_row_height();
        let leading = view.get_leading();
        let y = (row + 5.0) as usize;
        let probe_x = if dynamic {
            leading + 100.0
        } else {
            leading + 150.0
        };
        view.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(leading + 20.0, row + row / 2.0),
        });
        render(&view);
        let hovered = view.window().take_snapshot().unwrap();
        let mut changes = 0;
        let title_end = if dynamic {
            leading + 120.0
        } else {
            leading + 180.0
        };
        for yy in row as usize..(row * 2.0) as usize {
            for x in 0..886usize {
                if baseline.as_slice()[yy * 900 + x] != hovered.as_slice()[yy * 900 + x] {
                    assert!(
                        (x as f32) >= leading && (x as f32) < title_end,
                        "hover escaped metadata cell: dynamic={dynamic} x={x} leading={leading} end={title_end}"
                    );
                    changes += 1;
                }
            }
        }
        assert!(changes > 100, "metadata hover must paint the cell");
        assert_ne!(
            baseline.as_slice()[y * 900 + probe_x as usize],
            hovered.as_slice()[y * 900 + probe_x as usize]
        );
        let columns = if dynamic {
            vec![(120.0, 120.0), (240.0, 120.0), (360.0, 120.0)]
        } else {
            vec![
                (180.0, 150.0),
                (330.0, 150.0),
                (480.0, 886.0 - leading - 480.0),
            ]
        };
        for (offset, width) in columns {
            let left = leading + offset;
            let right = left + width;
            view.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(left + 20.0, row + row / 2.0),
            });
            render(&view);
            let hovered = view.window().take_snapshot().unwrap();
            let mut changes = 0;
            for yy in row as usize..(row * 2.0) as usize {
                for x in 0..886usize {
                    if baseline.as_slice()[yy * 900 + x] != hovered.as_slice()[yy * 900 + x] {
                        assert!(
                            (x as f32) >= left && (x as f32) < right,
                            "field hover escaped cell: {dynamic} {offset} {x}"
                        );
                        changes += 1;
                    }
                }
            }
            assert!(changes > 100, "each metadata field must hover");
        }
        // Moving to either utility never applies this metadata background.
        for x in [row / 2.0, row * 1.5] {
            view.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, row + row / 2.0),
            });
            render(&view);
            let utility = view.window().take_snapshot().unwrap();
            assert_eq!(
                baseline.as_slice()[y * 900 + probe_x as usize],
                utility.as_slice()[y * 900 + probe_x as usize]
            );
        }
        modality.set_keyboard_focus_visible(true);
        view.invoke_focus_first_row();
        render(&view);
        let keyboard = view.window().take_snapshot().unwrap();
        let frame = (row as usize + 1) * 900 + 9;
        assert_ne!(
            baseline.as_slice()[frame],
            keyboard.as_slice()[frame],
            "keyboard focus remains visible"
        );
        for _ in 0..2 {
            modality.set_keyboard_focus_visible(false);
            pointer(&view, leading + 20.0, row + row / 2.0, true);
            pointer(&view, leading + 20.0, row + row / 2.0, false);
            view.window().dispatch_event(WindowEvent::PointerExited);
            render(&view);
            let clicked = view.window().take_snapshot().unwrap();
            assert_eq!(view.get_selected(), 0);
            assert_eq!(
                baseline.as_slice()[frame],
                clicked.as_slice()[frame],
                "pointer frame must clear even with existing focus"
            );
            assert_eq!(
                baseline.as_slice()[y * 900 + probe_x as usize],
                clicked.as_slice()[y * 900 + probe_x as usize],
                "clicked tint must clear while logical selection remains"
            );
            assert_eq!(
                baseline.as_slice()[(row as usize + 15) * 900 + 3],
                clicked.as_slice()[(row as usize + 15) * 900 + 3],
                "consumed-playing marker stays"
            );
        }
        modality.set_keyboard_focus_visible(true);
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::DownArrow.into(),
        });
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::DownArrow.into(),
        });
        render(&view);
        assert_eq!(view.get_selected(), 1);
        let keyboard = view.window().take_snapshot().unwrap();
        let nextframe = ((row * 2.0) as usize + 1) * 900 + 9;
        assert_ne!(
            baseline.as_slice()[nextframe],
            keyboard.as_slice()[nextframe],
            "keyboard frame dynamic={dynamic} row={row}"
        );
    }
    assert!(calls.get() >= 6);
}

#[test]
fn clipped_song_items_keep_scroll_on_click_and_remain_keyboard_operable() {
    use slint::platform::{Key, WindowEvent};
    use std::cell::RefCell;

    platform();
    let view = TableHarness::new().unwrap();
    view.set_dynamic(true);
    view.set_linked_values(true);
    view.on_begin(|_| "ticket".into());
    view.on_consume(|_, intent| intent);
    view.on_validate(|intent| intent);
    let rows = Rc::new(RefCell::new(Vec::new()));
    let seen = rows.clone();
    view.on_intent(move |intent| seen.borrow_mut().push((intent.index, intent.action)));
    let values = Rc::new(RefCell::new(Vec::new()));
    let seen = values.clone();
    view.on_metadata_value(move |intent| {
        seen.borrow_mut()
            .push((intent.row, intent.field, intent.ordinal));
    });
    let key = |key: Key| {
        view.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        view.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
        render(&view);
    };

    for detail in [false, true] {
        view.set_detail(detail);
        show(&view, 240, 145);
        let row_height = view.get_row_height();
        let y = 1.25 * row_height;
        let offsets = (-8.0, -row_height / 2.0);
        let scroll = || (view.get_horizontal_offset(), view.get_vertical_offset());
        let reset_scroll = || {
            view.set_horizontal_offset(offsets.0);
            view.invoke_scroll_to(offsets.1);
            render(&view);
            assert_eq!(scroll(), offsets);
        };
        let click = |x, expected_offsets| {
            pointer(&view, x, y, true);
            pointer(&view, x, y, false);
            render(&view);
            assert_eq!(scroll(), expected_offsets, "click at {x}, detail={detail}");
        };

        reset_scroll();
        click(view.get_leading() + 15.0, offsets);
        assert_eq!(rows.borrow().last(), Some(&(0, 2)));
        key(Key::Home);
        assert_eq!(view.get_vertical_offset(), 0.0);
        assert_eq!(view.get_horizontal_offset(), offsets.0);

        reset_scroll();
        click(12.0, offsets);
        let count = rows.borrow().len();
        assert_eq!(rows.borrow().last(), Some(&(0, 0)));
        key(Key::Space);
        assert_eq!(rows.borrow().len(), count + 1);
        assert_eq!(rows.borrow().last(), Some(&(0, 0)));

        view.invoke_focus_first_row();
        reset_scroll();
        let count = values.borrow().len();
        click(view.get_leading() + 128.0 + offsets.0 + 8.0, offsets);
        assert_eq!(values.borrow().len(), count + 1);
        assert_eq!(values.borrow().last(), Some(&(0, "artist".into(), 0)));
        key(Key::Return);
        assert_eq!(values.borrow().len(), count + 2);
        assert_eq!(values.borrow().last(), Some(&(0, "artist".into(), 0)));

        // Tab from the checkbox to a linked value that is horizontally clipped.
        view.invoke_scroll_to(0.0);
        render(&view);
        click(12.0, (offsets.0, 0.0));
        key(Key::Tab);
        let keyboard_scroll = scroll();
        assert!(keyboard_scroll.0 < offsets.0);
        assert_eq!(keyboard_scroll.1, 0.0);
        let count = values.borrow().len();
        key(Key::Return);
        assert_eq!(values.borrow().len(), count + 1);
        assert_eq!(values.borrow().last(), Some(&(0, "artist".into(), 0)));
    }
}

#[test]
fn repair_select_all_keyboard_reveals_leading_cell_without_changing_vertical_viewport() {
    use slint::{
        ModelRc, StandardListViewItem, VecModel,
        platform::{Key, WindowEvent},
    };
    use std::cell::RefCell;
    platform();
    let view = HeaderFocusHarness::new().unwrap();
    view.set_items(ModelRc::from(Rc::new(VecModel::from(
        (0..80)
            .map(|i| StandardListViewItem::from(format!("Synthetic {i}").as_str()))
            .collect::<Vec<_>>(),
    ))));
    view.set_rows(ModelRc::from(Rc::new(VecModel::from(
        (0..80)
            .map(|i| SongRow {
                title: format!("Synthetic {i}").into(),
                artist: "Artist".into(),
                album: "Album".into(),
                date: "2026".into(),
                accessible_name: format!("Synthetic {i}").into(),
            })
            .collect::<Vec<_>>(),
    ))));
    view.set_cells(ModelRc::from(Rc::new(VecModel::from(
        (0..80)
            .map(|i| SongCell {
                identity: format!("track-{i}").into(),
                ready: true,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    ))));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let sink = calls.clone();
    view.on_intent(move |intent| {
        sink.borrow_mut().push((
            intent.action,
            intent.checked,
            intent.scope.to_string(),
            intent.display.to_string(),
        ))
    });
    view.on_validate(|intent| intent);
    show(&view, 360, 400);
    let key = |value: Key| {
        let text: slint::SharedString = value.into();
        view.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        view.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        render(&view);
    };
    let shift_tab = || {
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
        key(Key::Tab);
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
        render(&view);
    };
    for detail in [false, true] {
        for font in [14.0, 40.0] {
            view.set_detail(detail);
            view.set_font_size(font);
            render(&view);
            view.invoke_scroll_to(-300.0);
            render(&view);
            let vertical = view.get_scroll_y();
            assert!(vertical < -100.0);
            view.invoke_focus_header(3);
            render(&view);
            assert_eq!(view.get_focused_header(), 3);
            assert!(view.get_header_visible());
            assert!(
                view.get_all_right() <= 0.5,
                "starting control must be fully clipped"
            );
            for expected in [2, 1, 0] {
                shift_tab();
                assert_eq!(view.get_focused_header(), expected);
                assert!(view.get_header_visible());
            }
            shift_tab();
            assert!(view.get_all_left() >= -0.5 && view.get_all_right() <= 360.5);
            assert!(
                (view.get_scroll_y() - vertical).abs() < 0.5,
                "header focus must preserve vertical scroll"
            );
            assert!((view.get_title_x() - view.get_title_header_x()).abs() < 0.5);
            let before = calls.borrow().len();
            key(Key::Space);
            assert_eq!(calls.borrow().len(), before + 1);
            assert_eq!(
                calls.borrow().last().unwrap(),
                &(10, false, "scope-a".into(), "display-a".into())
            );
            key(Key::Tab);
            assert_eq!(view.get_focused_header(), 0);
            assert!(view.get_header_visible());
            assert!((view.get_scroll_y() - vertical).abs() < 0.5);
            view.invoke_focus_header(3);
            render(&view);
            view.invoke_focus_all();
            render(&view);
            assert!(view.get_all_left() >= -0.5 && view.get_all_right() <= 360.5);
            assert!((view.get_scroll_y() - vertical).abs() < 0.5);
            view.set_all_checked(true);
            render(&view);
            let before = calls.borrow().len();
            view.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::Shift.into(),
            });
            key(Key::Space);
            view.window().dispatch_event(WindowEvent::KeyReleased {
                text: Key::Shift.into(),
            });
            assert_eq!(calls.borrow().len(), before + 1);
            assert!(calls.borrow().last().unwrap().1);
            view.set_all_checked(false);
            view.set_partial(true);
            render(&view);
            let before = calls.borrow().len();
            view.invoke_invoke_all();
            assert_eq!(
                calls.borrow().len(),
                before + 1,
                "AX-shared immediate path keeps current mixed authority"
            );
            assert!(!calls.borrow().last().unwrap().1);
            view.set_partial(false);
            view.set_pending(true);
            render(&view);
            view.invoke_focus_header(3);
            render(&view);
            let x = view.get_horizontal_offset();
            view.invoke_focus_all();
            render(&view);
            view.invoke_invoke_all();
            assert_eq!(calls.borrow().len(), before + 2,
                "a current header can supersede a pending selection");
            assert_ne!(view.get_horizontal_offset(), x);
            assert!(view.get_all_left() >= -0.5 && view.get_all_right() <= 360.5);
            view.invoke_focus_header(3);
            render(&view);
            let x = view.get_horizontal_offset();
            view.set_pending(false);
            view.set_ready(false);
            render(&view);
            view.invoke_focus_all();
            view.invoke_invoke_all();
            render(&view);
            assert_eq!(calls.borrow().len(), before + 2);
            assert_eq!(view.get_horizontal_offset(), x);
            view.set_ready(true);
            view.set_enabled(false);
            render(&view);
            view.invoke_focus_all();
            view.invoke_invoke_all();
            render(&view);
            assert_eq!(calls.borrow().len(), before + 2);
            assert_eq!(view.get_horizontal_offset(), x);
            view.set_enabled(true);
            render(&view);
            println!(
                "detail={detail} font={font} preserved_vertical={vertical} reverse/direct/forward/current-bit/mixed/refusal controls passed"
            );
        }
    }
    // Header focus must still pass through the host validator, never mint authority.
    view.on_validate(|_| SongPress::default());
    view.invoke_focus_all();
    render(&view);
    let before = calls.borrow().len();
    key(Key::Space);
    assert_eq!(calls.borrow().len(), before);
}

#[test]
fn repair_font_scaling_preserves_horizontal_data_anchor_and_manual_scroll() {
    use slint::{ModelRc, StandardListViewItem, VecModel};
    platform();
    let view = HeaderFocusHarness::new().unwrap();
    view.set_items(ModelRc::from(Rc::new(VecModel::from(
        (0..80)
            .map(|_| StandardListViewItem::from("Synthetic"))
            .collect::<Vec<_>>(),
    ))));
    view.set_rows(ModelRc::from(Rc::new(VecModel::from(
        (0..80)
            .map(|_| SongRow {
                title: "Synthetic".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                date: "2026".into(),
                accessible_name: "Synthetic".into(),
            })
            .collect::<Vec<_>>(),
    ))));
    view.set_cells(ModelRc::from(Rc::new(VecModel::from(
        (0..80)
            .map(|i| SongCell {
                identity: format!("t{i}").into(),
                ready: true,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    ))));
    view.set_title_width(820.0);
    show(&view, 600, 520);
    let close = |actual: f32, expected: f32| {
        assert!(
            (actual - expected).abs() < 0.5,
            "actual={actual}, expected={expected}"
        )
    };
    for detail in [false, true] {
        view.set_detail(detail);
        view.set_font_size(40.0);
        render(&view);
        view.invoke_scroll_to(-300.0);
        view.invoke_focus_header(0);
        render(&view);
        let vertical = view.get_scroll_y();
        let anchor = view.get_title_x();
        let old = view.get_horizontal_offset();
        assert!(old < -200.0);
        close(anchor, 8.0);
        view.set_shown(false);
        render(&view);
        view.set_font_size(14.0);
        render(&view);
        view.set_shown(true);
        render(&view);
        close(view.get_title_x(), anchor);
        close(view.get_title_header_x(), anchor);
        close(view.get_scroll_y(), vertical);
        close(view.get_horizontal_offset(), -view.get_leading_width());
        let pixels = view.window().take_snapshot().unwrap();
        let text_pixels = (2..36)
            .flat_map(|y| (2..590).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let p = pixels.as_slice()[(*y * pixels.width() + *x) as usize];
                p.r > 180 && p.g > 180 && p.b > 180
            })
            .count();
        assert!(
            text_pixels > 0,
            "Title header text remains rendered after font shrink"
        );
        // A manual interior offset is preserved through an unchanged-font turn.
        view.set_horizontal_offset(-400.0);
        render(&view);
        let anchor = view.get_title_x();
        for _ in 0..3 {
            view.set_font_size(14.0);
            render(&view);
            close(view.get_horizontal_offset(), -400.0);
        }
        view.set_font_size(40.0);
        render(&view);
        close(view.get_title_x(), anchor);
        close(view.get_scroll_y(), vertical);
        view.set_font_size(14.0);
        render(&view);
        close(view.get_horizontal_offset(), -400.0);
        close(view.get_title_x(), anchor);
        // Viewport-only resize does not compensate leading width a second time.
        view.window().set_size(slint::PhysicalSize::new(500, 520));
        render(&view);
        close(view.get_horizontal_offset(), -400.0);
        close(view.get_scroll_y(), vertical);
        view.window().set_size(slint::PhysicalSize::new(600, 520));
        render(&view);
        close(view.get_horizontal_offset(), -400.0);
        // Shrink at the real far-right bound: compensate BEFORE bounds clamping.
        view.set_font_size(40.0);
        render(&view);
        let right = (view.get_visible_width() - view.get_content_width()).min(0.0);
        view.set_horizontal_offset(right);
        render(&view);
        let anchor = view.get_title_x();
        view.set_font_size(14.0);
        render(&view);
        let right = (view.get_visible_width() - view.get_content_width()).min(0.0);
        close(view.get_horizontal_offset(), right);
        close(view.get_title_x(), anchor);
        close(view.get_scroll_y(), vertical);
        // Ordinary width expansion still performs the original bounds clamp.
        view.window().set_size(slint::PhysicalSize::new(900, 520));
        render(&view);
        close(
            view.get_horizontal_offset(),
            (view.get_visible_width() - view.get_content_width()).min(0.0),
        );
        close(view.get_scroll_y(), vertical);
        view.window().set_size(slint::PhysicalSize::new(600, 520));
        render(&view);
        // Left-edge intent stays at zero in either font direction.
        view.set_horizontal_offset(0.0);
        render(&view);
        view.set_font_size(40.0);
        render(&view);
        close(view.get_horizontal_offset(), 0.0);
        view.set_font_size(14.0);
        render(&view);
        close(view.get_horizontal_offset(), 0.0);
        close(view.get_scroll_y(), vertical);
        println!(
            "detail={detail}: hidden Title40->14 anchor preserved; manual/far-right/zero/viewport/vertical controls passed"
        );
    }
}

fn platform() -> Rc<Cell<Duration>> {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Platform(Rc<Cell<Duration>>);
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> Duration {
            self.0.get()
        }
    }
    let time = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Platform(time.clone()))).unwrap();
    time
}
fn render(view: &impl ComponentHandle) {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn show(view: &impl ComponentHandle, width: u32, height: u32) {
    view.window()
        .set_size(slint::PhysicalSize::new(width, height));
    view.show().unwrap();
    render(view);
}
fn snapshot(view: &impl ComponentHandle, name: &str) {
    use std::io::Write;
    if let Some(folder) = std::env::var_os("KOUPHONIC_POLISH_QA_DIR") {
        let folder = std::path::PathBuf::from(folder);
        assert!(
            folder.is_absolute()
                && folder.starts_with(std::env::current_dir().unwrap().join("dev/artifacts"))
        );
        let image = view.window().take_snapshot().unwrap();
        let mut file = std::io::BufWriter::new(
            std::fs::File::create_new(folder.join(format!("{name}.ppm"))).unwrap(),
        );
        write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
        for p in image.as_slice() {
            file.write_all(&[p.r, p.g, p.b]).unwrap();
        }
    }
}
fn pointer(view: &impl ComponentHandle, x: f32, y: f32, down: bool) {
    use slint::platform::{PointerEventButton, WindowEvent};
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
fn songs_and_detail_scale_artwork_and_keep_one_footer_at_all_sizes_and_widths() {
    platform();
    let view = TableHarness::new().unwrap();
    for detail in [false, true] {
        view.set_detail(detail);
        let mut previous = 0.;
        for size in [10., 14., 24., 40.] {
            view.set_font_size(size);
            for width in [640, 240] {
                show(&view, width, 500);
                view.set_checked(false);
                render(&view);
                let before = (
                    view.get_footer_y(),
                    view.get_footer_height(),
                    view.get_body_height(),
                );
                assert_eq!(view.get_footer_label(), "2 songs");
                snapshot(&view, &format!("table-unchecked-{detail}-{size}-{width}"));
                assert!(view.get_artwork_height() >= 22.);
                assert!((view.get_artwork_height() / view.get_row_height() - 0.8).abs() < 0.01);
                assert_eq!(view.get_artwork_height(), view.get_artwork_width());
                assert!((0.65..=0.70).contains(&(view.get_check_size() / view.get_row_height())));
                assert_eq!(view.get_title_x(), view.get_title_header_x());
                view.set_horizontal_offset(-30.);
                render(&view);
                assert_eq!(view.get_title_x(), view.get_title_header_x());
                view.set_horizontal_offset(0.);
                view.set_checked(true);
                render(&view);
                assert_eq!(
                    before,
                    (
                        view.get_footer_y(),
                        view.get_footer_height(),
                        view.get_body_height()
                    )
                );
                assert_eq!(view.get_footer_label(), "2 songs · 1 checked");
                snapshot(&view, &format!("table-{detail}-{size}-{width}"));
                println!(
                    "table detail={detail} font={size} width={width} row={} artwork={} footer_y={} footer_h={}",
                    view.get_row_height(),
                    view.get_artwork_height(),
                    view.get_footer_y(),
                    view.get_footer_height()
                );
            }
            assert!(view.get_row_height() > previous);
            previous = view.get_row_height();
        }
    }
}

#[test]
fn missing_artwork_uses_themed_svg_and_decoded_pixels_stay_unmodified() {
    platform();
    let view = ArtworkHarness::new().unwrap();
    view.global::<Palette>().set_color_scheme(slint::language::ColorScheme::Dark);
    show(&view, 100, 100);
    assert!(view.get_fallback());
    let fallback = view.window().take_snapshot().unwrap();
    assert!(
        fallback
            .as_slice()
            .iter()
            .any(|p| p.r == 200 && p.g == 199 && p.b == 200)
    );
    snapshot(&view, "artwork-fallback");
    let pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
        &[255u8, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0],
        2,
        2,
    );
    view.set_artwork(slint::Image::from_rgb8(pixels));
    render(&view);
    assert!(!view.get_fallback());
    let actual = view.window().take_snapshot().unwrap();
    let center = actual.as_slice()[50 * 100 + 50];
    assert_eq!((center.r, center.g, center.b), (255, 0, 0));
    snapshot(&view, "artwork-decoded");
}

#[test]
fn queue_rows_keep_only_eight_pixels_of_vertical_padding_and_fit_signed_numbers() {
    platform();
    let view = QueueHarness::new().unwrap();
    let mut previous = 0.;
    for font in [10., 14., 24., 40.] {
        view.set_font_size(font);
        show(&view, 240, 400);
        assert!((view.get_row_height() - view.get_line_height() - 8.).abs() < 0.5);
        assert_eq!(view.get_row_height(), view.get_next_y());
        assert!(view.get_row_height() > previous);
        previous = view.get_row_height();
        assert!(view.get_number_width() >= view.get_number_natural_width());
        assert!(view.get_title_width() > 40. && view.get_title_right() <= 240.);
        snapshot(&view, &format!("queue-{font}"));
        println!(
            "queue font={font} row={} line={} number={} title_x={} title_width={}",
            view.get_row_height(),
            view.get_line_height(),
            view.get_number_width(),
            view.get_title_x(),
            view.get_title_width()
        );
    }
    view.set_show_number(false);
    render(&view);
    assert_eq!(view.get_number_width(), 0.);
    assert_eq!(view.get_title_x(), 8.);
}

#[test]
fn dock_repeat_frame_matches_standard_eq_states_and_keeps_acknowledged_semantics() {
    use slint::platform::WindowEvent;
    let time = platform();
    let view = ControlHarness::new().unwrap();
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    let requests = Rc::new(Cell::new(0));
    let seen = requests.clone();
    view.on_requested(move |mode| {
        assert_eq!(mode, QueueRepeat::Queue);
        seen.set(seen.get() + 1);
    });
    show(&view, 200, 80);
    for (state, enabled, down) in [
        ("normal", true, false),
        ("hover", true, false),
        ("pressed", true, true),
        ("disabled", false, false),
    ] {
        view.set_enabled(enabled);
        if state != "normal" {
            view.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(20., 20.),
            });
        }
        if down {
            pointer(&view, 20., 20., true);
        }
        time.set(time.get() + Duration::from_millis(200));
        render(&view);
        let eq = view.window().take_snapshot().unwrap();
        if down {
            pointer(&view, 20., 20., false);
        }
        if state != "normal" {
            view.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(80., 20.),
            });
        }
        if down {
            pointer(&view, 80., 20., true);
        }
        time.set(time.get() + Duration::from_millis(200));
        render(&view);
        let repeat = view.window().take_snapshot().unwrap();
        // Compare frame pixels, excluding the repeat icon and focus border.
        for y in 13..16 {
            for x in 15..45 {
                assert_eq!(
                    eq.as_slice()[y * 200 + x],
                    repeat.as_slice()[y * 200 + x + 60],
                    "{state} {x},{y}"
                );
            }
        }
        snapshot(&view, &format!("control-{state}"));
        if down {
            pointer(&view, 80., 20., false);
        }
    }
    assert_eq!(requests.get(), 1); // only the enabled repeat release
    assert_eq!(view.get_mode(), QueueRepeat::Off); // request is not an acknowledgment
    pointer(&view, 80., 20., true);
    pointer(&view, 80., 20., false);
    assert_eq!(requests.get(), 1);
    view.set_enabled(true);
    view.invoke_focus_repeat();
    view.window().dispatch_event(WindowEvent::KeyPressed {
        text: slint::platform::Key::Space.into(),
    });
    view.window().dispatch_event(WindowEvent::KeyReleased {
        text: slint::platform::Key::Space.into(),
    });
    assert_eq!(requests.get(), 2);
}

#[test]
fn footer_pointer_capture_cannot_survive_scope_retirement() {
    platform();
    let view = TableHarness::new().unwrap();
    view.set_checked(true);
    view.set_selection_ready(true);
    let pressed = Rc::new(Cell::new(false));
    let begin = pressed.clone();
    view.on_begin(move |_| {
        begin.set(true);
        "ticket-a".into()
    });
    let current = view.as_weak();
    let capture = pressed.clone();
    view.on_consume(move |_, intent| {
        let view = current.upgrade().unwrap();
        if capture.replace(false) && intent.scope == view.get_scope() {
            intent
        } else {
            SongPress::default()
        }
    });
    let retire = pressed.clone();
    view.on_retired(move || {
        retire.set(false);
        "boundary".into()
    });
    let calls = Rc::new(Cell::new(0));
    let invoked = calls.clone();
    view.on_intent(move |_| invoked.set(invoked.get() + 1));
    show(&view, 640, 500);
    let y = view.get_footer_y() + view.get_footer_height() / 2.;
    pointer(&view, 620., y, true);
    assert!(pressed.get());
    view.set_scope("scope-b".into());
    render(&view);
    pointer(&view, 620., y, false);
    assert_eq!(calls.get(), 0);
    pointer(&view, 620., y, true);
    pointer(&view, 620., y, false);
    assert_eq!(calls.get(), 1);
}

#[test]
fn checked_actions_stay_visible_and_library_retry_keeps_its_position() {
    use std::cell::RefCell;
    platform();
    let view = TableHarness::new().unwrap();
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    view.set_selection_ready(true);
    view.set_retry(true);
    let retried = Rc::new(Cell::new(0));
    let calls = retried.clone();
    view.on_retried(move || calls.set(calls.get() + 1));
    let actions = Rc::new(RefCell::new(Vec::new()));
    let invoked = actions.clone();
    view.on_begin(|_| "footer-ticket".into());
    view.on_consume(|_, intent| intent);
    view.on_intent(move |intent| invoked.borrow_mut().push(intent.action));
    show(&view, 640, 500);
    let width = view.get_footer_height().min(44.);
    let y = view.get_footer_y() + view.get_footer_height() / 2.;
    let centers = [3., 2., 1.].map(|slot| 640. - (slot - 0.5) * width - (slot - 1.) * 4.);
    let retry_x = centers[0] - width - 4.;
    let icon_levels = || {
        let image = view.window().take_snapshot().unwrap();
        centers.map(|x| {
            let (x, y) = (x as usize, y as usize);
            (y - 9..=y + 9)
                .flat_map(|row| (x - 9..=x + 9).map(move |column| row * 640 + column))
                .map(|index| image.as_slice()[index].r)
                .max()
                .unwrap()
        })
    };
    let unchecked = icon_levels();
    view.set_checked(true);
    render(&view);
    let checked = icon_levels();
    for (disabled, enabled) in unchecked.into_iter().zip(checked) {
        assert!(disabled > 0x2c && disabled < enabled);
    }

    for (is_checked, expected) in [(true, &[4, 11, 12][..]), (false, &[][..])] {
        view.set_checked(is_checked);
        render(&view);
        for x in centers {
            pointer(&view, x, y, true);
            pointer(&view, x, y, false);
        }
        assert_eq!(actions.borrow().as_slice(), expected);
        actions.borrow_mut().clear();
        pointer(&view, retry_x, y, true);
        pointer(&view, retry_x, y, false);
    }
    assert_eq!(retried.get(), 2);
    assert_eq!(view.get_footer_label(), "2 songs");
}

#[test]
fn repair_select_all_uses_current_bit_and_retires_held_pointer_on_mixed_change() {
    use std::cell::RefCell;
    platform();
    let view = TableHarness::new().unwrap();
    let armed = Rc::new(Cell::new(false));
    let down = armed.clone();
    view.on_begin(move |intent| {
        println!("header begin {intent:?}");
        assert_eq!(intent.action, 10);
        assert!(!intent.checked);
        down.set(true);
        "all-ticket".into()
    });
    let receipt = armed.clone();
    view.on_consume(move |_, intent| {
        println!("header consume armed={} {intent:?}", receipt.get());
        if receipt.replace(false) {
            intent
        } else {
            SongPress::default()
        }
    });
    let retired = armed.clone();
    view.on_retired(move || {
        println!("header retired armed={}", retired.get());
        retired.set(false);
        "all-boundary".into()
    });
    let calls = Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    view.on_intent(move |intent| seen.borrow_mut().push((intent.action, intent.checked)));
    view.on_validate(|intent| intent);
    show(&view, 640, 500);
    view.invoke_invoke_all();
    assert!(
        calls.borrow().is_empty(),
        "unwired readiness stays disabled"
    );
    view.set_selection_ready(true);
    render(&view);
    let (x, y) = (view.get_all_x(), view.get_all_y());
    println!("header geometry {x},{y}");
    pointer(&view, x, y, true);
    view.set_selection_partial(true); // all-checked still false
    render(&view);
    pointer(&view, x, y, false);
    assert!(
        calls.borrow().is_empty(),
        "mixed publication cancels the old press"
    );
    pointer(&view, x, y, true);
    pointer(&view, x, y, false);
    assert_eq!(&*calls.borrow(), &[(10, false)]);
    view.set_all_checked(true);
    view.set_selection_partial(false);
    render(&view);
    view.invoke_focus_all();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Space.into(),
        });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Space.into(),
        });
    assert_eq!(&*calls.borrow(), &[(10, false), (10, true)]);
    view.set_selection_pending(true);
    render(&view);
    view.invoke_invoke_all();
    assert_eq!(&*calls.borrow(), &[(10, false), (10, true), (10, true)]);
    view.set_selection_ready(false);
    render(&view);
    view.invoke_invoke_all();
    assert_eq!(
        calls.borrow().len(),
        3,
        "a retired summary cannot issue a new intent"
    );
}

#[test]
fn repair_non_square_artwork_letterboxes_and_repeat_is_white_in_all_modes() {
    platform();
    let art = ArtworkHarness::new().unwrap();
    art.global::<Palette>().set_color_scheme(slint::language::ColorScheme::Dark);
    show(&art, 100, 100);
    for (w, h, edge) in [(2, 1, (50, 15)), (1, 2, (15, 50))] {
        let bytes = [255u8, 0, 0].repeat(w * h);
        let pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
            &bytes, w as u32, h as u32,
        );
        art.set_artwork(slint::Image::from_rgb8(pixels));
        render(&art);
        let image = art.window().take_snapshot().unwrap();
        let center = image.as_slice()[50 * 100 + 50];
        let margin = image.as_slice()[edge.1 * 100 + edge.0];
        assert_eq!((center.r, center.g, center.b), (255, 0, 0));
        assert_eq!((margin.r, margin.g, margin.b), (0x2c, 0x2b, 0x2c));
    }
    let controls = ControlHarness::new().unwrap();
    controls
        .global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    show(&controls, 200, 80);
    for mode in [QueueRepeat::Off, QueueRepeat::Queue, QueueRepeat::One] {
        controls.set_mode(mode);
        render(&controls);
        let image = controls.window().take_snapshot().unwrap();
        let icon: Vec<_> = (18..42)
            .flat_map(|y| (78..102).map(move |x| y * 200 + x))
            .map(|i| image.as_slice()[i])
            .collect();
        assert!(
            icon.iter().any(|p| (p.r, p.g, p.b) == (255, 255, 255)),
            "white {mode:?}"
        );
        assert!(
            !icon.iter().any(|p| (p.r, p.g, p.b) == (77, 192, 253)),
            "no accent {mode:?}"
        );
    }
}

#[test]
fn repair_single_row_menu_uses_current_identity_while_checkbox_projection_is_unknown() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use std::cell::RefCell;
    platform();
    // Match the current row-actions gesture. Keep the separate checkbox probe
    // below on the ordinary left-button helper.
    let menu_pointer = |view: &TableHarness, x: f32, y: f32, down: bool| {
        let position = slint::LogicalPosition::new(x, y);
        view.window().dispatch_event(WindowEvent::PointerMoved { position });
        view.window().dispatch_event(if down {
            WindowEvent::PointerPressed { position, button: PointerEventButton::Right }
        } else {
            WindowEvent::PointerReleased { position, button: PointerEventButton::Right }
        });
    };
    for detail in [false, true] {
        let view = TableHarness::new().unwrap();
        view.set_detail(detail);
        view.set_checks_ready(false);
        view.set_selection_pending(true);
        let receipt = Rc::new(RefCell::new(None::<SongPress>));
        let down = receipt.clone();
        view.on_begin(move |intent| {
            assert_eq!(intent.action, 1);
            assert!(intent.valid && !intent.identity.is_empty());
            *down.borrow_mut() = Some(intent);
            "single-row-ticket".into()
        });
        let accepted = receipt.clone();
        view.on_consume(move |ticket, intent| {
            let original = accepted.borrow_mut().take();
            if ticket == "single-row-ticket"
                && original.is_some_and(|p| {
                    p.identity == intent.identity
                        && p.index == intent.index
                        && p.scope == intent.scope
                        && p.display == intent.display
                        && p.action == intent.action
                })
            {
                intent
            } else {
                SongPress::default()
            }
        });
        let retired = receipt.clone();
        view.on_retired(move || {
            retired.borrow_mut().take();
            "single-row-boundary".into()
        });
        let current = view.as_weak();
        view.on_validate(move |intent| {
            let current = current.upgrade().unwrap();
            if intent.valid
                && intent.action == 1
                && intent.identity == current.get_first_identity()
                && intent.scope == current.get_scope()
            {
                intent
            } else {
                SongPress::default()
            }
        });
        let calls = Rc::new(RefCell::new(Vec::new()));
        let seen = calls.clone();
        view.on_intent(move |intent| {
            seen.borrow_mut()
                .push((intent.action, intent.identity.to_string()))
        });
        show(&view, 640, 500);
        let y = view.get_row_height() * 1.5;
        // Both the artwork and whitespace at the end of the title cell act on
        // this one row, despite unknown checkbox projection / pending bulk work.
        for x in [view.get_row_height() * 1.5, 240.] {
            menu_pointer(&view, x, y, true);
            menu_pointer(&view, x, y, false);
            menu_pointer(&view, x, y, false); // one receipt cannot be consumed twice
        }
        assert_eq!(
            &*calls.borrow(),
            &[(1, "track-a".into()), (1, "track-a".into())]
        );
        view.invoke_focus_first_row();
        let key = |key: Key| {
            view.window()
                .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
            view.window()
                .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
        };
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
        key(Key::F10);
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
        key(Key::Menu);
        view.invoke_invoke_row_menu(); // same immediate validator as AX default
        assert_eq!(
            calls.borrow().len(),
            5,
            "pointer/keyboard/immediate menu: detail={detail}"
        );
        key(Key::Space);
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
        key(Key::Space);
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
        pointer(&view, view.get_row_height() / 2., y, true);
        pointer(&view, view.get_row_height() / 2., y, false);
        assert_eq!(
            calls.borrow().len(),
            5,
            "unknown checks still block checkbox/Shift range"
        );
        menu_pointer(&view, 240., y, true);
        view.set_first_identity("replacement".into());
        render(&view);
        menu_pointer(&view, 240., y, false);
        assert_eq!(
            calls.borrow().len(),
            5,
            "recycled identity rejects the held press"
        );
        menu_pointer(&view, 240., y, true);
        menu_pointer(&view, 240., y, false);
        assert_eq!(calls.borrow().last(), Some(&(1, "replacement".into())));
        menu_pointer(&view, 240., y, true);
        view.set_scope("replacement-scope".into());
        render(&view);
        menu_pointer(&view, 240., y, false);
        assert_eq!(
            calls.borrow().len(),
            6,
            "scope retirement rejects the held press"
        );
        view.set_first_identity("".into());
        render(&view);
        menu_pointer(&view, 240., y, true);
        menu_pointer(&view, 240., y, false);
        view.invoke_invoke_row_menu();
        view.invoke_focus_first_row();
        key(Key::Menu);
        assert_eq!(
            calls.borrow().len(),
            6,
            "no current identity remains unavailable"
        );
        println!("SingleRow unknown-checkbox component controls passed: detail={detail}");
    }
}
