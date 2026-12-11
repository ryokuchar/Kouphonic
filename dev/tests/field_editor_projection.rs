// GPL-3.0-only. Reused production editor, real keyboard edits, stable-ID draft owner.
#[allow(dead_code)]
#[path = "../../src/ui/field_settings.rs"]
mod owner;
use kouphonic::library_fields::{FieldId, FieldRegistry, NativeFamily};
use owner::{FieldSettingsEditor, family_label};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

slint::slint! {
    import { FieldEditor, FieldFamilyDraft } from "../../src/field_editor.slint";
    export component NameProjectionHarness inherits Window {
        width: 900px; height: 820px; default-font-size: 14px;
        in-out property <string> name;
        in property <string> error;
        in property <int> field-icon;
        in property <[FieldFamilyDraft]> families;
        out property <bool> can-save: editor.can-save;
        callback edited(string);
        callback commit;
        callback cancel;
        public function focus-name() { editor.focus-first(); }
        public function focus-cancel() { editor.focus-cancel(); }
        public function submit() { editor.submit(); }
        public function dismiss() { editor.dismiss(); }
        editor := FieldEditor {
            width:parent.width; height:parent.height; name:root.name;
            error:root.error; busy:false; readback-available:false;
            icon-index:root.field-icon;
            families:root.families;
            name-edited(value)=>{root.edited(value);}
            commit=>{root.commit();} cancel=>{root.cancel();}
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
        fn duration_since_start(&self) -> std::time::Duration {
            std::time::Duration::ZERO
        }
    }
    slint::platform::set_platform(Box::new(Fixed)).unwrap();
}
fn render(v: &NameProjectionHarness) {
    v.window().set_size(slint::PhysicalSize::new(900, 820));
    v.show().unwrap();
    for _ in 0..2 {
        slint::platform::update_timers_and_animations();
        v.window().take_snapshot().unwrap();
    }
}
fn key(v: &NameProjectionHarness, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    let text: slint::SharedString = key.into();
    v.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    v.window().dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}
fn type_text(v: &NameProjectionHarness, text: &str) {
    use slint::platform::WindowEvent;
    for ch in text.chars() {
        let text: slint::SharedString = ch.to_string().into();
        v.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        v.window().dispatch_event(WindowEvent::KeyReleased { text });
    }
    slint::platform::update_timers_and_animations();
}
fn replace_name(v: &NameProjectionHarness, text: &str) {
    use slint::platform::{Key, WindowEvent};
    v.invoke_focus_name();
    v.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    type_text(v, "a");
    v.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    type_text(v, text);
}
// This invokes the same shipping Slint accessible SetValue action used by a
// native provider, under the isolated renderer. It does not emulate Windows UIA.
fn name_item(v: &NameProjectionHarness) -> slint::private_unstable_api::re_exports::ItemRc {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    let mut pending = vec![ItemRc::new_root(
        WindowInner::from_pub(v.window()).component(),
    )];
    let mut found = Vec::new();
    let mut visited = 0;
    while let Some(item) = pending.pop() {
        visited += 1;
        assert!(visited <= 1024);
        if item
            .accessible_string_property(AccessibleStringProperty::Label)
            .as_deref()
            == Some("Field display name")
        {
            found.push(item.clone());
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            pending.push(item);
        }
    }
    assert_eq!(
        found.len(),
        1,
        "Find the actual accessible name editor uniquely"
    );
    found.pop().unwrap()
}
fn accessible_name(v: &NameProjectionHarness, value: &str) {
    use slint::private_unstable_api::re_exports::AccessibilityAction;
    name_item(v).accessible_action(&AccessibilityAction::SetValue(value.into()));
    slint::platform::update_timers_and_animations();
}
fn name_rect(v: &NameProjectionHarness) -> (usize, usize, usize, usize) {
    let item = name_item(v);
    let geometry = item.geometry();
    let origin = item.map_to_window(geometry.origin);
    (
        origin.x.floor() as usize,
        origin.y.floor() as usize,
        geometry.size.width.ceil() as usize,
        geometry.size.height.ceil() as usize,
    )
}
fn project(v: &NameProjectionHarness, e: &FieldSettingsEditor) {
    let Some(p) = &e.popup else { return };
    if v.get_name().as_str() != p.definition.name {
        v.set_name(p.definition.name.as_str().into());
    }
    v.set_field_icon(owner::effective_icon_index(&p.definition) as i32);
    v.set_error(
        p.validate()
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
            .into(),
    );
    v.set_families(ModelRc::new(VecModel::from(
        p.family_order
            .iter()
            .map(|f| FieldFamilyDraft {
                family: f.index() as i32,
                label: family_label(*f).into(),
                text: p.candidates[f.index()].as_str().into(),
            })
            .collect::<Vec<_>>(),
    )));
}
struct Session {
    view: NameProjectionHarness,
    owner: Rc<RefCell<FieldSettingsEditor>>,
    edits: Rc<Cell<usize>>,
    saves: Rc<Cell<usize>>,
}
impl Session {
    fn new(registry: FieldRegistry) -> Self {
        let view = NameProjectionHarness::new().unwrap();
        let owner = Rc::new(RefCell::new(FieldSettingsEditor::new(registry).unwrap()));
        let edits = Rc::new(Cell::new(0));
        let saves = Rc::new(Cell::new(0));
        let (e, n, w) = (owner.clone(), edits.clone(), view.as_weak());
        view.on_edited(move |text| {
            n.set(n.get() + 1);
            let mut e = e.borrow_mut();
            e.edit(|p| p.definition.name = text.to_string()).unwrap();
            project(&w.upgrade().unwrap(), &e);
        });
        let (e, n) = (owner.clone(), saves.clone());
        view.on_commit(move || {
            let mut e = e.borrow_mut();
            let request = e.commit(n.get() as u64 + 1).unwrap();
            assert!(e.durable(request.request_id, &request.draft));
            n.set(n.get() + 1);
        });
        let e = owner.clone();
        view.on_cancel(move || e.borrow_mut().cancel().unwrap());
        Self {
            view,
            owner,
            edits,
            saves,
        }
    }
    fn open(&self, id: FieldId) {
        self.owner.borrow_mut().open(id).unwrap();
        project(&self.view, &self.owner.borrow());
        render(&self.view);
        self.view.invoke_focus_name();
    }
    fn assert_projection(&self, label: &str) {
        self.view.invoke_focus_cancel();
        render(&self.view);
        let expected = NameProjectionHarness::new().unwrap();
        project(&expected, &self.owner.borrow());
        render(&expected);
        expected.invoke_focus_cancel();
        render(&expected);
        let actual = self.view.window().take_snapshot().unwrap();
        let canonical = expected.window().take_snapshot().unwrap();
        let a = actual.as_bytes();
        let b = canonical.as_bytes();
        if let Some(root) = std::env::var_os("KOUPHONIC_FIELDS_RENDER_ROOT") {
            use std::io::Write;
            let root = std::path::PathBuf::from(root);
            for (suffix, bytes) in [("actual", a), ("expected", b)] {
                let p = root.join(format!("{label}-{suffix}.rgb"));
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(p)
                    .unwrap()
                    .write_all(bytes)
                    .unwrap();
            }
        }
        assert_eq!(a.len(), b.len());
        // Compare exactly the rendered name control, with geometry and AX value
        // checked separately. A reused ScrollView's thumb can retain a different
        // extent while its offscreen text layout settles; that is not name text.
        let rect = name_rect(&self.view);
        assert_eq!(rect, name_rect(&expected));
        let (x, y, width, height) = rect;
        assert!(width > 0 && height > 0 && x + width <= 900 && y + height <= 820);
        let different = (y..y + height)
            .flat_map(|row| {
                let start = (row * 900 + x) * 4;
                a[start..start + width * 4]
                    .iter()
                    .zip(&b[start..start + width * 4])
            })
            .filter(|(a, b)| a != b)
            .count();
        use slint::private_unstable_api::re_exports::AccessibleStringProperty;
        let actual_name = name_item(&self.view)
            .accessible_string_property(AccessibleStringProperty::Value)
            .unwrap();
        let expected_name = self
            .owner
            .borrow()
            .popup
            .as_ref()
            .unwrap()
            .definition
            .name
            .clone();
        eprintln!(
            "{label}: actual={actual_name:?}, owner={expected_name:?}, differing rendered bytes={different}"
        );
        assert_eq!(actual_name.as_str(), expected_name);
        assert_eq!(
            different, 0,
            "{label}: rendered name differs from a fresh editor for the same owned draft"
        );
        expected.hide().unwrap();
    }
}
#[test]
fn reused_name_accessible_writes_cross_field_reopen_equal_empty_and_caret() {
    platform();
    let s = Session::new(FieldRegistry::default());
    s.open(FieldId::TITLE);
    accessible_name(&s.view, "Track name");
    assert_eq!(
        s.owner.borrow().popup.as_ref().unwrap().definition.name,
        "Track name"
    );
    s.view.invoke_submit();
    s.open(FieldId::ARTIST);
    s.assert_projection("ax-title-artist");
    accessible_name(&s.view, "Canceled Artist");
    s.view.invoke_dismiss();
    s.open(FieldId::ARTIST);
    s.assert_projection("ax-same-reopen");
    accessible_name(&s.view, "");
    assert!(!s.view.get_can_save());
    s.view.invoke_dismiss();
    s.open(FieldId::TITLE);
    s.assert_projection("ax-empty-cancel-title");
    accessible_name(&s.view, "Track name");
    s.view.invoke_focus_name();
    use slint::private_unstable_api::re_exports::AccessibilityAction;
    name_item(&s.view).accessible_action(&AccessibilityAction::SetSelectionOffsets(5, 5));
    type_text(&s.view, "Q");
    project(&s.view, &s.owner.borrow());
    type_text(&s.view, "R");
    assert_eq!(
        s.owner.borrow().popup.as_ref().unwrap().definition.name,
        "TrackQR name"
    );
    s.view.invoke_dismiss();
    assert_eq!(s.saves.get(), 1);
    assert_eq!(
        s.owner
            .borrow()
            .saved()
            .field(FieldId::ARTIST)
            .unwrap()
            .name,
        "Artist"
    );
}
#[test]
fn reused_name_title_to_artist_and_reverse_preserves_stable_identity() {
    platform();
    let s = Session::new(FieldRegistry::default());
    for (id, name, next, label) in [
        (
            FieldId::TITLE,
            "Track name",
            FieldId::ARTIST,
            "title-to-artist",
        ),
        (
            FieldId::ARTIST,
            "Performer",
            FieldId::TITLE,
            "artist-to-title",
        ),
    ] {
        s.open(id);
        replace_name(&s.view, name);
        assert_eq!(s.owner.borrow().popup.as_ref().unwrap().definition.id, id);
        assert_eq!(
            s.owner.borrow().popup.as_ref().unwrap().definition.name,
            name
        );
        s.view.invoke_submit();
        assert_eq!(s.owner.borrow().saved().field(id).unwrap().name, name);
        s.open(next);
        s.assert_projection(label);
        assert_eq!(s.owner.borrow().popup.as_ref().unwrap().definition.id, next);
        s.view.invoke_dismiss();
    }
    assert_eq!(s.saves.get(), 2);
    assert_eq!(s.owner.borrow().saved().fields[0].id, FieldId::TITLE);
}
#[test]
fn reused_name_cancel_then_other_and_same_existing_drafts() {
    platform();
    let mut registry = FieldRegistry::default();
    registry.fields[0].name = "Track label 音楽".into();
    registry.fields[1].name = "Performer 演奏者".into();
    let s = Session::new(registry.clone());
    for (id, next, label) in [
        (FieldId::TITLE, FieldId::ARTIST, "cancel-title-artist"),
        (FieldId::ARTIST, FieldId::TITLE, "cancel-artist-title"),
        (FieldId::TITLE, FieldId::TITLE, "cancel-title-reopen"),
    ] {
        s.open(id);
        replace_name(&s.view, "Discarded draft");
        s.view.invoke_dismiss();
        assert_eq!(s.owner.borrow().saved(), &registry);
        s.open(next);
        s.assert_projection(label);
        s.view.invoke_dismiss();
    }
    assert_eq!(s.saves.get(), 0);
}
#[test]
fn reused_name_same_draft_caret_and_duplicate_validation_remain_owned() {
    platform();
    let s = Session::new(FieldRegistry::default());
    s.open(FieldId::TITLE);
    s.view.invoke_focus_name();
    key(&s.view, slint::platform::Key::End);
    key(&s.view, slint::platform::Key::LeftArrow);
    type_text(&s.view, "-");
    project(&s.view, &s.owner.borrow());
    key(&s.view, slint::platform::Key::LeftArrow);
    type_text(&s.view, "Q");
    assert_eq!(
        s.owner.borrow().popup.as_ref().unwrap().definition.name,
        "TitlQ-e"
    );
    let edits = s.edits.get();
    s.assert_projection("same-draft-caret");
    assert_eq!(s.edits.get(), edits, "projection is not another user edit");
    s.view.invoke_dismiss();
    s.open(FieldId::ARTIST);
    replace_name(&s.view, "  tItLe  ");
    render(&s.view);
    assert!(!s.view.get_can_save());
    assert!(s.view.get_error().contains("already used"));
    s.view.invoke_submit();
    assert_eq!(s.saves.get(), 0);
    assert_eq!(
        s.owner.borrow().popup.as_ref().unwrap().definition.id,
        FieldId::ARTIST
    );
    replace_name(&s.view, "  aRtIsT  ");
    render(&s.view);
    assert!(
        s.view.get_can_save(),
        "self identity is excluded from duplicate comparison"
    );
    s.view.invoke_submit();
    assert_eq!(s.saves.get(), 1);
    assert_eq!(
        s.owner
            .borrow()
            .saved()
            .field(FieldId::ARTIST)
            .unwrap()
            .name,
        "aRtIsT"
    );
    assert_eq!(
        s.owner.borrow().saved().field(FieldId::TITLE).unwrap().name,
        "Title"
    );
    assert_eq!(s.owner.borrow().saved().family_order, NativeFamily::ALL);
}
#[test]
fn reused_name_owner_changes_without_refocus_include_empty_draft() {
    platform();
    let s = Session::new(FieldRegistry::default());
    s.open(FieldId::TITLE);
    accessible_name(&s.view, "Local draft");
    for (name, label) in [("", "owner-empty"), ("Restored owner", "owner-restored")] {
        s.owner
            .borrow_mut()
            .edit(|p| p.definition.name = name.into())
            .unwrap();
        let edits = s.edits.get();
        project(&s.view, &s.owner.borrow());
        s.assert_projection(label);
        assert_eq!(s.edits.get(), edits);
        assert_eq!(s.view.get_can_save(), !name.is_empty());
    }
    s.view.invoke_dismiss();
    assert_eq!(s.saves.get(), 0);
    assert_eq!(
        s.owner.borrow().saved().field(FieldId::TITLE).unwrap().name,
        "Title"
    );
}
#[test]
fn rejected_local_accessibility_text_is_restored_before_and_after_reopen() {
    use slint::private_unstable_api::re_exports::AccessibleStringProperty;
    platform();
    let v = NameProjectionHarness::new().unwrap();
    v.set_name("Title".into());
    render(&v);
    v.invoke_focus_name();
    // The owner rejects these writes by retaining the previous name.
    for value in ["Rejected local draft", ""] {
        accessible_name(&v, value);
        assert_eq!(v.get_name(), "Title");
        assert_eq!(
            name_item(&v)
                .accessible_string_property(AccessibleStringProperty::Value)
                .unwrap()
                .as_str(),
            "Title"
        );
        v.invoke_dismiss();
        v.invoke_focus_name();
        assert_eq!(
            name_item(&v)
                .accessible_string_property(AccessibleStringProperty::Value)
                .unwrap(),
            "Title"
        );
    }
}
