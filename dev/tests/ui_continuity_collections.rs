//! GPL-3.0-only. Generated SQL and actual shared root; no native window or endpoint.
use super::*;

fn shell_visible_labels(view: &MainWindow) -> Vec<String> {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    let mut stack=vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];
    let mut result=Vec::new();
    while let Some(item)=stack.pop() {
        if item.is_visible() {
            if let Some(text)=item.accessible_string_property(AccessibleStringProperty::Label) {result.push(text.to_string());}
        }
        let mut child=item.first_child();
        while let Some(item)=child {child=item.next_sibling();stack.push(item);}
    }
    result
}

#[test]
fn shell_information_cover_keeps_detail_scope_checks_search_and_model() {
    use slint::platform::{WindowEvent, Key};
    let sb=crate::test_support::Sandbox::new("shell-info-cover");
    let db=crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db,3).unwrap();
    let mut stamp=db.create_playlist(CollectionName::new("Covered 音 detail").unwrap()).unwrap();
    for id in 1..=3 {stamp=db.append_member(stamp,TrackId::new(id).unwrap()).unwrap();}
    db.close().unwrap();
    composed_root(&sb,|owner,view,model,window| {
        open_detail_current(owner,view,model,window,3);
        table_input(owner,view,0,0,false);
        until(owner,view,model,window,||owner.checked.get()==1 && settled_checks(owner));
        let scope=owner.table.live.get();let visit=view.get_playlist_search_context();
        let rows=view.get_detail_model();let detail=view.get_detail_token();let epoch=owner.detail_epoch.get();
        view.invoke_focus_metadata_card();
        for event in [WindowEvent::KeyPressed{text:Key::Return.into()},WindowEvent::KeyReleased{text:Key::Return.into()}] {view.window().dispatch_event(event);}
        for _ in 0..3 {turn(owner,view,model,window);}
        assert_eq!(view.get_section(),4);assert!(!view.get_main_content_visible());
        assert_eq!(owner.table.live.get(),scope);assert_eq!(owner.checked.get(),1);
        assert_eq!(view.get_playlist_search_context(),visit);assert_eq!(owner.detail_epoch.get(),epoch);
        assert!(std::ptr::eq(rows.model_tracker(),view.get_detail_model().model_tracker()));
        for event in [WindowEvent::KeyPressed{text:Key::Escape.into()},WindowEvent::KeyReleased{text:Key::Escape.into()}] {view.window().dispatch_event(event);}
        until(owner,view,model,window,||view.get_main_content_visible() && view.get_table_selection_ready());
        assert_eq!(view.get_section(),4);assert_eq!(owner.table.live.get(),scope);assert_eq!(owner.checked.get(),1);
        assert_eq!(view.get_playlist_search_context(),visit);assert_eq!(view.get_detail_token(),detail);
    });
}

#[test]
fn ui_content_b_empty_library_is_accepted_zero_and_pending_is_neutral() {
    use crate::ui::TrackContentState as State;
    let sb = crate::test_support::Sandbox::new("content-b-empty-library");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || view.get_track_content_state() == State::EmptyLibrary);
        assert_eq!(view.get_track_content_message(), "Your library is empty");
        assert_eq!(owner.fields.display.borrow().count, Some(0));
        owner.fields.display.borrow_mut().count = None;
        owner.publish_track_content(view, &latest_snapshot(&owner.app));
        assert_eq!(view.get_track_content_state(), State::Pending);
        assert_eq!(view.get_track_content_message(), "");
        view.set_library_failed(true);
        assert!(view.get_track_content_message().starts_with("Library unavailable"));
        view.set_library_failed(false);
        owner.fields.display.borrow_mut().count = Some(0);
        owner.publish_track_content(view, &latest_snapshot(&owner.app));
        assert_eq!(view.get_track_content_state(), State::EmptyLibrary);
    });
}

