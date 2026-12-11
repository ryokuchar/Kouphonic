// GPL-3.0-only. Original root/router/SQL; generated data, no native endpoint.
use super::*;
use crate::collections::CollectionError;

struct ReclaimRetryOnUnwind<'a>(&'a Coordinator, &'a MainWindow);
impl Drop for ReclaimRetryOnUnwind<'_> {
    fn drop(&mut self) {
        if self.0.selection.borrow().can_retry_reclaim() {
            self.1.invoke_collection_recovery_retry();
        }
    }
}

fn controlled_reclaim_failure(owner: &Coordinator, view: &MainWindow) -> u64 {
    owner.selection.borrow_mut().action_retired();
    let (local, request) = owner.selection.borrow_mut().next().unwrap();
    assert!(matches!(
        request,
        w::Request::PlaylistsSelection(p::Request::Reclaim)
    ));
    let mut completion = read(
        owner,
        view,
        Client::Playlists,
        Route::Selection(local),
        request,
    );
    assert!(completion.result.is_ok() && !completion.reclaim_rolled_back);
    // Controlled delivery of a real SQL rollback error from a separate generated
    // DB proof fixture, not a naturally induced failure of Application's worker.
    // The actual worker reply is held at its root route before substitution.
    let error = crate::database::tests::playlist_reclaim_rollback_error();
    assert!(matches!(error, crate::worker::LibraryError::Sql(_)));
    completion.result = Err(error.to_string().into());
    completion.reclaim_rolled_back = true;
    owner.completion(view, completion);
    local
}

#[test]
fn feedback_reclaim_root_songs_navigation_retry_restores_original_table_ack() {
    let sb = crate::test_support::Sandbox::new("feedback-reclaim-root");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4).unwrap();
    let survivor = db
        .create_playlist(CollectionName::new("Generated survivor").unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        let _release = ReclaimRetryOnUnwind(owner, view);
        until(owner, view, model, window, || !view.get_collection_busy());
        controlled_reclaim_failure(owner, view);
        until(owner, view, model, window, || {
            view.get_ready() && view.get_collection_busy() && view.get_collection_recovery_available()
        });
        assert!(
            view.get_collection_recovery_notice()
                .contains("Playlist scratch cleanup")
        );
        assert!(
            owner
                .selection
                .borrow()
                .error()
                .unwrap()
                .starts_with("Library database failed:")
        );
        let failure = owner.selection.borrow().reclaim_failure();
        for section in [2, 0] {
            view.invoke_navigate(section);
            for _ in 0..6 {
                turn(owner, view, model, window);
            }
            assert_eq!(owner.selection.borrow().reclaim_failure(), failure);
            assert!(view.get_collection_busy() && view.get_collection_recovery_available());
            assert!(
                !owner
                    .pending
                    .borrow()
                    .iter()
                    .any(|p| matches!(p.route, Route::Selection(_)))
            );
        }
        until(owner, view, model, window, || {
            owner.table.summary_current.get()
                && !owner.table.visible.borrow().is_empty()
                && owner
                    .table
                    .visible
                    .borrow()
                    .iter()
                    .all(|r| r.checked.is_some())
        });
        let row = owner.table.visible.borrow()[0];
        let press = crate::ui::SongPress {
            valid: true,
            identity: format!("t:{}", row.track.get()).into(),
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            index: row.index as i32,
            action: 0,
            ..Default::default()
        };
        assert!(!view.invoke_table_press_validate(press.clone()).valid);
        // Fatal availability is checked separately without injecting a terminal
        // owner transition or changing the live SQL fixture's actual status.
        owner.fatal_sql.set(true);
        assert!(!owner.recovery_available());
        owner.fatal_sql.set(false);
        view.invoke_collection_recovery_retry();
        owner.error("Generated newer independent feedback");
        until(owner, view, model, window, || {
            !view.get_collection_busy() && owner.selection.borrow().reclaim_failure().is_none()
        });
        assert!(view.get_collection_recovery_notice().is_empty());
        assert_eq!(
            owner.error_message().as_deref(),
            Some("Generated newer independent feedback")
        );
        until(owner, view, model, window, || {
            owner.table.summary_current.get()
                && owner
                    .table
                    .visible
                    .borrow()
                    .iter()
                    .all(|r| r.checked.is_some())
        });
        let row = owner.table.visible.borrow()[0];
        let press = crate::ui::SongPress {
            valid: true,
            identity: format!("t:{}", row.track.get()).into(),
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            index: row.index as i32,
            action: 0,
            ..Default::default()
        };
        let ticket = view.invoke_table_press_begin(press.clone());
        assert!(!ticket.is_empty());
        let accepted = view.invoke_table_press_consume(ticket, press);
        assert!(accepted.valid);
        view.invoke_table_intent(accepted, 0.0, 0.0);
        until(owner, view, model, window, || owner.checked.get() == 1);
        assert!(owner.table.cells.row_data(row.index).unwrap().checked);
        assert!(owner.action.borrow().is_none());
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.collection_summary(survivor.id).unwrap().stamp, survivor);
    assert_eq!(db.playlist_count().unwrap(), 1);
    db.close().unwrap();
}

