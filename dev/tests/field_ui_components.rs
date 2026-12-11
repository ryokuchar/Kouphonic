#[path = "ui_compact_revision.rs"]
mod compact_revision;
// GPL-3.0-only. Actual isolated components plus pure registry-intent adapter.
#[allow(dead_code)]
#[path = "../../src/ui/field_settings.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "../../src/ui/notification_binding.rs"]
mod notification_binding;
#[allow(dead_code)]
#[path = "../../src/ui/notifications.rs"]
mod notifications;
#[allow(dead_code)]
#[path = "../../src/ui/source_viewport.rs"]
mod source_viewport;
use adapter::*;
use kouphonic::library_fields::{FieldIcon, FieldId, FieldRegistry, NativeFamily, NativeSelector};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

slint::slint! {
    import { DelimiterSettings, DelimiterDraft } from "../../src/delimiter_settings.slint";
    import { ScrollView,LineEdit } from "std-widgets.slint";
    import { CollectionHorizontalRow } from "../../src/collection_overview.slint";
    import { CollectionDetailSurface } from "../../src/collection_detail.slint";
    import { PopupPolicy } from "../../src/popup_motion.slint";
    import { SearchFieldRow, SearchSettings } from "../../src/search_settings.slint";
    import { PlaylistButton } from "../../src/playlist_gestures.slint";
    import { FieldSettingsPanel, FieldSettingsEntry, FieldSettingsRow, FieldConfirmation } from "../../src/field_settings.slint";
    import { FieldEditor, FieldFamilyDraft } from "../../src/field_editor.slint";
    import { ContentPopupFrame, PopupText } from "../../src/popup_style.slint";
    import { SourcePanel, SourceRow } from "../../src/source_panel.slint";
    import { NotificationCenter, NotificationEntry, NotificationRow, LibraryMaintenanceAction } from "../../src/notification_center.slint";
    export component SourceHarness inherits Window {
        preferred-width:624px;preferred-height:441px;min-width:0px;min-height:0px;
        in-out property <int> count;
        in-out property <int> first;
        in-out property <string> catalog:"catalog-1";
        in-out property <string> rows-catalog:"catalog-1";
        in-out property <bool> busy;
        in property <[SourceRow]> rows;
        in-out property <float> font-size:14;
        default-font-size:root.font-size * 1px;
        out property <float> list-height:panel.list-height / 1px;
        out property <float> row-extent:panel.row-extent / 1px;
        out property <int> pending-focus:panel.pending-focus;
        out property <int> focused-index:panel.focused-index;
        out property <float> scroll-y:scroll.content-y / 1px;
        out property <float> focused-y:panel.focused-action-y / 1px;
        out property <float> focused-height:panel.focused-action-height / 1px;
        out property <int> reveal-count;
        callback demand(int,int,int);
        public function focus-row(index:int) { panel.focus-field(index); }
        scroll := ScrollView {
            width:parent.width;height:parent.height;content-width:self.visible-width;
            content-height:panel.preferred-height;horizontal-scrollbar-policy:always-off;
            panel := SourcePanel {
                width:scroll.visible-width;total-count:root.count;window-first:root.first;rows:root.rows;
                catalog:root.catalog;rows-catalog:root.rows-catalog;
                available:true;busy:root.busy;font-size:root.font-size * 1px;
                demand(first,count,focus) => { root.demand(first,count,focus); }
                reveal(y,h) => {
                    root.reveal-count+=1;
                    if y < scroll.absolute-position.y { scroll.content-y=min(0px,scroll.content-y + scroll.absolute-position.y - y); }
                    else if y+h > scroll.absolute-position.y+scroll.visible-height { scroll.content-y=max(min(0px,scroll.visible-height - scroll.content-height),scroll.content-y - (y + h - scroll.absolute-position.y - scroll.visible-height)); }
                }
            }
        }
    }
    export component NotificationTraversalHarness inherits Window {
        width:624px;height:441px;
        in property <[NotificationRow]> rows;
        out property <string> copied-token;
        out property <string> dismissed-id;
        out property <float> scroll-y:center.scroll-y / 1px;
        out property <float> viewport-top:center.viewport-top / 1px;
        out property <float> viewport-height:center.viewport-height / 1px;
        out property <float> focused-top:center.focused-top / 1px;
        out property <float> focused-height:center.focused-height / 1px;
        out property <string> focus-id:center.focus-id;
        out property <int> focus-slot:center.focus-control-slot;
        out property <int> reveal-count:center.reveal-count;
        public function focus-notification(index:int,slot:int) { center.focus-notification(index,slot); }
        center := NotificationCenter {
            width:parent.width;client-height:root.height;rows:root.rows;
            copy(token) => {root.copied-token=token;}
            dismiss(id) => { root.dismissed-id=id; }
        }
    }
    export component NoticeHarness inherits Window {
        preferred-width:624px;preferred-height:441px;min-width:0px;min-height:0px;
        in property <[NotificationRow]> rows;
        in property <string> message:"Captured error";
        in property <string> action;
        in property <bool> settings;
        in property <float> font-size:14;
        default-font-size:root.font-size * 1px;
        out property <float> notice-height:center.height / 1px;
        out property <float> message-x:entry.message-x / 1px;
        out property <float> message-width:entry.message-width / 1px;
        out property <float> message-viewport:entry.text-rect.width / 1px;
        callback copied(string);
        callback dismiss(string);
        callback applied;
        public function focus-error() { entry.focus-entry(); }
        public function focus-action() { entry.focus-control(1); }
        entry := NotificationEntry {
            y: 240px; width: parent.width;
            reading:root.settings;
            row-data: {id:"capture",generation:"7",text:root.message,error:true,action:root.action,
                settings:root.settings,fixed-height:root.settings};
            copy(token) => {root.copied(token);}
            dismiss(id) => { root.dismiss(id); }
            action(id,token) => { root.applied(); }
        }
        center := NotificationCenter {
            width: parent.width; rows:root.rows; client-height:root.height; reading:root.settings;
            copy(token) => {root.copied(token);}
        }
        LibraryMaintenanceAction { y:center.height;width:parent.width;available:true; }
    }

    export component DelimiterHarness inherits Window {
        width: 624px; height: 650px;
        in-out property <float> font-size: 14;
        default-font-size: root.font-size * 1px;
        in property <[DelimiterDraft]> rows;
        in property <string> revision;
        in property <string> error;
        callback edited(string,string,string);
        callback removed(string,string);
        callback add(string);
        callback commit(string,string);
        public function focus-row(index:int) { panel.focus-row(index); }
        public function focus-add() { panel.focus-add(); }
        panel := DelimiterSettings {
            width:parent.width; rows:root.rows;revision:root.revision;validation:root.error;available:true;
            edited(token,text,revision)=>{root.edited(token,text,revision);}
            request-delete(token,label,revision)=>{root.removed(token,revision);}
            add(revision)=>{root.add(revision);}
            commit(token,revision)=>{root.commit(token,revision);}
        }
    }
    export component EditorHarness inherits Window {
        preferred-width: 640px; preferred-height: 680px;
        min-width: 0px; min-height: 0px; max-width: 10000px; max-height: 10000px;
        default-font-size: root.font-size * 1px;
        in-out property <float> font-size: 14;
        in-out property <bool> busy;
        in-out property <bool> readback-available;
        in-out property <string> name: "Artist 音楽";
        in-out property <string> error;
        in-out property <int> icon-index;
        in property <[FieldFamilyDraft]> families;
        in-out property <bool> split-values;
        in-out property <bool> split-locked;
        callback split-edited(bool);
        out property <bool> can-save: editor.can-save;
        out property <bool> name-focused: editor.name-focused;
        out property <bool> cancel-focused: editor.cancel-focused;
        out property <float> footer-top: editor.footer-top / 1px;
        out property <float> footer-bottom: editor.footer-bottom / 1px;
        out property <float> body-width: editor.body-width / 1px;
        callback commit;
        callback cancel;
        callback readback;
        callback candidates(int,string);
        callback family-moved(int,int);
        public function focus-first() { editor.focus-first(); }
        public function focus-cancel() { editor.focus-cancel(); }
        public function focus-candidates(family: int) { editor.focus-candidates(family); }
        public function submit() { editor.submit(); }
        public function dismiss() { editor.dismiss(); }
        editor := FieldEditor {
            width: parent.width; height: parent.height; name: root.name;
            busy: root.busy; readback-available: root.readback-available; error: root.error; families: root.families;
            icon-index: root.icon-index;
            split-values:root.split-values;split-locked:root.split-locked;
            split-edited(value)=>{root.split-edited(value);}
            name-edited(value) => { root.name = value; }
            icon-edited(value) => { root.icon-index = value; }
            candidates-edited(family,value) => { root.candidates(family,value); }
            family-moved(index,delta) => { root.family-moved(index,delta); }
            commit => { root.commit(); } cancel => { root.cancel(); }
            readback => { root.readback(); }
        }
    }
    export component RowHarness inherits Window {
        width: 900px; height: 100px;
        in-out property <string> revision: "revision-1";
        in-out property <bool> locked;
        in-out property <string> token: "2";
        out property <bool> column-checked: row.column-checked;
        out property <bool> sidebar-checked: row.sidebar-checked;
        out property <bool> edit-enabled: row.edit-enabled;
        callback moved(int);
        callback songs(bool);
        out property <bool> dragging: row.dragging;
        out property <float> handle-x: row.handle-x / 1px;
        out property <float> handle-y: row.handle-y / 1px;
        out property <float> row-height: row.row-height / 1px;
        public function focus-row() { row.focus-row(); }
        public function begin(y: float) { row.drag-begin(y * 1px); }
        public function end(y: float) { row.drag-end(y * 1px); }
        row := FieldSettingsEntry {
            width: parent.width; row-data: { token:root.token,name:"Artist",songs:true,sidebar:true,icon-index:1,locked:root.locked };
            index: 2; count: 5; revision: root.revision;
            move(value) => { root.moved(value); } songs(value) => { root.songs(value); }
        }
    }
    export component PanelHarness inherits Window {
        preferred-width: 780px; preferred-height: 600px;
        min-width: 0px; min-height: 0px; max-width: 10000px; max-height: 10000px;
        in property <[FieldSettingsRow]> rows;
        in-out property <float> font-size: 14;
        default-font-size: root.font-size * 1px;
        out property <float> footer-bottom: panel.footer-bottom / 1px;
        out property <float> body-height: panel.body-height / 1px;
        out property <float> scroll-height: scroll.content-height / 1px;
        out property <float> actions-viewport:panel.actions-viewport-width / 1px;
        out property <float> actions-content:panel.actions-content-width / 1px;
        out property <float> actions-scroll:panel.actions-scroll-x / 1px;
        out property <float> add-x:panel.add-action-rect.x / 1px;
        out property <float> add-y:panel.add-action-rect.y / 1px;
        out property <float> add-width:panel.add-action-rect.width / 1px;
        out property <float> reset-x:panel.reset-action-rect.x / 1px;
        out property <float> reset-y:panel.reset-action-rect.y / 1px;
        out property <float> reset-width:panel.reset-action-rect.width / 1px;
        out property <bool> add-focused:panel.add-focused;
        out property <bool> reset-focused:panel.reset-focused;
        public function focus-add() {panel.focus-add();}
        public function focus-reset() {panel.focus-last();}
        in-out property <string> revision: "registry-1";
        out property <bool> modal-shown: modal.shown;
        out property <bool> cancel-focused: modal.cancel-focused;
        callback deleted(string,string);
        callback reset(string);
        public function open-delete() { modal.open-delete("2","Artist",root.revision); }
        public function open-reset() { modal.open-reset(); }
        public function submit() { modal.submit(); }
        scroll := ScrollView {
            width: parent.width; height: parent.height; content-width: self.visible-width;
            content-height: panel.body-height;
            panel := FieldSettingsPanel {
            width: scroll.visible-width; rows: root.rows;
            font-size: root.font-size * 1px; available: true; revision:root.revision;
            request-delete(token,label,rev) => { modal.open-delete(token,label,rev); }
            request-reset => { modal.open-reset(); }
            }
        }
        modal := FieldConfirmation {
            width: parent.width; height: parent.height; revision: root.revision;
            deleted(token,rev) => { root.deleted(token,rev); } reset(rev) => { root.reset(rev); }
        }
    }
    export component SearchRowKeyHarness inherits Window {
        preferred-width:212px;preferred-height:120px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        in-out property <string> value:"abcdef";
        out property <float> scroll-x:lane.scroll-x / 1px;
        out property <bool> edit-focused:edit.has-focus;
        out property <string> group-label:lane.label;
        public function focus-edit() {lane.reveal(edit.x,edit.width);edit.focus();}
        lane := CollectionHorizontalRow {
            width:parent.width;minimum-content-width:700px;row-height:44px;label:"Collection search";text-edit-focused:edit.has-focus;
            PlaylistButton {x:0px;y:0px;width:80px;height:44px;label:"Back";}
            edit := LineEdit {x:88px;y:0px;width:400px;height:44px;text<=>root.value;}
            PlaylistButton {x:496px;y:0px;width:120px;height:44px;label:"Search";}
        }
    }
    export component ContentWidthHarness inherits Window {
        min-width: 0px; min-height: 0px;
        default-font-size: 14px;
        in property <[string]> samples;
        in property <length> sample-minimum-height;
        out property <length> popup-width: popup.surface-width;
        out property <length> initial-text-height: initial.preferred-height;
        out property <length> selected-text-height: selected.preferred-height;
        initial := PopupText { visible: false; width: 300px; text: root.samples[0]; }
        selected := PopupText { visible: false; width: max(0px,popup.surface-width - 40px); text: root.samples[0]; }
        popup := ContentPopupFrame {
            width: parent.width; height: parent.height;
            popup-open: true; opening-speed: 3;
            minimum-surface-width: 340px;
            wrap-count: root.samples.length;
            wrap-line(index) => {
                return { text: root.samples[index], inset: 0px, minimum-height: root.sample-minimum-height };
            }
        }
    }
    export component SearchLayoutHarness inherits Window {
        preferred-width: 624px; preferred-height: 441px;
        min-width: 0px; min-height: 0px;
        in property <length> font-size: 14px;
        default-font-size: root.font-size;
        in property <[SearchFieldRow]> fields;
        in-out property <bool> popup-shown;
        in property <length> popup-minimum-width: 300px;
        in property <bool> superseded;
        out property <bool> popup-presented: settings.visible;
        in-out property <int> background-wheels;
        out property <length> table-top: detail.content-rect.y;
        out property <length> scroll-y: settings.scroll-y;
        out property <length> heading-inset: settings.heading-inset;
        out property <length> library-bottom: settings.library-rect.y + settings.library-rect.height;
        out property <length> library-width: settings.library-rect.width;
        out property <length> library-x: settings.library-rect.x;
        out property <length> library-height: settings.library-rect.height;
        out property <length> popup-width: settings.surface-width;
        out property <float> close-x: settings.close-rect.x / 1px;
        out property <float> close-y: settings.close-rect.y / 1px;
        out property <float> close-width: settings.close-rect.width / 1px;
        out property <float> close-height: settings.close-rect.height / 1px;
        callback dismissed(bool);
        init => { PopupPolicy.allowed = false; }
        public function allow-motion() { PopupPolicy.allowed = true; }
        public function open() { root.popup-shown = true; settings.focus-initial(); }
        detail := CollectionDetailSurface {
            width: parent.width; height: parent.height;
            show-back: false; search-enabled: true; search-context: "search";
        }
        TouchArea {
            width: parent.width; height: parent.height;
            scroll-event(event) => { root.background-wheels += 1; return accept; }
        }
        settings := SearchSettings {
            width: parent.width; height: parent.height;
            minimum-surface-width: root.popup-minimum-width;
            shown: root.popup-shown; enabled: root.popup-shown; rows: root.fields;
            superseded: root.superseded;
            dismissed(jump) => { root.popup-shown = false; root.dismissed(jump); }
        }
    }
}