#[test]
fn source_add_updates_songs_without_reopening_the_view() {
    use crate::ui::{TrackContentState, notification_root};
    use kouphonic::{application::Command, import::ImportStatus, worker::SourceKind};

    let sb = crate::test_support::Sandbox::new("source-add-live-songs");
    let folder = sb.paths.root().join("music");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("added.wav");
    crate::import::tests::tagged_wav(&file, "Added song");
    let second = sb.paths.root().join("second.wav");
    crate::import::tests::tagged_wav(&second, "Second song");
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            view.get_track_content_state() == TrackContentState::EmptyLibrary
        });
        owner.app.try_command(Command::ImportSource {
            kind: SourceKind::Folder,
            path: folder,
        }).unwrap();
        until(owner, view, model, window, || {
            owner.app.snapshot().is_some_and(|snapshot| snapshot.import.retired)
                && view.get_track_content_state() == TrackContentState::Populated
        });
        let snapshot = latest_snapshot(&owner.app);
        assert_eq!(snapshot.import.status, ImportStatus::Completed);
        assert_eq!(snapshot.import.committed, 1);
        assert_eq!(owner.fields.display.borrow().count, Some(1));

        let baseline = snapshot.fields.registry.as_ref().unwrap().as_ref().clone();
        let mut draft = baseline.clone();
        draft.add_custom("Import test field".into()).unwrap();
        draft.fields.last_mut().unwrap().selectors[0] = vec![
            kouphonic::library_fields::NativeSelector::Text { key: "IMPORT_TEST".into() },
        ];
        owner.app.try_save_fields_with_proof(
            draft, baseline, 1, snapshot.fields.action_proof().unwrap(),
        ).unwrap();
        until(owner, view, model, window, || {
            owner.app.snapshot().is_some_and(|s| {
                s.fields.ready() && s.library_read.pending_fields == Some(1)
            })
        });
        assert_eq!(latest_snapshot(&owner.app).import.request_id, snapshot.import.request_id);

        owner.app.try_command(Command::ImportSource {
            kind: SourceKind::File,
            path: second,
        }).unwrap();
        until(owner, view, model, window, || {
            owner.app.snapshot().is_some_and(|s| {
                s.import.request_id > snapshot.import.request_id && s.import.retired
            })
        });
        let added = latest_snapshot(&owner.app);
        assert_eq!(added.import.committed, 1, "{:?}", added.import);
        assert!(!added.import.metadata_refresh);
        assert_eq!(added.library_read.pending_fields, Some(1));
        until(owner, view, model, window, || {
            view.get_track_content_state() == TrackContentState::Populated
                && owner.fields.display.borrow().count == Some(2)
        });

        notification_root::register(view, &owner.app);
        notification_root::present(view, &added);
        let rows = view.get_notification_rows();
        let pending = (0..rows.row_count()).filter_map(|i| rows.row_data(i))
            .find(|row| row.action == "Apply pending settings").unwrap();
        drop(rows);
        view.invoke_notification_action(pending.id, pending.action_token);
        until(owner, view, model, window, || {
            owner.app.snapshot().is_some_and(|s| {
                s.import.metadata_refresh && s.import.retired
                    && s.library_read.pending_fields == Some(0)
            })
        });
    });
}

#[test]
fn ui_content_b_playlist_empty_and_filtered_zero_use_distinct_messages() {
    use crate::ui::TrackContentState as State;
    let sb = crate::test_support::Sandbox::new("content-b-playlist-zero");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2).unwrap();
    db.create_playlist(CollectionName::new("Empty").unwrap()).unwrap();
    let mut full = db.create_playlist(CollectionName::new("Full").unwrap()).unwrap();
    for id in 1..=2 { full = db.append_member(full, TrackId::new(id).unwrap()).unwrap(); }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_detail_current(owner, view, model, window, 0);
        until(owner, view, model, window, || view.get_track_content_state() == State::EmptyPlaylist);
        assert_eq!(view.get_track_content_message(), "This playlist is empty");
        view.invoke_playlist_search("Absent sentinel".into(), view.get_detail_token(), view.get_table_scope(), view.get_table_display(), view.get_playlist_search_context());
        until(owner, view, model, window, || view.get_track_content_state() == State::EmptyResult);
        assert_eq!(owner.fields.display.borrow().count, Some(0));
        assert_eq!(view.get_track_content_message(), "No matching songs");
        view.invoke_playlist_back();
        until(owner, view, model, window, || view.get_playlist_selection_ready());
        let row = (0..view.get_playlist_rows().row_count()).filter_map(|i| view.get_playlist_rows().row_data(i)).find(|r| r.name == "Full").unwrap();
        view.invoke_playlist_opened(row.token, view.get_playlist_revision());
        until(owner, view, model, window, || view.get_track_content_state() == State::Populated && view.get_table_selection_ready());
        view.invoke_playlist_search("Absent sentinel".into(), view.get_detail_token(), view.get_table_scope(), view.get_table_display(), view.get_playlist_search_context());
        until(owner, view, model, window, || view.get_track_content_state() == State::EmptyResult);
        assert_eq!(owner.fields.display.borrow().count, Some(0));
        assert_eq!(view.get_track_content_message(), "No matching songs");
    });
}