#[test]
fn feedback_reclaim_root_repeated_failure_is_actionable_and_close_waits_for_retry() {
    let sb = crate::test_support::Sandbox::new("feedback-reclaim-root-close");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        let _release = ReclaimRetryOnUnwind(owner, view);
        until(owner, view, model, window, || !view.get_collection_busy());
        controlled_reclaim_failure(owner, view);
        view.invoke_collection_recovery_retry();
        // Hold the next actual successful maintenance reply and substitute a
        // second known rollback failure through the same root completion lane.
        let (local, request) = owner.selection.borrow_mut().next().unwrap();
        let mut completion = read(
            owner,
            view,
            Client::Playlists,
            Route::Selection(local),
            request,
        );
        completion.result = Err("Library database failed: Generated repeated rollback".into());
        completion.reclaim_rolled_back = true;
        owner.completion(view, completion);
        let repeated = owner.selection.borrow().reclaim_failure();
        owner.begin_close(view);
        for _ in 0..8 {
            turn(owner, view, model, window);
        }
        assert!(!owner.close_ready());
        assert_eq!(owner.selection.borrow().reclaim_failure(), repeated);
        assert!(
            view.get_collection_recovery_available()
                && !view.get_collection_recovery_notice().is_empty()
        );
        assert!(owner.selection.borrow_mut().next().is_none());
        view.invoke_collection_recovery_retry();
        until(owner, view, model, window, || owner.close_ready());
        assert!(owner.selection.borrow().close_ready());
        assert!(owner.selection.borrow().error().is_none());
    });
}

