//! Actual generated MainWindow + original Application/SQL owners; no desktop/output endpoint.
#[path = "table_hidden_root.rs"]
mod hidden_projection;
#[path = "information_navigation.rs"]
mod information_navigation;
#[path = "search_pending_review.rs"]
mod search_pending_review;
use super::*;
use crate::{application::Command, test_support::Sandbox};
use std::time::{Duration, Instant};
#[track_caller]
fn until(mut action: impl FnMut() -> bool) {
    let start = Instant::now();
    while !action() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "Composed root did not reach its required state"
        );
        slint::platform::update_timers_and_animations();
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn snapshot(app: &Application) -> ApplicationSnapshot {
    let mut value = None;
    until(|| {
        value = app.snapshot();
        value.is_some()
    });
    value.unwrap()
}
fn pump(view: &MainWindow, app: &Application, c: &Coordinator) {
    if let Some(s) = app.snapshot() {
        c.present(view, &s);
        assert!(
            view.get_error_message().is_empty(),
            "Root error: {}",
            view.get_error_message()
        );
    }
}
fn close(view: MainWindow, app: Rc<Application>, c: Rc<Coordinator>) {
    view.set_closing(true);
    c.begin_close(&view);
    until(|| {
        pump(&view, &app, &c);
        c.close_ready()
    });
    assert!(c.fields.pending_search.borrow().is_none());
    c.stop_continuation();
    app.request_close();
    until(|| app.is_finished());
    let budget = c.fields.budget.clone();
    drop(view);
    assert!(c.finish_renderer_retirement());
    drop(c);
    assert_eq!(budget.used_bytes(), 0);
    Rc::try_unwrap(app).ok().unwrap().join().unwrap();
}

#[test]
fn collection_search_models_equivalent_songs_search_keeps_scope_checks_and_sort() {
    equivalent_search_scope(false, false);
}
#[test]
fn collection_search_models_equivalent_playlist_search_keeps_scope_checks_and_sort() {
    equivalent_search_scope(true, false);
}
#[test]
fn collection_search_models_failed_songs_display_retries_equivalent_search() {
    equivalent_search_scope(false, true);
}
#[test]
fn collection_search_models_failed_playlist_display_retries_equivalent_search() {
    equivalent_search_scope(true, true);
}
#[test]
fn collection_search_models_snapshot_busy_songs_preserves_current_submission() {
    equivalent_search_scope_with_contention(false, true, true);
}
#[test]
fn collection_search_models_snapshot_busy_playlist_preserves_current_submission() {
    equivalent_search_scope_with_contention(true, true, true);
}
fn equivalent_search_scope(playlist: bool, retry_failure: bool) {
    equivalent_search_scope_with_contention(playlist, retry_failure, false);
}
fn equivalent_search_scope_with_contention(playlist: bool, retry_failure: bool, contend: bool) {
    let sandbox = Sandbox::new("equivalent-search-scope");
    let music = crate::import::tests::music(&sandbox);
    crate::import::tests::tagged_wav(&music.join("one.wav"), "Alpha 日本語");
    crate::import::tests::tagged_wav(&music.join("two.wav"), "Beta");
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    app.try_command(Command::Import(music)).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.import.finished() && s.count == 2)
    });
    app.request_close();
    until(|| app.is_finished());
    app.join().unwrap();
    if playlist {
        let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
        let mut stamp = db
            .create_playlist(CollectionName::new("Search fixture").unwrap())
            .unwrap();
        for id in 1..=2 {
            stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
        }
        db.close().unwrap();
    }
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_section(if playlist { 1 } else { 0 });
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    if playlist {
        until(|| {
            pump(&view, &app, &c);
            view.get_playlist_rows().row_count() == 1
        });
        let row = view.get_playlist_rows().row_data(0).unwrap();
        view.invoke_playlist_opened(row.token, view.get_playlist_revision());
    }
    let ready = |count| {
        c.fields.rows.row_count() == count
            && (count == 0 || c.fields.rows.handle(0).is_some())
            && c.table.selection_ready()
            && c.table.summary_current.get()
            && !view.get_table_header_authority().is_empty()
    };
    until(|| {
        pump(&view, &app, &c);
        ready(2)
    });
    let invoke_search = |text: &str, context: slint::SharedString| {
        if playlist {
            view.invoke_playlist_search(
                text.into(),
                view.get_detail_token(),
                view.get_table_scope(),
                view.get_table_display(),
                context,
            );
        } else {
            view.invoke_field_search(text.into(), context);
        }
    };
    let search = |text: &str, context: slint::SharedString| {
        if contend && text == "bETA" {
            let scope = c.table.live.get();
            app.with_collection_snapshot_held(|| {
                invoke_search(text, context);
                assert!(
                    view.get_error_message().is_empty(),
                    "Snapshot contention must preserve a current search: {}",
                    view.get_error_message()
                );
                assert!(c.fields.pending_search.borrow().is_some());
                assert_eq!(c.table.live.get(), scope);
                assert_eq!(c.fields.search_text.borrow().as_str(), "Beta");
            });
        } else {
            invoke_search(text, context);
        }
        // Ordinary admission is synchronous. A contended snapshot read waits
        // for the next original presentation without replaying the callback.
        until(|| {
            if c.fields.pending_search.borrow().is_none() {
                return true;
            }
            pump(&view, &app, &c);
            c.fields.pending_search.borrow().is_none()
        });
    };
    let context = || {
        if playlist {
            view.get_playlist_search_context()
        } else {
            view.get_field_search_context()
        }
    };
    for (text, count) in [("", 2), ("Beta", 1), ("bETA", 1)] {
        if text == "Beta" {
            search(text, context());
            assert!(
                c.fields.rows.handle(0).is_none(),
                "A changed filter retires row authority immediately"
            );
            until(|| {
                pump(&view, &app, &c);
                ready(count)
            });
            until(|| {
                if !ready(count) {
                    pump(&view, &app, &c);
                    return false;
                }
                view.invoke_field_sort(
                    "1".into(),
                    view.get_table_scope(),
                    view.get_table_header_authority(),
                );
                if view.get_error_message() == "Application presentation is busy" {
                    view.set_notification_error("".into());
                    return false;
                }
                true
            });
            until(|| {
                pump(&view, &app, &c);
                ready(count)
            });
        }
        c.table.select_all(&view, true).unwrap();
        until(|| {
            pump(&view, &app, &c);
            ready(count) && c.checked.get() == count as u64
        });
        let scope = c.table.live.get();
        let row = c.fields.rows.handle(0).unwrap();
        let header = view.get_table_header_authority();
        let revision = c.fields.display.borrow().revision;
        let query = c.fields.query.borrow().clone();
        search(text, context());
        assert_eq!(c.table.live.get(), scope);
        assert_eq!(c.fields.rows.handle(0).unwrap().stamp, row.stamp);
        assert_eq!(view.get_table_header_authority(), header);
        assert_eq!(c.fields.display.borrow().revision, revision);
        assert_eq!(*c.fields.query.borrow(), query);
        assert_eq!(c.fields.search_text.borrow().as_str(), text);
        for _ in 0..3 {
            pump(&view, &app, &c);
        }
        assert_eq!(c.table.live.get(), scope);
        assert_eq!(c.checked.get(), count as u64);
    }
    if contend {
        let scope = c.table.live.get();
        let query = c.fields.query.borrow().clone();
        app.with_collection_snapshot_held(|| {
            invoke_search("Alpha", context());
            invoke_search("BETA", context());
            assert_eq!(c.fields.pending_search.borrow().as_ref().unwrap().text, "BETA");
            assert_eq!(c.fields.search_text.borrow().as_str(), "bETA");
            assert_eq!(*c.fields.query.borrow(), query);
            assert_eq!(c.table.live.get(), scope);
        });
        until(|| {
            pump(&view, &app, &c);
            c.fields.pending_search.borrow().is_none()
        });
        assert_eq!(c.fields.search_text.borrow().as_str(), "BETA");
        assert_eq!(*c.fields.query.borrow(), query);
        assert_eq!(c.table.live.get(), scope);

        app.with_collection_snapshot_held(|| invoke_search("Alpha", context()));
        assert!(c.fields.pending_search.borrow().is_some());
        c.search_navigation(&view);
        assert!(c.fields.pending_search.borrow().is_none());
        pump(&view, &app, &c);
        assert_eq!(*c.fields.query.borrow(), query);
        assert_eq!(c.fields.search_text.borrow().as_str(), "BETA");
        assert_eq!(c.table.live.get(), scope);
    }
    if retry_failure {
        crate::ui::notification_root::register(&view, &app);
        for page_failure in [true, false] {
            until(|| {
                pump(&view, &app, &c);
                ready(1) && c.free(Client::Display) && c.fields.display.borrow().width_quiescent()
            });
            let prior_scope = c.table.live.get().unwrap();
            let query = c.fields.query.borrow().clone();
            let message = "Synthetic current field-page read failed";
            if page_failure {
                // Use a real current scope/reservation and the production
                // failure route. Only the completed preparation count and
                // following non-stale page failure are synthetic inputs.
                c.bind_field_display(&view, prior_scope).unwrap();
                let local = {
                    let mut display = c.fields.display.borrow_mut();
                    let (local, request) = display.next().unwrap();
                    assert!(matches!(
                        request,
                        w::Request::Selection(s::Request::BuildScope(_))
                    ));
                    display
                        .accept_selection(
                            local,
                            &s::Response::Progress(s::SelectionProgress {
                                rows: 1,
                                checked: 0,
                                complete: true,
                                inspected: 0,
                            }),
                        )
                        .unwrap();
                    let (local, request) = display.next().unwrap();
                    assert!(matches!(
                        request,
                        w::Request::Selection(s::Request::FieldPage { .. })
                    ));
                    local
                };
                c.failed_classified(&view, Route::FieldDisplay(local), message, None);
                assert_eq!(c.fields.display.borrow().error.as_deref(), Some(message));
                assert!(c.fields.display.borrow_mut().next().is_none());
            } else {
                c.fail_track_content(message);
            }
            c.publish_track_content(&view, &snapshot(&app));
            assert_eq!(
                view.get_track_content_state(),
                super::super::super::TrackContentState::Failed
            );
            assert_eq!(c.table.live.get(), Some(prior_scope));
            assert!(c.table.selection_ready());
            search("BETA", context());
            assert!(
                c.scope_spec.borrow().is_none(),
                "An equivalent explicit search must retry failed content"
            );
            assert!(c.table.live.get().is_none());
            assert!(c.fields.rows.handle(0).is_none());
            assert_eq!(*c.fields.query.borrow(), query);
            until(|| {
                if let Some(s) = app.snapshot() {
                    c.present(&view, &s);
                }
                ready(1)
                    && c.table.live.get().is_some_and(|scope| scope != prior_scope)
                    && c.fields.display.borrow().error.is_none()
                    && c.fields.content.borrow().error.is_none()
            });
            c.publish_track_content(&view, &snapshot(&app));
            assert_ne!(
                view.get_track_content_state(),
                super::super::super::TrackContentState::Failed
            );
            until(|| {
                crate::ui::notification_root::project(&view);
                let notifications = view.get_notification_rows();
                let ids = (0..notifications.row_count())
                    .filter_map(|i| notifications.row_data(i).map(|r| r.id))
                    .collect::<Vec<_>>();
                drop(notifications);
                for id in ids {
                    view.invoke_notification_dismiss(id);
                }
                view.get_error_message().is_empty()
            });
            let recovered = c.table.live.get();
            search("beta", context());
            assert_eq!(
                c.table.live.get(),
                recovered,
                "Recovered displays regain the healthy fast path"
            );
        }
        if contend {
            app.with_collection_snapshot_held(|| invoke_search("Alpha", context()));
            assert!(c.fields.pending_search.borrow().is_some());
        }
        close(view, app, c);
        return;
    }
    let before = c.fields.query.borrow().clone();
    crate::ui::notification_root::register(&view, &app);
    search("Alpha", "retired-search-visit".into());
    assert_eq!(
        *c.fields.query.borrow(),
        before,
        "Stale controls still fail before any query update"
    );
    let error = view.get_notification_rows().row_data(0).unwrap();
    assert!(error.text.contains("search"));
    view.invoke_notification_dismiss(error.id);
    assert!(view.get_error_message().is_empty());
    search("Beta ", context());
    assert!(c.fields.rows.handle(0).is_none());
    until(|| {
        pump(&view, &app, &c);
        c.fields.rows.row_count() == 0 && c.table.selection_ready()
    });
    assert_eq!(
        c.fields.query.borrow().search(),
        "beta ",
        "Whitespace remains significant"
    );
    close(view, app, c);
}