#[test]
fn ui_content_b_populated_requires_current_viewport_pages_and_failure_survives_cover() {
    use crate::ui::TrackContentState as State;
    let sb = crate::test_support::Sandbox::new("content-b-coverage");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || view.get_track_content_state() == State::Populated && settled_checks(owner));
        owner.detail_epoch.set(owner.bump());
        owner.publish_track_content(view, &latest_snapshot(&owner.app));
        assert_eq!(view.get_track_content_state(), State::Populated, "An unrelated detail visit is not the Songs owner");
        owner.fields.enabled.set(false);
        owner.publish_track_content(view, &latest_snapshot(&owner.app));
        assert_eq!(view.get_track_content_state(), State::Pending, "Model length alone grants no populated-scope proof");
        owner.fields.enabled.set(true);
        owner.publish_track_content(view, &latest_snapshot(&owner.app));
        assert_eq!(view.get_track_content_state(), State::Populated);
        let projection = owner.fields.display.borrow().stamp().unwrap();
        let pages = owner.fields.rows.retire();
        assert_eq!(owner.fields.display.borrow().count, Some(4));
        owner.publish_track_content(view, &latest_snapshot(&owner.app));
        assert_eq!(view.get_track_content_state(), State::Pending);
        assert_eq!(view.get_track_content_message(), "");
        owner.fields.rows.replace_compatible(projection, 4, pages.clone()).unwrap();
        owner.publish_track_content(view, &latest_snapshot(&owner.app));
        assert_eq!(view.get_track_content_state(), State::Populated);
        let old_scope = view.get_table_scope();
        let header = view.get_table_header_authority();
        view.invoke_field_sort(kouphonic::library_fields::FieldId::TITLE.get().to_string().into(), old_scope.clone(), header);
        until(owner, view, model, window, || owner.fields.display.borrow().stamp().is_some_and(|p| p != projection) && view.get_track_content_state() == State::Populated);
        let current = owner.fields.display.borrow().stamp().unwrap();
        let current_pages = owner.fields.rows.retire();
        owner.fields.rows.replace_compatible(projection, 4, pages).unwrap();
        owner.publish_track_content(view, &latest_snapshot(&owner.app));
        assert_eq!(view.get_track_content_state(), State::Pending, "Old visit pages cannot prove current content");
        owner.fields.rows.replace_compatible(current, 4, current_pages).unwrap();
        owner.fail_track_content("Generated terminal scope failure");
        owner.publish_track_content(view, &latest_snapshot(&owner.app));
        assert_eq!(view.get_track_content_state(), State::Failed);
        assert_eq!(view.get_track_content_message(), "Generated terminal scope failure");
        let scope = owner.table.live.get();
        view.invoke_toggle_artwork();
        until(owner, view, model, window, || view.get_lyrics_visible());
        assert_eq!(owner.table.live.get(), scope);
        assert_eq!(view.get_track_content_state(), State::Failed);
        view.invoke_toggle_artwork();
        until(owner, view, model, window, || view.get_main_content_visible());
        assert_eq!(view.get_track_content_state(), State::Failed);
        view.invoke_field_search("Absent sentinel".into(), view.get_field_search_context());
        until(owner, view, model, window, || view.get_track_content_state() == State::EmptyResult);
        assert_eq!(view.get_track_content_message(), "No matching songs");
    });
}

fn open_detail_current(
    owner: &Coordinator,
    view: &MainWindow,
    model: &ContinuousModel,
    window: &MinimalSoftwareWindow,
    count: u64,
) {
    view.invoke_navigate(1);
    until(owner, view, model, window, || {
        view.get_playlist_selection_ready()
    });
    let row = view.get_playlist_rows().row_data(0).unwrap();
    view.invoke_playlist_opened(row.token, view.get_playlist_revision());
    until(owner, view, model, window, || {
        owner.table.live.get().is_some()
            && (if owner.fields.enabled.get() {
                owner.fields.display.borrow().count
            } else {
                owner.dense.borrow().count()
            }) == Some(count)
            && (count == 0 || !owner.table.visible.borrow().is_empty())
            && settled_checks(owner)
    });
}