#[test]
fn content_popup_width_rewards_fewer_rendered_lines_and_bounds_outliers() {
    platform();
    let view = ContentWidthHarness::new().unwrap();
    let samples = Rc::new(VecModel::from(vec!["Short text".into()]));
    view.set_samples(ModelRc::from(samples.clone()));
    render(&view, 1000, 480);
    assert_eq!(view.get_popup_width(), 340.);
    let line_height = view.get_initial_text_height();

    samples.set_row_data(0, "W".repeat(600).into());
    settle(&view);
    assert_eq!(view.get_popup_width(), 340.);

    let line = "Choose the fields that appear in your library and search results.";
    samples.set_row_data(0, line.into());
    samples.push(line.into());
    samples.push(line.into());
    settle(&view);
    assert!(
        view.get_popup_width() > 340. && view.get_selected_text_height() < view.get_initial_text_height(),
        "width {}, height {} → {}", view.get_popup_width(), view.get_initial_text_height(), view.get_selected_text_height(),
    );

    view.set_sample_minimum_height(view.get_initial_text_height());
    settle(&view);
    assert_eq!(view.get_popup_width(), 340., "wrapped text does not increase the row height");
    view.set_sample_minimum_height(0.);

    let paragraph = "Read the selected metadata and its original source in the Details view. ".repeat(6);
    samples.set_vec(vec![paragraph.into(); 6]);
    settle(&view);
    assert!(view.get_popup_width() > 340., "long paragraphs still earn width");
    assert!(view.get_selected_text_height() > 3. * line_height);
    assert!(view.get_selected_text_height() < view.get_initial_text_height());

    render(&view, 390, 480);
    assert_eq!(view.get_popup_width(), 318.);
    view.hide().unwrap();
}