#[test]
fn information_review_value_link_opens_real_group_without_catalog_page_handle() {
    use kouphonic::library_fields::{FieldId,NativeFamily,NativeSelector};
    let sandbox=Sandbox::new("information-value-navigation");
    let mut settings=kouphonic::settings::Settings::default();
    settings.metadata.registry.fields.iter_mut().find(|f|f.id==FieldId::ARTIST).unwrap().selectors[NativeFamily::RiffInfo.index()]=vec![NativeSelector::Text{key:"INAM".into()}];
    settings.metadata=kouphonic::settings::MetadataSettings::from_registry(settings.metadata.registry.clone()).unwrap();
    kouphonic::settings::save_settings(&sandbox.paths,&settings).unwrap();
    let music=crate::import::tests::music(&sandbox);
    crate::import::tests::tagged_wav(&music.join("one.wav"),"Alpha 日本語");crate::import::tests::tagged_wav(&music.join("two.wav"),"Beta");
    let app=Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(||app.snapshot().is_some_and(|s|s.state==ApplicationState::Ready && s.fields.ready()));
    app.try_command(Command::Import(music)).unwrap();until(||app.snapshot().is_some_and(|s|s.import.finished() && s.count==2));
    let view=crate::ui::tests::isolated_component();view.window().set_size(slint::PhysicalSize::new(1280,800));view.set_ready(true);
    let c=Coordinator::attach(&view,app.clone(),Rc::new(ContinuousModel::new()));view.show().unwrap();
    until(||{pump(&view,&app,&c);c.fields.rows.row_count()==2 && c.fields.rows.handle(0).is_some() && c.table.selection_ready() && c.table.summary_current.get()});
    view.set_shown_scene(view.get_target_scene());view.window().take_snapshot().unwrap();pump(&view,&app,&c);
    assert_eq!(view.get_group_values().row_count(),0);
    let track=c.fields.rows.handle(0).unwrap().track;
    let intent=crate::ui::ValueIntent{row:0,field:"2".into(),ordinal:0,scope:view.get_table_scope(),display:view.get_table_display()};
    let catalog_serial = || c.serials.get()[Client::Catalog as usize];
    let before = catalog_serial();
    app.with_collection_snapshot_held(|| view.invoke_metadata_value(intent.clone()));
    assert_eq!(catalog_serial(), before);
    c.present(&view, &snapshot(&app));
    assert_eq!(catalog_serial(), before + 1, "The original click must submit after snapshot contention clears");
    until(||{pump(&view,&app,&c);view.get_group_tracks() && c.fields.rows.row_count()==1 && c.fields.rows.handle(0).is_some_and(|h|h.track==track)});
    assert_eq!(view.get_group_field_token(),"2");assert!(c.fields.query.borrow().group().is_some());
    let before = catalog_serial();
    app.with_collection_snapshot_held(|| view.invoke_metadata_value(intent));
    c.present(&view, &snapshot(&app));
    assert_eq!(catalog_serial(), before, "A retired source projection cannot submit another lookup");
    view.hide().unwrap();
    close(view,app,c);
}
#[test]
fn improvement_root_width_save_preserves_offscreen_checks_and_renews_authority() {
    let sandbox = Sandbox::new("width-save-check-retention");
    let music = crate::import::tests::music(&sandbox);
    for index in 0..260 {
        media_root_art_wav(&music.join(format!("{index:03}.wav")), index);
    }
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    app.try_command(Command::Import(music)).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.import.finished() && s.count == 260)
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_section(0);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    let editor = crate::ui::field_settings_binding::register(&view, &app);
    {
        let owner = Rc::downgrade(&c);
        crate::ui::field_settings_binding::bind_width_document(&editor, move |key| {
            owner.upgrade()?.header_document(key)
        });
    }
    let project = || {
        let s = snapshot(&app);
        crate::ui::field_settings_binding::present(&view, &s, &editor);
        c.present(&view, &s);
    };
    until(|| {
        project();
        c.fields.rows.row_count() == 260
            && c.fields.rows.handle(0).is_some()
            && c.table.selection_ready()
            && c.table.summary_current.get()
    });
    let first = c.fields.rows.handle(0).unwrap();
    view.invoke_scroll_songs(131. * view.get_song_row_height());
    until(|| {
        project();
        c.fields.rows.handle(131).is_some()
    });
    let last = c.fields.rows.handle(131).unwrap();
    for (track, count) in [(first.track, 1), (last.track, 2)] {
        let document = snapshot(&app).fields.action_proof().unwrap();
        let request = c
            .table
            .actions
            .borrow_mut()
            .click(track, true, false)
            .unwrap();
        c.table.queue(request, Some(document));
        c.summary_dirty.set(true);
        until(|| {
            project();
            c.checked.get() == count && c.table.summary_current.get() && c.table.selection_ready()
        });
    }
    view.invoke_scroll_songs(0.);
    until(|| {
        project();
        c.fields.rows.handle(0).is_some()
            && c.table
                .visible
                .borrow()
                .iter()
                .all(|r| r.track != last.track)
            && c.table
                .visible
                .borrow()
                .iter()
                .any(|r| r.index == 0 && r.track == first.track && r.checked == Some(true))
    });
    let before = snapshot(&app);
    until(|| {
        project();
        media_root_pixels(&c) == c.table.visible.borrow().len()
            && c.fields.display.borrow().width_quiescent()
            && !view.get_table_header_authority().is_empty()
    });
    let retained = c
        .table
        .visible
        .borrow()
        .iter()
        .map(|row| {
            (
                row.index,
                row.track,
                c.table.cells.row_data(row.index).unwrap().artwork,
            )
        })
        .collect::<Vec<_>>();
    assert!(!retained.is_empty());
    let old_scope = c.table.live.get().unwrap();
    let press = crate::ui::SongPress {
        valid: true,
        identity: format!("t:{}", first.track.get()).into(),
        scope: view.get_table_scope(),
        display: view.get_table_display(),
        index: 0,
        action: 2,
        checked: true,
        ..Default::default()
    };
    let held = view.invoke_table_press_begin(press.clone());
    assert!(!held.is_empty());
    let request = view.invoke_field_column_resized(
        "2".into(),
        125.,
        view.get_table_scope(),
        view.get_table_header_authority(),
    );
    assert!(!request.is_empty(), "width commit was not admitted");
    until(|| {
        project();
        assert_eq!(
            c.table.visible.borrow().len(),
            retained.len(),
            "width-only bridge erased visible rows"
        );
        for (index, track, image) in &retained {
            assert!(
                c.table
                    .visible
                    .borrow()
                    .iter()
                    .any(|row| row.index == *index && row.track == *track)
            );
            assert_eq!(
                &c.table.cells.row_data(*index).unwrap().artwork,
                image,
                "retained artwork changed during width Save"
            );
        }
        let s = snapshot(&app);
        s.fields.ready()
            && s.fields.stamp != before.fields.stamp
            && !view.get_field_busy()
            && c.table.selection_ready()
            && c.table.summary_current.get()
            && c.fields.rows.handle(0).is_some()
    });
    assert_eq!(c.checked.get(), 2);
    assert_eq!(
        request.as_str(),
        snapshot(&app).metadata.save_request.to_string()
    );
    drop(retained);
    assert_eq!(c.table_total.get(), Some(260));
    assert_eq!(
        old_scope.token.table_scope(),
        c.table.live.get().unwrap().token.table_scope()
    );
    assert_ne!(old_scope.token, c.table.live.get().unwrap().token);
    assert!(!view.invoke_table_press_consume(held, press).valid);
    assert_eq!(
        before.database_generation,
        snapshot(&app).database_generation
    );
    let mut stale = None;
    until(|| {
        project();
        match app.begin_row(false) {
            Ok(ticket) => {
                stale = Some(ticket);
                true
            }
            Err(kouphonic::application::CommandAdmission::Busy) => false,
            Err(error) => panic!("row ticket admission failed: {error:?}"),
        }
    });
    let stale = stale.unwrap();
    until(|| {
        project();
        match app.try_field_row(stale, first.track, first.stamp) {
            Ok(_) => true,
            Err(kouphonic::application::CommandAdmission::Busy) => false,
            Err(error) => panic!("stale row submission failed: {error:?}"),
        }
    });
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.row_ack.is_some_and(|a| a.ticket == stale))
    });
    assert!(matches!(
        snapshot(&app).row_ack.unwrap().outcome,
        kouphonic::application::RowOutcome::Rejected
    ));
    // After width adoption, mix one retained old-stamped page with a freshly
    // hydrated third page. Only the exact retained Rc owner may be aliased.
    view.invoke_scroll_songs(259. * view.get_song_row_height());
    until(|| {
        project();
        assert!(view.get_error_message().is_empty());
        c.fields.rows.handle(259).is_some()
    });
    view.invoke_scroll_songs(0.);
    until(|| {
        project();
        assert!(view.get_error_message().is_empty());
        c.fields.rows.handle(0).is_some() && c.table.summary_current.get()
    });
    // A changed projection alone has no original WidthCommit/Save request and
    // must take ordinary retirement, never fabricate the retained-width proof.
    let mut pending = snapshot(&app);
    let old = pending.metadata.saved.registry().unwrap();
    let mut draft = old.clone();
    draft.fields[1].width = 126;
    pending.metadata.saved = Arc::new(
        kouphonic::settings::MetadataSettings::from_registry(draft.saved_after(&old).unwrap())
            .unwrap(),
    );
    pending.fields = kouphonic::application::FieldPresentation {
        phase: kouphonic::application::FieldApplyPhase::Applying,
        ..Default::default()
    };
    c.observe_fields(&view, &pending);
    assert!(c.fields.renewal.borrow().is_none());
    assert!(c.table.live.get().is_none());
    assert!(!c.table.selection_ready());
    // Leave the original retirement request with its normal service owner.
    pending.fields.phase = kouphonic::application::FieldApplyPhase::Unavailable;
    c.observe_fields(&view, &pending);
    assert!(c.fields.renewal.borrow().is_none());
    assert!(c.table.live.get().is_none());
    until(|| {
        project();
        c.table.selection_ready()
            && c.table.summary_current.get()
            && c.fields.rows.handle(0).is_some()
    });
    assert_eq!(c.checked.get(), 0);
    // Query changes retain their existing intentional empty-set replacement.
    view.invoke_field_search("Generated 001".into(), view.get_field_search_context());
    until(|| {
        project();
        c.fields.rows.row_count() == 1
            && c.fields.rows.handle(0).is_some()
            && c.table.summary_current.get()
    });
    assert_eq!(c.checked.get(), 0);
    assert_ne!(
        old_scope.token.table_scope(),
        c.table.live.get().unwrap().token.table_scope()
    );
    close(view, app, c);
}
#[test]
fn final_integration_root_field_save_columns_groups_search_and_exact_row_selection() {
    use kouphonic::application::CommandAdmission;

    fn wait_for_admission<T>(mut submit: impl FnMut() -> Result<T, CommandAdmission>) -> T {
        let mut admitted = None;
        until(|| match submit() {
            Ok(value) => {
                admitted = Some(value);
                true
            }
            Err(CommandAdmission::Busy | CommandAdmission::Full) => false,
            Err(error) => panic!("Unexpected admission refusal: {error:?}"),
        });
        admitted.unwrap()
    }

    fn admit_field_edit(view: &MainWindow, mut change: impl FnMut()) {
        until(|| {
            change();
            if view.get_field_busy() {
                return true;
            }
            crate::ui::notification_root::project(view);
            let rows = view.get_notification_rows();
            let text = (0..rows.row_count())
                .filter_map(|index| rows.row_data(index))
                .find(|notice| notice.settings && notice.error)
                .map(|notice| notice.text)
                .expect("A refused field edit must publish its reason");
            assert!(
                text.starts_with("Library settings are synchronizing.")
                    || text.starts_with("Library settings were not admitted: Busy.")
                    || text.starts_with("Library settings were not admitted: Full."),
                "Unexpected field edit refusal: {text}"
            );
            false
        });
    }

    let sandbox = Sandbox::new("final-fields-root");
    let music = crate::import::tests::music(&sandbox);
    crate::import::tests::tagged_wav(&music.join("one.wav"), "Alpha 日本語");
    crate::import::tests::tagged_wav(&music.join("two.wav"), "Beta");
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    app.try_command(Command::Import(music.clone())).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.import.finished() && s.count == 2)
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_section(0);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    let editor = crate::ui::field_settings_binding::register(&view, &app);
    {
        let owner = Rc::downgrade(&c);
        crate::ui::field_settings_binding::bind_width_document(&editor, move |key| {
            owner.upgrade()?.header_document(key)
        });
    }
    until(|| {
        pump(&view, &app, &c);
        crate::ui::field_settings_binding::present(&view, &snapshot(&app), &editor);
        c.fields.rows.row_count() == 2
            && c.fields.rows.handle(0).is_some()
            && c.table.summary_current.get()
    });
    assert!(view.get_field_table_mode());
    assert_eq!(view.get_field_columns().row_count(), 4);
    let registry = snapshot(&app).fields.registry.unwrap();
    assert_eq!(view.get_field_columns().row_data(0).unwrap().token, "1");
    let row = c.fields.rows.handle(0).unwrap();
    let ticket = wait_for_admission(|| app.begin_row(false));
    wait_for_admission(|| app.try_field_row(ticket, row.track, row.stamp));
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.selected == Some(row.track))
    });
    // List visibility must traverse the real durable writer and exact SQL mirror.
    let revision = view.get_field_revision();
    admit_field_edit(&view, || {
        view.invoke_field_visibility("2".into(), true, false, revision.clone());
    });
    until(|| {
        let s = snapshot(&app);
        crate::ui::field_settings_binding::present(&view, &s, &editor);
        c.present(&view, &s);
        !view.get_field_busy()
            && s.fields.ready()
            && view.get_field_columns().row_count() == 3
            && c.fields.rows.handle(0).is_some()
    });
    assert!(
        !snapshot(&app)
            .metadata
            .saved
            .registry
            .field(FieldId::ARTIST)
            .unwrap()
            .songs
    );
    // The old row proof cannot act after the registry publication changes.
    let stale = wait_for_admission(|| app.begin_row(false));
    wait_for_admission(|| app.try_field_row(stale, row.track, row.stamp));
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.row_ack.is_some_and(|a| a.ticket == stale))
    });
    assert!(matches!(
        snapshot(&app).row_ack.unwrap().outcome,
        kouphonic::application::RowOutcome::Rejected
    ));
    view.invoke_field_search("Beta".into(), view.get_field_search_context());
    until(|| {
        pump(&view, &app, &c);
        c.fields.rows.row_count() == 1 && c.fields.rows.handle(0).is_some()
    });
    assert!(
        view.get_field_data()
            .row_data(0)
            .unwrap()
            .values
            .row_data(0)
            .unwrap()
            .contains("Beta")
    );
    view.invoke_group_field("2".into(), view.get_group_scope(), view.get_group_display());
    assert_eq!(view.get_section(), 5);
    until(|| {
        pump(&view, &app, &c);
        !view.get_group_loading()
            && c.groups.borrow().proof().is_some()
            && view.get_group_values().row_data(0).is_some_and(|row| !row.token.is_empty())
    });
    let group = view.get_group_values().row_data(0).unwrap();
    assert!(group.missing);
    assert_eq!(group.count, "2");
    let gs = view.get_group_scope();
    let gd = view.get_group_display();
    view.invoke_group_opened(group.token.clone(), gs.clone(), gd.clone());
    until(|| {
        pump(&view, &app, &c);
        c.fields.rows.row_count() == 2 && c.fields.rows.handle(0).is_some()
    });
    assert_eq!(view.get_section(), 0);
    assert!(view.get_group_tracks());
    // Both group destination actions use the original checked-set/capture pipeline.
    for action in [1, 2] {
        view.invoke_group_back();
        until(|| {
            pump(&view, &app, &c);
            view.get_section() == 5 && !view.get_group_loading()
                && c.groups.borrow().proof().is_some()
        });
        let group = view.get_group_values().row_data(0).unwrap();
        view.invoke_group_action(
            group.token,
            action,
            view.get_group_scope(),
            view.get_group_display(),
        );
        until(|| {
            pump(&view, &app, &c);
            view.get_destination_picker_open() && view.get_picker_source_ready()
        });
        assert_eq!(view.get_section(), 5);
        assert!(c.groups.borrow().prepared_capture().is_some());
        view.invoke_picker_dismissed(view.get_picker_session());
        until(|| {
            pump(&view, &app, &c);
            c.interaction_close_ready() && !view.get_collection_modal()
        });
        if action == 1 {
            until(|| {
                pump(&view, &app, &c);
                c.groups.borrow().proof().is_some()
            });
            let group = view.get_group_values().row_data(0).unwrap();
            view.invoke_group_opened(group.token, view.get_group_scope(), view.get_group_display());
            until(|| {
                pump(&view, &app, &c);
                view.get_section() == 0 && c.fields.rows.handle(0).is_some()
            });
        }
    }
    assert_eq!(
        snapshot(&app).metadata.saved.registry.fields.len(),
        registry.fields.len()
    );
    // Retiring the currently browsed canonical field retires its group query too.
    let revision = view.get_field_revision();
    admit_field_edit(&view, || view.invoke_field_delete("2".into(), revision.clone()));
    until(|| {
        let s = snapshot(&app);
        crate::ui::field_settings_binding::present(&view, &s, &editor);
        c.present(&view, &s);
        !view.get_field_busy() && s.fields.ready() && !view.get_group_tracks()
    });
    assert!(c.fields.query.borrow().group().is_none());
    assert!(
        snapshot(&app)
            .fields
            .registry
            .unwrap()
            .field(FieldId::ARTIST)
            .is_none()
    );

    close(view, app, c);
}
#[test]
fn field_cancel_routes_restore_actual_action_focus_reveal_and_preserve_field_fallback() {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    fn find(item: ItemRc, label: &str) -> Option<ItemRc> {
        if item
            .accessible_string_property(AccessibleStringProperty::Label)
            .as_deref()
            == Some(label)
        {
            return Some(item);
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            if let Some(found) = find(item.clone(), label) {
                return Some(found);
            }
            child = item.next_sibling();
        }
        None
    }
    fn contains(item: &ItemRc, focus: &ItemRc) -> bool {
        if item == focus {
            return true;
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            if contains(&item, focus) {
                return true;
            }
            child = item.next_sibling();
        }
        false
    }
    fn modal_action_focused(view: &MainWindow, label: &str) {
        fn matching(item: ItemRc, focus: &ItemRc, label: &str) -> bool {
            if item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some(label)
                && contains(&item, focus)
            {
                return true;
            }
            let mut child = item.first_child();
            while let Some(item) = child {
                if matching(item.clone(), focus, label) {
                    return true;
                }
                child = item.next_sibling();
            }
            false
        }
        let inner = WindowInner::from_pub(view.window());
        let focus = inner.focus_item.borrow().upgrade().expect("modal focus");
        assert!(
            matching(ItemRc::new_root(inner.component()), &focus, label),
            "the modal {label} button must own keyboard focus before dismissal"
        );
    }
    fn settle(view: &MainWindow) {
        for _ in 0..3 {
            let _ = view.window().take_snapshot().unwrap();
            slint::platform::update_timers_and_animations();
        }
    }
    fn key(view: &MainWindow, text: slint::SharedString) {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
        settle(view);
    }
    fn cancel_editor(view: &MainWindow) {
        // The editor intentionally consumes Escape; Shift+Tab from its initial
        // name input reaches the Close button, then Return activates it.
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Shift.into(),
            });
        key(view, slint::platform::Key::Tab.into());
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Shift.into(),
            });
        modal_action_focused(view, "Close");
        key(view, slint::platform::Key::Return.into());
    }
    #[track_caller]
    fn focused_visible(view: &MainWindow, label: &str) {
        let inner = WindowInner::from_pub(view.window());
        let item = find(ItemRc::new_root(inner.component()), label)
            .unwrap_or_else(|| panic!("missing {label}"));
        let focus = inner
            .focus_item
            .borrow()
            .upgrade()
            .expect("actual focused item");
        assert!(
            contains(&item, &focus),
            "actual focus did not return to {label}"
        );
        let origin = item.map_to_window(Default::default());
        let size = item.geometry().size;
        let body = view.get_settings_body_rect();
        assert!(size.width > 0. && size.height > 0.);
        assert!(
            origin.x >= body.x - 0.5
                && origin.y >= body.y - 0.5
                && origin.x + size.width <= body.x + body.width + 0.5
                && origin.y + size.height <= body.y + body.height + 0.5,
            "{label} must be fully revealed: origin={origin:?}, size={size:?}, body={body:?}"
        );
    }
    let sandbox = Sandbox::new("cancel-action-focus");
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| app.snapshot().is_some_and(|s| s.fields.ready()));
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(700, 620));
    view.set_ready(true);
    view.set_section(2);
    view.set_settings_category(0);
    let editor = crate::ui::field_settings_binding::register(&view, &app);

    crate::ui::field_settings_binding::present(&view, &snapshot(&app), &editor);
    view.show().unwrap();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let baseline = snapshot(&app).metadata.saved.registry.clone();
        let request = snapshot(&app).metadata.save_request;
        for font in [14., 40.] {
            view.set_song_font_size(font);
            settle(&view);
            view.invoke_focus_field_add();
            settle(&view);
            println!("Cancel route font={font}: initial Add focus");
            focused_visible(&view, "Add field");
            key(&view, slint::platform::Key::Return.into());
            assert!(
                view.get_field_popup(),
                "Return must open the real Add editor"
            );
            view.invoke_field_name_edited("Unsubmitted draft 音楽".into());
            // Move the underlying Settings viewport while the real modal owns focus.
            view.invoke_scroll_section(0.);
            cancel_editor(&view);
            assert!(!view.get_field_popup());
            println!("Cancel route font={font}: restored Add focus");
            focused_visible(&view, "Add field");
            // A subsequent real Tab distinguishes the restored Add action from Artist.
            key(&view, slint::platform::Key::Tab.into());
            focused_visible(&view, "Reset all fields");
            key(&view, slint::platform::Key::Return.into());
            modal_action_focused(&view, "Cancel");
            view.invoke_scroll_section(0.);
            key(&view, slint::platform::Key::Escape.into());
            focused_visible(&view, "Reset all fields");
            // Reopen using restored focus and activate the focused Cancel.
            // Return is the confirmation shortcut in this dialog.
            key(&view, slint::platform::Key::Return.into());
            modal_action_focused(&view, "Cancel");
            view.invoke_scroll_section(0.);
            key(&view, slint::platform::Key::Space.into());
            focused_visible(&view, "Reset all fields");
            let current = snapshot(&app);
            assert_eq!(current.metadata.saved.registry, baseline);
            assert_eq!(
                current.metadata.save_request, request,
                "Cancel must not submit a save"
            );
            assert!(!current.metadata.save_pending && !view.get_field_busy());
        }
        // Existing field identity and genuinely stale-field fallback remain distinct.
        view.set_song_font_size(14.);
        settle(&view);
        for (token, name, position) in [("3", "Album", 3), ("999999", "Artist", 2)] {
            if token == "3" {
                view.invoke_field_open(token.into(), view.get_field_revision());
                settle(&view);
                cancel_editor(&view);
            } else {
                view.invoke_field_return_focus(token.into());
                settle(&view);
            }
            focused_visible(
                &view,
                &format!(
                    "Reorder {name}, position {position}. Control Up or Down moves the field."
                ),
            );
        }
        assert_eq!(snapshot(&app).metadata.saved.registry, baseline);
        assert_eq!(snapshot(&app).metadata.save_request, request);
    }));
    view.set_closing(true);
    view.hide().unwrap();
    drop(editor);
    drop(view);
    app.request_close();
    until(|| app.is_finished());
    Rc::try_unwrap(app).ok().unwrap().join().unwrap();
    if let Err(error) = outcome {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn final_integration_root_popup_cancel_retains_registry_and_five_family_validation() {
    let sandbox = Sandbox::new("final-fields-popup");
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| app.snapshot().is_some_and(|s| s.fields.ready()));
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(700, 620));
    view.set_ready(true);
    view.set_section(2);
    let editor = crate::ui::field_settings_binding::register(&view, &app);
    let initial = snapshot(&app).metadata.saved;

    crate::ui::field_settings_binding::present(&view, &snapshot(&app), &editor);
    view.invoke_field_add();
    assert!(view.get_field_popup());
    view.invoke_field_name_edited("Unicode 演奏者".into());
    view.invoke_field_candidates_edited(3, "----:org.example:role".into());
    assert!(!view.get_field_error().is_empty());
    view.invoke_field_cancel();
    assert!(!view.get_field_popup());
    assert_eq!(snapshot(&app).metadata.saved.registry, initial.registry);
    view.invoke_field_add();
    view.invoke_field_name_edited("Custom empty".into());
    view.invoke_field_commit();
    assert!(view.get_field_busy());
    until(|| {
        crate::ui::field_settings_binding::present(&view, &snapshot(&app), &editor);
        !view.get_field_busy() && !view.get_field_popup() && view.get_field_message() == "Saved"
    });
    let saved = snapshot(&app).metadata.saved;
    assert_eq!(saved.registry.fields.len(), initial.registry.fields.len() + 1);
    let id = FieldId::new(initial.registry.next_custom_id).unwrap();
    assert_eq!(saved.registry.field(id).unwrap().name, "Custom empty");
    drop(view);
    drop(editor);
    app.request_close();
    until(|| app.is_finished());
    Rc::try_unwrap(app).ok().unwrap().join().unwrap();
}