fn read(
    owner: &Coordinator,
    view: &MainWindow,
    client: Client,
    route: Route,
    request: w::Request,
) -> CollectionCompletion {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !owner.free(client) {
        owner.dispatch();
        while let Some(reply) = owner.app.take_collection_completion() {
            owner.completion(view, reply);
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(
        owner.enqueue(client, route, request),
        "Client {client:?}, route {route:?}"
    );
    loop {
        owner.dispatch();
        while let Some(reply) = owner.app.take_collection_completion() {
            if reply.client == client {
                return reply;
            }
            owner.completion(view, reply);
        }
        assert!(
            Instant::now() < deadline,
            "Original collection read did not complete"
        );
        std::thread::yield_now();
    }
}

#[test]
fn feedback_catalog_create_navigation_both_ack_orderings_preserve_identity() {
    let sb = crate::test_support::Sandbox::new("feedback-catalog-fixed-navigation");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    let mut identity = None;
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        assert!(owner.enqueue(
            Client::Actions,
            Route::Mutation(-1),
            w::Request::CreatePlaylist(CollectionName::new("Generated retained playlist").unwrap())
        ));
        until(owner, view, model, window, || {
            owner
                .catalog
                .borrow()
                .page()
                .is_some_and(|p| p.rows.len() == 1)
                && owner.selection.borrow().selection_ready()
        });
        identity = Some(owner.catalog.borrow().page().unwrap().rows[0].stamp.id);
        for (index, observed_hidden) in [false, true].into_iter().enumerate() {
            view.invoke_navigate(0);
            turn(owner, view, model, window);
            let ticket = owner
                .app
                .try_queue_command(QueueCommand::Create(
                    CollectionName::new(&format!("Generated queue {index}")).unwrap(),
                ))
                .unwrap();
            // Deliberately do not pump Coordinator before this application ACK.
            let deadline = Instant::now() + Duration::from_secs(15);
            while !latest_snapshot(&owner.app)
                .queues
                .acknowledgment
                .is_some_and(|a| a.ticket == ticket)
            {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            if observed_hidden {
                until(owner, view, model, window, || {
                    owner.last_queue.borrow().len() == index + 1
                });
                assert_eq!(owner.section.get(), 0);
            }
            view.invoke_navigate(1);
            until(owner, view, model, window, || {
                owner.catalog.borrow().page().is_some()
                    && owner.selection.borrow().selection_ready()
            });
            assert_eq!(view.get_playlist_rows().row_count(), 1);
            assert_eq!(
                owner.catalog.borrow().page().unwrap().rows[0].stamp.id,
                identity.unwrap()
            );
            assert!(
                owner.error_message().is_none(),
                "{:?}",
                owner.error_message()
            );
            assert!(view.get_error_message().is_empty());
        }
        for section in [2, 0, 1] {
            view.invoke_navigate(section);
            turn(owner, view, model, window);
        }
        until(owner, view, model, window, || {
            owner.selection.borrow().selection_ready() && view.get_playlist_rows().row_count() == 1
        });
        assert_eq!(view.get_playlist_rows().row_count(), 1);
    });
    let reopened = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(
        reopened.playlist_catalog(None).unwrap().rows[0].stamp.id,
        identity.unwrap()
    );
    reopened.close().unwrap();
}

#[test]
fn feedback_catalog_import_retires_real_stale_reads_and_preserves_newer_intent() {
    use crate::application::Command;
    let sb = crate::test_support::Sandbox::new("feedback-catalog-import-stale-reads");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    let path = sb.paths.root().join("generated-new-import.wav");
    crate::import::tests::tagged_wav(&path, "Generated new import");
    composed_root(&sb, |owner, view, model, window| {
        let old = owner.table.live.get().unwrap();
        let (local, request) = owner
            .table
            .actions
            .borrow_mut()
            .inspect(TrackId::new(1).unwrap())
            .unwrap();
        let previous = latest_snapshot(&owner.app).import.request_id;
        admit(&owner.app, || Command::Import(path.clone()));
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let s = latest_snapshot(&owner.app);
            if s.import.request_id > previous && s.import.finished() && s.import.retired {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let completion = read(
            owner,
            view,
            Client::Table,
            Route::Table(local, None),
            w::Request::Selection(request),
        );
        assert_eq!(completion.policy, Some(CollectionError::Stale));
        assert_eq!(
            completion.result.as_ref().unwrap_err().as_ref(),
            CollectionError::Stale.to_string()
        );
        owner.present(view, &latest_snapshot(&owner.app));
        let newer_spec = *owner.scope_spec.borrow();
        assert!(newer_spec.is_some());
        owner.completion(view, completion);
        assert_eq!(
            *owner.scope_spec.borrow(),
            newer_spec,
            "Old failure cannot clear newer desired scope"
        );
        assert!(owner.error_message().is_none());
        until(owner, view, model, window, || {
            owner.table.selection_ready()
                && owner
                    .table
                    .live
                    .get()
                    .is_some_and(|s| s.library_revision != old.library_revision)
        });
        for (route, request) in [
            (Route::Summary(old), s::Request::Summary(old.token)),
            (
                Route::Point(old, TrackId::new(1).unwrap()),
                s::Request::InspectPoint {
                    token: old.token,
                    track: TrackId::new(1).unwrap(),
                },
            ),
        ] {
            let completion = read(
                owner,
                view,
                Client::Display,
                route,
                w::Request::Selection(request),
            );
            assert_eq!(completion.policy, Some(CollectionError::Stale));
            owner.completion(view, completion);
            assert!(owner.error_message().is_none());
        }
        let imported = latest_snapshot(&owner.app);
        assert_eq!(imported.import.errors, 0, "Import: {:?}", imported.import);
        assert_eq!(
            imported.import.committed, 1,
            "Import: {:?}",
            imported.import
        );
        // The active field table's SQL summary is authoritative. The legacy
        // Application page/count projection may be suspended in field mode.
        until(owner, view, model, window, || {
            owner.fields.display.borrow().count == Some(2)
        });
        let current_scope = owner.table.live.get().unwrap();
        let summary = read(
            owner,
            view,
            Client::Display,
            Route::Summary(current_scope),
            w::Request::Selection(s::Request::Summary(current_scope.token)),
        );
        assert!(
            matches!(&summary.result,Ok(Payload::Selection(s::Response::Summary(value))) if value.total_count==Some(2)),
            "{:?}",
            summary.result
        );
        owner.completion(view, summary);
        assert_eq!(
            latest_snapshot(&owner.app).import.last_issue,
            crate::import::ImportIssue::None
        );
        assert!(view.get_error_message().is_empty());
        let count_epoch = owner.catalog.borrow().incarnation();
        let mut count = read(
            owner,
            view,
            Client::Catalog,
            Route::Count(old.library_revision, count_epoch),
            w::Request::PlaylistCount,
        );
        assert!(count.result.is_ok());
        // Controlled delivery alteration after the real read: an old count
        // receipt cannot overwrite a newer projection, regardless of its value.
        count.result = Ok(Payload::Number(999));
        owner.completion(view, count);
        assert_ne!(owner.playlist_total.get(), Some(999));
        // A real current mutation rejection is still actionable and never replayed.
        let current = owner.table.live.get().unwrap();
        let (local, _) = owner
            .table
            .actions
            .borrow_mut()
            .click(TrackId::new(1).unwrap(), true, false)
            .unwrap();
        owner.failed_classified(
            view,
            Route::Table(local, None),
            &CollectionError::Stale.to_string(),
            Some(CollectionError::Stale),
        );
        assert_eq!(
            owner.error_message().as_deref(),
            Some(CollectionError::Stale.to_string().as_str())
        );
        assert_ne!(current.library_revision, old.library_revision);
        until(owner, view, model, window, || owner.table.selection_ready());
        // Actual I/O errors keep their prefix and are never classified as policy.
        let error =
            crate::worker::LibraryError::Io(std::io::Error::other("Generated current I/O failure"));
        assert!(error.to_string().starts_with("App-local storage failed:"));
        owner.failed_classified(
            view,
            Route::Summary(owner.table.live.get().unwrap()),
            &error.to_string(),
            None,
        );
        assert_eq!(
            owner.error_message().as_deref(),
            Some(error.to_string().as_str())
        );
        let newer = owner.error_message();
        let reply = read(
            owner,
            view,
            Client::Display,
            Route::Summary(old),
            w::Request::Selection(s::Request::Summary(old.token)),
        );
        assert_eq!(reply.policy, Some(CollectionError::Stale));
        owner.completion(view, reply);
        assert_eq!(
            owner.error_message(),
            newer,
            "Obsolete policy reply cannot overwrite newer genuine feedback"
        );
    });
    let reopened = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(
        reopened
            .count(&Query::new("", Direction::Ascending).unwrap())
            .unwrap(),
        2
    );
    reopened.close().unwrap();
}

#[test]
fn feedback_catalog_end_of_track_successor_mru_keeps_overview_and_actions_current() {
    use crate::application::Command;
    use crate::playback::device::{DevicePlayback, DeviceState};
    use std::sync::atomic::Ordering;
    let sb = crate::test_support::Sandbox::new("feedback-catalog-successor-mru");
    let defaults = crate::eq_contract::EqDocument::default();
    let eq = defaults
        .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
            profile: defaults.active_profile_id,
            mode: crate::eq_contract::ReplayGainMode::Disabled,
        })
        .unwrap();
    settings::save_settings(
        &sb.paths,
        &settings::Settings {
            eq,
            ..Default::default()
        },
    )
    .unwrap();
    let inputs: Vec<_> = (1..=2)
        .map(|n| {
            let path = sb.paths.root().join(format!("generated-successor-{n}.wav"));
            let frames = 4800u32;
            let mut bytes = b"RIFF".to_vec();
            bytes.extend((36 + frames * 4).to_le_bytes());
            bytes.extend(b"WAVEfmt ");
            bytes.extend(16u32.to_le_bytes());
            bytes.extend(1u16.to_le_bytes());
            bytes.extend(2u16.to_le_bytes());
            bytes.extend(48000u32.to_le_bytes());
            bytes.extend(192000u32.to_le_bytes());
            bytes.extend(4u16.to_le_bytes());
            bytes.extend(16u16.to_le_bytes());
            bytes.extend(b"data");
            bytes.extend((frames * 4).to_le_bytes());
            bytes.resize(44 + frames as usize * 4, 0);
            std::fs::write(&path, bytes).unwrap();
            path
        })
        .collect();
    let trace = Arc::new(retirement_output::Trace::default());
    let sink = trace.clone();
    composed_root_with_start(
        &sb,
        move |sb| {
            let app = Application::spawn_with_factory(sb.paths.clone(), move |engine, request| {
                let sink = sink.clone();
                DevicePlayback::with_output_factory(
                    engine,
                    request.endpoint,
                    Box::new(move |_, generation| {
                        Ok((
                            crate::platform::output_events::Factory::wrap(
                                retirement_output::Factory {
                                    trace: sink.clone(),
                                    generation,
                                },
                            ),
                            retirement_output::signals(),
                        ))
                    }),
                )
            })
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            while latest_snapshot(&app).state != ApplicationState::Ready {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            for (n, path) in inputs.into_iter().enumerate() {
                admit(&app, || Command::Import(path.clone()));
                while {
                    let s = latest_snapshot(&app);
                    !(s.import.retired && s.import.finished() && s.count == n as u64 + 1)
                } {
                    assert!(Instant::now() < deadline);
                    std::thread::yield_now();
                }
            }
            app
        },
        |owner, view, model, window| {
            view.invoke_navigate(1);
            assert!(owner.enqueue(
                Client::Actions,
                Route::Mutation(-1),
                w::Request::CreatePlaylist(
                    CollectionName::new("Generated successor playlist").unwrap()
                )
            ));
            until(owner, view, model, window, || {
                owner
                    .catalog
                    .borrow()
                    .page()
                    .is_some_and(|p| p.rows.len() == 1)
                    && owner.selection.borrow().selection_ready()
            });
            let playlist = owner.catalog.borrow().page().unwrap().rows[0].stamp.id;
            let queue =
                |command| {
                    let description = format!("{command:?}");
                    let expected = match &command {
                        QueueCommand::Create(name) => (Some(name.as_str().to_owned()), None, None),
                        QueueCommand::Append { stamp, .. } => (None, Some(*stamp), None),
                        QueueCommand::Select(id) => (None, None, Some(*id)),
                        _ => panic!("Unexpected fixture queue command"),
                    };
                    let ticket = owner.app.try_queue_command(command).unwrap();
                    until(owner, view, model, window, || {
                        latest_snapshot(&owner.app)
                            .queues
                            .acknowledgment
                            .is_some_and(|ack| ack.ticket == ticket)
                    });
                    let snapshot = latest_snapshot(&owner.app);
                    assert_eq!(
                        snapshot.queues.acknowledgment.unwrap().outcome,
                        QueueOutcome::Completed,
                        "{description}: error={:?}, persistence={:?}",
                        snapshot.error,
                        snapshot.queues.persistence_error
                    );
                    // Inactive edit ACK precedes its separately queued catalog
                    // refresh. A second explicit edit captures that fresh stamp.
                    until(owner, view, model, window, || {
                        let s = latest_snapshot(&owner.app);
                        !s.queues.busy
                            && match &expected {
                                (Some(name), _, _) => {
                                    s.queues.rows.iter().any(|r| r.name.as_ref() == name)
                                }
                                (_, Some(old), _) => s.queues.rows.iter().any(|r| {
                                    r.stamp.id == old.id && r.stamp.revision > old.revision
                                }),
                                (_, _, Some(id)) => s.queues.selected == Some(*id),
                                _ => false,
                            }
                    });
                    latest_snapshot(&owner.app)
                };
            let snapshot = queue(QueueCommand::Create(
                CollectionName::new("Generated successor queue").unwrap(),
            ));
            let mut stamp = snapshot
                .queues
                .rows
                .iter()
                .find(|row| row.name.as_ref() == "Generated successor queue")
                .unwrap()
                .stamp;
            let id = match stamp.id {
                CollectionId::Queue(id) => id,
                _ => panic!(),
            };
            for track in [1, 2] {
                let snapshot = queue(QueueCommand::Append {
                    stamp,
                    track: TrackId::new(track).unwrap(),
                });
                stamp = snapshot
                    .queues
                    .rows
                    .iter()
                    .find(|row| row.stamp.id == stamp.id)
                    .unwrap()
                    .stamp;
            }
            queue(QueueCommand::Select(id));
            admit(&owner.app, || Command::Play);
            until(owner, view, model, window, || {
                latest_snapshot(&owner.app).playing == Some(TrackId::new(1).unwrap())
            });
            until(owner, view, model, window, || {
                latest_snapshot(&owner.app).playing == Some(TrackId::new(2).unwrap())
            });
            until(owner, view, model, window, || {
                latest_snapshot(&owner.app)
                    .playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Ended)
            });
            until(owner, view, model, window, || {
                owner.selection.borrow().selection_ready()
                    && view.get_playlist_rows().row_count() == 1
                    && owner.catalog.borrow().page().is_some()
            });
            assert_eq!(
                owner.catalog.borrow().page().unwrap().rows[0].stamp.id,
                playlist
            );
            assert!(
                owner.error_message().is_none(),
                "{:?}",
                owner.error_message()
            );
            assert!(view.get_error_message().is_empty());
            let playlist = match playlist {
                CollectionId::Playlist(id) => id,
                _ => panic!(),
            };
            owner.selection.borrow_mut().click(playlist, true).unwrap();
            until(owner, view, model, window, || {
                owner.selection.borrow().selection_ready()
                    && owner.selection.borrow().checked_count() == 1
            });
            for section in [0, 1] {
                view.invoke_navigate(section);
                turn(owner, view, model, window);
            }
            until(owner, view, model, window, || {
                owner.selection.borrow().selection_ready()
                    && view.get_playlist_rows().row_count() == 1
            });
            assert_eq!(view.get_playlist_rows().row_count(), 1);
        },
    );
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    assert!(trace.sessions.lock().unwrap().len() >= 2);
}