#[test]
fn search_popup_width_tracks_measured_controls_and_caps_a_long_field() {
    platform();
    let view = SearchLayoutHarness::new().unwrap();
    let field = |label: &str| SearchFieldRow { token: "title".into(), label: label.into(), checked: true };
    let fields = Rc::new(VecModel::from(vec![field("Title")]));
    view.set_fields(ModelRc::from(fields.clone()));
    render(&view, 800, 441);
    view.invoke_open();
    settle(&view);

    let width = || view.get_popup_width();
    let short_width = width();
    let link_width = view.get_library_width();
    assert!((300. ..=360.).contains(&short_width), "short popup width: {short_width}");
    assert!((view.get_close_x() * 2. + view.get_close_width() - 800.).abs() < 0.5);
    assert!((view.get_close_y() + view.get_close_height() - 425.).abs() < 0.5);
    render(&view, 1280, 441);
    assert!((width() - short_width).abs() < 0.5, "short content stays compact");
    render(&view, 1800, 441);
    assert!((width() - short_width).abs() < 0.5, "a wide host does not inflate short content");
    render(&view, 800, 441);
    if std::env::var_os("KOUPHONIC_FIELDS_RENDER_ROOT").is_some() {
        field_frame(&view, "search-popup-short-field");
    }

    fields.set_row_data(0, field("WWWWWWWWWWWWWWWWWWWW"));
    fields.push(field("WWWWWWWWWWWWWWWWWWW雪"));
    fields.push(field("WWWWWWWWWWWWWWWWWWW音"));
    fields.push(field("WWWWWWWWWWWWWWWWWWW楽"));
    settle(&view);
    assert!(width() > short_width + 1., "a wider field should influence the measured width");
    assert!((view.get_library_width() - link_width).abs() < 0.5);
    assert!(view.get_library_width() < view.get_close_width());
    let inset = (width() * 0.05).clamp(8., 20.);
    assert!((view.get_library_x() - view.get_close_x() - (20. - inset)).abs() < 0.5);

    fields.set_vec(vec![field(&"LongField名".repeat(24))]);
    settle(&view);
    assert!(width() < short_width + 64., "a long field should wrap in a compact popup");
    assert!((view.get_library_width() - link_width).abs() < 0.5);
    if std::env::var_os("KOUPHONIC_FIELDS_RENDER_ROOT").is_some() {
        field_frame(&view, "search-popup-long-field");
    }

    view.set_font_size(40.);
    settle(&view);
    assert!(width() > short_width && width() <= 480.);
    let large_library_height = view.get_library_height();
    view.set_popup_minimum_width(480.);
    settle(&view);
    assert_eq!(width(), 480.);
    assert_eq!(view.get_library_height(), large_library_height, "the chosen width must not add a line to the Library fields action");
    view.set_popup_minimum_width(300.);
    render(&view, 280, 441);
    assert!((width() - (280. - 72.)).abs() < 0.5);
    assert!(view.get_library_width() <= view.get_close_width() + 0.5);
    assert!((view.get_close_y() + view.get_close_height() - 425.).abs() < 0.5);
    view.hide().unwrap();
}

#[test]
fn search_layout_scales_and_keeps_close_reachable_at_both_scroll_extents() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    platform();
    let view = SearchLayoutHarness::new().unwrap();
    view.set_fields(ModelRc::new(VecModel::from(
        (0..33).map(|index| SearchFieldRow {
            token: index.to_string().into(),
            label: format!("Library field {}", index + 1).into(),
            checked: index == 0,
        }).collect::<Vec<_>>()
    )));
    let dismissals = Rc::new(RefCell::new(Vec::new()));
    let seen = dismissals.clone();
    view.on_dismissed(move |jump| seen.borrow_mut().push(jump));
    render(&view, 624, 441);
    let close = |x| {
        let position = slint::LogicalPosition::new(x, view.get_close_y() + view.get_close_height() / 2.);
        view.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
        view.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        settle(&view);
        assert!(!view.get_popup_shown());
    };
    let mut previous_table_top = 0.;
    let mut previous_scroll = 0.;
    for font in [10., 14., 40.] {
        view.set_font_size(font);
        view.invoke_open();
        settle(&view);
        let table_top = view.get_table_top();
        if font < 40. {
            assert!(table_top < 4. + 44. + 8.);
        } else {
            assert!(table_top > previous_table_top);
        }
        previous_table_top = table_top;
        assert!((200. ..=440.).contains(&view.get_close_width()));
        assert_eq!(view.get_scroll_y(), 0.);
        assert!((16. ..=20.).contains(&view.get_heading_inset()));
        close(view.get_close_x() + 4.);
        view.invoke_open();
        settle(&view);
        let footer_y = view.get_close_y();
        view.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(300., 180.), delta_x: 0., delta_y: -100_000.,
        });
        settle(&view);
        assert!(view.get_scroll_y() < previous_scroll);
        previous_scroll = view.get_scroll_y();
        assert_eq!(view.get_close_y(), footer_y);
        assert!((footer_y - view.get_library_bottom() - 12.).abs() < 0.5);
        close(view.get_close_x() + view.get_close_width() - 4.);
    }
    assert_eq!(&*dismissals.borrow(), &[false; 6]);

    view.invoke_open();
    settle(&view);
    view.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Shift.into() });
    key(&view, Key::Tab);
    key(&view, Key::Tab);
    view.window().dispatch_event(WindowEvent::KeyReleased { text: Key::Shift.into() });
    key(&view, Key::Return);
    assert_eq!(dismissals.borrow().last(), Some(&true));

    view.invoke_open();
    settle(&view);
    view.invoke_allow_motion();
    view.set_popup_shown(false);
    slint::platform::update_timers_and_animations();
    assert!(view.get_popup_presented());
    let scroll_y = view.get_scroll_y();
    let before = view.get_background_wheels();
    view.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(300., 180.), delta_x: 0., delta_y: -40.,
    });
    assert_eq!(view.get_background_wheels(), before + 1);
    assert_eq!(view.get_scroll_y(), scroll_y);
    view.set_superseded(true);
    slint::platform::update_timers_and_animations();
    assert!(!view.get_popup_presented());
    view.hide().unwrap();
}

#[test]
fn layout_released_inline_field_actions_keep_width_and_reveal_both_directions() {
    platform();
    let view = PanelHarness::new().unwrap();
    for font in [10., 14., 40.] {
        view.set_font_size(font);
        for width in [120, 212, 362, 624] {
            render(&view, width, 700);
            assert!((view.get_add_y() - view.get_reset_y()).abs() < 0.5);
            assert!(view.get_add_width() > 0. && view.get_reset_width() > 0.);
            let natural_sum = view.get_add_width() + view.get_reset_width();
            assert!(view.get_actions_content() >= natural_sum);
            view.invoke_focus_reset();
            settle(&view);
            if view.get_reset_width() <= view.get_actions_viewport() {
                assert!(
                    view.get_reset_x() >= -0.5
                        && view.get_reset_x() + view.get_reset_width()
                            <= view.get_actions_viewport() + 0.5
                );
            } else {
                assert!(view.get_reset_x().abs() < 0.5);
            }
            view.invoke_focus_add();
            settle(&view);
            assert!(
                view.get_add_x().abs() < 0.5,
                "font={font} width={width} add={} reset={} scroll={} viewport={} content={}",
                view.get_add_x(),
                view.get_reset_x(),
                view.get_actions_scroll(),
                view.get_actions_viewport(),
                view.get_actions_content()
            );
            if natural_sum > view.get_actions_viewport() {
                assert!(view.get_actions_content() > view.get_actions_viewport());
            }
        }
    }
    view.set_font_size(40.);
    render(&view, 212, 700);
    view.invoke_focus_add();
    settle(&view);
    assert!(view.get_add_focused());
    key(&view, slint::platform::Key::Tab);
    settle(&view);
    assert!(view.get_reset_focused(), "Tab must reach Reset after Add");
    assert!(
        !view.get_modal_shown(),
        "Focus/reveal must not activate Reset"
    );
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Shift.into(),
        });
    key(&view, slint::platform::Key::Tab);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Shift.into(),
        });
    settle(&view);
    assert!(view.get_add_focused(), "Shift+Tab must return to Add");
    key(&view, slint::platform::Key::End);
    settle(&view);
    assert!(view.get_actions_scroll() < 0.);
    key(&view, slint::platform::Key::Home);
    settle(&view);
    assert!(view.get_actions_scroll().abs() < 0.5);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Alt.into(),
        });
    key(&view, slint::platform::Key::RightArrow);
    settle(&view);
    assert!(view.get_actions_scroll() < 0.);
    key(&view, slint::platform::Key::LeftArrow);
    settle(&view);
    assert!(view.get_actions_scroll().abs() < 0.5);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Alt.into(),
        });
    key(&view, slint::platform::Key::Tab);
    settle(&view);
    assert!(
        view.get_add_focused(),
        "Tab resumes at Add from the panning row background"
    );
    key(&view, slint::platform::Key::Tab);
    settle(&view);
    assert!(view.get_reset_focused());
    key(&view, slint::platform::Key::Return);
    settle(&view);
    assert!(
        view.get_modal_shown(),
        "Only explicit Return opens Reset confirmation"
    );
    key(&view, slint::platform::Key::Escape);
    settle(&view);
    assert!(!view.get_modal_shown());
    view.hide().unwrap();
    let search = SearchRowKeyHarness::new().unwrap();
    render(&search, 212, 120);
    search.invoke_focus_edit();
    settle(&search);
    assert!(search.get_edit_focused());
    assert_eq!(search.get_group_label(), "Collection search");
    let before = search.get_scroll_x();
    search
        .window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Alt.into(),
        });
    key(&search, slint::platform::Key::LeftArrow);
    key(&search, slint::platform::Key::RightArrow);
    search
        .window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Alt.into(),
        });
    settle(&search);
    assert_eq!(
        search.get_scroll_x(),
        before,
        "Unhandled edit shortcuts must not pan the row"
    );
    key(&search, slint::platform::Key::Home);
    type_text(&search, "X");
    key(&search, slint::platform::Key::End);
    type_text(&search, "Y");
    settle(&search);
    assert_eq!(search.get_value(), "XabcdefY");
    assert_eq!(
        search.get_scroll_x(),
        before,
        "Caret Home/End stays inside the edit"
    );
    search.hide().unwrap();
}

