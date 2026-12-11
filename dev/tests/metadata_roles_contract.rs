use super::*;

#[path = "../../src/ui/field_settings.rs"]
mod editor;

#[test]
fn metadata_roles_editor_title_and_serialized_settings_checkbox() {
    use editor::{FieldSettingsEditor, ListAction};
    let mut editor = FieldSettingsEditor::new(FieldRegistry::default()).unwrap();
    editor.open(FieldId::TITLE).unwrap();
    editor
        .edit(|p| p.definition.name = "Editable title".into())
        .unwrap();
    let request = editor.commit(1).unwrap();
    assert!(editor.busy());
    assert!(editor.list(ListAction::SameFolderLyrics(false), 2).is_err());
    assert_eq!(editor.pending_request(), Some(1));
    assert_eq!(editor.projected(), &request.draft);
    assert!(editor.durable(1, &request.draft));
    let revision = editor.event_revision();
    let request = editor.list(ListAction::SameFolderLyrics(false), 3).unwrap();
    assert_ne!(editor.event_revision(), revision);
    assert!(!editor.accepts_event(&revision));
    assert!(editor.durable(3, &request.draft));
    assert!(!editor.accepts_event(&revision));
    editor.open(FieldId::LYRICS).unwrap();
    editor
        .edit(|p| p.definition.name = " artist ".into())
        .unwrap();
    assert!(editor.commit(4).is_err());
}

#[test]
fn metadata_roles_names_validate_trim_fold_self_and_persistence() {
    let registry = FieldRegistry::default();
    let mut duplicate = registry.clone();
    duplicate.fields[2].name = "  aRtIsT  ".into();
    assert!(
        duplicate
            .normalized()
            .unwrap_err()
            .to_string()
            .contains("already used")
    );
    let mut own = registry.clone();
    own.fields[1].name = " artist ".into();
    assert_eq!(own.saved_after(&registry).unwrap().fields[1].name, "artist");
    let mut unicode = registry.clone();
    unicode.add_custom("Straße".into()).unwrap();
    assert!(unicode.add_custom("STRASSE".into()).is_err());
    unicode.add_custom("é".into()).unwrap();
    unicode.add_custom("e\u{301}".into()).unwrap();
    let mut settings = crate::settings::Settings::default();
    settings.metadata.registry = duplicate;
    assert!(crate::settings::serialized_settings(&settings).is_err());
}

#[test]
fn metadata_roles_title_edit_and_real_lyrics_default() {
    let before = FieldRegistry::default();
    assert_eq!(before.fields.len(), 13);
    assert_eq!(before.next_custom_id, 14);
    let lyrics = before.field(FieldId::LYRICS).unwrap();
    assert_eq!(lyrics.name, "Lyrics");
    assert!(!lyrics.songs && !lyrics.sidebar);
    assert!(lyrics.selectors.iter().all(Vec::is_empty));
    let mut edited = before.clone();
    edited.fields[0].name = "Track name".into();
    edited.fields[0].icon = FieldIcon::Album;
    edited.fields[0].selectors[0] = vec![NativeSelector::Text {
        key: "CUSTOM_TITLE".into(),
    }];
    let edited = edited.saved_after(&before).unwrap();
    assert_eq!(edited.extraction_revision, 2);
    let mut invalid = edited.clone();
    invalid.fields[0].sidebar = false;
    assert!(invalid.normalized().is_err());
    assert!(invalid.delete(FieldId::TITLE).is_err());
    let basis = snapshot::ExtractionBasis::capture(&edited, FieldId::TITLE).unwrap();
    basis.validate().unwrap();
}

#[test]
fn metadata_roles_delete_reset_roundtrip_never_revives_null() {
    let mut registry = FieldRegistry::default();
    let id = registry.add_custom("Role target".into()).unwrap();
    registry.roles.artist = Some(id);
    registry.roles.lyrics = Some(id);
    registry.roles.same_folder_lyrics = false;
    let previous = registry.clone();
    registry.delete(id).unwrap();
    let deleted = registry.saved_after(&previous).unwrap();
    assert_eq!(deleted.roles.artist, None);
    assert_eq!(deleted.roles.lyrics, None);
    assert_eq!(deleted.roles.revision, previous.roles.revision + 1);
    let reset = deleted.reset_fields().unwrap();
    assert_eq!(reset.roles.artist, None);
    assert_eq!(reset.roles.lyrics, None);
    assert!(!reset.roles.same_folder_lyrics);
    assert_eq!(reset.next_custom_id, deleted.next_custom_id);
    assert_eq!(
        serde_json::from_slice::<FieldRegistry>(&serde_json::to_vec(&reset).unwrap()).unwrap(),
        reset
    );
    let mut dangling = reset.clone();
    dangling.roles.artist = Some(id);
    assert!(dangling.normalized().is_err());
    let mut recreated = reset.clone();
    let next = recreated.add_custom("Role target".into()).unwrap();
    assert_ne!(id, next);
    assert_eq!(recreated.roles.artist, None);
}

#[test]
fn metadata_roles_classifier_matrix_and_nonreviving_policy_epoch() {
    let previous = FieldRegistry::default();
    let mut changed = previous.clone();
    changed.roles.artist = None;
    let changed = changed.saved_after(&previous).unwrap();
    assert_eq!(
        changed.presentation_revision,
        previous.presentation_revision
    );
    assert_eq!(changed.extraction_revision, previous.extraction_revision);
    assert_eq!(
        changed.collection_compatibility(&previous),
        CollectionCompatibility::RolePolicyOnly
    );
    let mut back = changed.clone();
    back.roles.artist = previous.roles.artist;
    let back = back.saved_after(&changed).unwrap();
    assert!(back.roles.revision > previous.roles.revision);
    assert_ne!(back, previous);
    for mutation in 0..7 {
        let mut draft = previous.clone();
        match mutation {
            0 => draft.fields[1].name = "Performer".into(),
            1 => draft.fields[1].icon = FieldIcon::Album,
            2 => draft.fields[1].sidebar = false,
            3 => draft.fields.swap(1, 2),
            4 => draft.fields[1].width += 1,
            5 => draft.fields[1].selectors[0].clear(),
            _ => {
                draft.delete(FieldId::ARTIST).unwrap();
            }
        }
        assert_eq!(
            draft
                .saved_after(&previous)
                .unwrap()
                .collection_compatibility(&previous),
            CollectionCompatibility::Incompatible
        );
    }
}
