// GPL-3.0-only. Actual popup widgets on a software renderer; no native window.
use slint::private_unstable_api::re_exports::{
    AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
};
use slint::{ComponentHandle, ModelRc, VecModel};
#[path = "keyboard_navigation.rs"]
mod keyboard_navigation;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

#[allow(dead_code, reason = "The popup fixture exercises the editor without the root graph gesture binding")]
#[path = "../../src/ui/eq_editor.rs"]
mod eq_editor;

slint::slint! {
    import { PlaylistDialog } from "../../src/playlist_dialog.slint";
    import { PlaylistDialogKind, PlaylistSubmission } from "../../src/playlist_types.slint";
    import { QueuePopup } from "../../src/queue_popup.slint";
    import { QueueChoice } from "../../src/queue_types.slint";
    import { EqProfileDialog } from "../../src/eq_profile_dialog.slint";
    import { FieldEditor } from "../../src/field_editor.slint";
    import { MetadataPriorityDialog } from "../../src/metadata_priority_dialog.slint";
    import { DestinationPicker } from "../../src/destination_picker.slint";
    export component PickerHarness inherits Window {
        width:900px;height:820px;
        in-out property <bool> shown;
        in-out property <bool> pending;
        in-out property <string> session:"one";
        in-out property <string> playlist;
        in-out property <string> queue;
        public function dismiss(){picker.dismiss();}
        picker:=DestinationPicker {width:parent.width;height:parent.height;shown<=>root.shown;session:root.session;source-ready:true;pending:root.pending;playlist-draft<=>root.playlist;queue-draft<=>root.queue;}
    }
    export component PlaylistHarness inherits Window {
        width:640px; height:720px;
        in-out property <string> revision:"one";
        out property <string> draft:dialog.draft;
        out property <bool> pending:dialog.pending;
        out property <bool> shown:dialog.shown;
        callback submitted(PlaylistSubmission,int,string,string,string,string);
        public function open(kind:PlaylistDialogKind,target:string,name:string) {dialog.open(kind,target,name,"");}
        public function dismiss(){dialog.dismiss();}
        public function submit(){dialog.submit();}
        public function outcome(serial:int,ok:bool){dialog.outcome(serial,ok,"");}
        dialog:=PlaylistDialog {width:parent.width;height:parent.height;revision:root.revision;motion-speed:3;
            in-out property <string> valid;
            validated-draft:self.valid; normalized-name:self.valid;
            draft-edited(value)=>{self.valid=value;}
            submitted(a,s,t,n,r,c)=>{root.submitted(a,s,t,n,r,c);}
        }
    }
    export component QueueHarness inherits Window {
        width:640px;height:720px;
        in property <[QueueChoice]> choices;
        out property <string> draft:popup.rename-draft;
        in-out property <string> create-draft;
        out property <bool> pending:popup.rename-pending;
        out property <bool> shown:popup.shown;
        callback renamed(string,string,string);
        callback created(string,string);
        public function open(){popup.open();}
        public function dismiss(){popup.dismiss();}
        public function rename(index:int){popup.begin-rename(index);}
        public function save(){popup.finish-rename();}
        public function result(ok:bool){popup.rename-result(ok);}
        public function create(){popup.submit-create();}
        public function create-result(ok:bool){popup.create-result(ok);}
        popup:=QueuePopup {width:parent.width;height:parent.height;choices:root.choices;revision:"one";enabled:true;user-count:2;motion-speed:3;
            create-draft<=>root.create-draft;
            renamed(t,n,r)=>{root.renamed(t,n,r);}created(n,r)=>{root.created(n,r);}
            pointer-watch-arm=>{return true;}pointer-watch-valid=>{return true;}
        }
    }
    export component ProfileHarness inherits Window {
        preferred-width:420px;preferred-height:540px;min-width:0px;min-height:0px;
        in-out property <string> name:"Profile 音🎵";
        in property <int> kind:1;
        in property <string> profile;
        in property <string> notice;
        out property <bool> cancel-focused:dialog.cancel-focused;
        out property <length> dialog-height:dialog.height;
        callback commit;
        callback cancel;
        public function open(){dialog.open-editor();}
        public function refocus(){dialog.focus-first();}
        dialog:=EqProfileDialog {width:parent.width;height:parent.height;kind:root.kind;name:root.name;profile:root.profile;notice:root.notice;name-edited(t)=>{root.name=t;}confirmed=>{root.commit();}cancel=>{root.cancel();}}
    }
    export component FieldHarness inherits Window {
        width:900px;height:820px;
        in-out property <string> name:"Artist 音🎵";
        in-out property <bool> busy;
        callback commit;
        callback cancel;
        public function open(){dialog.open-editor();}
        dialog:=FieldEditor {width:parent.width;height:parent.height;name:root.name;busy:root.busy;name-edited(t)=>{root.name=t;}commit=>{root.commit();}cancel=>{root.cancel();}}
    }
    export component MetadataHarness inherits Window {
        width:760px;height:700px;
        in-out property <string> text:"Vorbis:ARTIST";
        in-out property <bool> busy;
        callback commit;
        callback cancel;
        public function open(){dialog.open-editor();}
        dialog:=MetadataPriorityDialog {width:parent.width;height:parent.height;text:root.text;busy:root.busy;available:true;edited(t)=>{root.text=t;}commit=>{root.commit();}cancel=>{root.cancel();}}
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
        fn duration_since_start(&self) -> Duration {
            Duration::ZERO
        }
    }
    slint::platform::set_platform(Box::new(Fixed)).unwrap();
}
thread_local! {static FRAME:Cell<usize>=const{Cell::new(0)};}
fn render(v: &impl ComponentHandle) {
    if v.window().size().width == 0 {
        v.window().set_size(slint::PhysicalSize::new(900, 820));
    }
    v.show().unwrap();
    for _ in 0..2 {
        slint::platform::update_timers_and_animations();
        v.window().take_snapshot().unwrap();
    }
    if let Some(root) = std::env::var_os("KOUPHONIC_POPUP_RENDER_ROOT") {
        use std::io::Write;
        let shot = v.window().take_snapshot().unwrap();
        let n = FRAME.with(|f| {
            let n = f.get();
            f.set(n + 1);
            n
        });
        let mut f =
            std::fs::File::create(std::path::PathBuf::from(root).join(format!("frame-{n:03}.ppm")))
                .unwrap();
        write!(f, "P6\n{} {}\n255\n", shot.width(), shot.height()).unwrap();
        let rgb: Vec<u8> = shot
            .as_bytes()
            .chunks_exact(4)
            .flat_map(|p| p[..3].iter().copied())
            .collect();
        f.write_all(&rgb).unwrap();
    }
}
fn key(v: &impl ComponentHandle, text: impl Into<slint::SharedString>) {
    let text = text.into();
    v.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    v.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
    render(v);
}
fn item(v: &impl ComponentHandle, label: &str) -> ItemRc {
    matching_item(v, label, |_| true)
}