fn editor() -> FieldSettingsEditor {
    FieldSettingsEditor::new(FieldRegistry::default()).unwrap()
}
fn ack(editor: &mut FieldSettingsEditor, request: &SaveRequest) {
    assert!(editor.durable(request.request_id, &request.draft));
}
#[test]
fn all_icon_choices_keep_cancel_failure_and_exact_save_fences() {
    let mut e = editor();
    for (index, icon) in ICONS.into_iter().enumerate() {
        assert_eq!(icon_index(icon), index);
        let baseline = e.saved().clone();
        e.open(FieldId::TITLE).unwrap();
        e.edit(|p| p.definition.icon = icon).unwrap();
        e.cancel().unwrap();
        assert_eq!(e.saved(), &baseline);
        e.open(FieldId::TITLE).unwrap();
        e.edit(|p| p.definition.icon = icon).unwrap();
        let request = e.commit(index as u64 * 2 + 1).unwrap();
        assert_eq!(request.draft.extraction_revision, baseline.extraction_revision);
        assert!(e.failed(request.request_id, "Synthetic save denial"));
        assert_eq!(e.saved(), &baseline);
        assert_eq!(e.popup.as_ref().unwrap().definition.icon, icon);
        let request = e.commit(index as u64 * 2 + 2).unwrap();
        assert!(!e.durable(request.request_id + 1, &request.draft));
        ack(&mut e, &request);
        e.open(FieldId::TITLE).unwrap();
        assert_eq!(e.popup.as_ref().unwrap().definition.icon, icon);
        assert_eq!(effective_icon_index(&e.popup.as_ref().unwrap().definition), index);
        e.cancel().unwrap();
    }
}
#[test]
fn list_immediate_save_exact_ack_failure_rollback_retry_title_and_reset() {
    let mut e = editor();
    let original = e.saved().clone();
    for a in [
        ListAction::Delete(FieldId::TITLE),
        ListAction::Move(FieldId::TITLE, 1),
        ListAction::Move(FieldId::ARTIST, 0),
        ListAction::Songs(FieldId::TITLE, false),
    ] {
        assert!(e.list(a, 1).is_err());
    }
    let request = e
        .list(ListAction::Songs(FieldId::ARTIST, false), 1)
        .unwrap();
    assert!(!e.projected().field(FieldId::ARTIST).unwrap().songs);
    assert_eq!(e.saved(), &original);
    assert!(e.busy());
    assert!(!e.durable(2, &request.draft));
    let mut wrong = request.draft.clone();
    wrong.fields[1].name = "Same revision, wrong document".into();
    assert!(!e.durable(1, &wrong));
    assert!(!e.failed(2, "stale failure"));
    assert!(e.list(ListAction::Delete(FieldId::ALBUM), 2).is_err());
    assert!(e.failed(1, "Disk denied"));
    assert_eq!(e.projected(), &original);
    assert!(e.accepts_event(&e.event_revision()));
    assert!(!e.accepts_event("old-revision"));
    assert!(e.failed_list.is_some());
    let retry = e.retry_list(2).unwrap();
    ack(&mut e, &retry);
    assert_eq!(e.saved().extraction_revision, 1);
    let request = e.list(ListAction::Delete(FieldId::ARTIST), 3).unwrap();
    ack(&mut e, &request);
    assert!(e.saved().field(FieldId::ARTIST).is_none());
    let expected = e.saved().clone();
    let request = e.reset_fields(&expected, 4).unwrap();
    ack(&mut e, &request);
    assert_eq!(e.saved().fields[1].id, FieldId::ARTIST);
    assert_eq!(e.saved().fields[0].id, FieldId::TITLE);
    e.open(FieldId::TITLE).unwrap();
    assert_eq!(e.popup.as_ref().unwrap().definition.value_kind(), kouphonic::library_fields::FieldValueKind::Text);
}
#[test]
fn popup_cancel_failure_and_global_family_order_preserve_draft_until_exact_commit() {
    let mut e = editor();
    let original = e.saved().clone();
    e.open(FieldId::ARTIST).unwrap();
    e.edit(|p| {
        p.definition.name = "演奏者".into();
        p.definition.icon = FieldIcon::Composer;
        p.candidates[1] = "TPE1\nTXXX:\"Artist: exact description\"".into();
        p.candidates[2].clear();
        p.move_family(1, -1).unwrap();
    })
    .unwrap();
    let request = e.commit(1).unwrap();
    assert_eq!(request.draft.family_order[0], NativeFamily::Id3v2);
    assert!(request.draft.field(FieldId::ARTIST).unwrap().selectors[2].is_empty());
    assert!(e.cancel().is_err());
    assert!(e.edit(|p| p.definition.name.clear()).is_err());
    e.failed(1, "Commit denied");
    assert_eq!(e.saved(), &original);
    assert_eq!(e.popup.as_ref().unwrap().definition.name, "演奏者");
    let request = e.commit(2).unwrap();
    ack(&mut e, &request);
    assert!(e.popup.is_none());
    assert_eq!(e.saved().extraction_revision, 2);
    e.open(FieldId::ARTIST).unwrap();
    e.edit(|p| p.definition.name = "discard this".into())
        .unwrap();
    e.cancel().unwrap();
    assert_eq!(e.saved().field(FieldId::ARTIST).unwrap().name, "演奏者");
    assert!(e.mirror_outcome(&request.draft, Err("Mirror denied".into())));
    assert!(e.message.contains("Saved; library fields unavailable"));
}
#[test]
fn popup_merge_preserves_unrelated_list_changes_and_rejects_conflicting_mapping() {
    let mut e = editor();
    e.open(FieldId::ARTIST).unwrap();
    e.edit(|p| p.definition.name = "Performer".into()).unwrap();
    let request = e
        .list(ListAction::Sidebar(FieldId::ARTIST, false), 1)
        .unwrap();
    ack(&mut e, &request);
    let request = e.list(ListAction::Move(FieldId::ARTIST, 4), 2).unwrap();
    ack(&mut e, &request);
    let request = e.commit(3).unwrap();
    assert_eq!(request.draft.fields[4].name, "Performer");
    assert!(!request.draft.fields[4].sidebar);
    assert_eq!(request.draft.extraction_revision, 1);
    ack(&mut e, &request);
    e.open(FieldId::ARTIST).unwrap();
    let request = e.list(ListAction::Delete(FieldId::ARTIST), 4).unwrap();
    ack(&mut e, &request);
    assert!(e.commit(5).unwrap_err().to_string().contains("deleted"));
    assert!(e.popup.is_some());
}
#[test]
fn selector_validation_alias_txxx_empty_disable_numeric_limits_and_custom_identity() {
    assert_eq!(
        FieldId::INITIAL_FIELDS.map(|id| icon_index(kouphonic::library_fields::FieldIcon::initial_for(id))),
        [0, 1, 2, 3, 4, 5, 5, 6, 6, 7, 8, 1, 9]
    );
    assert_eq!(icon_index(kouphonic::library_fields::FieldIcon::initial_for(FieldId::new(13).unwrap())), 9);
    assert_eq!(ICON_LABELS.len(), 14);
    let artist = FieldRegistry::default().fields[1].clone();
    assert_eq!(effective_icon_index(&artist), 1);
    let mut e = editor();
    e.open(FieldId::ARTIST).unwrap();
    e.edit(|p| p.candidates[1] = "TPE1\nTP1".into()).unwrap();
    assert!(e.commit(1).is_err());
    e.edit(|p| p.candidates[1] = "TXXX".into()).unwrap();
    assert!(e.commit(1).is_err());
    e.edit(|p| p.candidates[1] = "TXXX:\" x:y \"\nTPE1".into())
        .unwrap();
    let f = e.popup.as_ref().unwrap().validate().unwrap();
    assert_eq!(
        f.selectors[1][0],
        NativeSelector::Id3UserText {
            description: " x:y ".into()
        }
    );
    e.edit(|p| p.candidates = Default::default()).unwrap();
    assert!(
        e.popup
            .as_ref()
            .unwrap()
            .validate()
            .unwrap()
            .selectors
            .iter()
            .all(Vec::is_empty)
    );
    e.cancel().unwrap();
    e.add().unwrap();
    let first_id = e.popup.as_ref().unwrap().definition.id;
    e.edit(|p| {
        p.definition.name = "Custom 音楽".into();
        p.candidates[0] = "CUSTOM".into();
    })
    .unwrap();
    let request = e.commit(1).unwrap();
    ack(&mut e, &request);
    let request = e.list(ListAction::Delete(first_id), 2).unwrap();
    ack(&mut e, &request);
    assert!(e.open(first_id).is_err());
    e.add().unwrap();
    assert!(e.popup.as_ref().unwrap().definition.id > first_id);
    e.cancel().unwrap();
    e.open(FieldId::TRACK_TOTAL).unwrap();
    e.edit(|p| p.candidates[3] = "1:\"trkn\"".into())
        .unwrap();
    assert!(e.popup.as_ref().unwrap().validate().is_ok());
    e.edit(|p| p.candidates[3] = "2:\"trkn\"".into())
        .unwrap();
    assert!(e.popup.as_ref().unwrap().validate().is_err());
    e.edit(|p| p.candidates[0] = "X\n".repeat(17)).unwrap();
    assert!(e.commit(3).is_err());
    let before = e.popup.as_ref().unwrap().candidates.clone();
    assert!(e.edit(|p| p.candidates[0] = "X".repeat(33793)).is_err());
    assert_eq!(e.popup.as_ref().unwrap().candidates, before);
}