#[test]
fn final_integration_root_sparse_stored_playlist_unaligned_abrupt_reverse_viewports() {
    let sandbox = Sandbox::new("final-sparse-playlist");
    let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 600).unwrap();
    let mut playlist = db
        .create_playlist(CollectionName::new("Sparse stored").unwrap())
        .unwrap();
    for id in 1..=600 {
        playlist = db
            .append_member(playlist, TrackId::new(id).unwrap())
            .unwrap();
    }
    for id in (2..=600).step_by(2) {
        playlist = db
            .remove_member(playlist, TrackId::new(id).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| app.snapshot().is_some_and(|s| s.fields.ready()));
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 8000));
    view.set_ready(true);
    view.set_song_font_size(10.0);
    view.set_section(1);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    until(|| {
        pump(&view, &app, &c);
        view.get_playlist_rows().row_count() == 1
    });
    let row = view.get_playlist_rows().row_data(0).unwrap();
    view.invoke_playlist_opened(row.token, view.get_playlist_revision());
    assert_eq!(view.get_section(), 4);
    until(|| {
        pump(&view, &app, &c);
        c.fields.rows.row_count() == 300 && c.fields.rows.handle(0).is_some()
    });
    assert_eq!(view.get_detail_sort_column(), -1);
    for requested in [119u64, 250, 1] {
        view.invoke_scroll_detail_to(-(requested as f32) * view.get_detail_row_height());
        until(|| {
            pump(&view, &app, &c);
            let first = view.get_detail_first_row().max(0) as u64;
            let visible = view.get_detail_visible_count().max(0).min(240) as u64;
            (first..(first + visible).min(300)).all(|n| c.fields.rows.handle(n).is_some())
        });
        let first = view.get_detail_first_row().max(0) as u64;
        let visible = view.get_detail_visible_count().max(0).min(240) as u64;
        assert!(visible > 0);
        for n in first..(first + visible).min(300) {
            assert_eq!(
                c.fields.rows.handle(n).unwrap().track.get(),
                (2 * n + 1) as i64
            );
        }
        assert!(c.fields.pages.borrow().iter().flatten().count() <= 2);
    }
    close(view, app, c);
}