fn matching_item(
    v: &impl ComponentHandle,
    label: &str,
    matches: impl Fn(&ItemRc) -> bool,
) -> ItemRc {
    let mut stack = vec![ItemRc::new_root(
        WindowInner::from_pub(v.window()).component(),
    )];
    let mut found = Vec::new();
    while let Some(i) = stack.pop() {
        if i.is_accessible()
            && i.is_visible()
            && i.accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some(label)
            && matches(&i)
        {
            found.push(i.clone());
        }
        let mut c = i.first_child();
        while let Some(i) = c {
            c = i.next_sibling();
            stack.push(i);
        }
    }
    assert_eq!(found.len(), 1, "unique editor/action: {label}");
    found.pop().unwrap()
}
fn value(v: &impl ComponentHandle, label: &str) -> String {
    item(v, label)
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap()
        .to_string()
}
fn set(v: &impl ComponentHandle, label: &str, text: &str) {
    item(v, label).accessible_action(&AccessibilityAction::SetValue(text.into()));
    render(v);
}
fn activate(v: &impl ComponentHandle, label: &str) {
    item(v, label).accessible_action(&AccessibilityAction::Default);
    slint::platform::update_timers_and_animations();
}

#[test]
fn popup_playlist_canceled_create_and_rename_rehydrate_visible_unicode_end_caret() {
    platform();
    let v = PlaylistHarness::new().unwrap();
    render(&v);
    v.invoke_open(PlaylistDialogKind::Create, "".into(), "".into());
    render(&v);
    set(&v, "Playlist name", "Canceled other popup");
    v.invoke_dismiss();
    for (target, name) in [("a", "Same 音🎵"), ("a", "Same 音🎵"), ("b", "Other 🎻")] {
        v.invoke_open(PlaylistDialogKind::Rename, target.into(), name.into());
        render(&v);
        assert_eq!(value(&v, "Playlist name"), name);
        key(&v, "終");
        assert_eq!(value(&v, "Playlist name"), format!("{name}終"));
        assert_eq!(v.get_draft().as_str(), format!("{name}終"));
        key(&v, slint::platform::Key::Escape);
    }
}

