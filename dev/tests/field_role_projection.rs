// GPL-3.0-only. Actual retained role controls and the stable-ID settings adapter.
#[allow(dead_code)]
#[path = "../../src/ui/field_settings.rs"]
mod owner;
use kouphonic::library_fields::{FieldId, FieldRegistry, FieldValueKind};
use owner::{FieldSettingsEditor, ListAction};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

slint::slint! {
    import { FieldSettingsPanel } from "../../src/field_settings.slint";
    import { FieldEditor } from "../../src/field_editor.slint";
    export component RoleProjectionHarness inherits Window {
        width: 900px; height: 1800px; default-font-size: 14px;
        in property <[string]> names;
        in property <int> title-index;
        in property <int> artist-index;
        in property <int> lyrics-index;
        in property <[int]> information-indices;
        in property <string> revision;
        in property <bool> saving;
        callback selected(int,int,string);
        public function blur-roles() { panel.focus-add(); }
        panel := FieldSettingsPanel {
            width: parent.width; rows: []; role-names: root.names;
            title-role-index: root.title-index; artist-role-index: root.artist-index;
            lyrics-role-index: root.lyrics-index; information-role-indices:root.information-indices; revision: root.revision;
            available: true; saving: root.saving;
            role(role,index,revision) => { root.selected(role,index,revision); }
        }
    }
    export component IconProjectionHarness inherits Window {
        width: 900px; height: 700px; default-font-size: 14px;
        in property <int> owner-icon;
        in property <int> owner-kind;
        callback edited(int);
        callback kind-edited(int);
        public function open() { editor.focus-first(); }
        public function blur-icon() { editor.focus-cancel(); }
        editor := FieldEditor {
            width:parent.width;height:parent.height;name:"Icon draft";families:[];
            icon-index:root.owner-icon;
            value-kind:root.owner-kind;
            icon-edited(index)=>{root.edited(index);}
            value-kind-edited(index)=>{root.kind-edited(index);}
        }
    }
}
#[test]
fn added_field_value_type_can_be_selected_and_saved() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::private_unstable_api::re_exports::AccessibleStringProperty;
    platform();
    let view = IconProjectionHarness::new().unwrap();
    let editor = Rc::new(RefCell::new(FieldSettingsEditor::new(FieldRegistry::default()).unwrap()));
    editor.borrow_mut().add().unwrap();
    let (e, w) = (editor.clone(), view.as_weak());
    view.on_kind_edited(move |index| {
        e.borrow_mut().edit(|p| p.definition.value_kind = Some(FieldValueKind::ALL[index as usize])).unwrap();
        w.upgrade().unwrap().set_owner_kind(index);
    });
    let render = || {
        settle_style();
        view.window().take_snapshot().unwrap();
    };
    view.set_owner_kind(1);
    view.set_owner_icon(owner::effective_icon_index(&editor.borrow().popup.as_ref().unwrap().definition) as i32);
    view.window().set_size(slint::PhysicalSize::new(900, 700));
    view.show().unwrap();
    view.invoke_open();
    render();
    let value = |label| window_item(view.window(), label).accessible_string_property(AccessibleStringProperty::Value).unwrap();
    assert_eq!(value("Field icon").as_str(), "Custom tag");
    let item = window_item(view.window(), "Field metadata value type");
    assert_eq!(value("Field metadata value type").as_str(), "Multiple text values");
    let g = item.geometry();
    let origin = item.map_to_window(g.origin);
    let position = slint::LogicalPosition::new(origin.x + g.size.width / 2., origin.y + g.size.height / 2.);
    view.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
    view.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
    render();
    let text: slint::SharedString = Key::DownArrow.into();
    view.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    view.window().dispatch_event(WindowEvent::KeyReleased { text });
    render();
    assert_eq!(value("Field metadata value type").as_str(), "Date");
    let request = editor.borrow_mut().commit(1).unwrap();
    assert!(editor.borrow_mut().durable(1, &request.draft));
    assert_eq!(editor.borrow().saved().fields.last().unwrap().value_kind(), FieldValueKind::Date);
    view.hide().unwrap();
}
#[test]
fn icon_picker_keyboard_reaches_every_choice_and_reopens_saved_owner() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::private_unstable_api::re_exports::AccessibleStringProperty;
    platform();
    let view = IconProjectionHarness::new().unwrap();
    let editor = Rc::new(RefCell::new(FieldSettingsEditor::new(FieldRegistry::default()).unwrap()));
    editor.borrow_mut().open(FieldId::TITLE).unwrap();
    let edits = Rc::new(Cell::new(0));
    let (e, n, w) = (editor.clone(), edits.clone(), view.as_weak());
    view.on_edited(move |index| {
        n.set(n.get() + 1);
        e.borrow_mut().edit(|p| p.definition.icon = owner::ICONS[index as usize]).unwrap();
        w.upgrade().unwrap().set_owner_icon(index);
    });
    let render = || {
        view.window().set_size(slint::PhysicalSize::new(900, 700));
        view.show().unwrap();
        settle_style();
        view.window().take_snapshot().unwrap();
    };
    render();
    view.invoke_open();
    let item = window_item(view.window(), "Field icon");
    let g = item.geometry();
    let origin = item.map_to_window(g.origin);
    let position = slint::LogicalPosition::new(origin.x + g.size.width / 2., origin.y + g.size.height / 2.);
    for event in [WindowEvent::PointerPressed { position, button: PointerEventButton::Left }, WindowEvent::PointerReleased { position, button: PointerEventButton::Left }] {
        view.window().dispatch_event(event);
    }
    render();
    for index in 1..owner::ICONS.len() {
        let text: slint::SharedString = Key::DownArrow.into();
        view.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        view.window().dispatch_event(WindowEvent::KeyReleased { text });
        render();
        assert_eq!(view.get_owner_icon(), index as i32);
        assert_eq!(window_item(view.window(), "Field icon").accessible_string_property(AccessibleStringProperty::Value).unwrap().as_str(), owner::ICON_LABELS[index]);
        assert_eq!(editor.borrow().popup.as_ref().unwrap().definition.icon, owner::ICONS[index]);
    }
    let text: slint::SharedString = Key::Escape.into();
    view.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    view.window().dispatch_event(WindowEvent::KeyReleased { text });
    let request = editor.borrow_mut().commit(1).unwrap();
    assert!(editor.borrow_mut().durable(1, &request.draft));
    editor.borrow_mut().open(FieldId::TITLE).unwrap();
    view.set_owner_icon(owner::icon_index(editor.borrow().popup.as_ref().unwrap().definition.icon) as i32);
    view.invoke_open();
    render();
    assert_eq!(edits.get(), owner::ICONS.len() - 1);
    assert_eq!(view.get_owner_icon(), owner::ICONS.len() as i32 - 1);
    assert_eq!(window_item(view.window(), "Field icon").accessible_string_property(AccessibleStringProperty::Value).unwrap().as_str(), "Equalizer");
    view.hide().unwrap();
}
const ARTIST: &str = "Artist application field";
const LYRICS: &str = "Lyrics application field";
thread_local! { static CLOCK_MS: Cell<u64> = const { Cell::new(0) }; }
fn settle_style() {
    // Deterministically finish Fluent's 150/200ms border/disabled transitions.
    // No wall-clock wait or application-worker progress is simulated.
    CLOCK_MS.with(|clock| clock.set(clock.get() + 300));
    slint::platform::update_timers_and_animations();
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
        fn duration_since_start(&self) -> std::time::Duration {
            CLOCK_MS.with(|clock| std::time::Duration::from_millis(clock.get()))
        }
    }
    slint::platform::set_platform(Box::new(Fixed)).unwrap();
}
fn render(v: &RoleProjectionHarness) {
    v.window().set_size(slint::PhysicalSize::new(900, 1800));
    v.show().unwrap();
    for _ in 0..3 {
        settle_style();
        v.window().take_snapshot().unwrap();
    }
}
fn item(v: &RoleProjectionHarness, label: &str) -> slint::private_unstable_api::re_exports::ItemRc {
    window_item(v.window(), label)
}
fn window_item(
    window: &slint::Window,
    label: &str,
) -> slint::private_unstable_api::re_exports::ItemRc {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    let mut pending = vec![ItemRc::new_root(WindowInner::from_pub(window).component())];
    let mut found = Vec::new();
    let mut visited = 0;
    while let Some(item) = pending.pop() {
        visited += 1;
        assert!(visited <= 2048);
        if item
            .accessible_string_property(AccessibleStringProperty::Label)
            .as_deref()
            == Some(label)
        {
            found.push(item.clone());
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            pending.push(item);
        }
    }
    assert_eq!(found.len(), 1, "Unique production role control: {label}");
    found.pop().unwrap()
}
fn value(v: &RoleProjectionHarness, label: &str) -> String {
    use slint::private_unstable_api::re_exports::AccessibleStringProperty;
    item(v, label)
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap()
        .to_string()
}
fn key(v: &RoleProjectionHarness, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    let text: slint::SharedString = key.into();
    v.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    v.window().dispatch_event(WindowEvent::KeyReleased { text });
    render(v);
}
fn project(v: &RoleProjectionHarness, e: &FieldSettingsEditor) {
    let r = e.projected();
    let mut names = vec![slint::SharedString::from("Unselected")];
    names.extend(
        r.fields
            .iter()
            .map(|f| slint::SharedString::from(f.name.as_str())),
    );
    // Preserve the production adapter's model-then-owner-index publication order.
    v.set_names(ModelRc::new(VecModel::from(names)));
    let index = |id: Option<FieldId>| {
        id.and_then(|id| r.fields.iter().position(|f| f.id == id))
            .map_or(0, |i| i as i32 + 1)
    };
    v.set_title_index(index(Some(FieldId::TITLE)));
    v.set_artist_index(index(r.roles.artist));
    v.set_lyrics_index(index(r.roles.lyrics));
    v.set_information_indices(ModelRc::new(VecModel::from(r.information_roles().fields.map(index).to_vec())));
    v.set_revision(e.event_revision().into());
    v.set_saving(e.busy());
}
struct Session {
    view: RoleProjectionHarness,
    owner: Rc<RefCell<FieldSettingsEditor>>,
    serial: Rc<Cell<u64>>,
    selections: Rc<Cell<usize>>,
    reject_next: Rc<Cell<bool>>,
    hold_next: Rc<Cell<bool>>,
}
impl Session {
    fn new(registry: FieldRegistry) -> Self {
        let view = RoleProjectionHarness::new().unwrap();
        let owner = Rc::new(RefCell::new(FieldSettingsEditor::new(registry).unwrap()));
        let serial = Rc::new(Cell::new(0u64));
        let selections = Rc::new(Cell::new(0usize));
        let reject_next = Rc::new(Cell::new(false));
        let hold_next = Rc::new(Cell::new(false));
        let (o, n, c, w, reject, hold) = (
            owner.clone(),
            serial.clone(),
            selections.clone(),
            view.as_weak(),
            reject_next.clone(),
            hold_next.clone(),
        );
        view.on_selected(move |role, index, revision| {
            let mut e = o.borrow_mut();
            assert_eq!(revision.as_str(), e.event_revision());
            let field = if index == 0 {
                None
            } else {
                Some(e.saved().fields[usize::try_from(index - 1).unwrap()].id)
            };
            let action = match role {
                1 => ListAction::ArtistRole(field),
                2 => ListAction::LyricsRole(field),
                3..=10 => ListAction::InformationRole((role-3) as usize,field),
                _ => panic!("Unexpected fixed-role edit"),
            };
            n.set(n.get() + 1);
            c.set(c.get() + 1);
            let request = e.list(action, n.get()).unwrap();
            if reject.replace(false) {
                assert!(e.failed(request.request_id, "Discriminating rejected Save"));
            } else if !hold.replace(false) {
                assert!(e.durable(request.request_id, &request.draft));
            }
            project(&w.upgrade().unwrap(), &e);
        });
        project(&view, &owner.borrow());
        render(&view);
        Self {
            view,
            owner,
            serial,
            selections,
            reject_next,
            hold_next,
        }
    }
    fn apply(&self, action: ListAction) {
        let count = self.selections.get();
        let mut e = self.owner.borrow_mut();
        self.serial.set(self.serial.get() + 1);
        let request = e.list(action, self.serial.get()).unwrap();
        assert!(e.durable(request.request_id, &request.draft));
        project(&self.view, &e);
        drop(e);
        render(&self.view);
        assert_eq!(
            count,
            self.selections.get(),
            "Authoritative projection must not submit a role change"
        );
    }
    fn add(&self, name: &str) -> FieldId {
        let count = self.selections.get();
        let mut e = self.owner.borrow_mut();
        e.add().unwrap();
        let id = e.popup.as_ref().unwrap().definition.id;
        e.edit(|p| p.definition.name = name.into()).unwrap();
        self.serial.set(self.serial.get() + 1);
        let request = e.commit(self.serial.get()).unwrap();
        assert!(e.durable(request.request_id, &request.draft));
        project(&self.view, &e);
        drop(e);
        render(&self.view);
        assert_eq!(count, self.selections.get());
        id
    }
    fn rename(&self, id: FieldId, name: &str) {
        let count = self.selections.get();
        let mut e = self.owner.borrow_mut();
        e.open(id).unwrap();
        e.edit(|p| p.definition.name = name.into()).unwrap();
        self.serial.set(self.serial.get() + 1);
        let request = e.commit(self.serial.get()).unwrap();
        assert!(e.durable(request.request_id, &request.draft));
        project(&self.view, &e);
        drop(e);
        render(&self.view);
        assert_eq!(count, self.selections.get());
    }
    fn acknowledge(&self) {
        let count = self.selections.get();
        let mut e = self.owner.borrow_mut();
        let request = e.pending_save().unwrap().clone();
        assert!(e.durable(request.request_id, &request.draft));
        project(&self.view, &e);
        drop(e);
        render(&self.view);
        assert_eq!(count, self.selections.get());
    }
    fn gesture(&self, label: &str, key_value: slint::platform::Key) {
        use slint::platform::{Key, PointerEventButton, WindowEvent};
        let i = item(&self.view, label);
        let g = i.geometry();
        let origin = i.map_to_window(g.origin);
        let position = slint::LogicalPosition::new(
            origin.x + g.size.width / 2.,
            origin.y + g.size.height / 2.,
        );
        self.view
            .window()
            .dispatch_event(WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            });
        self.view
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
        render(&self.view);
        key(&self.view, key_value);
        key(&self.view, Key::Escape);
    }
    fn assert_choices(&self, label: &str) {
        self.view.invoke_blur_roles();
        render(&self.view);
        let expected = RoleProjectionHarness::new().unwrap();
        project(&expected, &self.owner.borrow());
        render(&expected);
        expected.invoke_blur_roles();
        render(&expected);
        let r = self.owner.borrow();
        let r = r.projected();
        println!(
            "{label}: owner {:?}/{:?}, root {}/{}, actual {:?}/{:?}",
            r.roles.artist,
            r.roles.lyrics,
            self.view.get_artist_index(),
            self.view.get_lyrics_index(),
            value(&self.view, ARTIST),
            value(&self.view, LYRICS)
        );
        for (name, id, index) in [
            (ARTIST, r.roles.artist, self.view.get_artist_index()),
            (LYRICS, r.roles.lyrics, self.view.get_lyrics_index()),
        ] {
            let wanted = id
                .map(|id| r.fields.iter().find(|f| f.id == id).unwrap().name.as_str())
                .unwrap_or("Unselected");
            assert_eq!(
                index,
                id.and_then(|id| r.fields.iter().position(|f| f.id == id))
                    .map_or(0, |i| i as i32 + 1)
            );
            let actual = value(&self.view, name);
            let canonical = value(&expected, name);
            let actual_image = self.view.window().take_snapshot().unwrap();
            let expected_image = expected.window().take_snapshot().unwrap();
            let i = item(&self.view, name);
            let g = i.geometry();
            let origin = i.map_to_window(g.origin);
            let (x, y, w, h) = (
                origin.x.floor() as usize,
                origin.y.floor() as usize,
                g.size.width.ceil() as usize,
                g.size.height.ceil() as usize,
            );
            assert!(w > 0 && h > 0 && x + w <= 900 && y + h <= 1800);
            if let Some(root) = std::env::var_os("KOUPHONIC_FIELDS_RENDER_ROOT") {
                use std::io::Write;
                for (suffix, image) in [("actual", &actual_image), ("expected", &expected_image)] {
                    let path = std::path::PathBuf::from(&root).join(format!(
                        "{label}-{}-{suffix}.rgba",
                        if name == ARTIST { "artist" } else { "lyrics" }
                    ));
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(path)
                        .unwrap()
                        .write_all(image.as_bytes())
                        .unwrap();
                }
            }
            let a = actual_image.as_bytes();
            let b = expected_image.as_bytes();
            let different = (y..y + h)
                .flat_map(|row| {
                    let start = (row * 900 + x) * 4;
                    a[start..start + w * 4].iter().zip(&b[start..start + w * 4])
                })
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(
                actual, wanted,
                "{label}: {name}; owner index {index}, canonical {canonical}, differing control bytes {different}"
            );
            assert_eq!(canonical, wanted);
            assert_eq!(different, 0, "{label}: exact rendered {name} rectangle");
        }
    }
}
fn both_lyrics() -> FieldRegistry {
    let mut r = FieldRegistry::default();
    r.roles.artist = Some(FieldId::LYRICS);
    r.roles.lyrics = Some(FieldId::LYRICS);
    r
}
#[test]
fn roles_delete_selected_and_same_name_readd_remain_visibly_null() {
    platform();
    let s = Session::new(both_lyrics());
    for label in [ARTIST, LYRICS] {
        s.gesture(label, slint::platform::Key::UpArrow);
        s.gesture(label, slint::platform::Key::DownArrow);
    }
    assert_eq!(s.selections.get(), 4);
    s.assert_choices("selected");
    s.apply(ListAction::Delete(FieldId::LYRICS));
    s.assert_choices("deleted");
    let fresh = s.add("Lyrics");
    assert_ne!(fresh, FieldId::LYRICS);
    s.assert_choices("readded");
    assert!(s.owner.borrow().saved().roles.artist.is_none());
    assert!(s.owner.borrow().saved().roles.lyrics.is_none());
    assert_eq!(s.selections.get(), 4);
}
#[test]
fn roles_reorder_insert_delete_preserve_identity_and_allow_intentional_selection() {
    platform();
    let s = Session::new(both_lyrics());
    s.gesture(ARTIST, slint::platform::Key::UpArrow);
    s.gesture(ARTIST, slint::platform::Key::DownArrow);
    s.gesture(LYRICS, slint::platform::Key::UpArrow);
    s.gesture(LYRICS, slint::platform::Key::DownArrow);
    s.apply(ListAction::Move(FieldId::LYRICS, 1));
    s.assert_choices("reordered");
    let inserted = s.add("Inserted field");
    s.apply(ListAction::Move(inserted, 1));
    s.assert_choices("inserted");
    s.apply(ListAction::Delete(inserted));
    s.assert_choices("other-deleted");
    s.apply(ListAction::Delete(FieldId::LYRICS));
    s.assert_choices("null");
    let fresh = s.add("Lyrics");
    s.assert_choices("null-readded");
    s.gesture(ARTIST, slint::platform::Key::DownArrow);
    s.gesture(LYRICS, slint::platform::Key::DownArrow);
    assert_eq!(s.owner.borrow().saved().roles.artist, Some(FieldId::TITLE));
    assert_eq!(s.owner.borrow().saved().roles.lyrics, Some(FieldId::TITLE));
    s.assert_choices("intentionally-selected");
    assert!(
        s.owner
            .borrow()
            .saved()
            .fields
            .iter()
            .any(|f| f.id == fresh)
    );
    assert_eq!(s.selections.get(), 6);
}
#[test]
fn roles_reset_keeps_null_and_external_preference_without_synthetic_selection() {
    platform();
    let s = Session::new(both_lyrics());
    s.apply(ListAction::SameFolderLyrics(false));
    s.apply(ListAction::Delete(FieldId::LYRICS));
    let fresh = s.add("Lyrics");
    s.apply(ListAction::ResetFields);
    s.assert_choices("reset-null");
    let r = s.owner.borrow();
    let r = r.saved();
    assert!(r.roles.artist.is_none() && r.roles.lyrics.is_none());
    assert!(!r.roles.same_folder_lyrics);
    assert!(r.next_custom_id > fresh.get());
    assert!(r.fields.iter().any(|f| f.id == FieldId::LYRICS));
    assert_eq!(s.selections.get(), 0);
}
#[test]
fn roles_unchanged_index_replacement_rejected_unrelated_and_null_transitions() {
    platform();
    let s = Session::new(both_lyrics());
    for label in [ARTIST, LYRICS] {
        s.gesture(label, slint::platform::Key::UpArrow);
        s.gesture(label, slint::platform::Key::DownArrow);
    }
    for _ in 0..2 {
        project(&s.view, &s.owner.borrow());
        render(&s.view);
    }
    s.assert_choices("equal-index-model");
    s.reject_next.set(true);
    s.gesture(ARTIST, slint::platform::Key::UpArrow);
    assert_eq!(s.owner.borrow().saved().roles.artist, Some(FieldId::LYRICS));
    s.assert_choices("rejected-save");
    s.apply(ListAction::Songs(FieldId::ARTIST, false));
    s.assert_choices("unrelated-save");
    s.rename(FieldId::LYRICS, "Lyric text");
    s.assert_choices("same-index-new-name");
    s.apply(ListAction::ArtistRole(None));
    s.assert_choices("artist-null");
    s.apply(ListAction::LyricsRole(None));
    s.assert_choices("both-null");
    s.gesture(ARTIST, slint::platform::Key::DownArrow);
    s.gesture(LYRICS, slint::platform::Key::DownArrow);
    s.assert_choices("null-to-selected");
    assert_eq!(s.selections.get(), 7);
}
#[test]
fn roles_pending_save_preserves_actual_choice_before_owner_hydration() {
    platform();
    let s = Session::new(both_lyrics());
    s.hold_next.set(true);
    s.gesture(ARTIST, slint::platform::Key::UpArrow);
    assert!(s.owner.borrow().busy());
    assert!(s.view.get_saving());
    assert_eq!(s.owner.borrow().saved().roles.artist, Some(FieldId::LYRICS));
    assert_eq!(
        s.owner.borrow().pending_save().unwrap().draft.roles.artist,
        Some(FieldId::ORIGINAL_ARTIST)
    );
    s.assert_choices("pending-actual-choice");
    s.acknowledge();
    s.assert_choices("acknowledged-choice");
    assert!(!s.owner.borrow().busy());
    assert!(!s.view.get_saving());
    s.apply(ListAction::ArtistRole(None));
    s.hold_next.set(true);
    s.gesture(ARTIST, slint::platform::Key::DownArrow);
    assert!(s.owner.borrow().saved().roles.artist.is_none());
    assert_eq!(
        s.owner.borrow().pending_save().unwrap().draft.roles.artist,
        Some(FieldId::TITLE)
    );
    s.assert_choices("pending-from-null");
    s.acknowledge();
    s.assert_choices("acknowledged-from-null");
    assert_eq!(
        s.selections.get(),
        2,
        "Only the two genuine gestures submit changes"
    );
}
#[test]
fn icon_selector_reconciles_cross_field_and_equal_owner_reopen() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::private_unstable_api::re_exports::AccessibleStringProperty;
    platform();
    let view = IconProjectionHarness::new().unwrap();
    let edits = Rc::new(Cell::new(0));
    let mut registry = FieldRegistry::default();
    registry
        .fields
        .iter_mut()
        .find(|f| f.id == FieldId::TITLE)
        .unwrap()
        .icon = owner::ICONS[3];
    registry
        .fields
        .iter_mut()
        .find(|f| f.id == FieldId::ARTIST)
        .unwrap()
        .icon = owner::ICONS[1];
    let editor = Rc::new(RefCell::new(FieldSettingsEditor::new(registry).unwrap()));
    editor.borrow_mut().open(FieldId::TITLE).unwrap();
    let (n, w, e) = (edits.clone(), view.as_weak(), editor.clone());
    view.on_edited(move |index| {
        n.set(n.get() + 1);
        e.borrow_mut()
            .edit(|p| p.definition.icon = owner::ICONS[index as usize])
            .unwrap();
        w.upgrade().unwrap().set_owner_icon(index);
    });
    let render_icon = || {
        view.window().set_size(slint::PhysicalSize::new(900, 700));
        view.show().unwrap();
        for _ in 0..3 {
            settle_style();
            view.window().take_snapshot().unwrap();
        }
    };
    view.set_owner_icon(3);
    render_icon();
    view.invoke_open();
    let i = window_item(view.window(), "Field icon");
    let g = i.geometry();
    let origin = i.map_to_window(g.origin);
    let position =
        slint::LogicalPosition::new(origin.x + g.size.width / 2., origin.y + g.size.height / 2.);
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    render_icon();
    for key in [Key::UpArrow, Key::DownArrow, Key::Escape] {
        let text: slint::SharedString = key.into();
        view.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        view.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        render_icon();
    }
    assert_eq!(edits.get(), 2);
    assert_eq!(view.get_owner_icon(), 3);
    editor.borrow_mut().cancel().unwrap();
    editor.borrow_mut().open(FieldId::ARTIST).unwrap();
    view.set_owner_icon(
        owner::icon_index(editor.borrow().popup.as_ref().unwrap().definition.icon) as i32,
    );
    view.invoke_open();
    view.invoke_blur_icon();
    render_icon();
    let actual = window_item(view.window(), "Field icon")
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap();
    assert_eq!(
        actual.as_str(),
        owner::ICON_LABELS[1],
        "New field's authoritative icon must replace the retained widget's user-selected index"
    );
    assert_eq!(edits.get(), 2, "Reconciliation must not emit an icon edit");
    use slint::private_unstable_api::re_exports::AccessibilityAction;
    window_item(view.window(), "Field icon")
        .accessible_action(&AccessibilityAction::SetValue("Date".into()));
    render_icon();
    assert_eq!(view.get_owner_icon(), 1);
    assert_eq!(edits.get(), 2);
    view.invoke_open();
    view.invoke_blur_icon();
    render_icon();
    assert_eq!(
        window_item(view.window(), "Field icon")
            .accessible_string_property(AccessibleStringProperty::Value)
            .unwrap()
            .as_str(),
        owner::ICON_LABELS[1],
        "Equal owner reopen reconciles rejected local icon text"
    );
    assert_eq!(
        editor.borrow().popup.as_ref().unwrap().definition.id,
        FieldId::ARTIST
    );
    assert_eq!(
        editor
            .borrow()
            .saved()
            .fields
            .iter()
            .find(|f| f.id == FieldId::TITLE)
            .unwrap()
            .icon,
        owner::ICONS[3]
    );
}

#[test]
fn information_roles_actual_dropdowns_bind_ids_and_keep_null_after_delete_reset(){
    platform();
    let s=Session::new(FieldRegistry::default());
    for name in ["Album","Album Artist","Track Number","Total Tracks","Disc Number","Total Discs","Genre","Composer"] {
        assert_eq!(value(&s.view,&format!("{name} application field")),name);
    }
    for _ in 0..3 {s.gesture("Album application field",slint::platform::Key::UpArrow);}
    assert_eq!(s.owner.borrow().saved().information_roles().fields[0],None);
    let custom=s.add("Credit");s.apply(ListAction::InformationRole(7,Some(custom)));
    assert_eq!(value(&s.view,"Composer application field"),"Credit");
    s.rename(custom,"Credit 日本語");assert_eq!(value(&s.view,"Composer application field"),"Credit 日本語");
    s.apply(ListAction::Delete(custom));s.apply(ListAction::ResetFields);
    assert_eq!(value(&s.view,"Composer application field"),"Unselected");assert_eq!(value(&s.view,"Album application field"),"Unselected");
}