fn platform() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Platform;
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
    }
    slint::platform::set_platform(Box::new(Platform)).unwrap();
}
fn render(view: &impl ComponentHandle, w: u32, h: u32) {
    view.window().set_size(slint::PhysicalSize::new(w, h));
    view.show().unwrap();
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn settle(view: &impl ComponentHandle) {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn key(view: &impl ComponentHandle, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    view.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    slint::platform::update_timers_and_animations();
}

fn family_rows(editor: &FieldSettingsEditor) -> Vec<FieldFamilyDraft> {
    let draft = editor.popup.as_ref().unwrap();
    draft
        .family_order
        .iter()
        .map(|family| FieldFamilyDraft {
            family: family.index() as i32,
            label: family_label(*family).into(),
            text: draft.candidates[family.index()].as_str().into(),
        })
        .collect()
}
fn project_families(model: &VecModel<FieldFamilyDraft>, editor: &FieldSettingsEditor) {
    for (index, row) in family_rows(editor).into_iter().enumerate() {
        if model.row_data(index).as_ref() != Some(&row) {
            model.set_row_data(index, row);
        }
    }
}
fn type_text(view: &impl ComponentHandle, text: &str) {
    use slint::platform::WindowEvent;
    for ch in text.chars() {
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: ch.to_string().into(),
        });
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: ch.to_string().into(),
        });
    }
    slint::platform::update_timers_and_animations();
}
fn field_frame(view: &impl ComponentHandle, name: &str) -> Vec<u8> {
    let image = view.window().take_snapshot().unwrap();
    if let Some(root) = std::env::var_os("KOUPHONIC_FIELDS_RENDER_ROOT") {
        use std::io::Write;
        let root = std::path::PathBuf::from(root);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(format!("{name}.rgba")))
            .unwrap();
        file.write_all(image.as_bytes()).unwrap();
        std::fs::write(
            root.join(format!("{name}.size")),
            format!("{} {}", image.width(), image.height()),
        )
        .unwrap();
    }
    image.as_bytes().to_vec()
}
fn assert_owned_family_projection(view: &EditorHarness, owner: &FieldSettingsEditor, name: &str) {
    let actual = field_frame(view, &format!("{name}-actual"));
    let canonical = EditorHarness::new().unwrap();
    canonical.set_families(ModelRc::new(VecModel::from(family_rows(owner))));
    render(&canonical, 900, 1600);
    canonical.invoke_focus_cancel();
    render(&canonical, 900, 1600);
    let expected = field_frame(&canonical, &format!("{name}-owned-projection"));
    let different = actual.iter().zip(&expected).filter(|(a, b)| a != b).count();
    assert_eq!(actual.len(), expected.len());
    assert_eq!(
        different, 0,
        "Reused candidate widgets differ from the same owned data in fresh widgets"
    );
}

#[test]
fn native_repair_rendered_candidate_reorder_matches_owned_family_text_without_duplicates() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct FixedPlatform;
    impl slint::platform::Platform for FixedPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> std::time::Duration {
            std::time::Duration::ZERO
        }
    }
    slint::platform::set_platform(Box::new(FixedPlatform)).unwrap();
    let owner = Rc::new(RefCell::new(editor()));
    owner.borrow_mut().add().unwrap();
    let custom = owner.borrow().popup.as_ref().unwrap().definition.id;
    let model = Rc::new(VecModel::from(family_rows(&owner.borrow())));
    let view = EditorHarness::new().unwrap();
    view.set_families(ModelRc::from(model.clone()));
    let edits = Rc::new(Cell::new(0));
    let (e, state, rows) = (edits.clone(), owner.clone(), model.clone());
    view.on_candidates(move |family, text| {
        e.set(e.get() + 1);
        state
            .borrow_mut()
            .edit(|p| p.candidates[family as usize] = text.to_string())
            .unwrap();
        project_families(&rows, &state.borrow());
    });
    let (state, rows) = (owner.clone(), model.clone());
    view.on_family_moved(move |index, delta| {
        state
            .borrow_mut()
            .edit(|p| p.move_family(index as usize, delta).unwrap())
            .unwrap();
        project_families(&rows, &state.borrow());
    });
    render(&view, 900, 1600);
    view.invoke_focus_candidates(NativeFamily::Id3v2.index() as i32);
    type_text(&view, "TXXX:\"ABSENT\"");
    key(&view, slint::platform::Key::Return);
    type_text(&view, "TXXX:\"MOOD\"");
    let expected = "TXXX:\"ABSENT\"\nTXXX:\"MOOD\"";
    assert_eq!(
        owner.borrow().popup.as_ref().unwrap().candidates[1],
        expected
    );
    assert_eq!(owner.borrow().popup.as_ref().unwrap().candidates[0], "");
    // Equal owner projection must preserve the edited widget's insertion point.
    key(&view, slint::platform::Key::LeftArrow);
    type_text(&view, "X");
    assert_eq!(
        owner.borrow().popup.as_ref().unwrap().candidates[1],
        "TXXX:\"ABSENT\"\nTXXX:\"MOODX\""
    );
    key(&view, slint::platform::Key::Backspace);
    key(&view, slint::platform::Key::RightArrow);
    let before_edits = edits.get();
    let candidates = owner.borrow().popup.as_ref().unwrap().candidates.clone();
    view.invoke_family_moved(1, -1);
    render(&view, 900, 1600);
    view.invoke_focus_cancel();
    render(&view, 900, 1600);
    assert_eq!(
        edits.get(),
        before_edits,
        "Projection must not emit another user edit"
    );
    assert_eq!(
        owner.borrow().popup.as_ref().unwrap().candidates,
        candidates
    );
    assert_eq!(
        owner.borrow().popup.as_ref().unwrap().family_order[0],
        NativeFamily::Id3v2
    );
    assert_owned_family_projection(&view, &owner.borrow(), "reordered");
    view.invoke_family_moved(0, 1);
    render(&view, 900, 1600);
    view.invoke_focus_cancel();
    render(&view, 900, 1600);
    assert_eq!(
        owner.borrow().popup.as_ref().unwrap().candidates,
        candidates
    );
    assert_eq!(edits.get(), before_edits);
    assert_owned_family_projection(&view, &owner.borrow(), "restored-order");
    let saved = owner.borrow_mut().commit(91).unwrap();
    assert!(saved.draft.field(custom).unwrap().selectors[0].is_empty());
    assert_eq!(saved.draft.field(custom).unwrap().selectors[1].len(), 2);
}
#[test]
fn actual_popup_commit_cancel_pending_escape_tab_focus_and_bounded_geometry() {
    platform();
    let view = EditorHarness::new().unwrap();
    view.set_families(ModelRc::new(VecModel::from(
        NativeFamily::ALL
            .into_iter()
            .map(|f| FieldFamilyDraft {
                family: f.index() as i32,
                label: family_label(f).into(),
                text: "KEY\nSECOND".into(),
            })
            .collect::<Vec<_>>(),
    )));
    let commits = Rc::new(Cell::new(0));
    let c = commits.clone();
    view.on_commit(move || c.set(c.get() + 1));
    let cancels = Rc::new(Cell::new(0));
    let c = cancels.clone();
    view.on_cancel(move || c.set(c.get() + 1));
    let candidate_edits = Rc::new(RefCell::new(Vec::new()));
    let c = candidate_edits.clone();
    view.on_candidates(move |family, text| c.borrow_mut().push((family, text)));
    for font in [14., 40.] {
        for (w, h) in [(320, 441), (624, 441), (1000, 700)] {
            view.set_font_size(font);
            render(&view, w, h);
            assert!(view.get_body_width() > 0. && view.get_body_width() < w as f32);
            assert!(view.get_footer_top() > 0.);
            assert!((h as f32 - view.get_footer_bottom() - 8.).abs() <= 0.5);
            let save = split_control(&view, "Save");
            let cancel = split_control(&view, "Close");
            let save_rect = save.geometry();
            let cancel_rect = cancel.geometry();
            let save_origin = save.map_to_window(save_rect.origin);
            let cancel_origin = cancel.map_to_window(cancel_rect.origin);
            assert!((save_rect.size.width - cancel_rect.size.width).abs() <= 0.5);
            let inset = (w as f32 * 0.05).clamp(8., 20.);
            assert!((save_origin.x - inset).abs() <= 0.5);
            assert!((cancel_origin.x + cancel_rect.size.width - (w as f32 - inset)).abs() <= 0.5);
            if (save_origin.y - cancel_origin.y).abs() <= 0.5 {
                assert!(save_origin.x + save_rect.size.width < cancel_origin.x);
            } else {
                assert!((cancel_origin.x - save_origin.x).abs() <= 0.5);
                assert!(save_origin.y + save_rect.size.height < cancel_origin.y);
            }
            view.invoke_focus_first();
            assert!(view.get_name_focused());
            let before = cancels.get();
            key(&view, slint::platform::Key::Escape);
            assert_eq!(cancels.get(), before + 1);
            key(&view, slint::platform::Key::Return);
            assert_eq!(commits.get(), 0);
            view.invoke_focus_cancel();
            key(&view, slint::platform::Key::Tab);
            assert!(view.get_name_focused());
        }
    }
    view.invoke_focus_candidates(1);
    slint::platform::update_timers_and_animations();
    key(&view, slint::platform::Key::Return);
    assert_eq!(commits.get(), 0);
    assert_eq!(candidate_edits.borrow().last().unwrap().0, 1);
    assert_eq!(
        candidate_edits.borrow().last().unwrap().1.len(),
        "KEY\nSECOND".len() + 1
    );
    view.set_error("Invalid selector".into());
    render(&view, 320, 441);
    let error = split_control(&view, "Invalid selector");
    let rect = error.geometry();
    let origin = error.map_to_window(rect.origin);
    assert!(origin.y >= 0.0 && origin.y + rect.size.height <= view.get_footer_top());
    assert!(view.get_footer_bottom() <= 441.5);
    view.invoke_submit();
    assert_eq!(commits.get(), 0);
    view.set_error("".into());
    view.invoke_submit();
    assert_eq!(commits.get(), 1);
    view.set_busy(true);
    assert!(!view.get_can_save());
    view.invoke_submit();
    view.invoke_dismiss();
    assert_eq!(commits.get(), 1);
    assert_eq!(cancels.get(), 6);
    let readbacks = Rc::new(Cell::new(0));
    let r = readbacks.clone();
    view.on_readback(move || r.set(r.get() + 1));
    view.set_readback_available(true);
    render(&view, 320, 441);
    assert!(view.get_footer_bottom() <= 441.5);
    assert!(!view.get_can_save());
    // While the original save is busy, only the explicit read-only check can
    // be focused/activated. Tab stays within that sole enabled action.
    key(&view, slint::platform::Key::Tab);
    key(&view, slint::platform::Key::Return);
    assert_eq!(readbacks.get(), 1);
    assert_eq!(commits.get(), 1);
    assert_eq!(cancels.get(), 6);
    view.set_readback_available(false);
    render(&view, 320, 441);
    key(&view, slint::platform::Key::Return);
    assert_eq!(readbacks.get(), 1);
    view.set_busy(false);
    view.invoke_dismiss();
    assert_eq!(cancels.get(), 7);
    assert_eq!(view.get_name(), "Artist 音楽");
    view.hide().unwrap();
}
#[test]
fn actual_row_drag_revision_fence_title_lock_and_keyboard_alternative() {
    platform();
    let view = RowHarness::new().unwrap();
    render(&view, 900, 100);
    let moves = Rc::new(RefCell::new(Vec::new()));
    let m = moves.clone();
    view.on_moved(move |v| m.borrow_mut().push(v));
    use slint::platform::{PointerEventButton, WindowEvent};
    let start = slint::LogicalPosition::new(view.get_handle_x(), view.get_handle_y());
    let end = slint::LogicalPosition::new(start.x, start.y + view.get_row_height());
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position: start });
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: start,
        button: PointerEventButton::Left,
    });
    assert!(
        view.get_dragging(),
        "handle at {start:?}, row {}",
        view.get_row_height()
    );
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position: end });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: end,
        button: PointerEventButton::Left,
    });
    assert_eq!(*moves.borrow(), vec![3]);
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position: start });
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: start,
        button: PointerEventButton::Left,
    });
    assert!(view.get_dragging());
    view.set_revision("revision-2".into());
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position: end });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: end,
        button: PointerEventButton::Left,
    });
    assert_eq!(moves.borrow().len(), 1);
    view.invoke_focus_row();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    key(&view, slint::platform::Key::UpArrow);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    assert_eq!(*moves.borrow(), vec![3, 1]);
    view.set_locked(true);
    view.invoke_begin(0.);
    view.invoke_end(100.);
    assert_eq!(moves.borrow().len(), 2);
    view.hide().unwrap();
}
#[test]
fn actual_registry_34_rows_have_intrinsic_extent_in_single_outer_scroll() {
    platform();
    let view = PanelHarness::new().unwrap();
    view.set_rows(ModelRc::new(VecModel::from(
        (1..=34)
            .map(|i| FieldSettingsRow {
                token: if i == 34 {
                    "lyrics".into()
                } else {
                    i.to_string().into()
                },
                name: format!("Field {i} 演奏者").into(),
                icon_index: i % 9,
                songs: true,
                sidebar: false,
                locked: i == 1 || i == 34,
            })
            .collect::<Vec<_>>(),
    )));
    for font in [14., 40.] {
        for (w, h) in [(320, 441), (624, 441), (1000, 700)] {
            view.set_font_size(font);
            render(&view, w, h);
            assert!(view.get_body_height() > 0.);
            assert!(view.get_scroll_height() > h as f32);
            assert!(view.get_footer_bottom() <= view.get_body_height() + 0.5);
        }
    }
    view.hide().unwrap();
}