#[test]
fn popup_playlist_enter_submits_once_with_captured_identity_and_delayed_outcome() {
    platform();
    let v = PlaylistHarness::new().unwrap();
    render(&v);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    let weak = v.as_weak();
    v.on_submitted(move |a, serial, t, n, _, _| {
        assert!(weak.upgrade().unwrap().get_pending());
        s.borrow_mut().push((a, serial, t, n));
    });
    v.invoke_open(PlaylistDialogKind::Rename, "a".into(), "Actual 音楽".into());
    render(&v);
    let save = item(&v, "Save");
    let cancel = item(&v, "Cancel");
    assert!(
        (save.map_to_window(save.geometry().origin).y
            - cancel.map_to_window(cancel.geometry().origin).y)
            .abs()
            < 1.
    );
    key(&v, slint::platform::Key::Return);
    assert_eq!(seen.borrow().len(), 1);
    activate(&v, "Save");
    v.invoke_submit();
    assert_eq!(seen.borrow().len(), 1);
    set(&v, "Playlist name", "Unadmitted accessibility edit");
    assert_eq!(v.get_draft(), "Actual 音楽");
    assert_eq!(value(&v, "Playlist name"), "Actual 音楽");
    let serial = seen.borrow()[0].1;
    v.invoke_dismiss();
    v.invoke_open(PlaylistDialogKind::Rename, "b".into(), "B".into());
    v.invoke_outcome(serial, true);
    assert_eq!(v.get_draft(), "B");
    assert_eq!(seen.borrow()[0].2, "a");
    assert_eq!(seen.borrow()[0].3, "Actual 音楽");
}

#[test]
fn popup_playlist_held_delete_key_does_not_dismiss_pending_result() {
    use slint::platform::{Key, WindowEvent};
    platform();
    let v = PlaylistHarness::new().unwrap();
    let submitted = Rc::new(Cell::new(None));
    let sink = submitted.clone();
    v.on_submitted(move |action, serial, target, _, _, _| {
        assert!(matches!(action, PlaylistSubmission::Delete));
        assert_eq!(target, "a");
        assert!(sink.replace(Some(serial)).is_none());
    });
    render(&v);
    v.invoke_open(
        PlaylistDialogKind::Delete,
        "a".into(),
        "Playlist 音🎵".into(),
    );
    render(&v);
    key(&v, Key::Tab);
    v.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Return.into(),
    });
    render(&v);
    assert!(v.get_pending());
    v.window().dispatch_event(WindowEvent::KeyPressRepeated {
        text: Key::Return.into(),
    });
    v.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Return.into(),
    });
    render(&v);
    assert!(v.get_shown() && v.get_pending());
    v.invoke_outcome(submitted.get().unwrap(), true);
    assert!(!v.get_shown());
}

fn queue() -> QueueHarness {
    let v = QueueHarness::new().unwrap();
    v.set_choices(ModelRc::new(VecModel::from(vec![
        QueueChoice {
            token: "a".into(),
            name: "Queue 音🎵".into(),
            temporary: false,
        },
        QueueChoice {
            token: "b".into(),
            name: "Other 🎻".into(),
            temporary: false,
        },
    ])));
    render(&v);
    v.invoke_open();
    v
}