#[test]
fn feedback_catalog_selection_obsolete_failure_preserves_newer_scope_and_ticket() {
    let mut selection = Selection::new();
    selection.replace_scope(3, 1, 1);
    let (old, _) = selection.next().unwrap();
    selection.replace_scope(4, 2, 2);
    assert!(selection.failed(old + 1, "Wrong ticket").is_err());
    assert!(selection.next().is_none());
    assert!(!selection.failed(old, "Old refused read").unwrap());
    assert!(selection.error().is_none());
    let (
        _,
        w::Request::PlaylistsSelection(p::Request::OpenScope {
            catalog_revision,
            query_epoch,
            display_epoch,
            ..
        }),
    ) = selection.next().unwrap()
    else {
        panic!()
    };
    assert_eq!((catalog_revision, query_epoch, display_epoch), (4, 2, 2));
}

#[test]
fn feedback_catalog_read_refresh_waits_for_original_captured_playlist_retirement() {
    let sb = crate::test_support::Sandbox::new("feedback-catalog-live-capture");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    let playlist = db
        .create_playlist(CollectionName::new("Generated capture playlist").unwrap())
        .unwrap();
    db.append_member(playlist, TrackId::new(1).unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            owner.selection.borrow().selection_ready() && view.get_playlist_rows().row_count() == 1
        });
        let row = view.get_playlist_rows().row_data(0).unwrap();
        view.invoke_playlist_action(
            PlaylistAction::AddQueue,
            row.token,
            view.get_playlist_revision(),
            false,
        );
        until(owner, view, model, window, || {
            owner.source.borrow().is_some()
        });
        let scope = owner.selection.borrow().scope();
        let capture = owner.staging.borrow().as_ref().unwrap().capture;
        owner.refresh_catalog.set(true);
        for _ in 0..4 {
            turn(owner, view, model, window);
            assert_eq!(owner.selection.borrow().scope(), scope);
            assert_eq!(owner.staging.borrow().as_ref().unwrap().capture, capture);
            assert!(owner.refresh_catalog.get());
        }
        view.invoke_picker_dismissed(view.get_picker_session());
        until(owner, view, model, window, || {
            owner.staging.borrow().is_none()
                && owner.selection.borrow().selection_ready()
                && !owner.refresh_catalog.get()
        });
        assert!(
            owner.error_message().is_none(),
            "{:?}",
            owner.error_message()
        );
        assert_ne!(owner.selection.borrow().scope(), scope);
    });
}