// Suspend normal present while consuming the original router completion once.
// This creates an actual SQL currency race without a second DB connection.
fn original_completion(
    owner: &Coordinator,
    view: &MainWindow,
    client: Client,
    route: Route,
    request: w::Request,
) {
    assert!(owner.enqueue(client, route, request));
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        owner.dispatch();
        if let Some(completion) = owner.app.take_collection_completion() {
            assert_eq!(completion.client, client);
            owner.completion(view, completion);
            return;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

fn next_detail_scope_open(owner: &Coordinator, view: &MainWindow) -> (u64, w::Request) {
    loop {
        let (local, request) = owner.selection.borrow_mut().next().unwrap();
        if matches!(request, w::Request::PlaylistsSelection(p::Request::OpenDetailScope { .. })) {
            return (local, request);
        }
        assert!(matches!(
            request,
            w::Request::PlaylistsSelection(p::Request::RetireScope(_) | p::Request::Reclaim)
        ));
        original_completion(owner, view, Client::Playlists, Route::Selection(local), request);
    }
}

#[test]
fn ui_continuity_known_content_mutation_blanks_retained_counts_until_fresh_proof() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-invalid-count-proof");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Retained name").unwrap())
        .unwrap();
    for id in 1..=2 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready() && owner.pending.borrow().is_empty()
        });
        let original = view.get_playlist_rows();
        let old = original.row_data(0).unwrap();
        assert_eq!(old.count, "2");
        let revision = view.get_playlist_revision();
        original_completion(
            owner,
            view,
            Client::Actions,
            Route::Mutation(-1),
            w::Request::RemoveOne {
                stamp,
                track: TrackId::new(1).unwrap(),
            },
        );
        assert!(owner.counts_invalid.get());
        owner.refresh_catalogs(view);
        owner.publish_catalog(view, false);
        assert!(std::ptr::eq(
            original.model_tracker(),
            view.get_playlist_rows().model_tracker()
        ));
        assert_eq!(
            view.get_playlist_rows().row_data(0).unwrap().name,
            "Retained name"
        );
        assert_eq!(view.get_playlist_rows().row_data(0).unwrap().count, "");
        assert_eq!(view.get_playlist_total(), -1);
        assert!(owner.lookup(&old.token, &revision, false).is_none());
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready()
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.count == "1")
        });
    });
}

#[test]
fn ui_continuity_cached_spec_reacquires_only_after_original_read_scope_retirement() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-scope-restoration");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty()
        });
        let original = owner.table.live.get().unwrap();
        let spec = *owner.scope_spec.borrow();
        owner.table.leave(view);
        let epoch = owner.epoch.get();
        let snapshot = latest_snapshot(&owner.app);
        owner.ensure_scope(view, &snapshot);
        assert_eq!(
            owner.epoch.get(),
            epoch,
            "Retiring original owner was replaced early"
        );
        let (local, request, proof) = owner.table.next_proved().unwrap();
        assert!(matches!(request, s::Request::RetireScope(_)));
        // A moved request still has its original pending driver authority.
        owner.table.queue((local, request), None);
        owner.ensure_scope(view, &snapshot);
        assert_eq!(
            owner.epoch.get(),
            epoch,
            "Queued retirement permitted early scope admission"
        );
        let (same_local, request) = owner.table.next().unwrap();
        assert_eq!(same_local, local);
        assert!(owner.enqueue_proved(
            Client::Table,
            Route::Table(local, None),
            w::Request::Selection(request),
            proof
        ));
        until(owner, view, model, window, || {
            owner
                .table
                .live
                .get()
                .is_some_and(|scope| scope.token != original.token)
                && settled_checks(owner)
        });
        assert_eq!(*owner.scope_spec.borrow(), spec);
        assert_ne!(owner.table.live.get().unwrap().token, original.token);
    });
}

#[test]
fn ui_continuity_old_mutation_completion_cannot_clear_a_new_dialog_opening_with_same_serial() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-dialog-opening");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty()
        });
        view.invoke_playlist_create();
        for ch in "First A".chars() {
            view.window().dispatch_event(WindowEvent::KeyPressed {
                text: ch.to_string().into(),
            });
            view.window().dispatch_event(WindowEvent::KeyReleased {
                text: ch.to_string().into(),
            });
        }
        view.invoke_submit_playlist_dialog();
        assert!(view.get_playlist_dialog_pending());
        let serial = view.get_playlist_dialog_serial();
        let first_opening = owner.dialog_epoch.get();
        owner.dispatch();
        view.invoke_dismiss_playlist_dialog();
        view.invoke_playlist_create();
        let second_opening = owner.dialog_epoch.get();
        assert_ne!(first_opening, second_opening);
        assert_eq!(view.get_playlist_dialog_serial(), serial);
        for ch in "Second B".chars() {
            view.window().dispatch_event(WindowEvent::KeyPressed {
                text: ch.to_string().into(),
            });
            view.window().dispatch_event(WindowEvent::KeyReleased {
                text: ch.to_string().into(),
            });
        }
        assert_eq!(view.get_playlist_dialog_draft(), "Second B");
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(completion) = owner.app.take_collection_completion() {
                assert_eq!(completion.client, Client::Actions);
                owner.completion(view, completion);
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(owner.dialog_epoch.get(), second_opening);
        assert!(matches!(
            owner.dialog.borrow().as_ref(),
            Some(Dialog::Create)
        ));
        assert_eq!(view.get_playlist_dialog_draft(), "Second B");
        assert!(!view.get_playlist_dialog_pending());
        view.invoke_submit_playlist_dialog();
        until(owner, view, model, window, || {
            owner.dialog.borrow().is_none() && owner.pending.borrow().is_empty()
        });
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    let catalog = db.playlist_catalog(None).unwrap();
    let names = catalog
        .rows
        .iter()
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["First A", "Second B"]);
    db.close().unwrap();
}