#[test]
fn popup_queue_blur_cancel_target_switch_and_reopen_never_submit() {
    platform();
    let v = queue();
    let calls = Rc::new(Cell::new(0));
    let c = calls.clone();
    v.on_renamed(move |_, _, _| c.set(c.get() + 1));
    v.invoke_rename(0);
    render(&v);
    key(&v, "終");
    assert_eq!(v.get_draft(), "Queue 音🎵終");
    key(&v, slint::platform::Key::Tab);
    assert_eq!(v.get_draft(), "Queue 音🎵終");
    assert_eq!(calls.get(), 0);
    activate(&v, "Cancel");
    assert_eq!(calls.get(), 0);
    v.invoke_rename(0);
    render(&v);
    assert_eq!(value(&v, "Rename queue Queue 音🎵"), "Queue 音🎵");
    set(&v, "Rename queue Queue 音🎵", "Unconfirmed");
    v.invoke_rename(1);
    render(&v);
    assert_eq!(v.get_draft(), "Other 🎻");
    v.set_create_draft("Not created".into());
    v.invoke_dismiss();
    assert_eq!(calls.get(), 0);
    v.invoke_open();
    assert_eq!(v.get_create_draft(), "");
    v.invoke_rename(0);
    key(&v, slint::platform::Key::Escape);
    assert_eq!(calls.get(), 0);
}

#[test]
fn popup_queue_enter_once_sync_reject_and_pending_dismiss_blocks_conflicting_reopen() {
    platform();
    let v = queue();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    let weak = v.as_weak();
    v.on_renamed(move |t, n, r| {
        let v = weak.upgrade().unwrap();
        assert!(v.get_pending());
        s.borrow_mut().push((t, n, r));
        v.invoke_result(false);
    });
    v.invoke_rename(0);
    render(&v);
    key(&v, "終");
    key(&v, slint::platform::Key::Return);
    assert_eq!(seen.borrow().len(), 1);
    key(&v, slint::platform::Key::Tab);
    assert_eq!(seen.borrow().len(), 1);
    let s = seen.clone();
    v.on_renamed(move |t, n, r| s.borrow_mut().push((t, n, r)));
    v.invoke_save();
    assert!(v.get_pending());
    set(
        &v,
        "Rename queue Queue 音🎵",
        "Unadmitted accessibility edit",
    );
    assert_eq!(v.get_draft(), "Queue 音🎵終");
    v.invoke_dismiss();
    v.invoke_open();
    assert!(!v.get_shown());
    assert!(v.get_pending());
    v.invoke_result(true);
    v.invoke_open();
    v.invoke_rename(1);
    render(&v);
    assert_eq!(v.get_draft(), "Other 🎻");
    assert_eq!(seen.borrow().len(), 2);
    v.set_create_draft("New queue".into());
    v.invoke_create();
    set(&v, "New queue name", "Tamper");
    assert_eq!(v.get_create_draft(), "New queue");
    v.invoke_dismiss();
    v.invoke_open();
    assert!(!v.get_shown());
    v.invoke_create_result(true);
    v.invoke_open();
    assert!(v.get_shown());
    assert_eq!(v.get_create_draft(), "");
}

#[test]
fn popup_profile_equal_owner_open_hydrates_once_end_caret_and_no_blur_commit() {
    platform();
    let v = ProfileHarness::new().unwrap();
    render(&v);
    let calls = Rc::new(Cell::new(0));
    let c = calls.clone();
    v.on_commit(move || c.set(c.get() + 1));
    for _ in 0..2 {
        v.set_name("Profile 音🎵".into());
        v.invoke_open();
        render(&v);
        key(&v, "終");
        assert_eq!(value(&v, "Profile name"), "Profile 音🎵終");
        v.invoke_refocus();
        key(&v, "続");
        assert_eq!(v.get_name(), "Profile 音🎵終続");
        key(&v, slint::platform::Key::Tab);
        assert_eq!(calls.get(), 0);
    }
}

