// GPL-3.0-only. Root field editor owner; original application writer owns persistence.
use super::{
    DelimiterDraft, FieldFamilyDraft, FieldSettingsRow, MainWindow, field_settings::*,
    notification_root::{resolve_callback, setting_result}, notifications::{Owner as NoticeOwner, Severity},
};
use kouphonic::{
    application::{Application, ApplicationSnapshot, FieldActionProof, FieldApplyPhase, FieldDocumentSync},
    library_fields::{FieldId, FieldValueKind, NativeFamily},
};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::{Rc, Weak},
    sync::Arc,
};
#[derive(Default)]
pub(super) struct Binding {
    app: Weak<Application>,
    rows: Rc<VecModel<FieldSettingsRow>>,
    delimiters: Rc<VecModel<DelimiterDraft>>,
    families: Rc<VecModel<FieldFamilyDraft>>,
    editor: Option<FieldSettingsEditor>,
    opener: Option<FieldId>,
    mirror: Option<(
        Option<kouphonic::library_fields::projection::RegistryStamp>,
        FieldApplyPhase,
        FieldDocumentSync,
        Arc<str>,
    )>,
    dirty: Cell<bool>,
    popup_dirty: Cell<bool>,
    readback: bool,
    awaiting_apply: bool,
    reported_init_error: bool,
    focus_after_save: bool,
    focus_delimiter_after_save: bool,
    delimiter_commits: VecDeque<u64>,
    reset_baseline: Option<kouphonic::library_fields::FieldRegistry>,
    width_document: Option<Rc<dyn Fn(&str) -> Option<FieldActionProof>>>,
}
type Owner = Rc<RefCell<Binding>>;
pub(super) fn bind_width_document(
    owner: &Owner,
    resolve: impl Fn(&str) -> Option<FieldActionProof> + 'static,
) {
    owner.borrow_mut().width_document = Some(Rc::new(resolve));
}
/// Generated root callbacks with the original Application handle; no fake ACKs.
#[cfg(test)]
pub(crate) struct TestEditor {
    pub(crate) view: MainWindow,
    owner: Owner,
}
#[cfg(test)]
impl TestEditor {
    pub(crate) fn new(app: &Rc<Application>, snapshot: &ApplicationSnapshot) -> Self {
        let view = super::tests::isolated_component();
        view.set_ready(true);
        let owner = register(&view, app);
        present(&view, snapshot, &owner);
        Self { view, owner }
    }
    pub(crate) fn present(&self, snapshot: &ApplicationSnapshot) {
        present(&self.view, snapshot, &self.owner);
    }
    pub(crate) fn request(&self) -> Option<SaveRequest> {
        self.owner
            .borrow()
            .editor
            .as_ref()
            .unwrap()
            .pending_save()
            .cloned()
    }
    pub(crate) fn saved(&self) -> kouphonic::library_fields::FieldRegistry {
        self.owner.borrow().editor.as_ref().unwrap().saved().clone()
    }
    pub(crate) fn popup_baseline(&self) -> Option<kouphonic::library_fields::FieldRegistry> {
        self.owner
            .borrow()
            .editor
            .as_ref()
            .unwrap()
            .popup
            .as_ref()
            .map(|p| p.baseline.clone())
    }
}
fn project(view: &MainWindow, owner: &Binding) {
    let Some(e) = &owner.editor else { return };
    if !owner.dirty.replace(false) {
        return;
    }
    projection_work(|w| w.builds += 1);
    let projected = e
        .projected()
        .fields
        .iter()
        .map(|f| {
            projection_work(|w| w.formats += 1);
            FieldSettingsRow {
                token: f.id.get().to_string().into(),
                name: f.name.as_str().into(),
                icon_index: effective_icon_index(f) as i32,
                songs: f.songs,
                sidebar: f.sidebar,
                locked: f.id == FieldId::TITLE,
            }
        })
        .collect::<Vec<_>>();
    update_model(&owner.rows, projected);
    let delimiters: Vec<_> = e.delimiter_rows().map(|(id, text)| DelimiterDraft {
        token: id.to_string().into(), text: text.into(),
    }).collect();
    // Deletion retires the actual repeater item so cached accessibility input
    // cannot be retargeted to the next delimiter in the same visual position.
    if owner.delimiters.row_count() > delimiters.len() {
        let removed = delimiters.iter().enumerate().position(|(index, row)| {
            owner.delimiters.row_data(index).is_some_and(|previous| previous.token != row.token)
        }).unwrap_or(delimiters.len());
        owner.delimiters.remove(removed);
    }
    update_model(&owner.delimiters, delimiters);
    view.set_field_delimiter_revision(e.delimiter_revision().into());
    view.set_field_delimiter_error(e.delimiter_error().into());
    view.set_field_delimiter_message(e.delimiter_message().into());
    view.set_field_delimiter_retry(e.delimiter_save_failed());
    view.set_field_delimiter_readback(e.delimiter_save_pending() && owner.readback);
    let registry = e.projected();
    let mut names = vec![slint::SharedString::from("Unselected")];
    names.extend(
        registry
            .fields
            .iter()
            .map(|f| slint::SharedString::from(f.name.as_str())),
    );
    view.set_field_role_names(ModelRc::new(VecModel::from(names)));
    let index = |id: Option<FieldId>| {
        id.and_then(|id| registry.fields.iter().position(|f| f.id == id))
            .map_or(0, |i| i as i32 + 1)
    };
    view.set_field_title_role_index(index(Some(FieldId::TITLE)));
    view.set_field_artist_role_index(index(registry.roles.artist));
    view.set_field_lyrics_role_index(index(registry.roles.lyrics));
    view.set_field_information_role_indices(ModelRc::new(VecModel::from(registry.information_roles().fields.map(index).to_vec())));
    view.set_field_same_folder_lyrics(registry.roles.same_folder_lyrics);
    view.set_field_revision(e.event_revision().into());
    view.set_field_busy(e.busy());
    view.set_field_retry(e.failed_list.is_some());
    view.set_field_readback(owner.readback && !e.delimiter_save_pending());
    view.set_field_message(if e.delimiter_save_pending() { "".into() } else { e.message.as_str().into() });
    if owner.popup_dirty.replace(false)
        && let Some(p) = &e.popup
    {
        if view.get_field_name().as_str() != p.definition.name {
            view.set_field_name(p.definition.name.as_str().into());
        }
        view.set_field_icon(effective_icon_index(&p.definition) as i32);
        let value_kind = p.definition.value_kind();
        let index = FieldValueKind::ALL.iter().position(|kind| *kind == value_kind).unwrap();
        view.set_field_value_kind(index as i32);
        view.set_field_adding(p.is_new);
        view.set_field_split_values(p.definition.split_values == Some(true) && value_kind != FieldValueKind::Number);
        view.set_field_split_locked(p.definition.id == FieldId::TITLE);
        let projected = p
            .family_order
            .iter()
            .map(|f| FieldFamilyDraft {
                family: f.index() as i32,
                label: family_label(*f).into(),
                text: p.candidates[f.index()].as_str().into(),
            })
            .collect::<Vec<_>>();
        update_model(&owner.families, projected);
        projection_work(|w| w.validations += 1);
        view.set_field_error(
            p.validate()
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default()
                .into(),
        );
    }
    view.set_field_popup(e.popup.is_some());
}
// Callbacks can leave a locally edited widget different from its authority even
// when an edit is rejected. Always rehydrate that attempt; unchanged owner polls
// must not format rows, compare model data or validate a retained popup again.
fn reproject(view: &MainWindow, owner: &Binding) {
    owner.dirty.set(true);
    owner.popup_dirty.set(true);
    project(view, owner);
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ProjectionWork {
    builds: usize,
    formats: usize,
    reads: usize,
    validations: usize,
}
#[cfg(test)]
thread_local! { static WORK: Cell<ProjectionWork> = const { Cell::new(ProjectionWork { builds:0, formats:0, reads:0, validations:0 }) }; }
#[inline]
fn projection_work(_update: impl FnOnce(&mut ProjectionWork)) {
    #[cfg(test)]
    WORK.with(|work| {
        let mut value = work.get();
        _update(&mut value);
        work.set(value);
    });
}
fn edit(
    view: &MainWindow,
    owner: &Owner,
    action: impl FnOnce(&mut FieldSettingsEditor) -> std::io::Result<()>,
) {
    if !view.get_ready() || view.get_closing() {
        return;
    }
    let mut o = owner.borrow_mut();
    let rejection = o.editor.as_mut().and_then(|e| {
        let error = action(e).err()?.to_string();
        e.message = error.clone();
        Some(error)
    });
    reproject(view, &o);
    drop(o);
    if let Some(message) = rejection {
        setting_result(view, NoticeOwner::FieldEdit, Severity::Error, &message);
    }
}
fn save(
    view: &MainWindow,
    app: &Application,
    owner: &Owner,
    action: impl FnOnce(&mut FieldSettingsEditor, u64) -> std::io::Result<SaveRequest>,
) -> Option<SaveRequest> {
    let Some(proof) = app.snapshot().and_then(|s| s.fields.action_proof()) else {
        setting_result(view, NoticeOwner::FieldEdit, Severity::Error,
            "Library settings are synchronizing. Try the change again.");
        return None;
    };
    save_proved(view, app, owner, proof, action)
}
fn save_proved(
    view: &MainWindow,
    app: &Application,
    owner: &Owner,
    proof: FieldActionProof,
    action: impl FnOnce(&mut FieldSettingsEditor, u64) -> std::io::Result<SaveRequest>,
) -> Option<SaveRequest> {
    if !view.get_ready() || view.get_closing() {
        return None;
    }
    let mut o = owner.borrow_mut();
    let e = o.editor.as_mut()?;
    let result = app
        .allocate_settings_request()
        .map_err(|e| std::io::Error::other(format!("Settings request unavailable: {e:?}")))
        .and_then(|id| action(e, id));
    let mut rejection = None;
    let admitted = match result {
        Ok(r) => {
            if let Err(err) = app.try_save_fields_with_proof(
                r.draft.clone(),
                r.baseline.clone(),
                r.request_id,
                proof,
            ) {
                let message = format!("Library settings were not admitted: {err:?}. Retry explicitly.");
                e.failed(r.request_id, &message);
                rejection = Some(message);
                None
            } else {
                Some(r)
            }
        }
        Err(err) => {
            let message = err.to_string();
            e.message = message.clone();
            rejection = Some(message);
            None
        }
    };
    reproject(view, &o);
    drop(o);
    if let Some(message) = rejection {
        setting_result(view, NoticeOwner::FieldEdit, Severity::Error, &message);
    } else if admitted.is_some() {
        resolve_callback(view, NoticeOwner::FieldEdit);
    }
    admitted
}
fn delimiter_id(token: &str) -> std::io::Result<u64> {
    token.parse().map_err(|_| std::io::Error::other("Invalid delimiter identity"))
}
fn flush_delimiter_commit(view: &MainWindow, owner: &Owner) {
    if !view.get_delimiter_write_available() {
        return;
    }
    let (app, proof, delimiter, revision) = {
        let mut binding = owner.borrow_mut();
        let Binding { app, editor, delimiter_commits, .. } = &mut *binding;
        if delimiter_commits.is_empty() { return; }
        let Some(editor) = editor.as_ref().filter(|e| !e.busy() && e.popup.is_none()) else { return };
        let Some(app) = app.upgrade() else { return };
        let Some(proof) = app.snapshot().and_then(|s| s.fields.action_proof()) else { return };
        let Some(index) = delimiter_commits.iter().position(|id| editor.delimiter_needs_commit(*id)) else {
            delimiter_commits.clear();
            return;
        };
        let delimiter = delimiter_commits[index];
        drop(delimiter_commits.drain(..=index));
        (app, proof, delimiter, editor.delimiter_revision())
    };
    save_proved(view, &app, owner, proof, |e, id| e.commit_delimiter(&revision, delimiter, id));
}
fn retry_save(view: &MainWindow, app: &Application, owner: &Owner, delimiter: bool) {
    if !view.get_ready() || view.get_closing() { return; }
    let pending = owner.borrow().editor.as_ref()
        .and_then(|e| e.pending_request().map(|id| (id, e.delimiter_save_pending())));
    if let Some((id, delimiter_pending)) = pending {
        let mut binding = owner.borrow_mut();
        if !binding.readback || delimiter != delimiter_pending { return; }
        let mut rejection = None;
        match app.try_readback_metadata(id) {
            Ok(()) => {
                binding.readback = false;
                binding.editor.as_mut().unwrap().message = "Checking the original library settings save outcome…".into();
            }
            Err(error) => {
                let message = format!("Library settings outcome check was not admitted: {error:?}. Original edit retained.");
                binding.editor.as_mut().unwrap().message = message.clone();
                rejection = Some(message);
            }
        }
        reproject(view, &binding);
        drop(binding);
        if let Some(message) = rejection {
            setting_result(view, NoticeOwner::FieldEdit, Severity::Error, &message);
        }
    } else {
        save(view, app, owner, |e, id| {
            if delimiter { e.retry_delimiter(id) } else { e.retry_list(id) }
        });
    }
}
fn row(e: &FieldSettingsEditor, token: &str, revision: &str) -> std::io::Result<FieldId> {
    if !e.accepts_event(revision) {
        return Err(std::io::Error::other(
            "The field row changed. Use its current controls.",
        ));
    }
    parse_id(token)
}
fn can_return_focus(view: &MainWindow) -> bool {
    !view.get_closing() && view.get_section() == 2 && view.get_settings_category() == 0
}
fn focus(view: &MainWindow, o: &Binding) {
    if !can_return_focus(view) {
        return;
    }
    let index = o
        .editor
        .as_ref()
        .and_then(|e| {
            o.opener
                .and_then(|id| e.saved().fields.iter().position(|f| f.id == id))
        })
        .map_or(-1, |n| n as i32);
    view.invoke_focus_field_opener(index);
}
pub(super) fn register(view: &MainWindow, app: &Rc<Application>) -> Owner {
    let owner = Rc::new(RefCell::new(Binding {
        app: Rc::downgrade(app),
        ..Binding::default()
    }));
    view.set_field_delimiters(ModelRc::from(owner.borrow().delimiters.clone()));
    view.set_field_settings_rows(ModelRc::from(owner.borrow().rows.clone()));
    view.set_field_families(ModelRc::from(owner.borrow().families.clone()));
    macro_rules! cb {($method:ident,|$v:ident,$a:ident,$o:ident $(,$arg:ident)*| $body:block)=>{{let weak=view.as_weak();let $a=app.clone();let $o=owner.clone();view.$method(move |$($arg),*| {let Some($v)=weak.upgrade() else{return};$body});}}}
    cb!(on_field_return_focus, |v, _a, o, token| {
        // Only Reset confirmation uses an empty return token. A stale nonempty
        // FieldId still follows the existing first-available-field fallback.
        if token.is_empty() {
            if can_return_focus(&v) {
                v.invoke_focus_field_reset();
            }
            return;
        }
        let mut binding = o.borrow_mut();
        binding.opener = parse_id(&token).ok();
        focus(&v, &binding);
    });
    {
        let weak = view.as_weak();
        let a = app.clone();
        let o = owner.clone();
        view.on_field_width_save(move |token, width, authority| {
            let Some(v) = weak.upgrade() else {
                return Default::default();
            };
            let Some(snapshot) = a.snapshot() else {
                return Default::default();
            };
            if authority.is_empty()
                || authority != v.get_table_header_authority()
                || !snapshot.fields.ready()
                || snapshot.metadata.save_pending
                || snapshot.metadata.save_uncertain
                || snapshot.metadata.save_readback_pending
            {
                return Default::default();
            }
            let valid = {
                let binding = o.borrow();
                binding.editor.as_ref().is_some_and(|e| {
                    !e.busy()
                        && e.popup.is_none()
                        && snapshot.fields.registry.as_deref() == Some(e.saved())
                        && parse_id(&token)
                            .ok()
                            .and_then(|id| e.saved().field(id))
                            .is_some_and(|field| i32::from(field.width) != width)
                })
            };
            if !valid {
                return Default::default();
            }
            let Some(proof) = o
                .borrow()
                .width_document
                .as_ref()
                .and_then(|resolve| resolve(&authority))
            else {
                return Default::default();
            };
            save_proved(&v, &a, &o, proof, |e, id| {
                e.list(
                    ListAction::Width(
                        parse_id(&token)?,
                        u16::try_from(width)
                            .map_err(|_| std::io::Error::other("Invalid field width"))?,
                    ),
                    id,
                )
            })
            .map(|r| r.request_id.to_string().into())
            .unwrap_or_default()
        });
    }
    cb!(
        on_field_visibility,
        |v, a, o, token, songs, value, revision| {
            let _ = save(&v, &a, &o, |e, id| {
                let f = row(e, &token, &revision)?;
                e.list(
                    if songs {
                        ListAction::Songs(f, value)
                    } else {
                        ListAction::Sidebar(f, value)
                    },
                    id,
                )
            });
        }
    );
    cb!(on_field_role, |v, a, o, role, index, revision| {
        let _ = save(&v, &a, &o, |e, id| {
            if !e.accepts_event(&revision) {
                return Err(std::io::Error::other(
                    "Fields changed; select the role again",
                ));
            }
            let field = if index == 0 {
                None
            } else {
                Some(
                    e.saved()
                        .fields
                        .get(
                            usize::try_from(index - 1)
                                .map_err(|_| std::io::Error::other("Invalid role selection"))?,
                        )
                        .ok_or_else(|| std::io::Error::other("Field no longer exists"))?
                        .id,
                )
            };
            e.list(
                match role {
                    1 => ListAction::ArtistRole(field),
                    2 => ListAction::LyricsRole(field),
                3..=10 => ListAction::InformationRole((role - 3) as usize, field),
                    _ => return Err(std::io::Error::other("Title role is fixed")),
                },
                id,
            )
        });
    });
    cb!(on_field_external_lyrics, |v, a, o, value, revision| {
        let _ = save(&v, &a, &o, |e, id| {
            if !e.accepts_event(&revision) {
                return Err(std::io::Error::other(
                    "Fields changed; try the lyrics setting again",
                ));
            }
            e.list(ListAction::SameFolderLyrics(value), id)
        });
    });
    cb!(on_field_reorder, |v, a, o, token, index, revision| {
        {
            let mut binding = o.borrow_mut();
            binding.opener = parse_id(&token).ok();
            binding.focus_after_save = true;
        }
        let _ = save(&v, &a, &o, |e, id| {
            let f = row(e, &token, &revision)?;
            e.list(
                ListAction::Move(f, usize::try_from(index).unwrap_or(usize::MAX)),
                id,
            )
        });
    });
    cb!(on_field_delete, |v, a, o, token, revision| {
        {
            let mut binding = o.borrow_mut();
            binding.opener = None;
            binding.focus_after_save = true;
        }
        let _ = save(&v, &a, &o, |e, id| {
            let f = row(e, &token, &revision)?;
            e.list(ListAction::Delete(f), id)
        });
    });
    cb!(on_field_reset_open, |v, _a, o| {
        let mut binding = o.borrow_mut();
        binding.reset_baseline = binding
            .editor
            .as_ref()
            .filter(|e| !e.busy() && e.popup.is_none())
            .map(|e| e.saved().clone());
        if binding.reset_baseline.is_some() {
            v.invoke_open_field_reset();
        }
    });
    cb!(on_field_reset, |v, a, o, revision| {
        {
            let mut binding = o.borrow_mut();
            binding.opener = None;
            binding.focus_after_save = true;
        }
        let expected = o.borrow_mut().reset_baseline.take();
        if let Some(expected) = expected {
            let _ = save(&v, &a, &o, |e, id| {
                if !e.accepts_event(&revision) {
                    return Err(std::io::Error::other(
                        "Fields changed; reopen the reset confirmation",
                    ));
                }
                e.reset_fields(&expected, id)
            });
        }
    });
    cb!(on_field_open, |v, _a, o, token, revision| {
        let id = parse_id(&token).ok();
        o.borrow_mut().opener = id;
        edit(&v, &o, |e| {
            let id = row(e, &token, &revision)?;
            e.open(id)
        });
    });
    cb!(on_field_add, |v, _a, o| {
        o.borrow_mut().opener = None;
        edit(&v, &o, |e| e.add());
    });
    cb!(on_field_retry_save, |v, a, o| {
        retry_save(&v, &a, &o, false);
    });
    cb!(on_delimiter_retry_save, |v, a, o| {
        if can_return_focus(&v) && !v.get_table_modal_blocked() {
            retry_save(&v, &a, &o, true);
        }
    });
    cb!(on_field_split_edited, |v, _a, o, enabled| {
        edit(&v, &o, |e| {
            if e.popup.as_ref().is_some_and(|p| p.definition.id == FieldId::TITLE || p.definition.value_kind() == FieldValueKind::Number) {
                return Err(std::io::Error::other("Splitting is disabled for this field"));
            }
            e.edit(|p| p.definition.split_values = Some(enabled))
        });
    });
    cb!(on_field_value_kind_edited, |v, _a, o, index| {
        edit(&v, &o, |e| {
            if e.popup.as_ref().is_some_and(|p| p.definition.id == FieldId::TITLE) {
                return Err(std::io::Error::other("Title always uses a single text value"));
            }
            let kind = *FieldValueKind::ALL.get(index as usize)
                .ok_or_else(|| std::io::Error::other("Invalid field value type"))?;
            e.edit(|p| p.set_value_kind(kind))
        });
    });
    cb!(on_delimiter_edited, |v, _a, o, token, text, revision| {
        if !can_return_focus(&v) || !v.get_delimiter_write_available() { return; }
        let mut edited = None;
        edit(&v, &o, |e| {
            let id = delimiter_id(&token)?;
            if e.edit_delimiter(&revision, id, text.to_string())? { edited = Some(id); }
            Ok(())
        });
        if let Some(id) = edited { o.borrow_mut().delimiter_commits.retain(|entry| *entry != id); }
    });
    cb!(on_delimiter_add, |v, _a, o, revision| {
        if !can_return_focus(&v) || !v.get_delimiter_write_available() { return; }
        let mut index = None;
        edit(&v, &o, |e| {
            e.add_delimiter(&revision)?;
            index = Some(e.delimiter_rows().len() as i32 - 1);
            Ok(())
        });
        if let Some(index) = index { v.invoke_focus_delimiter_row(index); }
    });
    cb!(on_delimiter_removed, |v, a, o, token, revision| {
        if !can_return_focus(&v) || !v.get_delimiter_write_available() { return; }
        let mut removal = None;
        edit(&v, &o, |e| {
            let delimiter = delimiter_id(&token)?;
            removal = Some((delimiter, e.discard_unsaved_delimiter(&revision, delimiter)?));
            Ok(())
        });
        let Some((delimiter, discarded)) = removal else { return };
        o.borrow_mut().delimiter_commits.retain(|id| *id != delimiter);
        if !discarded {
            let Some(proof) = a.snapshot().and_then(|s| s.fields.action_proof()) else {
                super::notification_root::report(&v, super::notifications::Owner::Fields,
                    "Library settings are synchronizing. Confirm the delimiter deletion again.");
                v.invoke_focus_delimiter_delete(token);
                return;
            };
            if save_proved(&v, &a, &o, proof, |e, id| e.remove_delimiter(&revision, delimiter, id)).is_some() {
                o.borrow_mut().focus_delimiter_after_save = true;
            } else {
                v.invoke_focus_delimiter_delete(token);
            }
            return;
        }
        v.invoke_focus_delimiter_add();
    });
    cb!(on_delimiter_commit, |v, _a, o, token, revision| {
        if !v.get_ready() || v.get_closing() { return; }
        let Ok(id) = delimiter_id(&token) else { return };
        {
            let mut binding = o.borrow_mut();
            if !binding.editor.as_ref().is_some_and(|e| {
                e.delimiter_revision() == revision.as_str() && e.delimiter_needs_commit(id)
            }) || binding.delimiter_commits.contains(&id) { return; }
            binding.delimiter_commits.push_back(id);
        }
        flush_delimiter_commit(&v, &o);
    });
    cb!(on_field_name_edited, |v, _a, o, text| {
        edit(&v, &o, |e| e.edit(|p| p.definition.name = text.to_string()));
    });
    cb!(on_field_icon_edited, |v, _a, o, index| {
        edit(&v, &o, |e| {
            let icon = *ICONS
                .get(index as usize)
                .ok_or_else(|| std::io::Error::other("Invalid icon"))?;
            e.edit(|p| p.definition.icon = icon)
        });
    });
    cb!(on_field_candidates_edited, |v, _a, o, family, text| {
        edit(&v, &o, |e| {
            let family = *NativeFamily::ALL
                .get(family as usize)
                .ok_or_else(|| std::io::Error::other("Invalid tag family"))?;
            e.edit(|p| p.candidates[family.index()] = text.to_string())
        });
    });
    cb!(on_field_family_moved, |v, _a, o, index, delta| {
        edit(&v, &o, |e| {
            let mut result = Ok(());
            e.edit(|p| result = p.move_family(index as usize, delta))?;
            result
        });
    });
    cb!(on_field_commit, |v, a, o| {
        let _ = save(&v, &a, &o, |e, id| e.commit(id));
    });
    cb!(on_field_cancel, |v, _a, o| {
        let adding = o
            .borrow()
            .editor
            .as_ref()
            .and_then(|e| e.popup.as_ref())
            .is_some_and(|p| p.is_new);
        edit(&v, &o, |e| e.cancel());
        if !v.get_field_popup() {
            if adding {
                if can_return_focus(&v) {
                    v.invoke_focus_field_add();
                }
            } else {
                focus(&v, &o.borrow());
            }
        }
    });
    owner
}
pub(super) fn present(view: &MainWindow, snapshot: &ApplicationSnapshot, owner: &Owner) {
    if !snapshot.presentation_ready {
        return;
    }
    let mut o = owner.borrow_mut();
    if o.editor.is_none() {
        match snapshot
            .metadata
            .saved
            .registry()
            .and_then(FieldSettingsEditor::new)
        {
            Ok(e) => {
                o.editor = Some(e);
                o.dirty.set(true);
                o.popup_dirty.set(true);
            }
            Err(e) => {
                let first = !std::mem::replace(&mut o.reported_init_error, true);
                drop(o);
                if first {
                    setting_result(view, NoticeOwner::Fields, Severity::Error,
                        &format!("Library field settings are unavailable: {e}"));
                }
                return;
            }
        }
    }
    let mut changed = false;
    let was_readback_available = o.readback;
    let mirror_was_unavailable = o.mirror.as_ref().is_some_and(|(_, phase, sync, _)| {
        matches!(phase, FieldApplyPhase::Unavailable | FieldApplyPhase::RestartRequired)
            || matches!(sync, FieldDocumentSync::Uncertain { .. } | FieldDocumentSync::Failed { .. })
    });
    let e = o.editor.as_mut().unwrap();
    let had_popup = e.popup.is_some();
    let mut durable_ack = false;
    let mut finished_save = false;
    let mut notice = None;
    if e.pending_request() == Some(snapshot.metadata.save_request) && snapshot.metadata.save_pending
    {
        let message_changed = e.message != snapshot.metadata.save_message.as_ref();
        if message_changed {
            e.message = snapshot.metadata.save_message.to_string();
            changed = true;
        }
        if snapshot.metadata.save_uncertain && !snapshot.metadata.save_readback_pending
            && (!was_readback_available || message_changed)
        {
            notice = Some((Severity::Error, e.message.clone()));
        }
    }
    if let Some(id) = e.pending_request()
        && snapshot.metadata.save_request == id
        && !snapshot.metadata.save_pending
    {
        finished_save = true;
        changed = true;
        let saved = &snapshot.metadata.saved.registry;
        if !snapshot.metadata.save_durable || !e.durable(id, saved) {
            e.failed(id, snapshot.metadata.save_message.to_string());
            notice = Some((Severity::Error, snapshot.metadata.save_message.to_string()));
        } else {
            durable_ack = true;
            notice = Some((Severity::Progress, "Library settings saved. Applying library fields…".into()));
        }
    }
    let readback = e.pending_request() == Some(snapshot.metadata.save_request)
        && snapshot.metadata.save_uncertain
        && !snapshot.metadata.save_readback_pending;
    changed |= o.readback != readback;
    o.readback = readback;
    o.awaiting_apply |= durable_ack;
    let mirror = (
        snapshot.fields.stamp,
        snapshot.fields.phase,
        snapshot.fields.document_sync,
        snapshot.fields.message.clone(),
    );
    if durable_ack || o.mirror.as_ref() != Some(&mirror) {
        let e = o.editor.as_mut().unwrap();
        if snapshot.fields.actions_current()
            && let Some(saved) = &snapshot.fields.registry
            && e.mirror_outcome(saved, Ok(()))
        {
            changed = true;
            if std::mem::take(&mut o.awaiting_apply) || mirror_was_unavailable {
                notice = Some((Severity::Info, "Library field settings applied.".into()));
            }
        } else if (!finished_save || durable_ack)
            && (matches!(snapshot.fields.phase, FieldApplyPhase::Unavailable | FieldApplyPhase::RestartRequired)
                || matches!(snapshot.fields.document_sync, FieldDocumentSync::Uncertain { .. } | FieldDocumentSync::Failed { .. }))
        {
            let saved = e.saved().clone();
            if e.mirror_outcome(&saved, Err(snapshot.fields.message.to_string())) {
                changed = true;
                o.awaiting_apply = false;
                notice = Some((Severity::Error, snapshot.fields.message.to_string()));
            }
        }
        o.mirror = Some(mirror);
    }
    let closed = had_popup && o.editor.as_ref().is_some_and(|e| e.popup.is_none());
    if changed {
        o.dirty.set(true);
    }
    project(view, &o);
    if closed || (finished_save && o.focus_after_save) {
        focus(view, &o);
        o.focus_after_save = false;
    }
    // The original writer and exact SQL mirror have separate terminal receipts.
    let busy = o.editor.as_ref().is_some_and(|e| e.busy()) || !snapshot.fields.actions_current();
    view.set_field_busy(busy);
    if !busy && std::mem::take(&mut o.focus_delimiter_after_save)
        && can_return_focus(view) && !view.get_table_modal_blocked()
    {
        view.invoke_focus_delimiter_add();
    }
    drop(o);
    if let Some((severity, message)) = notice {
        setting_result(view, NoticeOwner::Fields, severity, &message);
    }
    flush_delimiter_commit(view, owner);
}

fn update_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let count = rows.len();
    for (index, row) in rows.into_iter().enumerate() {
        if index >= model.row_count() {
            model.push(row);
        } else {
            projection_work(|w| w.reads += 1);
            if model.row_data(index).as_ref() != Some(&row) {
                model.set_row_data(index, row);
            }
        }
    }
    while model.row_count() > count {
        model.remove(model.row_count() - 1);
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/rendering_fields.rs"]
    mod rendering_tests;
}