#[test]
fn ui_continuity_lyrics_cover_keeps_detail_scope_checks_and_search_visit() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-detail-cover");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 3).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Covered detail").unwrap())
        .unwrap();
    for id in 1..=3 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_detail_current(owner, view, model, window, 3);
        table_input(owner, view, 0, 0, false);
        until(owner, view, model, window, || {
            owner.checked.get() == 1 && settled_checks(owner)
        });
        let scope = owner.table.live.get();
        let detail = view.get_detail_token();
        let visit = view.get_playlist_search_context();
        let rows = view.get_detail_model();
        let epoch = owner.detail_epoch.get();
        view.invoke_toggle_artwork();
        until(owner, view, model, window, || view.get_lyrics_visible());
        assert_eq!(view.get_section(), 4);
        assert!(!view.get_track_viewport_active());
        assert_eq!(owner.table.live.get(), scope);
        assert_eq!(owner.checked.get(), 1);
        assert_eq!(view.get_playlist_search_context(), visit);
        assert_eq!(view.get_detail_token(), detail);
        assert_eq!(owner.detail_epoch.get(), epoch);
        assert!(std::ptr::eq(
            rows.model_tracker(),
            view.get_detail_model().model_tracker()
        ));
        let old = owner.table.visible.borrow()[0];
        let press = super::super::super::SongPress {
            valid: true,
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            identity: format!("t:{}", old.track.get()).into(),
            index: old.index as i32,
            action: 0,
            ..Default::default()
        };
        assert!(!view.invoke_table_press_validate(press).valid);
        view.invoke_toggle_artwork();
        until(owner, view, model, window, || {
            view.get_main_content_visible() && view.get_table_selection_ready()
        });
        assert_eq!(view.get_section(), 4);
        assert_eq!(owner.table.live.get(), scope);
        assert_eq!(owner.checked.get(), 1);
        assert_eq!(view.get_playlist_search_context(), visit);
        assert_eq!(view.get_detail_token(), detail);
    });
}

#[test]
fn ui_continuity_unknown_counts_keep_128_row_model_scroll_and_focus() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-count-focus");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    for n in 0..128 {
        db.create_playlist(CollectionName::new(&format!("Generated {n:03}")).unwrap())
            .unwrap();
    }
    db.action_test_connection().execute("UPDATE collection_generations SET live_count=NULL,count_library_revision=NULL,count_content_revision=NULL", []).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_rows().row_count() == 128
        });
        let original = view.get_playlist_rows();
        assert!(original.iter().any(|row| row.count.is_empty()));
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready()
        });
        let target = view.get_playlist_rows().row_data(70).unwrap();
        view.invoke_restore_playlist_focus(70, target.token);
        until(owner, view, model, window, || {
            view.get_playlist_scroll_y() < -100.0
        });
        let scroll = view.get_playlist_scroll_y();
        let navigation = view.get_playlist_navigation();
        until(owner, view, model, window, || {
            view.get_playlist_rows().iter().all(|row| row.count == "0")
                && owner.pending.borrow().is_empty()
        });
        assert!(std::ptr::eq(
            original.model_tracker(),
            view.get_playlist_rows().model_tracker()
        ));
        assert_eq!(view.get_playlist_scroll_y(), scroll);
        assert_eq!(view.get_playlist_navigation(), navigation);
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Return.into(),
        });
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: slint::platform::Key::Return.into(),
        });
        until(owner, view, model, window, || view.get_section() == 4);
        assert_eq!(
            view.get_detail_name(),
            "Generated 070",
            "Count hydration moved keyboard focus"
        );
    });
}