#[test]
fn popup_profile_delete_reveals_its_actions_in_a_short_viewport() {
    use slint::platform::Key;
    platform();
    let v = ProfileHarness::new().unwrap();
    v.window().set_size(slint::PhysicalSize::new(300, 138));
    v.set_kind(2);
    v.set_profile(format!("{}音🎵", "W".repeat(60)).into());
    v.set_notice("Could not remove the profile. ".repeat(9).into());
    let cancels = Rc::new(Cell::new(0));
    let sink = cancels.clone();
    v.on_cancel(move || sink.set(sink.get() + 1));
    let commits = Rc::new(Cell::new(0));
    let sink = commits.clone();
    v.on_commit(move || sink.set(sink.get() + 1));
    render(&v);
    v.invoke_open();
    render(&v);
    assert_eq!(v.get_dialog_height(), 138.);
    assert!(v.get_cancel_focused());
    for label in ["Cancel", "Delete profile"] {
        let action = matching_item(&v, label, |item| {
            item.accessible_role() == slint::private_unstable_api::re_exports::AccessibleRole::Button
        });
        let geometry = action.geometry();
        let origin = action.map_to_window(geometry.origin);
        assert!(
            origin.y >= 0. && origin.y + geometry.size.height <= 138.,
            "{label} top {} and height {} must fit the 138-pixel viewport",
            origin.y,
            geometry.size.height
        );
    }
    key(&v, Key::Return);
    assert_eq!(commits.get(), 1);
    assert_eq!(cancels.get(), 0);
    key(&v, Key::Escape);
    assert_eq!(cancels.get(), 1);
}

#[test]
fn popup_profile_enter_confirms_rename_and_leaves_creation_to_its_buttons() {
    use slint::platform::Key;
    platform();
    let v = ProfileHarness::new().unwrap();
    render(&v);
    let calls = Rc::new(Cell::new(0));
    let sink = calls.clone();
    v.on_commit(move || sink.set(sink.get() + 1));

    v.invoke_open();
    render(&v);
    key(&v, Key::Return);
    assert_eq!(calls.get(), 1);

    v.set_kind(3);
    v.invoke_open();
    render(&v);
    key(&v, Key::Return);
    assert_eq!(calls.get(), 1);
    activate(&v, "Create");
    assert_eq!(calls.get(), 2);
}

#[test]
fn popup_field_and_metadata_escape_share_pending_cancel_guard_and_multiline_enter() {
    platform();
    let f = FieldHarness::new().unwrap();
    render(&f);
    f.invoke_open();
    key(&f, "終");
    assert_eq!(f.get_name(), "Artist 音🎵終");
    let canceled = Rc::new(Cell::new(0));
    let c = canceled.clone();
    f.on_cancel(move || c.set(c.get() + 1));
    f.set_busy(true);
    set(&f, "Field display name", "Tamper");
    assert_eq!(f.get_name(), "Artist 音🎵終");
    assert_eq!(value(&f, "Field display name"), "Artist 音🎵終");
    key(&f, slint::platform::Key::Escape);
    assert_eq!(canceled.get(), 0);
    f.set_busy(false);
    key(&f, slint::platform::Key::Escape);
    assert_eq!(canceled.get(), 1);
    f.hide().unwrap();
    let m = MetadataHarness::new().unwrap();
    render(&m);
    m.invoke_open();
    let saves = Rc::new(Cell::new(0));
    let s = saves.clone();
    m.on_commit(move || s.set(s.get() + 1));
    key(&m, slint::platform::Key::Return);
    assert!(m.get_text().contains('\n'));
    assert_eq!(saves.get(), 0);
    let c = canceled.clone();
    m.on_cancel(move || c.set(c.get() + 1));
    m.set_busy(true);
    key(&m, slint::platform::Key::Escape);
    assert_eq!(canceled.get(), 1);
    m.set_busy(false);
    key(&m, slint::platform::Key::Escape);
    assert_eq!(canceled.get(), 2);
}

