//! Real application/decoder ownership with the existing simulated output driver.
//! This opens no physical endpoint and measures no audio/device performance.
use super::*;
use crate::settings::{
    MetadataSettings,
    metadata::{ArtistSelector, NativeFamily},
};

#[test]
fn metadata_settings_playing_and_paused_refresh_preserves_actual_session_owner() {
    for paused in [false, true] {
        for off_query in [false, true] {
            let sandbox = Sandbox::new("metadata-playback-session");
            // This scenario qualifies metadata/session ownership on simulated
            // Exclusive PCM16 output, not an initial ReplayGain processing bank.
            // Use the same saved identity-processing fixture as the current
            // import/transport parity scenario; retain every session assertion.
            let defaults = crate::eq_contract::EqDocument::default();
            let eq = defaults
                .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
                    profile: defaults.active_profile_id,
                    mode: crate::eq_contract::ReplayGainMode::Disabled,
                })
                .unwrap();
            settings::save_settings(
                &sandbox.paths,
                &Settings {
                    eq,
                    ..Settings::default()
                },
            )
            .unwrap();
            let root = crate::import::tests::music(&sandbox);
            let path = root.join("generated.wav");
            wave(&path, "Original", 48000, 2, 48000);
            let simulation = Arc::new(Simulation::default());
            let app = application(&sandbox, &simulation);
            if off_query {
                wave(&root.join("other.wav"), "Other", 48000, 2, 48000);
            }
            let view = import(
                &app,
                if off_query { &root } else { &path },
                if off_query { 2 } else { 1 },
            );
            let id = select(&app, &view, 0);
            drop(view);
            mode_format(&app, ExclusiveFormat::Pcm16);
            command(&app, || Command::Play);
            admitted(&app, id);
            simulation.credit.store(64, Ordering::Release);
            wait_view(&app, |v| {
                v.playback
                    .as_ref()
                    .is_some_and(|p| p.played_position_frames >= 64)
            });
            if paused {
                command(&app, || Command::Pause);
                wait_view(&app, |v| {
                    v.playback.as_ref().is_some_and(|p| {
                        p.state == DeviceState::Paused && p.output_stop_acknowledged
                    })
                });
            }
            if off_query {
                command(&app, || {
                    Command::Query(Query::new("Other", Direction::Ascending).unwrap())
                });
                let other = wait_view(&app, |v| {
                    v.count == 1
                        && v.page
                            .as_ref()
                            .is_some_and(|p| p.rows().len() == 1 && p.rows()[0].title() == "Other")
                });
                select(&app, &other, 0);
                assert!(
                    other
                        .page
                        .as_ref()
                        .unwrap()
                        .rows()
                        .iter()
                        .all(|row| row.id() != id)
                );
            }
            // Global library revision also covers configuration-only field
            // publications. Capture their provenance separately from media reads.
            command(&app, || Command::MetadataVisible(true));
            let mut before = wait_view(&app, |v| {
                v.metadata.details.as_ref().is_some_and(|p| {
                    Some(p.track) == v.selected
                        && p.db_generation == v.database_generation
                        && p.field_states.iter().any(|f| {
                            f.field == crate::library_fields::FieldId::LYRICS
                                && !f.pending
                                && f.state
                                    == crate::library_fields::snapshot::FieldState::ConfiguredEmpty
                        })
                })
            });
            let before_details = before.metadata.details.as_ref().unwrap();
            let before_values = before_details
                .field_values
                .as_ref()
                .unwrap()
                .iter()
                .map(|v| (v.field, v.ordinal, v.value.clone()))
                .collect::<Vec<_>>();
            // These historical display pages are no longer comparison inputs.
            // Retaining them would consume reply slots needed by final Queue SQL.
            drop(before.page.take());
            before.viewport_pages.clear();
            let device = before.playback.as_ref().unwrap();
            let (generation, session, epoch) = (
                device.generation,
                device.source_session,
                before.transport_epoch,
            );
            let released_before = simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.released)
                .collect::<Vec<_>>();
            let draft = MetadataSettings {
                revision: 1,
                artist: vec![ArtistSelector {
                    family: NativeFamily::RiffInfo,
                    key: "INAM".into(),
                    description: None,
                }],
                ..MetadataSettings::default()
            };
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match app.try_save_metadata(draft.clone(), 1, 1) {
                    Ok(()) => break,
                    Err(CommandAdmission::Busy) => thread::yield_now(),
                    other => panic!("{other:?}"),
                };
                assert!(Instant::now() < deadline);
            }
            let mut saved = wait_view(&app, |v| {
                v.metadata.saved.revision == 2
                    && !v.metadata.save_pending
                    && v.fields.ready()
                    && v.metadata.details_request > before.metadata.details_request
                    && v.metadata.details.as_ref().is_some_and(|p| {
                        p.db_generation == v.database_generation && p.field_states.iter().any(|f| {
                            f.field == crate::library_fields::FieldId::LYRICS
                                && !f.pending
                                && f.state
                                    == crate::library_fields::snapshot::FieldState::ConfiguredEmpty
                                && f.basis.as_ref()
                                    == Some(
                                        &crate::library_fields::snapshot::ExtractionBasis::capture(
                                            &v.metadata.saved.registry,
                                            crate::library_fields::FieldId::LYRICS,
                                        )
                                        .unwrap(),
                                    )
                        })
                    })
            });
            // Compare the acknowledged field basis and receipts. The global
            // revision does not count configuration-only work per object.
            assert_ne!(
                saved.metadata.saved.registry.family_order,
                before.metadata.saved.registry.family_order
            );
            assert!(saved.database_generation >= before.database_generation);
            let saved_details = saved.metadata.details.as_ref().unwrap();
            for previous in &before_details.field_states {
                let current = saved_details
                    .field_states
                    .iter()
                    .find(|f| f.field == previous.field)
                    .unwrap();
                assert_eq!(current.state, previous.state);
                assert_eq!(current.receipt, previous.receipt);
                assert_eq!(current.basis, previous.basis);
                if previous.field == crate::library_fields::FieldId::LYRICS {
                    assert!(current.basis.as_ref().is_some_and(|basis| basis.configured_empty()));
                    assert!(current.receipt.is_none());
                } else {
                    assert!(current.receipt.is_some());
                    if current.field == crate::library_fields::FieldId::ARTIST {
                        assert!(current.pending, "The edited Artist mapping requires a reread");
                    }
                }
            }
            assert_eq!(
                saved_details
                    .field_values
                    .as_ref()
                    .unwrap()
                    .iter()
                    .map(|v| (v.field, v.ordinal, v.value.clone()))
                    .collect::<Vec<_>>(),
                before_values
            );
            assert_eq!(saved.metadata.refresh.request_id, 0);
            assert_eq!(saved.import.request_id, before.import.request_id);
            assert_eq!(saved.import.committed, before.import.committed);
            drop(saved.page.take());
            saved.viewport_pages.clear();
            // Historical snapshots retain real Details leases. Both slots were
            // used by this comparison; release them before requesting a new page.
            drop(before.metadata.details.take());
            drop(saved.metadata.details.take());
            command(&app, || Command::RefreshMetadata { saved_revision: 2 });
            wait_view(&app, |v| {
                v.metadata.refresh.request_id != 0 && v.metadata.refresh.retired
            });
            command(&app, || Command::MetadataVisible(true));
            let mut after = wait_view(&app, |v| {
                v.metadata.details.as_ref().is_some_and(|p| {
                    p.field_states.iter().any(|f| {
                        f.field == crate::library_fields::FieldId::ARTIST
                            && !f.pending
                            && f.state == crate::library_fields::snapshot::FieldState::MediaComplete
                            && f.basis.as_ref()
                                == Some(
                                    &crate::library_fields::snapshot::ExtractionBasis::capture(
                                        &v.metadata.saved.registry,
                                        crate::library_fields::FieldId::ARTIST,
                                    )
                                    .unwrap(),
                                )
                    })
                }) && v.playing_artist.as_ref() == "Original"
            });
            assert!(after.database_generation > saved.database_generation);
            assert!(
                after
                    .metadata
                    .details
                    .as_ref()
                    .unwrap()
                    .applied_mapping_revision
                    .is_none()
            );
            assert_eq!(
                after.metadata.details.as_ref().unwrap().adapter.as_deref(),
                Some(crate::library_fields::FIELD_ADAPTER_ID)
            );
            assert!(
                after
                    .metadata
                    .details
                    .as_ref()
                    .unwrap()
                    .field_values
                    .as_ref()
                    .expect("Admitted dynamic details")
                    .iter()
                    .any(|v| v.field == crate::library_fields::FieldId::ARTIST
                        && v.value.text == if off_query { "Other" } else { "Original" })
            );
            let current = after.playback.as_ref().unwrap();
            assert_eq!(
                (
                    current.generation,
                    current.source_session,
                    after.transport_epoch
                ),
                (generation, session, epoch)
            );
            assert_eq!(after.playing, Some(id));
            assert_eq!(after.playing_title.as_ref(), "Original");
            assert_eq!(after.playing_artist.as_ref(), "Original");
            assert_eq!(
                current.played_position_frames,
                device.played_position_frames
            );
            assert!(current.submitted_content_frames >= device.submitted_content_frames);
            assert!(device.played_position_frames > 0);
            assert_eq!(
                current.state,
                if paused {
                    DeviceState::Paused
                } else {
                    DeviceState::Playing
                }
            );
            assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
            assert_eq!(
                simulation
                    .records
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|r| r.released)
                    .collect::<Vec<_>>(),
                released_before
            );
            // Release observer-owned payload history before the original Close
            // checkpoint; the application retains its own current publication.
            drop(after.page.take());
            after.viewport_pages.clear();
            drop(after.metadata.details.take());
            finish(app);
            assert!(
                simulation
                    .records
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|r| r.released)
            );
        }
    }
}