#[test]
fn final_integration_root_unchanged_save_requires_durable_ack_and_settles_mirror() {
    let sandbox = Sandbox::new("repair-unchanged-save");
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| app.snapshot().is_some_and(|s| s.fields.ready()));
    let view = crate::ui::tests::isolated_component();
    view.set_ready(true);
    let editor = crate::ui::field_settings_binding::register(&view, &app);

    crate::ui::field_settings_binding::present(&view, &snapshot(&app), &editor);
    let before_request = snapshot(&app).metadata.save_request;
    let before = snapshot(&app).metadata.saved;
    view.invoke_field_open("2".into(), view.get_field_revision());
    let name = view.get_field_name();
    view.invoke_field_name_edited(name.clone());
    view.invoke_field_commit();
    assert!(view.get_field_busy());
    // A matching unresolved outcome must keep its popup and draft, even equal.
    let mut acknowledged = None;
    until(|| {
        let s = snapshot(&app);
        if s.metadata.save_request > before_request && !s.metadata.save_pending {
            acknowledged = Some(s);
            true
        } else {
            false
        }
    });
    let mut unresolved = acknowledged.unwrap();
    assert!(unresolved.metadata.save_durable);
    unresolved.metadata.save_pending = true;
    crate::ui::field_settings_binding::present(&view, &unresolved, &editor);
    assert!(view.get_field_busy() && view.get_field_popup());
    assert_eq!(view.get_field_name(), name);
    until(|| {
        crate::ui::field_settings_binding::present(&view, &snapshot(&app), &editor);
        !view.get_field_busy() && !view.get_field_popup() && view.get_field_message() == "Saved"
    });
    let saved = snapshot(&app).metadata.saved;
    assert!(!std::sync::Arc::ptr_eq(&before, &saved));
    assert_eq!(before.registry, saved.registry);
    let durable_bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    // Definite writer refusal: an incompatible file inserted after startup is
    // preserved. This is generated app-owned test data, never user settings.
    let incompatible = br#"{"schema_version":2,"preserve":"repair fixture"}"#;
    std::fs::write(sandbox.paths.settings_path(), incompatible).unwrap();
    view.invoke_field_open("2".into(), view.get_field_revision());
    view.invoke_field_name_edited(name.clone());
    view.invoke_field_commit();
    until(|| {
        let state = snapshot(&app);
        crate::ui::field_settings_binding::present(&view, &state, &editor);
        state.metadata.save_request > unresolved.metadata.save_request
            && !state.metadata.save_pending && !state.metadata.save_durable
    });
    assert!(view.get_field_popup());
    assert_eq!(view.get_field_name(), name);
    assert!(
        view.get_field_message().contains("not saved"),
        "{}",
        view.get_field_message()
    );
    assert!(std::sync::Arc::ptr_eq(
        &saved,
        &snapshot(&app).metadata.saved
    ));
    assert_eq!(
        std::fs::read(sandbox.paths.settings_path()).unwrap(),
        incompatible
    );
    // Restore only the exact bytes produced by this test before final close.
    std::fs::write(sandbox.paths.settings_path(), durable_bytes).unwrap();
    drop(view);
    drop(editor);
    drop(unresolved);
    app.request_close();
    until(|| app.is_finished());
    Rc::try_unwrap(app).ok().unwrap().join().unwrap();
}