#[test]
fn popup_destination_columns_keep_in_popup_drafts_guard_pending_and_discard_on_dismiss() {
    platform();
    let v = PickerHarness::new().unwrap();
    render(&v);
    v.set_shown(true);
    render(&v);
    set(&v, "New Playlist name", "Playlist draft");
    set(&v, "New Queue name", "Queue draft");
    key(&v, slint::platform::Key::Tab);
    assert_eq!(v.get_playlist(), "Playlist draft");
    assert_eq!(v.get_queue(), "Queue draft");
    v.set_pending(true);
    set(&v, "New Playlist name", "Tamper");
    assert_eq!(v.get_playlist(), "Playlist draft");
    v.invoke_dismiss();
    assert_eq!(
        v.get_playlist(),
        "Playlist draft",
        "submitted presentation belongs to its original owner"
    );
    // Model the original owner's retirement and next empty PickerKey.
    v.set_pending(false);
    v.set_session("two".into());
    v.set_playlist("".into());
    v.set_queue("".into());
    v.set_shown(true);
    render(&v);
    assert_eq!(value(&v, "New Playlist name"), "");
    assert_eq!(value(&v, "New Queue name"), "");
    set(&v, "New Playlist name", "Canceled");
    v.invoke_dismiss();
    assert_eq!(v.get_playlist(), "");
    assert_eq!(v.get_queue(), "");
}

fn editor() -> eq_editor::Editor {
    use kouphonic::eq_contract::*;
    let mut e = eq_editor::Editor::new(OperationToken::new(100).unwrap());
    e.publish(
        eq_editor::EditorViewModel {
            saved: EqDocument::default(),
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: String::new(),
        },
        None,
        &mut |_| panic!("unexpected submit"),
    );
    e.open();
    e
}
#[test]
fn popup_eq_text_blur_keeps_valid_invalid_draft_close_discards_without_save() {
    use eq_editor::*;
    use kouphonic::eq_contract::*;
    for text in ["3.125", "-"] {
        let mut e = editor();
        let field = Field::Preamp(PreampBranch::Applied);
        let t = e.begin(field).unwrap();
        e.edit_text(t, text);
        e.blur(t, &mut |_| panic!("blur saved text"));
        assert_eq!(e.display_text(field), text);
        e.navigate(Navigation::Close, &mut |_| panic!("close saved text"));
        assert!(!e.visible);
        assert!(e.transaction.is_none());
        assert_eq!(e.scalar(field), Some(0.));
    }
}
#[test]
fn popup_eq_separate_immediate_action_discards_text_and_explicit_enter_keeps_original_receipt() {
    use eq_editor::*;
    use kouphonic::eq_contract::*;
    let mut e = editor();
    let field = Field::Preamp(PreampBranch::Applied);
    let t = e.begin(field).unwrap();
    e.edit_text(t, "4");
    let profile = e.profile().unwrap().id;
    let mut ops = Vec::new();
    e.navigate(
        Navigation::Action(ProfileAction::SetEqEnabled {
            profile,
            enabled: true,
        }),
        &mut |op| {
            ops.push(op);
            Admission::Accepted
        },
    );
    assert_eq!(ops.len(), 1);
    assert!(matches!(ops[0].action, ProfileAction::SetEqEnabled { .. }));
    assert!(e.pending());
    let mut e = editor();
    let t = e.begin(field).unwrap();
    e.edit_text(t, "4");
    let mut ops = Vec::new();
    e.complete(t, &mut |op| {
        ops.push(op);
        Admission::Accepted
    });
    e.navigate(Navigation::Close, &mut |_| panic!("second submit"));
    assert!(e.pending());
    assert!(e.visible);
    let mut view = e.view().unwrap().clone();
    view.saved.revision = DocumentRevision::new(view.saved.revision.get() + 1).unwrap();
    let mut p = view.saved.profiles.as_slice()[0].clone();
    p.preamp_applied_db = PreampDb::new(4.).unwrap();
    view.saved.profiles = BoundedVec::new(vec![p]).unwrap();
    let result = SaveResult {
        token: ops[0].token,
        document_revision: view.saved.revision,
        disposition: SaveDisposition::Durable,
    };
    e.publish(view, Some(&result), &mut |_| panic!("replay"));
    assert!(!e.pending());
    assert!(!e.visible);
    assert_eq!(e.scalar(field), Some(4.));
}