#[test]
fn feedback_catalog_sidebar_highlight_follows_destination_not_remembered_field() {
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1150, 800));
    view.set_motion_speed_index(3);
    view.set_field_table_mode(true);
    view.set_fields_available(true);
    view.set_rail_choice(1);
    view.set_group_fields(ModelRc::new(slint::VecModel::from(vec![
        super::super::super::GroupFieldRow {
            token: "1".into(),
            label: "Title".into(),
            ..Default::default()
        },
        super::super::super::GroupFieldRow {
            token: "2".into(),
            label: "Artist".into(),
            selected: true,
            ..Default::default()
        },
    ])));
    view.show().unwrap();
    view.window().dispatch_event(WindowEvent::PointerExited);
    let selected = [(65, 64, 65), (222, 222, 225)];
    let pixel = |artist: bool| {
        slint::platform::update_timers_and_animations();
        let image = view.window().take_snapshot().unwrap();
        let y = view.get_sidebar_field_y() + view.get_sidebar_row_height() / 2.
            - if artist {
                0.
            } else {
                view.get_sidebar_row_height() + 2.
            };
        let p = image.as_slice()[y.round() as usize * image.width() as usize + 80];
        (p.r, p.g, p.b)
    };
    for (section, grouped, artist, title) in [
        (5, false, true, false),
        (0, true, true, false),
        (1, true, false, false),
        (4, true, false, false),
        (2, true, false, false),
        (0, false, false, true),
    ] {
        view.set_group_tracks(grouped);
        view.invoke_navigate(section);
        view.set_shown_scene(view.get_target_scene());
        assert_eq!(
            selected.contains(&pixel(true)),
            artist,
            "Artist selection in section {section}"
        );
        assert_eq!(
            selected.contains(&pixel(false)),
            title,
            "Title selection in section {section}"
        );
        assert!(view.get_group_fields().row_data(1).unwrap().selected);
    }
    let activations = Rc::new(Cell::new(0));
    let seen = activations.clone();
    let weak = view.as_weak();
    view.on_group_field(move |token, _, _| {
        assert_eq!(token.as_str(), "2");
        seen.set(seen.get() + 1);
        weak.upgrade().unwrap().invoke_navigate(5);
    });
    view.invoke_navigate(1);
    let position = slint::LogicalPosition::new(
        80.,
        view.get_sidebar_field_y() + view.get_sidebar_row_height() / 2.,
    );
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: slint::platform::PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: slint::platform::PointerEventButton::Left,
    });
    assert_eq!(activations.get(), 1);
    view.window().dispatch_event(WindowEvent::KeyPressed {
        text: slint::platform::Key::Return.into(),
    });
    view.window().dispatch_event(WindowEvent::KeyReleased {
        text: slint::platform::Key::Return.into(),
    });
    assert_eq!(
        activations.get(),
        2,
        "Focused Artist keyboard activation remains routed"
    );
    view.set_rail_choice(0);
    view.invoke_navigate(1);
    view.window().dispatch_event(WindowEvent::PointerExited);
    let image = view.window().take_snapshot().unwrap();
    let y = (view.get_sidebar_field_y() + view.get_sidebar_row_height() / 2.).round() as usize;
    let p = image.as_slice()[y * image.width() as usize + 8];
    assert!(
        !selected.contains(&(p.r, p.g, p.b)),
        "Collapsed inactive Artist has no selected background"
    );
    view.hide().unwrap();
}