#[test]
fn modal_cancel_escape_tab_and_stale_revision_do_not_submit() {
    platform();
    let view = PanelHarness::new().unwrap();
    render(&view, 624, 441);
    let deleted = Rc::new(Cell::new(0));
    let d = deleted.clone();
    view.on_deleted(move |_, _| d.set(d.get() + 1));
    let reset = Rc::new(Cell::new(0));
    let d = reset.clone();
    view.on_reset(move |_| d.set(d.get() + 1));
    view.invoke_open_delete();
    assert!(view.get_modal_shown());
    assert!(view.get_cancel_focused());
    key(&view, slint::platform::Key::Space);
    assert_eq!(deleted.get(), 0);
    assert!(!view.get_modal_shown());
    view.invoke_open_reset();
    key(&view, slint::platform::Key::Tab);
    assert!(!view.get_cancel_focused());
    key(&view, slint::platform::Key::Tab);
    assert!(view.get_cancel_focused());
    key(&view, slint::platform::Key::Escape);
    assert!(!view.get_modal_shown());
    assert_eq!(reset.get(), 0);
    view.invoke_open_reset();
    view.set_revision("registry-2".into());
    view.invoke_submit();
    assert_eq!(reset.get(), 0);
    view.invoke_open_reset();
    key(&view, slint::platform::Key::Return);
    assert_eq!(reset.get(), 1);
    view.hide().unwrap();
}
#[test]
fn reset_exact_baseline_preserves_custom_high_water_and_only_actual_extraction_delta() {
    let mut e = editor();
    let initial = e.saved().clone();
    let r = e.reset_fields(&initial, 1).unwrap();
    assert_eq!(r.draft.extraction_revision, initial.extraction_revision);
    ack(&mut e, &r);
    e.add().unwrap();
    let r = e.commit(2).unwrap();
    ack(&mut e, &r);
    let watermark = e.saved().next_custom_id;
    assert!(e.reset_fields(&initial, 3).is_err());
    let baseline = e.saved().clone();
    let r = e.reset_fields(&baseline, 3).unwrap();
    assert_eq!(r.draft.next_custom_id, watermark);
    assert_eq!(r.draft.fields, FieldRegistry::default().fields);
    ack(&mut e, &r);
    e.add().unwrap();
    assert_eq!(e.popup.as_ref().unwrap().definition.id.get(), watermark);
}

#[test]
fn source_empty_extent_then_65_registrations_have_one_uniform_outer_extent() {
    platform();
    let view = SourceHarness::new().unwrap();
    render(&view, 624, 441);
    assert_eq!(view.get_list_height(), 0.);
    view.set_count(65);
    for font in [14., 40.] {
        view.set_font_size(font);
        render(&view, 624, 441);
        assert_eq!(view.get_list_height(), 65. * view.get_row_extent());
    }
    let demands = Rc::new(RefCell::new(Vec::new()));
    let d = demands.clone();
    view.on_demand(move |a, b, c| d.borrow_mut().push((a, b, c)));
    view.invoke_focus_row(64);
    assert_eq!(demands.borrow().last().unwrap().2, 64);
    view.hide().unwrap();
}
#[test]
fn multiple_notifications_are_bounded_by_client_height() {
    platform();
    let view = NoticeHarness::new().unwrap();
    view.set_rows(ModelRc::new(VecModel::from(
        (0..16)
            .map(|i| NotificationRow {
                id: i.to_string().into(),
                generation: "1".into(),
                text: "Long error 音楽 ".repeat(40).into(),
                error: true,
                action: "".into(),
                action_token: "".into(),
                settings: false,
                fixed_height: false,
            })
            .collect::<Vec<_>>(),
    )));
    render(&view, 624, 441);
    assert!(view.get_notice_height() <= 110.5);
    assert!(view.get_notice_height() > 0.);
    view.hide().unwrap();
}

#[test]
fn eq_apply_progress_and_success_use_the_normal_notification_height() {
    use notification_binding::NotificationRows;
    use notifications::{Action, NotificationCenter, Owner, Severity};

    platform();
    let view = NoticeHarness::new().unwrap();
    view.set_settings(true);
    let measure = |owner, severity, text| {
        let mut center = NotificationCenter::default();
        center.publish(owner, 1, 0, severity, text, Action::None);
        let rows = NotificationRows::capture(&center).unwrap();
        let projected = rows.row_data(0).unwrap();
        view.set_rows(ModelRc::new(rows));
        render(&view, 624, 441);
        (view.get_notice_height(), projected.fixed_height)
    };
    let normal = measure(Owner::Audio, Severity::Info, "Audio settings saved.").0;
    for (severity, text) in [
        (Severity::Progress, "EQ settings saved. Applying to playback…"),
        (Severity::Info, "EQ settings applied to playback."),
    ] {
        assert_eq!(measure(Owner::EqualizerApply, severity, text), (normal, false));
    }
    let (warning_height, fixed_height) = measure(
        Owner::EqualizerApply,
        Severity::Error,
        "EQ saved. Live update unavailable for this source or output.",
    );
    assert!(fixed_height && warning_height > normal);
    view.hide().unwrap();
}

