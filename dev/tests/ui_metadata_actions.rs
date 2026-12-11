//! Product regression: displayed command identity and no borrowed editor during dispatch.
use super::*;

#[test]
fn ui_metadata_actions_use_displayed_exact_ids_and_release_editor_before_dispatch() {
    let view = super::super::tests::isolated_component();
    view.set_ready(true);
    view.show().unwrap();
    view.set_information_popup(true);
    view.set_metadata_details_capture_available(true);
    let mut snapshot = ApplicationSnapshot::default();
    let saved = Arc::new(MetadataSettings {
        revision: u64::MAX - 7,
        ..Default::default()
    });
    snapshot.metadata.saved = saved.clone();
    snapshot.metadata.refresh.request_id = u64::MAX - 5;
    snapshot.metadata.refresh.retired = false;
    snapshot.metadata.details_request = u64::MAX - 3;
    let editor = Rc::new(RefCell::new(Editor {
        draft: saved.as_ref().clone(),
        saved,
        loaded: true,
        displayed: Some(DisplayedActions::of(&snapshot)),
        ..Default::default()
    }));
    let received = Rc::new(RefCell::new(Vec::new()));
    let sink = received.clone();
    let reentrant = editor.clone();
    register_action_callbacks(&view, &editor, move |_, command| {
        assert!(
            reentrant.try_borrow_mut().is_ok(),
            "dispatch must not hold an editor borrow"
        );
        sink.borrow_mut().push(command);
    });
    // A newer owner state exists but has not been presented. Clicks retain the
    // exact visible request; there is intentionally no snapshot provider here.
    snapshot.metadata.refresh.request_id = 11;
    snapshot.metadata.details_request = 12;
    view.invoke_metadata_cancel();
    view.invoke_metadata_page(false);
    assert!(
        matches!(&received.borrow()[0], Ok(Command::CancelMetadataRefresh { request_id }) if *request_id == u64::MAX - 5)
    );
    assert!(
        matches!(&received.borrow()[1], Ok(Command::MetadataPage { request_id, next: false }) if *request_id == u64::MAX - 3)
    );
    editor.borrow_mut().displayed = Some(DisplayedActions::of(&snapshot));
    view.invoke_metadata_cancel();
    assert!(matches!(
        &received.borrow()[2],
        Ok(Command::CancelMetadataRefresh { request_id: 11 })
    ));
    snapshot.metadata.refresh.retired = true;
    editor.borrow_mut().displayed = Some(DisplayedActions::of(&snapshot));
    view.invoke_metadata_refresh();
    assert!(
        matches!(&received.borrow()[3], Ok(Command::RefreshMetadata { saved_revision }) if *saved_revision == u64::MAX - 7)
    );
    view.set_closing(true);
    view.invoke_metadata_refresh();
    view.invoke_metadata_cancel();
    view.invoke_metadata_page(false);
    assert_eq!(received.borrow().len(), 4);
}

#[test]
fn ui_metadata_actions_reject_unpublished_dirty_pending_and_retired_work() {
    let mut editor = Editor::default();
    assert!(action_command(&editor, MetadataAction::Refresh).is_err());
    let mut snapshot = ApplicationSnapshot::default();
    snapshot.metadata.details_request = 19;
    snapshot.metadata.details_pending = true;
    snapshot.metadata.refresh.request_id = 17;
    snapshot.metadata.refresh.retired = false;
    snapshot.metadata.cancel_requested = Some(17);
    editor.loaded = true;
    editor.displayed = Some(DisplayedActions::of(&snapshot));
    assert!(action_command(&editor, MetadataAction::Cancel).is_err());
    assert!(action_command(&editor, MetadataAction::Page(false)).is_err());
    snapshot.metadata.details_pending = false;
    snapshot.metadata.refresh.retired = true;
    editor.displayed = Some(DisplayedActions::of(&snapshot));
    assert!(action_command(&editor, MetadataAction::Cancel).is_err());
    assert!(action_command(&editor, MetadataAction::Page(true)).is_err());
    editor.submitted = Some(1);
    assert!(action_command(&editor, MetadataAction::Refresh).is_err());
    editor.submitted = None;
    editor.draft.artist.clear();
    editor.draft.artist.push(ArtistSelector {
        family: NativeFamily::Vorbis,
        key: "DIFFERENT".into(),
        description: None,
    });
    assert!(action_command(&editor, MetadataAction::Refresh).is_err());
}
