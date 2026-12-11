//! Generated payloads and real projection leases; no audio or personal media.
use super::*;
use kouphonic::{
    metadata::artwork::{DisplayTarget, SourceObservation},
    query::TrackId,
    worker::{MetadataDetails, metadata::budget::DetailsBudget},
};
use slint::Model;

fn target(track: i64, database: u64) -> Arc<DisplayTarget> {
    Arc::new(DisplayTarget {
        track: TrackId::new(track).unwrap(),
        database,
        incarnation: track as u64,
        source: SourceObservation {
            object_key: vec![1],
            size: 8,
            mtime_ns: 1,
        },
    })
}
fn details_snapshot(budget: &DetailsBudget) -> (ApplicationSnapshot, Editor) {
    let target = target(1, 7);
    let mut snapshot = ApplicationSnapshot::default();
    snapshot.metadata.captured = Some(target.clone());
    snapshot.metadata.capture_reply = Some((target.clone(), true));
    snapshot.metadata.details_request = 43;
    snapshot.metadata.details = Some(Arc::new(MetadataDetails {
        admission: Some(budget.reserve().unwrap()),
        field_values: None,
        field_states: Vec::new(),
        mixed_provenance: false,
        technical_observation: None,
        track: target.track,
        db_generation: target.database,
        metadata_revision: 8,
        snapshot_revision: None,
        applied_file_bytes: None,
        applied_modified_ns: None,
        applied_mapping_revision: None,
        adapter: None,
        attempted_mapping_revision: None,
        diagnostic: None,
        attempt_status: None,
        values: Vec::new(),
        next_after_value: Some(5),
        retired: false,
    }));
    let editor = Editor {
        loaded: true,
        popup_target: Some(target),
        ..Default::default()
    };
    (snapshot, editor)
}
fn project(view: &MainWindow, snapshot: &ApplicationSnapshot, editor: &mut Editor, active: bool) {
    let mut displayed = DisplayedActions::of(snapshot);
    project_details(view, snapshot, editor, active, &mut displayed);
    editor.displayed = Some(displayed);
}

#[test]
fn ui_models_details_hide_releases_root_and_retries_only_after_real_clone_retirement() {
    let view = super::super::tests::isolated_component();
    view.set_information_popup(true);
    let budget = DetailsBudget::default();
    let (mut snapshot, mut editor) = details_snapshot(&budget);
    let page = snapshot.metadata.details.as_ref().unwrap().clone();
    let lease = page.admission.as_ref().unwrap();
    project(&view, &snapshot, &mut editor, true);
    let first = view.get_metadata_details_body();
    assert_eq!(first.row_count(), 1);
    let first_text = first.row_data(0).unwrap();
    let width_sample = view.get_metadata_details_wrap_text();
    assert!((1..=12).contains(&width_sample.row_count()));
    for _ in 0..100 {
        project(&view, &snapshot, &mut editor, true);
        assert_eq!(view.get_metadata_details_body(), first);
    }
    project(&view, &snapshot, &mut editor, false);
    assert_eq!(view.get_metadata_details_body().row_count(), 0);
    assert!(view.get_metadata_details_values().is_empty());
    assert!(
        editor.popup_target.is_some(),
        "Hide preserves captured popup identity"
    );
    assert_eq!(first.row_data(0).unwrap(), first_text);
    snapshot.metadata.details_request += 1;
    project(&view, &snapshot, &mut editor, true);
    let second = view.get_metadata_details_body();
    assert_eq!(second.row_count(), 1);
    assert_ne!(second, first);
    assert_eq!(view.get_metadata_details_wrap_text(), width_sample);
    project(&view, &snapshot, &mut editor, false);
    assert!(
        lease.projection().is_none(),
        "Retained models still own both slots"
    );
    project(&view, &snapshot, &mut editor, true);
    assert_eq!(view.get_metadata_details_body().row_count(), 0);
    assert!(
        editor.details.is_none(),
        "Refused projection stays retryable"
    );
    drop(first);
    project(&view, &snapshot, &mut editor, true);
    assert_eq!(view.get_metadata_details_body().row_count(), 1);
    assert_eq!(second.row_data(0).unwrap(), first_text);
    drop(second);
    view.set_information_popup(false);
    project(&view, &snapshot, &mut editor, true);
    assert_eq!(view.get_metadata_details_body().row_count(), 0);
    assert!(view.get_metadata_details_values().is_empty());
    assert!(editor.popup_target.is_none());
    let a = lease.projection().unwrap();
    let b = lease.projection().unwrap();
    assert!(lease.projection().is_none());
    drop((a, b, snapshot));
    assert!(
        budget.reserved_bytes() > 0,
        "Borrowed original page remains charged"
    );
    drop(page);
    assert_eq!(budget.reserved_bytes(), 0);
}