#[test]
fn notification_message_panning_stays_in_bounds_after_resize_and_apply_ignores_key_repeat() {
    platform();
    let view = NoticeHarness::new().unwrap();
    view.set_font_size(40.);
    view.set_settings(true);
    view.set_action("Apply now".into());
    view.set_message("EQ saved. Apply now to restart this track from the current position. 音楽".into());
    render(&view, 320, 441);
    view.invoke_focus_error();
    key(&view, slint::platform::Key::End);
    let old_end = view.get_message_x();
    assert!(old_end < 0.);
    let old_viewport = view.get_message_viewport();
    render(&view, 960, 441);
    assert!(view.get_message_viewport() > old_viewport);
    assert!(view.get_message_x() > old_end);
    assert!((view.get_message_x() + view.get_message_width() - view.get_message_viewport()).abs() < 0.5);
    key(&view, slint::platform::Key::Home);
    assert_eq!(view.get_message_x(), 0.);
    key(&view, slint::platform::Key::RightArrow);
    assert!(view.get_message_x() < 0.);
    key(&view, slint::platform::Key::LeftArrow);
    assert_eq!(view.get_message_x(), 0.);

    let calls = Rc::new(std::cell::Cell::new(0));
    let sink = calls.clone();
    view.on_applied(move || sink.set(sink.get() + 1));
    view.invoke_focus_action();
    let text: slint::SharedString = slint::platform::Key::Return.into();
    view.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    view.window().dispatch_event(slint::platform::WindowEvent::KeyPressRepeated { text: text.clone() });
    view.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
    assert_eq!(calls.get(), 1);
    view.hide().unwrap();
}

#[test]
fn focused_error_copy_replaces_menu_keyboard_and_right_click_options() {
    platform();
    let view = NoticeHarness::new().unwrap();
    render(&view, 624, 441);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let c = copies.clone();
    view.on_copied(move |token| c.borrow_mut().push(token));
    view.invoke_focus_error();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Shift.into(),
        });
    key(&view, slint::platform::Key::F10);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Shift.into(),
        });
    key(&view, slint::platform::Key::Menu);
    assert!(copies.borrow().is_empty());
    let pos = slint::LogicalPosition::new(20., 255.);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: pos });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position: pos,
            button: slint::platform::PointerEventButton::Right,
        });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position: pos,
            button: slint::platform::PointerEventButton::Right,
        });
    assert!(copies.borrow().is_empty());
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: "c".into() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: "c".into() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    assert_eq!(
        copies.borrow().as_slice(),
        &[slint::SharedString::from("capture:7")]
    );
    view.hide().unwrap();
}

#[test]
fn title_visibility_is_fixed_and_title_and_lyrics_are_editable() {
    platform();
    let view = RowHarness::new().unwrap();
    render(&view, 624, 100);
    view.set_locked(true);
    view.set_token("1".into());
    assert!(view.get_column_checked());
    assert!(view.get_sidebar_checked());
    assert!(view.get_edit_enabled());
    view.set_token("13".into());
    view.set_locked(false);
    assert!(view.get_column_checked());
    assert!(view.get_sidebar_checked());
    assert!(view.get_edit_enabled());
    view.hide().unwrap();
}

#[test]
fn source_placeholder_retains_keyboard_focus_until_current_loaded_reply_and_reveals_once() {
    platform();
    let view = SourceHarness::new().unwrap();
    view.set_count(128);
    render(&view, 624, 441);
    view.invoke_focus_row(64);
    view.set_first(64);
    view.set_rows(ModelRc::new(VecModel::from(vec![SourceRow {
        name: "Loading…".into(),
        ..Default::default()
    }])));
    settle(&view);
    assert_eq!(view.get_pending_focus(), 64);
    assert_eq!(view.get_focused_index(), -1);
    assert_eq!(view.get_reveal_count(), 0);
    let loaded = |id: &str| {
        ModelRc::new(VecModel::from(vec![SourceRow {
            id: id.into(),
            request: "7".into(),
            name: "Loaded source".into(),
            ..Default::default()
        }]))
    };
    view.set_busy(true);
    view.set_rows(loaded("65"));
    settle(&view);
    assert_eq!(view.get_pending_focus(), 64);
    assert_eq!(view.get_reveal_count(), 0);
    view.set_busy(false);
    settle(&view);
    assert_eq!(view.get_pending_focus(), -1);
    assert_eq!(view.get_focused_index(), 64);
    assert_eq!(view.get_reveal_count(), 1);
    assert!(view.get_focused_y() >= -0.5);
    assert!(view.get_focused_y() + view.get_focused_height() <= 441.5);
    assert!(view.get_scroll_y() < 0.);
    view.invoke_focus_row(96);
    view.invoke_focus_row(32);
    view.set_first(96);
    view.set_rows(loaded("97"));
    settle(&view);
    assert_eq!(view.get_pending_focus(), 32);
    assert_eq!(view.get_reveal_count(), 1);
    view.set_first(32);
    view.set_rows_catalog("old-catalog".into());
    view.set_rows(loaded("33"));
    settle(&view);
    assert_eq!(view.get_pending_focus(), 32);
    assert_eq!(view.get_reveal_count(), 1);
    view.set_rows_catalog("catalog-1".into());
    settle(&view);
    assert_eq!(view.get_focused_index(), 32);
    assert_eq!(view.get_pending_focus(), -1);
    assert_eq!(view.get_reveal_count(), 2);
    view.invoke_focus_row(100);
    view.set_catalog("catalog-2".into());
    settle(&view);
    assert_eq!(view.get_pending_focus(), -1);
    view.hide().unwrap();
}
#[test]
fn notification_center_tab_reverse_minimum_reveal_copy_focus_and_manual_scroll() {
    platform();
    let view = NotificationTraversalHarness::new().unwrap();
    view.set_rows(ModelRc::new(VecModel::from(
        (0..4)
            .map(|i| NotificationRow {
                id: i.to_string().into(),
                generation: "7".into(),
                text: "Long notification text 音楽 ".repeat(60).into(),
                error: i != 2,
                action: "Retry remaining".into(),
                action_token: "retry:3:5".into(),
                settings: false,
                fixed_height: false,
            })
            .collect::<Vec<_>>(),
    )));
    render(&view, 624, 441);
    let contained = |v: &NotificationTraversalHarness| {
        assert!(
            v.get_focused_top() >= v.get_viewport_top() - 0.5,
            "above {}",
            v.get_focused_top()
        );
        assert!(
            v.get_focused_top() + v.get_focused_height()
                <= v.get_viewport_top() + v.get_viewport_height() + 0.5,
            "below {}+{}",
            v.get_focused_top(),
            v.get_focused_height()
        );
    };
    view.invoke_focus_notification(0, 0);
    settle(&view);
    contained(&view);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..11 {
        key(&view, slint::platform::Key::Tab);
        settle(&view);
        contained(&view);
        seen.insert(view.get_focus_id().to_string());
    }
    assert!(seen.len() >= 3);
    assert!(view.get_scroll_y() < 0.);
    for _ in 0..8 {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Shift.into(),
            });
        key(&view, slint::platform::Key::Tab);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Shift.into(),
            });
        settle(&view);
        contained(&view);
    }
    view.invoke_focus_notification(2, 3);
    settle(&view);
    let origin = (view.get_focus_id(), view.get_focus_slot());
    key(&view, slint::platform::Key::Menu);
    settle(&view);
    key(&view, slint::platform::Key::Escape);
    settle(&view);
    assert_eq!((view.get_focus_id(), view.get_focus_slot()), origin);
    contained(&view);
    view.invoke_focus_notification(2, 0);
    settle(&view);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: "c".into() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: "c".into() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    assert_eq!(view.get_copied_token(), "2:7");
    view.invoke_focus_notification(2, 3);
    settle(&view);
    key(&view, slint::platform::Key::Return);
    assert_eq!(view.get_dismissed_id(), "2");
    let reveals = view.get_reveal_count();
    let pointer = slint::LogicalPosition::new(20., view.get_viewport_top() + 10.);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: pointer });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: pointer,
            delta_x: 0.,
            delta_y: 100_000.,
        });
    settle(&view);
    assert_eq!(view.get_scroll_y(), 0.);
    assert_eq!(view.get_reveal_count(), reveals);
    settle(&view);
    assert_eq!(view.get_scroll_y(), 0.);
    view.hide().unwrap();
}