#[test]
fn ui_continuity_create_and_delete_empty_playlist_in_same_session() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-delete-new-empty");
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || view.get_playlist_total() == 0);
        view.invoke_playlist_create();
        for ch in "Empty".chars() {
            let text: slint::SharedString = ch.to_string().into();
            view.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            view.window().dispatch_event(WindowEvent::KeyReleased { text });
        }
        assert_eq!(view.get_playlist_dialog_draft(), "Empty");
        view.invoke_submit_playlist_dialog();
        until(owner, view, model, window, || {
            view.get_playlist_total() == 1 && view.get_playlist_selection_ready()
        });
        open_detail_current(owner, view, model, window, 0);
        view.invoke_playlist_delete(view.get_detail_token(), view.get_table_scope());
        until(owner, view, model, window, || owner.deletion.borrow().capture_ready());
        assert_eq!(owner.deletion.borrow().captured_count(), Some(1));
        view.invoke_submit_playlist_dialog();
        until(owner, view, model, window, || {
            view.get_section() == 1 && view.get_playlist_total() == 0
                && owner.deletion.borrow().close_ready()
        });
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 0);
    db.close().unwrap();
}

#[test]
fn ui_continuity_stale_detail_scope_open_finishes_intent_without_retry() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-stale-delete-open");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.create_playlist(CollectionName::new("Retained").unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_detail_current(owner, view, model, window, 0);
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty() && !owner.selection.borrow().busy()
        });
        view.invoke_playlist_delete(view.get_detail_token(), view.get_table_scope());
        let (local, request) = next_detail_scope_open(owner, view);
        let stamp = owner.detail.borrow().as_ref().unwrap().stamp;
        original_completion(
            owner,
            view,
            Client::Actions,
            Route::Mutation(-1),
            w::Request::Rename {
                stamp,
                name: CollectionName::new("Renamed").unwrap(),
            },
        );
        original_completion(
            owner,
            view,
            Client::Playlists,
            Route::Selection(local),
            request,
        );
        assert!(owner.detail_delete.borrow().is_none());
        assert!(owner.deletion.borrow().is_idle());
        assert!(owner.dialog.borrow().is_none());
        until(owner, view, model, window, || !view.get_collection_busy());
        assert!(owner.detail_delete.borrow().is_none());
        assert!(owner.dialog.borrow().is_none());
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 1);
    assert_eq!(db.playlist_catalog(None).unwrap().rows[0].name.as_str(), "Renamed");
    db.close().unwrap();
}

#[test]
fn ui_continuity_acquired_detail_capture_navigation_drains_without_old_confirmation() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-held-delete-capture");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.create_playlist(CollectionName::new("Retained").unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_detail_current(owner, view, model, window, 0);
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty() && !owner.selection.borrow().busy()
        });
        view.invoke_playlist_delete(view.get_detail_token(), view.get_table_scope());
        let (local, request) = next_detail_scope_open(owner, view);
        original_completion(
            owner,
            view,
            Client::Playlists,
            Route::Selection(local),
            request,
        );
        owner.advance_detail_delete(view);
        let (local, DeleteStep::Request(request)) = owner.deletion.borrow_mut().next().unwrap()
        else {
            panic!()
        };
        assert!(matches!(
            request.as_ref(),
            w::Request::PlaylistsSelection(p::Request::OpenSingleCapture { .. })
        ));
        assert!(owner.enqueue(Client::Actions, Route::Deletion(local), *request));
        let deadline = Instant::now() + Duration::from_secs(15);
        let original = loop {
            owner.dispatch();
            if let Some(completion) = owner.app.take_collection_completion() {
                break completion;
            }
            assert!(Instant::now() < deadline, "The original Delete capture did not complete");
            std::thread::yield_now();
        };
        assert_eq!(original.client, Client::Actions);
        assert!(matches!(
            original.result.as_ref(),
            Ok(Payload::PlaylistsSelection(p::Response::Capture(_)))
        ));
        view.invoke_navigate(0);
        owner.schedule();
        let scope_released_early = !owner.free(Client::Playlists);
        owner.completion(view, original);
        until(owner, view, model, window, || {
            owner.deletion.borrow().close_ready()
                && !owner.selection.borrow().busy()
                && owner.pending.borrow().is_empty()
        });
        assert!(!scope_released_early, "The original scope is needed until Delete retires");
        assert_eq!(view.get_section(), 0);
        assert!(owner.dialog.borrow().is_none());
        assert!(!owner.deletion.borrow().capture_ready());
        assert!(owner.deletion.borrow().error().is_none());
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 1);
    db.close().unwrap();
}