#[test]
fn native_repair_root_family_reorder_cancel_save_preserves_selection_and_mapping() {
    let sandbox = Sandbox::new("native-repair-fields-root");
    let music = crate::import::tests::music(&sandbox);
    let source = music.join("selection.wav");
    crate::import::tests::tagged_wav(&source, "Generated native repair selection");
    let source_bytes = std::fs::read(&source).unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| app.snapshot().is_some_and(|s| s.fields.ready()));
    app.try_command(Command::Import(music)).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.import.finished() && s.count == 1 && s.page.is_some())
    });
    let initial = snapshot(&app);
    let track = initial.page.as_ref().unwrap().rows()[0].id();
    app.try_command(Command::Select {
        track,
        query_generation: initial.query_generation,
    })
    .unwrap();
    until(|| app.snapshot().is_some_and(|s| s.selected == Some(track)));
    let before = snapshot(&app).metadata.saved;
    let settings_bytes = std::fs::read(sandbox.paths.settings_path()).ok();
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 1000));
    view.set_ready(true);
    view.set_section(2);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    let editor = crate::ui::field_settings_binding::register(&view, &app);
    {
        let owner = Rc::downgrade(&c);
        crate::ui::field_settings_binding::bind_width_document(&editor, move |key| {
            owner.upgrade()?.header_document(key)
        });
    }
    crate::ui::field_settings_binding::present(&view, &snapshot(&app), &editor);
    let candidates = "TXXX:\"ABSENT\"\nTXXX:\"MOOD\"";
    for save in [false, true] {
        view.invoke_field_add();
        view.invoke_field_name_edited("Mood Validation".into());
        view.invoke_field_icon_edited(1);
        view.invoke_field_candidates_edited(1, candidates.into());
        view.invoke_field_family_moved(1, -1);
        let rows = view.get_field_families();
        assert_eq!(rows.row_count(), 5);
        assert_eq!(rows.row_data(0).unwrap().family, 1);
        assert_eq!(rows.row_data(0).unwrap().text, candidates);
        assert_eq!(rows.row_data(1).unwrap().family, 0);
        assert!(rows.row_data(1).unwrap().text.is_empty());
        for n in 2..5 {
            assert!(rows.row_data(n).unwrap().text.is_empty());
        }
        // Reverse and repeat the move through the same original popup/model.
        view.invoke_field_family_moved(0, 1);
        assert_eq!(rows.row_data(0).unwrap().family, 0);
        assert!(rows.row_data(0).unwrap().text.is_empty());
        assert_eq!(rows.row_data(1).unwrap().text, candidates);
        view.invoke_field_family_moved(1, -1);
        assert_eq!(snapshot(&app).selected, Some(track));
        assert!(view.get_field_error().is_empty());
        assert!(Arc::ptr_eq(&before, &snapshot(&app).metadata.saved));
        if !save {
            view.invoke_field_cancel();
            assert!(!view.get_field_popup());
            assert!(Arc::ptr_eq(&before, &snapshot(&app).metadata.saved));
            assert_eq!(
                std::fs::read(sandbox.paths.settings_path()).ok(),
                settings_bytes
            );
        } else {
            view.show().unwrap();
            slint::platform::update_timers_and_animations();
            let image = view.window().take_snapshot().unwrap();
            if let Some(root) = std::env::var_os("KOUPHONIC_ROOT_RENDER_ROOT") {
                use std::io::Write;
                let root = std::path::PathBuf::from(root);
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(root.join("reordered-popup.rgba"))
                    .unwrap();
                file.write_all(image.as_bytes()).unwrap();
                std::fs::write(
                    root.join("reordered-popup.size"),
                    format!("{} {}", image.width(), image.height()),
                )
                .unwrap();
            }
            view.invoke_field_commit();
            assert!(view.get_field_busy());
            until(|| {
                let s = snapshot(&app);
                crate::ui::field_settings_binding::present(&view, &s, &editor);
                c.present(&view, &s);
                !view.get_field_busy()
                    && !view.get_field_popup()
                    && s.fields.ready()
                    && view.get_field_message() == "Saved"
            });
        }
    }
    let saved = snapshot(&app);
    assert_eq!(saved.selected, Some(track));
    assert_eq!(saved.count, 1);
    let initial_fields = &before.registry.fields;
    let custom_id = FieldId::new(before.registry.next_custom_id).unwrap();
    assert_eq!(
        &saved.metadata.saved.registry.fields[..initial_fields.len()],
        initial_fields.as_slice()
    );
    let registry = &saved.metadata.saved.registry;
    assert_eq!(
        registry.family_order[0],
        kouphonic::library_fields::NativeFamily::Id3v2
    );
    let custom = registry.field(custom_id).unwrap();
    assert_eq!(custom.name, "Mood Validation");
    assert_eq!(
        custom.icon,
        kouphonic::library_fields::FieldIcon::ArtistSong
    );
    assert!(custom.selectors[0].is_empty());
    assert_eq!(
        custom.selectors[1],
        [
            kouphonic::library_fields::NativeSelector::parse_line(
                "TXXX:\"ABSENT\"",
                kouphonic::library_fields::NativeFamily::Id3v2,
                custom.value_kind()
            )
            .unwrap(),
            kouphonic::library_fields::NativeSelector::parse_line(
                "TXXX:\"MOOD\"",
                kouphonic::library_fields::NativeFamily::Id3v2,
                custom.value_kind()
            )
            .unwrap(),
        ]
    );
    for family in 2..5 {
        assert!(custom.selectors[family].is_empty());
    }
    assert_eq!(saved.fields.registry.as_deref().unwrap(), registry);
    assert_eq!(std::fs::read(source).unwrap(), source_bytes);
    drop(saved);
    drop(before);
    drop(initial);
    drop(editor);
    // This case actually showed the software window; release its shown-window
    // registration before the existing full component/model retirement fence.
    view.hide().unwrap();
    close(view, app, c);
    let durable = crate::settings::load_settings(&sandbox.paths).unwrap();
    let custom = durable
        .metadata
        .registry
        .field(custom_id)
        .unwrap();
    assert!(custom.selectors[0].is_empty());
    assert_eq!(custom.selectors[1].len(), 2);
}
// GPL-3.0-only. Appended to the existing registered final_fields_root module.
fn media_root_art_wav(path: &std::path::Path, index: u32) {
    use image::{ExtendedColorType, ImageEncoder};
    crate::import::tests::tagged_wav(path, &format!("Generated {index:03}"));
    let color = [index as u8, (index >> 8) as u8, 71, 255];
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&color.repeat(32 * 32), 32, 32, ExtendedColorType::Rgba8)
        .unwrap();
    let mut picture = b"\0image/png\0\x03\0".to_vec();
    picture.extend(png);
    let mut frame = b"APIC".to_vec();
    frame.extend((picture.len() as u32).to_be_bytes());
    frame.extend([0, 0]);
    frame.extend(picture);
    let n = frame.len() as u32;
    let mut id3 = b"ID3\x03\0\0".to_vec();
    id3.extend([
        (n >> 21) as u8 & 127,
        (n >> 14) as u8 & 127,
        (n >> 7) as u8 & 127,
        n as u8 & 127,
    ]);
    id3.extend(frame);
    let mut bytes = std::fs::read(path).unwrap();
    bytes.extend(b"id3 ");
    bytes.extend((id3.len() as u32).to_le_bytes());
    bytes.extend(&id3);
    if id3.len() % 2 != 0 {
        bytes.push(0)
    }
    let n = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&n.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
}
fn media_root_pixels(c: &Coordinator) -> usize {
    c.table
        .visible
        .borrow()
        .iter()
        .filter(|r| {
            c.table
                .cells
                .row_data(r.index)
                .is_some_and(|cell| cell.artwork.size().width > 0)
        })
        .count()
}
fn media_root_press(view: &MainWindow, c: &Coordinator, index: usize) -> crate::ui::SongPress {
    let row = c
        .table
        .visible
        .borrow()
        .iter()
        .find(|r| r.index == index)
        .copied()
        .unwrap();
    crate::ui::SongPress {
        valid: true,
        identity: format!("t:{}", row.track.get()).into(),
        scope: view.get_table_scope(),
        display: view.get_table_display(),
        index: index as i32,
        action: 0,
        checked: row.checked.unwrap_or(false),
        ..Default::default()
    }
}
#[test]
fn media_artwork_root_default_fields_scroll_clear_checks_shift_and_fresh_input() {
    let sandbox = Sandbox::new("media-artwork-active-root");
    let music = crate::import::tests::music(&sandbox);
    for index in 0..132 {
        media_root_art_wav(&music.join(format!("{index:03}.wav")), index);
    }
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    app.try_command(Command::Import(music)).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.import.finished() && s.import.committed == 132)
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_section(0);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    let project = || pump(&view, &app, &c);
    until(|| {
        project();
        c.fields.rows.handle(0).is_some()
            && c.table.selection_ready()
            && c.table.summary_current.get()
            && !c.table.visible.borrow().is_empty()
    });
    let first = c.fields.rows.handle(0).unwrap();
    c.art.borrow_mut().hold_presentation_for_test(true);
    until(|| {
        project();
        slint::platform::update_timers_and_animations();
        c.pending.borrow().is_empty()
            && c.table.summary_current.get()
            && !c.table.actions.borrow().pending()
            && !c.summary_dirty.get()
            && c.fields.display.borrow().width_quiescent()
    });
    for _ in 0..4 {
        project();
        slint::platform::update_timers_and_animations();
    }
    c.art.borrow_mut().retire_presentation(&view, &c.table);
    c.art
        .borrow_mut()
        .demand(&view, &c.table, view.get_song_row_height().ceil() as u32)
        .unwrap();
    // Image-only publication preserves the original receipt. Real authority
    // changes retain their separate stale checks later in this fixture.
    let press = media_root_press(&view, &c, 0);
    let held = view.invoke_table_press_begin(press.clone());
    assert!(!held.is_empty());
    let initial = media_root_pixels(&c);
    c.art.borrow_mut().hold_presentation_for_test(false);
    until(|| {
        project();
        media_root_pixels(&c) > initial
    });
    assert!(
        media_root_pixels(&c) < c.table.visible.borrow().len(),
        "fresh input is tested during continuing fill"
    );
    assert!(view.invoke_table_press_consume(held, press).valid);
    let fresh = media_root_press(&view, &c, 0);
    let ticket = view.invoke_table_press_begin(fresh.clone());
    assert!(!ticket.is_empty());
    let consumed = view.invoke_table_press_consume(ticket, fresh);
    assert!(consumed.valid);
    view.invoke_table_intent(consumed, 0.0, 0.0);
    until(|| {
        project();
        c.checked.get() == 1 && c.table.selection_ready() && c.table.summary_current.get()
    });
    until(|| {
        project();
        media_root_pixels(&c) == c.table.visible.borrow().len()
    });
    for row in c.table.visible.borrow().iter() {
        let px = c
            .table
            .cells
            .row_data(row.index)
            .unwrap()
            .artwork
            .to_rgba8()
            .unwrap();
        assert_eq!(px.as_bytes()[0], row.index as u8);
    }
    view.invoke_scroll_songs(131. * view.get_song_row_height());
    until(|| {
        project();
        c.fields.rows.handle(131).is_some()
            && c.table.visible.borrow().iter().any(|r| r.index == 131)
            && media_root_pixels(&c) == c.table.visible.borrow().len()
    });
    let last = c.fields.rows.handle(131).unwrap();
    for (track, count) in [(first.track, 1), (last.track, 2)] {
        let document = snapshot(&app).fields.action_proof().unwrap();
        let request = c
            .table
            .actions
            .borrow_mut()
            .click(track, true, false)
            .unwrap();
        c.table.queue(request, Some(document));
        c.summary_dirty.set(true);
        until(|| {
            project();
            c.checked.get() == count && c.table.summary_current.get() && c.table.selection_ready()
        });
    }
    let scope = c.table.live.get();
    let state = c
        .table
        .visible
        .borrow()
        .iter()
        .map(|r| (r.index, r.track, r.checked))
        .collect::<Vec<_>>();
    c.art.borrow_mut().retire_presentation(&view, &c.table);
    assert_eq!(media_root_pixels(&c), 0);
    assert_eq!(c.table.live.get(), scope);
    assert_eq!(c.checked.get(), 2);
    assert!(c.table.selection_ready());
    assert_eq!(
        state,
        c.table
            .visible
            .borrow()
            .iter()
            .map(|r| (r.index, r.track, r.checked))
            .collect::<Vec<_>>()
    );
    let before = view.get_table_display();
    c.art.borrow_mut().retire_presentation(&view, &c.table);
    assert_eq!(
        view.get_table_display(),
        before,
        "empty image clear must be idempotent"
    );
    let second_last = c.fields.rows.handle(130).unwrap();
    let document = snapshot(&app).fields.action_proof().unwrap();
    let request = c
        .table
        .actions
        .borrow_mut()
        .click(second_last.track, true, true)
        .unwrap();
    c.table.queue(request, Some(document));
    c.summary_dirty.set(true);
    until(|| {
        project();
        c.checked.get() == 3 && c.table.selection_ready() && c.table.summary_current.get()
    });
    c.art
        .borrow_mut()
        .demand(&view, &c.table, view.get_song_row_height().ceil() as u32)
        .unwrap();
    until(|| {
        project();
        media_root_pixels(&c) == c.table.visible.borrow().len()
    });
    // Edge-only renewal uses the same logical rows and SQL scope.
    let prior_edge = c.artwork_edge.get();
    view.set_song_font_size(20.0);
    until(|| {
        project();
        c.artwork_edge.get() != prior_edge
            && media_root_pixels(&c) == c.table.visible.borrow().len()
    });
    assert_eq!(c.checked.get(), 3);
    let scope = c.table.live.get();
    let media_facts = (c.fields.rows.row_count(), c.checked.get());
    view.invoke_toggle_artwork();
    until(|| {
        project();
        !view.get_track_viewport_active()
    });
    assert_eq!(c.table.live.get(), scope);
    assert_eq!((c.fields.rows.row_count(), c.checked.get()), media_facts);
    assert!(!view.get_table_selection_ready());
    view.invoke_toggle_artwork();
    until(|| {
        project();
        !c.table.visible.borrow().is_empty()
            && media_root_pixels(&c) == c.table.visible.borrow().len()
            && c.table.selection_ready()
    });
    let fresh = media_root_press(&view, &c, c.table.visible.borrow()[0].index);
    let ticket = view.invoke_table_press_begin(fresh.clone());
    assert!(!ticket.is_empty());
    let consumed = view.invoke_table_press_consume(ticket, fresh);
    assert!(consumed.valid);
    let before = c.checked.get();
    view.invoke_table_intent(consumed, 0.0, 0.0);
    until(|| {
        project();
        c.checked.get() != before && c.table.selection_ready() && c.table.summary_current.get()
    });
    close(view, app, c);
}
#[test]
fn media_artwork_root_playlist_and_group_tracks_receive_correct_cover_pixels() {
    let sandbox = Sandbox::new("media-artwork-playlist-groups");
    let music = crate::import::tests::music(&sandbox);
    for index in 0..3 {
        media_root_art_wav(&music.join(format!("{index:03}.wav")), index);
    }
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    app.try_command(Command::Import(music)).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.import.finished() && s.import.committed == 3)
    });
    app.request_close();
    until(|| app.is_finished());
    app.join().unwrap();
    let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
    let mut playlist = db
        .create_playlist(CollectionName::new("Generated covers").unwrap())
        .unwrap();
    for id in 1..=3 {
        playlist = db
            .append_member(playlist, TrackId::new(id).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| app.snapshot().is_some_and(|s| s.fields.ready()));
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_section(1);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    let project = || pump(&view, &app, &c);
    until(|| {
        project();
        view.get_playlist_rows().row_count() == 1
    });
    let row = view.get_playlist_rows().row_data(0).unwrap();
    view.invoke_playlist_opened(row.token, view.get_playlist_revision());
    until(|| {
        project();
        view.get_section() == 4 && c.table.visible.borrow().len() == 3 && media_root_pixels(&c) == 3
    });
    let colors = c
        .table
        .visible
        .borrow()
        .iter()
        .map(|r| {
            c.table
                .cells
                .row_data(r.index)
                .unwrap()
                .artwork
                .to_rgba8()
                .unwrap()
                .as_bytes()[0]
        })
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(colors, std::collections::HashSet::from([0, 1, 2]));
    // Start on an active real Playlist, with an original demand/result, before
    // entering zero geometry. This is distinct from opening an already hidden
    // table. Retry is deterministic fixture state; completion/pin is real.
    assert!(view.get_track_viewport_active());
    c.stop_continuation(); // This fixture explicitly owns every following turn.
    let scope = c.table.live.get().unwrap();
    let identities = c
        .table
        .visible
        .borrow()
        .iter()
        .map(|row| (row.index, row.track))
        .collect::<Vec<_>>();
    {
        let mut art = c.art.borrow_mut();
        art.retire_presentation(&view, &c.table);
        art.demand(&view, &c.table, view.get_detail_row_height().ceil() as u32)
            .unwrap();
    }
    let epoch = c.art.borrow_mut().stage_viewport_retry_for_test();
    until(|| c.art.borrow().viewport_retry_probe().2);
    view.set_song_font_size(40.);
    view.window().set_size(slint::LogicalSize::new(624., 441.));
    view.set_shown_scene(view.get_target_scene());
    assert!(
        !view.get_track_viewport_active(),
        "real font40 Playlist body must be zero-height"
    );
    until(|| {
        c.art.borrow_mut().tick(&view, &c.table);
        let (now, retry, has_result) = c.art.borrow().viewport_retry_probe();
        assert_eq!(now, epoch, "inactive retry minted a new demand epoch");
        assert!(retry, "inactive geometry discarded retry intent");
        !has_result
    });
    // All real accepted reuse completions drained under inactive geometry.
    assert!(!c.art.borrow().viewport_retry_probe().2);
    println!("Inactive retry: all original completions drained without a new epoch.");
    for _ in 0..8 {
        project();
        assert!(!view.get_track_viewport_active());
        let (now, retry, _) = c.art.borrow().viewport_retry_probe();
        assert_eq!(now, epoch);
        assert!(retry);
        assert_eq!(c.table.live.get(), Some(scope));
        assert_eq!(
            c.table
                .visible
                .borrow()
                .iter()
                .map(|row| (row.index, row.track))
                .collect::<Vec<_>>(),
            identities
        );
    }
    c.art
        .borrow_mut()
        .demand(&view, &c.table, view.get_detail_row_height().ceil() as u32)
        .unwrap();
    assert_eq!(
        c.art.borrow().viewport_retry_probe().0,
        epoch,
        "direct inactive demand bypassed admission guard"
    );
    view.set_song_font_size(14.);
    view.window().set_size(slint::LogicalSize::new(1150., 900.));
    view.set_shown_scene(view.get_target_scene());
    assert!(view.get_track_viewport_active());
    until(|| {
        c.art.borrow_mut().tick(&view, &c.table);
        let (now, retry, _) = c.art.borrow().viewport_retry_probe();
        now == epoch + 1 && !retry
    });
    assert_eq!(c.table.live.get(), Some(scope));
    until(|| {
        project();
        media_root_pixels(&c) == 3
    });
    println!("Inactive retry: same-scope active resume accepted exactly one retry.");
    // Exercise the actual departure owner, including its query/row retirement.
    view.invoke_navigate(0);
    until(|| {
        project();
        c.table.selection_ready() && c.fields.rows.handle(0).is_some()
    });
    view.invoke_group_field("2".into(), view.get_group_scope(), view.get_group_display());
    until(|| {
        project();
        view.get_section() == 5
            && !view.get_group_loading()
            && view.get_group_values().row_count() > 0
    });
    let group = view.get_group_values().row_data(0).unwrap();
    view.invoke_group_opened(
        group.token,
        view.get_group_scope(),
        view.get_group_display(),
    );
    until(|| {
        project();
        view.get_section() == 0
            && view.get_group_tracks()
            && c.table.visible.borrow().len() == 3
            && media_root_pixels(&c) == 3
    });
    let colors = c
        .table
        .visible
        .borrow()
        .iter()
        .map(|r| {
            c.table
                .cells
                .row_data(r.index)
                .unwrap()
                .artwork
                .to_rgba8()
                .unwrap()
                .as_bytes()[0]
        })
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(colors, std::collections::HashSet::from([0, 1, 2]));
    close(view, app, c);
}