#[test]
fn split_values_editor_draft_validation_stale_delete_failure_retry_and_checkbox_commit() {
    let mut registry = FieldRegistry::default();
    registry.delimiters = Some(vec![";".into()]);
    let mut e = FieldSettingsEditor::new(registry).unwrap();
    let original = e.saved().clone();
    let revision = e.delimiter_revision();
    e.add_delimiter(&revision).unwrap();
    let placeholder = e.delimiter_rows().last().unwrap().0;
    assert!(!e.delimiter_error().is_empty());
    assert!(!e.delimiter_needs_commit(placeholder));
    assert!(e.remove_delimiter(&revision,1,1).is_err());
    e.edit_delimiter(&e.delimiter_revision(),placeholder,"🌸".into()).unwrap();
    let request = e.commit_delimiter(&e.delimiter_revision(),placeholder,1).unwrap();
    assert_eq!(e.saved(),&original);
    assert!(e.commit_delimiter(&e.delimiter_revision(),placeholder,2).is_err());
    assert!(e.failed(request.request_id,"Injected failure"));
    assert!(!e.delimiter_needs_commit(placeholder));
    assert_eq!(e.delimiter_rows().collect::<Vec<_>>(),[(1,";"),(placeholder,"🌸")]);
    let retry = e.retry_delimiter(2).unwrap(); ack(&mut e,&retry);
    assert!(!e.delimiter_needs_commit(placeholder));
    e.edit_delimiter(&e.delimiter_revision(),1,",".into()).unwrap();
    e.edit_delimiter(&e.delimiter_revision(),1,";".into()).unwrap();
    assert!(!e.delimiter_needs_commit(1));
    e.edit_delimiter(&e.delimiter_revision(),1,",".into()).unwrap();
    let failed=e.commit_delimiter(&e.delimiter_revision(),1,3).unwrap();
    assert!(e.failed(failed.request_id,"Injected failure before further edits"));
    e.edit_delimiter(&e.delimiter_revision(),1,";".into()).unwrap();
    assert!(!e.delimiter_save_failed(),"Returning to the saved value retires the failed delimiter retry");
    e.open(FieldId::TITLE).unwrap();
    e.edit(|p|p.definition.split_values=Some(true)).unwrap();
    assert!(e.commit(4).is_err()); e.cancel().unwrap();
    e.open(FieldId::ARTIST).unwrap(); e.edit(|p|p.definition.split_values=Some(false)).unwrap();
    let request=e.commit(4).unwrap(); ack(&mut e,&request);
    assert_eq!(e.saved().field(FieldId::ARTIST).unwrap().split_values,Some(false));

    e.add_delimiter(&e.delimiter_revision()).unwrap();
    let blank = e.delimiter_rows().last().unwrap().0;
    let removal = e.remove_delimiter(&e.delimiter_revision(),1,5).unwrap();
    assert_eq!(removal.draft.delimiters.as_ref().unwrap(), &["🌸"]);
    assert_eq!(e.delimiter_rows().collect::<Vec<_>>(), [(1,";"),(placeholder,"🌸"),(blank,"")]);
    assert!(e.failed(removal.request_id, "Injected removal failure"));
    assert_eq!(e.delimiter_rows().next(), Some((1,";")));
    let other_save = e.list(ListAction::Songs(FieldId::ARTIST, false), 6).unwrap();
    ack(&mut e, &other_save);
    assert!(e.delimiter_save_failed());
    let retry = e.retry_delimiter(7).unwrap();
    ack(&mut e,&retry);
    assert_eq!(e.delimiter_rows().collect::<Vec<_>>(), [(placeholder,"🌸"),(blank,"")]);
    assert!(e.discard_unsaved_delimiter(&e.delimiter_revision(),blank).unwrap());
    assert_eq!(e.saved().delimiters.as_ref().unwrap(), &["🌸"]);
}

fn split_control(view: &impl ComponentHandle, label: &str) -> slint::private_unstable_api::re_exports::ItemRc {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    let mut pending=vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];
    while let Some(item)=pending.pop() {
        if item.is_visible() && item.accessible_string_property(AccessibleStringProperty::Label).as_deref()==Some(label) {return item;}
        let mut child=item.first_child();while let Some(next)=child {child=next.next_sibling();pending.push(next);}
    }
    panic!("Missing split control: {label}");
}
#[test]
fn split_values_actual_delimiter_inputs_reuse_accessible_owner_and_title_is_disabled() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction,AccessibleStringProperty};
    platform();
    let view=DelimiterHarness::new().unwrap();
    let mut registry = FieldRegistry::default();
    registry.delimiters = Some(vec![";".into()]);
    let e = Rc::new(RefCell::new(FieldSettingsEditor::new(registry).unwrap()));
    let model=Rc::new(VecModel::default());view.set_rows(ModelRc::from(model.clone()));
    let project=|v:&DelimiterHarness,e:&FieldSettingsEditor,m:&VecModel<DelimiterDraft>| {
        for (i,(token,text)) in e.delimiter_rows().enumerate() {
            let row=DelimiterDraft{token:token.to_string().into(),text:text.into()};
            if i<m.row_count() {m.set_row_data(i,row);}else{m.push(row);}
        }
        while m.row_count()>e.delimiter_rows().len(){m.remove(m.row_count()-1);}
        v.set_revision(e.delimiter_revision().into());v.set_error(e.delimiter_error().into());
    };
    project(&view,&e.borrow(),&model);
    {let weak=view.as_weak();let e=e.clone();let m=model.clone();view.on_edited(move|token,text,revision|{let v=weak.upgrade().unwrap();e.borrow_mut().edit_delimiter(&revision,token.parse().unwrap(),text.to_string()).unwrap();project(&v,&e.borrow(),&m);});}
    {let weak=view.as_weak();let e=e.clone();let m=model.clone();view.on_add(move|revision|{let v=weak.upgrade().unwrap();e.borrow_mut().add_delimiter(&revision).unwrap();project(&v,&e.borrow(),&m);});}
    let id = Rc::new(Cell::new(0));
    {
        let weak = view.as_weak();
        let e = e.clone();
        let m = model.clone();
        let id = id.clone();
        view.on_removed(move |token, revision| {
            let mut e = e.borrow_mut();
            id.set(id.get() + 1);
            let request = e.remove_delimiter(&revision, token.parse().unwrap(), id.get()).unwrap();
            ack(&mut e, &request);
            project(&weak.upgrade().unwrap(), &e, &m);
        });
    }
    {
        let weak = view.as_weak();
        let e = e.clone();
        let m = model.clone();
        view.on_commit(move |token, revision| {
            let mut e = e.borrow_mut();
            let token = token.parse().unwrap();
            if e.delimiter_needs_commit(token) {
                id.set(id.get() + 1);
                let request = e.commit_delimiter(&revision, token, id.get()).unwrap();
                ack(&mut e, &request);
                project(&weak.upgrade().unwrap(), &e, &m);
            }
        });
    }
    render(&view,624,650);
    split_control(&view,"Add delimiter").accessible_action(&AccessibilityAction::Default);settle(&view);
    view.invoke_focus_row(1);
    settle(&view);
    split_control(&view,"Delimiter 2").accessible_action(&AccessibilityAction::SetValue("雪 + ".into()));settle(&view);
    assert_eq!(e.borrow().delimiter_rows().nth(1).unwrap().1,"雪 + ");
    assert_eq!(e.borrow().saved().delimiters.as_ref().unwrap().len(), 1);
    key(&view, slint::platform::Key::Return);
    assert_eq!(e.borrow().saved().delimiters.as_ref().unwrap()[1], "雪 + ");
    split_control(&view,"Delimiter 2").accessible_action(&AccessibilityAction::SetValue("🌸 ".into()));
    view.invoke_focus_add();
    settle(&view);
    assert_eq!(e.borrow().saved().delimiters.as_ref().unwrap()[1], "🌸 ");
    split_control(&view,"Delete delimiter 1").accessible_action(&AccessibilityAction::Default);settle(&view);
    assert_eq!(split_control(&view,"Delimiter 1").accessible_string_property(AccessibleStringProperty::Value).as_deref(),Some("🌸 "));
    view.set_font_size(40.);render(&view,624,650);
    view.hide().unwrap();
    let popup=EditorHarness::new().unwrap();let edits=Rc::new(Cell::new(0));
    {let sink=edits.clone();popup.on_split_edited(move|_|sink.set(sink.get()+1));}
    popup.set_split_values(false);popup.set_split_locked(true);render(&popup,624,820);
    split_control(&popup,"Split values (always off for Title)").accessible_action(&AccessibilityAction::Default);
    assert_eq!(edits.get(),0);
    popup.set_split_locked(false);settle(&popup);
    split_control(&popup,"Split values using configured delimiters").accessible_action(&AccessibilityAction::Default);
    assert_eq!(edits.get(),1);popup.hide().unwrap();
}

#[test]
fn type_switch_preserves_incompatible_rows_and_disables_number_splitting() {
    use kouphonic::library_fields::FieldValueKind;
    let mut editor = editor();
    editor.open(FieldId::GENRE).unwrap();
    let old_lines = editor.popup.as_ref().unwrap().candidates.clone();
    editor.edit(|draft| draft.set_value_kind(FieldValueKind::Number)).unwrap();
    let draft = editor.popup.as_ref().unwrap();
    assert_eq!(draft.definition.split_values, Some(false));
    assert_eq!(draft.candidates, old_lines);
    assert!(draft.validate().unwrap_err().to_string().contains("MP4 / iTunes, line 2"));
    editor.edit(|draft| draft.candidates[3] = r#"literal:"gnre""#.into()).unwrap();
    let request = editor.commit(1).unwrap();
    let saved = request.draft.field(FieldId::GENRE).unwrap();
    assert_eq!(saved.value_kind(), FieldValueKind::Number);
    assert_eq!(saved.split_values, Some(false));
    assert_eq!(saved.selectors[0][0].editor_line(), r#"0:"GENRE""#);
}

#[test]
fn normalized_number_duplicates_report_physical_line_numbers() {
    let mut editor = editor();
    editor.open(FieldId::TRACK_NUMBER).unwrap();
    editor.edit(|draft| {
        draft.candidates[1] = "TRCK\n\n00:\"TRCK\"".into();
    }).unwrap();
    let error = editor.popup.as_ref().unwrap().validate().unwrap_err();
    assert!(error.to_string().contains("ID3v2, line 3: duplicates line 1"));
}