#[test]
fn ui_continuity_group_projection_reuses_model_updates_count_and_retires_changed_identity() {
    use crate::ui::field_groups_ui::{CatalogItem, CatalogStamp, GroupBrowser};
    use crate::{
        library_fields::{FieldId, projection::RegistryStamp},
        page::FieldUiBudget,
        query::GroupId,
    };
    let budget = FieldUiBudget::default();
    let mut browser = GroupBrowser::default();
    let stamp = |request| CatalogStamp {
        registry: RegistryStamp {
            incarnation: 1,
            presentation_revision: 1,
            extraction_revision: 1,
        },
        database_revision: 7,
        field: FieldId::ARTIST,
        request,
        display_generation: request,
    };
    let id = GroupId::new(1).unwrap();
    browser.expect(stamp(1)).unwrap();
    browser
        .publish(
            stamp(1),
            &[CatalogItem {
                id,
                missing: false,
                label: "演奏",
                tracks: 3,
            }],
            None,
            None,
            &budget,
        )
        .unwrap();
    let original = browser.rows.clone();
    let handle = browser
        .capture("1", &stamp(1).scope_key(), &stamp(1).display_key())
        .unwrap();
    let charged = budget.used_bytes();
    browser.expect(stamp(2)).unwrap();
    assert!(!browser.accepts(handle));
    browser
        .publish(
            stamp(2),
            &[CatalogItem {
                id,
                missing: false,
                label: "演奏",
                tracks: 3,
            }],
            None,
            None,
            &budget,
        )
        .unwrap();
    assert!(std::ptr::eq(
        original.model_tracker(),
        browser.rows.model_tracker()
    ));
    assert_eq!(browser.rows.row_data(0).unwrap().count, "3");
    assert_eq!(browser.rows.row_data(0).unwrap().label, "演奏");
    assert_eq!(budget.used_bytes(), charged);
    assert!(browser.take_retired_rows().is_none());
    browser.expect(stamp(3)).unwrap();
    browser
        .publish(
            stamp(3),
            &[CatalogItem {
                id,
                missing: false,
                label: "Updated 演奏",
                tracks: 4,
            }],
            None,
            None,
            &budget,
        )
        .unwrap();
    assert!(!std::ptr::eq(
        original.model_tracker(),
        browser.rows.model_tracker()
    ));
    assert!(browser.take_retired_rows().is_some());
    assert_eq!(browser.rows.row_data(0).unwrap().count, "4");
    drop(original);
    drop(browser.retire());
    assert_eq!(budget.used_bytes(), 0);
    let mut browser = GroupBrowser::default();
    browser.expect(stamp(4)).unwrap();
    browser
        .publish(
            stamp(4),
            &[CatalogItem {
                id,
                missing: false,
                label: "Artist value",
                tracks: 3,
            }],
            None,
            None,
            &budget,
        )
        .unwrap();
    let old = browser.rows.clone();
    let mut album = stamp(5);
    album.field = FieldId::ALBUM;
    browser.expect(album).unwrap();
    assert_eq!(
        browser.rows.row_count(),
        0,
        "A different field displayed old group rows"
    );
    assert!(browser.take_retired_rows().is_some());
    drop(old);
    browser
        .publish(
            album,
            &[CatalogItem {
                id: GroupId::new(2).unwrap(),
                missing: false,
                label: "Album value",
                tracks: 1,
            }],
            None,
            None,
            &budget,
        )
        .unwrap();
    assert_eq!(browser.rows.row_data(0).unwrap().label, "Album value");
    drop(browser.retire());
    assert_eq!(budget.used_bytes(), 0);
}