#[test]
fn ui_models_closed_and_stale_details_never_materialize_or_supply_page_actions() {
    let view = super::super::tests::isolated_component();
    let budget = DetailsBudget::default();
    let (mut snapshot, mut editor) = details_snapshot(&budget);
    // A closed popup must not format even a current original payload.
    project(&view, &snapshot, &mut editor, true);
    assert!(editor.details.is_none());
    assert_eq!(view.get_metadata_details_body().row_count(), 0);
    assert!(action_command(&editor, MetadataAction::Page(false)).is_err());
    view.set_information_popup(true);
    editor.popup_target = snapshot.metadata.captured.clone();
    editor.popup_after_request = snapshot.metadata.details_request;
    for request in [42, 43, 0] {
        snapshot.metadata.details_request = request;
        project(&view, &snapshot, &mut editor, true);
        assert_eq!(view.get_metadata_details_body().row_count(), 0);
        assert!(view.get_metadata_details_pending());
        assert!(!view.get_metadata_details_capture_available());
        assert!(action_command(&editor, MetadataAction::Page(false)).is_err());
    }
    snapshot.metadata.details_request = 44;
    // An old opening can finish a later page after the new opening's baseline.
    // Equal target values still cannot acknowledge this new capture identity.
    let reopened = Arc::new(editor.popup_target.as_ref().unwrap().as_ref().clone());
    editor.popup_target = Some(reopened.clone());
    project(&view, &snapshot, &mut editor, true);
    assert_eq!(view.get_metadata_details_body().row_count(), 0);
    assert!(action_command(&editor, MetadataAction::Page(false)).is_err());
    snapshot.metadata.captured = Some(reopened.clone());
    snapshot.metadata.capture_reply = Some((reopened, true));
    project(&view, &snapshot, &mut editor, true);
    assert_eq!(view.get_metadata_details_body().row_count(), 1);
    assert!(matches!(
        action_command(&editor, MetadataAction::Page(true)),
        Ok(Command::MetadataPage {
            request_id: 44,
            next: true
        })
    ));
    // A replaced target or a page from another database cannot reuse these rows.
    editor.popup_target = Some(target(2, 7));
    project(&view, &snapshot, &mut editor, true);
    assert_eq!(view.get_metadata_details_body().row_count(), 0);
    assert!(action_command(&editor, MetadataAction::Page(true)).is_err());
    editor.popup_target = snapshot.metadata.captured.clone();
    Arc::get_mut(snapshot.metadata.details.as_mut().unwrap())
        .unwrap()
        .db_generation += 1;
    project(&view, &snapshot, &mut editor, true);
    assert_eq!(view.get_metadata_details_body().row_count(), 0);
    assert!(!view.get_metadata_details_next());
    drop(snapshot);
    assert_eq!(budget.reserved_bytes(), 0);
}

#[test]
fn ui_models_cached_page_callback_requires_visible_current_popup() {
    let view = super::super::tests::isolated_component();
    view.set_ready(true);
    view.show().unwrap();
    view.set_information_popup(true);
    let (snapshot, editor) = details_snapshot(&DetailsBudget::default());
    let editor = Rc::new(RefCell::new(editor));
    project(&view, &snapshot, &mut editor.borrow_mut(), true);
    let dispatched = Rc::new(std::cell::Cell::new(0));
    let sink = dispatched.clone();
    register_action_callbacks(&view, &editor, move |_, command| {
        assert!(matches!(
            command,
            Ok(Command::MetadataPage { request_id: 43, .. })
        ));
        sink.set(sink.get() + 1);
    });
    view.invoke_metadata_page(true);
    assert_eq!(dispatched.get(), 1);
    view.set_information_popup(false);
    view.invoke_metadata_page(false);
    view.set_information_popup(true);
    view.hide().unwrap();
    view.invoke_metadata_page(false);
    view.show().unwrap();
    view.set_metadata_details_capture_available(false);
    view.invoke_metadata_page(false);
    view.set_metadata_details_capture_available(true);
    view.set_metadata_details_pending(true);
    view.invoke_metadata_page(false);
    view.set_metadata_details_pending(false);
    view.set_closing(true);
    view.invoke_metadata_page(false);
    assert_eq!(dispatched.get(), 1);
    view.hide().unwrap();
}