#[test]
fn integrated_review_refresh_updates_now_playing_without_position_reset() {
    let mut labels = Vec::new();
    for paused in [false, true] {
        let sandbox = Sandbox::new("metadata-playback-session");
        // Metadata/position ownership on unqualified simulated Exclusive PCM16
        // uses the same explicit neutral intent as the session matrix above.
        let defaults = crate::eq_contract::EqDocument::default();
        let eq = defaults
            .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
                profile: defaults.active_profile_id,
                mode: crate::eq_contract::ReplayGainMode::Disabled,
            })
            .unwrap();
        settings::save_settings(
            &sandbox.paths,
            &Settings {
                eq,
                ..Settings::default()
            },
        )
        .unwrap();
        let path = sandbox.paths.root().join("generated.wav");
        wave(&path, "Original", 48000, 2, 48000);
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let view = import(&app, &path, 1);
        let id = select(&app, &view, 0);
        mode_format(&app, ExclusiveFormat::Pcm16);
        command(&app, || Command::Play);
        admitted(&app, id);
        if paused {
            command(&app, || Command::Pause);
            wait_view(&app, |v| {
                v.playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Paused && p.output_stop_acknowledged)
            });
        }
        simulation.credit.store(64, Ordering::Release);
        if !paused {
            wait_view(&app, |v| {
                v.playback
                    .as_ref()
                    .is_some_and(|p| p.played_position_frames > 0)
            });
        }
        let before = app.snapshot().unwrap();
        let device = before.playback.as_ref().unwrap();
        let (generation, session, epoch) = (
            device.generation,
            device.source_session,
            before.transport_epoch,
        );
        let released_before = simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.released)
            .collect::<Vec<_>>();
        let draft = MetadataSettings {
            revision: 1,
            artist: vec![ArtistSelector {
                family: NativeFamily::RiffInfo,
                key: "INAM".into(),
                description: None,
            }],
            ..MetadataSettings::default()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match app.try_save_metadata(draft.clone(), 1, 1) {
                Ok(()) => break,
                Err(CommandAdmission::Busy) => thread::yield_now(),
                other => panic!("{other:?}"),
            };
            assert!(Instant::now() < deadline);
        }
        let saved = wait_view(&app, |v| {
            v.metadata.saved.revision == 2 && !v.metadata.save_pending && v.fields.ready()
        });
        assert_eq!(saved.database_generation, before.database_generation);
        assert_eq!(saved.metadata.refresh.request_id, 0);
        command(&app, || Command::RefreshMetadata { saved_revision: 2 });
        wait_view(&app, |v| {
            v.metadata.refresh.request_id != 0 && v.metadata.refresh.retired
        });
        command(&app, || Command::MetadataVisible(true));
        let after = wait_view(&app, |v| {
            v.metadata
                .details
                .as_ref()
                .is_some_and(|p| {
                    p.db_generation == v.database_generation
                        && p.field_states.iter().any(|field| {
                            field.field == crate::library_fields::FieldId::ARTIST
                                && !field.pending
                                && field.state == crate::library_fields::snapshot::FieldState::MediaComplete
                                && field.basis == crate::library_fields::snapshot::ExtractionBasis::capture(
                                    &v.metadata.saved.registry,
                                    crate::library_fields::FieldId::ARTIST,
                                ).ok()
                        })
                })
                && v.playing_artist.as_ref() == "Original"
        });
        assert!(after.database_generation > before.database_generation);
        assert!(
            after
                .metadata
                .details
                .as_ref()
                .unwrap()
                .field_values
                .as_ref()
                .expect("Admitted dynamic details")
                .iter()
                .any(|v| v.field == crate::library_fields::FieldId::ARTIST
                    && v.value.text == "Original")
        );
        let current = after.playback.as_ref().unwrap();
        assert_eq!(
            (
                current.generation,
                current.source_session,
                after.transport_epoch
            ),
            (generation, session, epoch),
            "paused={paused}, state={:?}, queue error={:?}, error={:?}, retirement={:?}",
            current.state, after.queues.persistence_error, after.error, after.queues.last_retirement
        );
        assert_eq!(after.playing, Some(id));
        assert_eq!(
            current.state,
            if paused {
                DeviceState::Paused
            } else {
                DeviceState::Playing
            }
        );
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        assert_eq!(
            simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.released)
                .collect::<Vec<_>>(),
            released_before
        );
        assert!(current.played_position_frames >= device.played_position_frames);
        assert!(current.submitted_content_frames >= device.submitted_content_frames);
        println!(
            "REVIEW paused={paused} list_artist=Original details_artist=Original now_playing_artist={:?} positions={}->{} session={session} generation={generation} epoch={epoch}",
            after.playing_artist, device.played_position_frames, current.played_position_frames
        );
        labels.push((paused, after.playing_artist.to_string()));
        finish(app);
        assert!(
            simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.released)
        );
    }
    assert!(
        labels.iter().all(|(_, artist)| artist == "Original"),
        "Current list and details use mapping 2 but Now Playing keeps old artist: {labels:?}"
    );
}