#[test]
fn ui_continuity_catalog_revalidation_retains_pixels_counts_and_model_but_revokes_old_actions() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-catalog");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 3).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Counted 演奏").unwrap())
        .unwrap();
    for id in 1..=3 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    db.create_playlist(CollectionName::new("Empty").unwrap())
        .unwrap();
    // Unknown is admitted explicitly; the original bounded scan must prove it.
    db.action_test_connection().execute("UPDATE collection_generations SET live_count=NULL,count_library_revision=NULL,count_content_revision=NULL WHERE id=?1", [stamp.generation.get()]).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_rows().row_count() == 2
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.count == "3")
                && view.get_playlist_selection_ready()
        });
        let original = view.get_playlist_rows();
        assert_eq!(original.row_data(1).unwrap().count, "0");
        let old_revision = view.get_playlist_revision();
        let old_row = original.row_data(0).unwrap();
        let old_navigation = view.get_playlist_navigation();
        owner.refresh_catalog.set(true);
        owner.refresh_catalogs(view);
        owner.publish_catalog(view, false);
        assert_eq!(view.get_playlist_rows().row_count(), 2);
        assert_eq!(view.get_playlist_rows().row_data(0).unwrap().count, "3");
        assert!(!view.get_playlist_selection_ready());
        assert!(owner.lookup(&old_row.token, &old_revision, false).is_none());
        assert!(
            owner
                .lookup(&old_row.token, &view.get_playlist_revision(), false)
                .is_none()
        );
        assert_eq!(view.get_playlist_total(), 2);
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready() && !owner.retaining_catalog.get()
        });
        let renewed = view.get_playlist_rows();
        assert!(
            std::ptr::eq(original.model_tracker(), renewed.model_tracker()),
            "Same-content refresh replaced the shared model"
        );
        assert_eq!(view.get_playlist_navigation(), old_navigation);
        assert_ne!(view.get_playlist_revision(), old_revision);
        assert!(owner.lookup(&old_row.token, &old_revision, false).is_none());
        assert!(
            owner
                .lookup(&old_row.token, &view.get_playlist_revision(), false)
                .is_some()
        );
    });
}

#[test]
fn ui_continuity_detail_delete_with_retained_overview_checks_targets_only_open_playlist() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-detail-delete");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 3).unwrap();
    let mut open = db
        .create_playlist(CollectionName::new("Open 音 playlist").unwrap())
        .unwrap();
    open = db.append_member(open, TrackId::new(1).unwrap()).unwrap();
    let other = db
        .create_playlist(CollectionName::new("Other playlist").unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready()
        });
        let checked = view.get_playlist_rows().row_data(1).unwrap();
        view.invoke_playlist_checked(checked.token, true, view.get_playlist_revision());
        until(owner, view, model, window, || {
            owner.selection.borrow().checked_count() == 1 && !owner.selection.borrow().busy()
        });
        let row = view.get_playlist_rows().row_data(0).unwrap();
        view.invoke_playlist_opened(row.token, view.get_playlist_revision());
        until(owner, view, model, window, || {
            view.get_detail_available()
                && owner.table.live.get().is_some()
                && !owner.selection.borrow().busy()
                && owner.selection.borrow().scope().is_some()
        });
        assert_eq!(owner.selection.borrow().checked_count(), 1);
        let token = view.get_detail_token();
        let scope = view.get_table_scope();
        view.invoke_playlist_delete(token.clone(), scope.clone());
        until(owner, view, model, window, || {
            owner.deletion.borrow().capture_ready()
        });
        assert_eq!(owner.deletion.borrow().captured_count(), Some(1));
        let labels=shell_visible_labels(view);
        assert!(labels.iter().any(|s|s.contains("Delete “Open 音 playlist”?")),"Exact displayed name missing: {labels:?}");
        assert!(!labels.iter().any(|s|s.contains("1 selected playlist(s)")));
        view.invoke_dismiss_playlist_dialog();
        until(owner, view, model, window, || {
            owner.deletion.borrow().close_ready()
        });
        assert_eq!(view.get_section(), 4);
        view.invoke_playlist_delete(token, scope);
        until(owner, view, model, window, || {
            owner.deletion.borrow().capture_ready()
        });
        view.invoke_submit_playlist_dialog();
        until(owner, view, model, window, || {
            view.get_section() == 1
                && owner.deletion.borrow().close_ready()
                && view.get_playlist_total() == 1
        });
        assert!(owner.detail.borrow().is_none());
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert!(db.collection_summary(open.id).is_err());
    assert!(db.collection_summary(other.id).is_ok());
    assert_eq!(
        db.count(&Query::new("", Direction::Ascending).unwrap())
            .unwrap(),
        3
    );
    db.close().unwrap();
}

#[test]
fn ui_continuity_pending_detail_delete_navigation_cannot_delete_a_later_visit() {
    let sb = crate::test_support::Sandbox::new("ui-continuity-delete-navigation");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.create_playlist(CollectionName::new("Retained").unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_detail_current(owner, view, model, window, 0);
        view.invoke_playlist_delete(view.get_detail_token(), view.get_table_scope());
        assert!(owner.detail_delete.borrow().is_some());
        view.invoke_navigate(0);
        assert!(owner.detail_delete.borrow().is_none());
        until(owner, view, model, window, || {
            !owner.selection.borrow().busy()
        });
        assert!(!owner.deletion.borrow().capture_ready());
        assert!(owner.deletion.borrow().is_idle());
        assert!(owner.dialog.borrow().is_none());
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 1);
    db.close().unwrap();
}