#[test]
fn ui_models_production_presenter_hides_information_and_rebuilds_current_projection() {
    use kouphonic::library_fields::{
        FieldId,
        information::{Budget, Information, Value},
    };
    use std::time::{Duration, Instant};
    let view = super::super::tests::isolated_component();
    let sandbox = crate::test_support::Sandbox::new("ui-model-information-retention");
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    let started = Instant::now();
    let mut snapshot = loop {
        if let Some(snapshot) = app.snapshot()
            && snapshot.fields.actions_current()
            && snapshot.presentation_ready
        {
            break snapshot;
        }
        assert!(started.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    };
    let budget = Budget::default();
    let target = target(1, snapshot.database_generation);
    let info = Arc::new(Information {
        admission: budget.reserve().unwrap(),
        track: target.track,
        revision: 1,
        database: target.database,
        source: target.source.clone(),
        roles: snapshot
            .fields
            .registry
            .as_ref()
            .unwrap()
            .information_roles(),
        values: vec![Value::project(FieldId::ALBUM, 0, "Generated album 音楽")],
    });
    let original = Arc::downgrade(&info);
    snapshot.metadata.information = Some(info);
    snapshot.artwork_target = Some(target);
    view.set_ready(true);
    view.set_section(0);
    view.show().unwrap();
    let editor = Rc::new(RefCell::new(Editor::default()));
    present(&view, &snapshot, &editor, &app);
    let rows = view.get_information_rows();
    assert!(rows.row_count() > 0);
    let nested = rows.row_data(0).unwrap().values;
    assert_eq!(nested.row_data(0).unwrap().text, "Generated album 音楽");
    for _ in 0..100 {
        present(&view, &snapshot, &editor, &app);
        assert_eq!(view.get_information_rows(), rows);
    }
    view.hide().unwrap();
    present(&view, &snapshot, &editor, &app);
    assert_eq!(view.get_information_rows().row_count(), 0);
    assert!(editor.borrow().information.is_none());
    assert!(editor.borrow().information_target.is_none());
    assert!(view.get_information_token().is_empty());
    assert_eq!(nested.row_data(0).unwrap().text, "Generated album 音楽");
    // Restore reacquires the current source instead of reviving cached rows.
    view.show().unwrap();
    present(&view, &snapshot, &editor, &app);
    assert!(view.get_information_rows().row_count() > 0);
    assert_ne!(view.get_information_rows(), rows);
    // Navigate through the real visit callback so the projection sees the
    // new destination and releases the original card model.
    view.invoke_navigate(2);
    present(&view, &snapshot, &editor, &app);
    assert!(!view.get_metadata_card_visible());
    assert_eq!(view.get_information_rows().row_count(), 0);
    snapshot.metadata.information = None;
    assert!(
        original.upgrade().is_none(),
        "Hidden presenter keeps no canonical payload"
    );
    assert!(
        budget.reserved_bytes() > 0,
        "Retiring nested models retain their charge"
    );
    drop(rows);
    assert!(budget.reserved_bytes() > 0);
    drop(nested);
    assert_eq!(budget.reserved_bytes(), 0);
    view.hide().unwrap();
    app.request_close();
    let started = Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
    app.join().unwrap();
}

#[test]
fn ui_models_empty_information_releases_owner_on_hide_and_navigation() {
    use kouphonic::library_fields::{
        FieldRegistry, InformationRoles,
        information::{Budget, Information},
    };
    let view = super::super::tests::isolated_component();
    let snapshot = ApplicationSnapshot::default();
    for offscreen in [false, true] {
        view.set_section(0);
        let budget = Budget::default();
        let target = target(1, 1);
        let information = Arc::new(Information {
            admission: budget.reserve().unwrap(),
            track: target.track,
            revision: 1,
            database: target.database,
            source: target.source.clone(),
            roles: InformationRoles { fields: [None; 8] },
            values: Vec::new(),
        });
        let canonical = Arc::downgrade(&information);
        let retained = super::super::information_ui::rows(
            &information,
            &FieldRegistry::default(),
            "all-roles-unselected",
        )
        .unwrap();
        assert_eq!(retained.row_count(), 0);
        assert_ne!(
            retained,
            ModelRc::default(),
            "Empty projection still has an owner"
        );
        view.set_information_rows(retained.clone());
        let mut editor = Editor {
            information: Some(information),
            information_target: Some(target),
            ..Default::default()
        };
        if offscreen {
            view.set_section(2);
        }
        project_information(&view, &snapshot, &mut editor, offscreen);
        assert!(canonical.upgrade().is_none());
        assert!(
            budget.reserved_bytes() > 0,
            "Retained empty model keeps its original charge"
        );
        drop(retained);
        assert_eq!(
            budget.reserved_bytes(),
            0,
            "Hidden/offscreen root must release an empty admitted model"
        );
        assert_eq!(view.get_information_rows(), ModelRc::default());
        for _ in 0..10 {
            project_information(&view, &snapshot, &mut editor, offscreen);
            assert_eq!(view.get_information_rows(), ModelRc::default());
            assert_eq!(budget.reserved_bytes(), 0);
        }
    }
}
