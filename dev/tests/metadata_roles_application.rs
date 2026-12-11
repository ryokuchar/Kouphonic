//! Generated audio + original Application/SQL/decoder owners; simulated output only.
use super::*;
use crate::application::queues::QueueCommand;
use crate::collections::{
    CollectionId, CollectionMember, CollectionName, CollectionStamp, QueueId,
};
use crate::library_fields::{
    ARTIST_DISABLED, FieldId, FieldRegistry, LYRICS_DISABLED, NativeFamily, NativeSelector,
};

struct MetadataHarness {
    owner: Owner,
    app: Application,
    simulation: Arc<Simulation>,
    root: Sandbox,
    artist: FieldId,
    lyrics: FieldId,
}

#[test]
fn deep_review_configuration_only_apply_reloads_covered_lyrics_and_information() {
    let mut h = MetadataHarness::new("metadata-configure-only-current-display");
    h.named();
    h.send(Command::Play);
    h.playing(1);
    h.send(Command::Pause);
    h.wait(|h| h.owner.view.playback.as_ref().is_some_and(|p| p.state == DeviceState::Paused && p.worker_completed));
    h.lyrics_ready("Stored A");
    let lyrics = h.lyrics;
    h.save(|r| {
        r.materialize_information_roles();
        r.roles.information.as_mut().unwrap().fields[7] = Some(lyrics);
    });
    h.wait(|h| h.owner.view.metadata.information.as_ref().is_some_and(|info|
        info.values.iter().any(|v| v.field == lyrics && v.text.contains("Stored A"))));
    let before = h.owner.view.playback.as_ref().unwrap().clone();
    let original = std::fs::read(h.root.paths.root().join("a.wav")).unwrap();
    h.save(|r| r.fields.iter_mut().find(|f| f.id == lyrics).unwrap().selectors = Default::default());
    h.lyrics_ready("Stored A");
    h.reread();
    let progress = h.owner.view.metadata.refresh;
    assert_eq!(progress.refreshed_track, Some(TrackId::new(1).unwrap()));
    assert_eq!(progress.refreshed_lyrics_field, Some(lyrics));
    h.lyrics_ready("Sidecar A");
    h.wait(|h| h.owner.view.metadata.information.as_ref().is_some_and(|info|
        info.roles.fields[7] == Some(lyrics) && info.values.iter().all(|v| v.field != lyrics)));
    let after = h.owner.view.playback.as_ref().unwrap();
    assert_eq!((after.generation, after.source_session), (before.generation, before.source_session));
    assert_eq!(std::fs::read(h.root.paths.root().join("a.wav")).unwrap(), original);
    h.close();
}

#[test]
fn deep_review_pending_successful_empty_role_keeps_current_fallback_until_apply() {
    let mut h = MetadataHarness::new("metadata-pending-empty-current-display");
    h.named();
    h.send(Command::Play);
    h.playing(1);
    h.send(Command::Pause);
    h.wait(|h| h.owner.view.playback.as_ref().is_some_and(|p| p.state == DeviceState::Paused && p.worker_completed));
    h.save(|r| r.roles.lyrics = Some(FieldId::DATE));
    h.lyrics_ready("Sidecar A");
    let session = h.owner.view.playback.as_ref().unwrap().source_session;
    h.save(|r| r.fields.iter_mut().find(|f| f.id == FieldId::DATE).unwrap()
        .selectors[NativeFamily::RiffInfo.index()] = vec![NativeSelector::Text { key: "IART".into() }]);
    h.lyrics_ready("Sidecar A");
    h.reread();
    h.lyrics_ready("Stored A");
    assert_eq!(h.owner.view.playback.as_ref().unwrap().source_session, session);
    h.close();
}

#[test]
fn information_review_committed_summary_captured_details_and_acknowledged_roles() {
    let mut h=MetadataHarness::new("information-committed-capture");
    h.named();h.send(Command::Play);h.playing(1);h.send(Command::Pause);
    h.wait(|h|h.owner.view.playback.as_ref().is_some_and(|p|p.state==DeviceState::Paused));
    h.wait(|h|h.owner.view.metadata.information.as_ref().is_some_and(|i|i.track==TrackId::new(1).unwrap()));
    let before=h.owner.view.playback.as_ref().unwrap().clone();
    let target=h.owner.view.artwork_target.clone().unwrap();
    h.send(Command::MetadataCapture(target.clone()));
    h.wait(|h|h.owner.view.metadata.details.as_ref().is_some_and(|p|p.track==target.track));
    h.owner.view.selected=Some(TrackId::new(2).unwrap());h.owner.metadata_selection_changed();
    for _ in 0..20 {h.tick();}
    assert_eq!(h.owner.view.metadata.details.as_ref().unwrap().track,target.track);
    assert_eq!(h.owner.view.metadata.information.as_ref().unwrap().track,target.track);
    let reread=h.owner.view.metadata.refresh.request_id;
    h.save(|r|{r.materialize_information_roles();r.roles.information.as_mut().unwrap().fields[7]=Some(FieldId::TITLE);});
    h.wait(|h|h.owner.view.metadata.information.as_ref().is_some_and(|i|i.roles.fields[7]==Some(FieldId::TITLE)));
    let info=h.owner.view.metadata.information.as_ref().unwrap();
    assert!(info.values.iter().any(|v|v.field==FieldId::TITLE && v.text=="Title A"));
    assert_eq!(h.owner.view.metadata.refresh.request_id,reread);
    let after=h.owner.view.playback.as_ref().unwrap();assert_eq!((after.generation,after.source_session),(before.generation,before.source_session));
    let mut stale=target.as_ref().clone();stale.incarnation+=1;
    h.owner.capture_metadata(Arc::new(stale));assert!(h.owner.view.metadata.captured.is_none());assert!(h.owner.view.metadata.capture_reply.as_ref().is_some_and(|(_,ok)|!ok));
    h.send(Command::MetadataVisible(false));h.wait(|h|h.owner.view.metadata.captured.is_none());
    h.close();
}
impl MetadataHarness {
    fn new(label: &str) -> Self {
        let root = Sandbox::new(label);
        // Metadata composition uses simulated output and does not qualify DSP.
        // Capture a neutral profile explicitly instead of assuming that
        // disabling ReplayGain alone makes the evolving default profile neutral.
        let mut initial = Settings::default();
        let profile = initial.eq.active_profile_id;
        initial.eq = initial.eq.apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
            profile, mode: crate::eq_contract::ReplayGainMode::Disabled,
        }).unwrap().apply_action(&crate::eq_contract::ProfileAction::SetPreamp {
            profile, branch: crate::eq_contract::PreampBranch::WithoutGain,
            value: crate::eq_contract::PreampDb::new(0.0).unwrap(),
        }).unwrap();
        assert!(initial.eq.active_profile().unwrap().is_source_independent_passthrough());
        settings::save_settings(&root.paths, &initial).unwrap();
        let mut settings = settings::load_settings(&root.paths).unwrap();
        let mut registry = FieldRegistry::default();
        let artist = registry.add_custom("Application performer".into()).unwrap();
        let lyrics = registry.add_custom("Application lyrics".into()).unwrap();
        registry
            .fields
            .iter_mut()
            .find(|f| f.id == artist)
            .unwrap()
            .selectors[NativeFamily::RiffInfo.index()] =
            vec![NativeSelector::Text { key: "IPRD".into() }];
        registry
            .fields
            .iter_mut()
            .find(|f| f.id == lyrics)
            .unwrap()
            .selectors[NativeFamily::RiffInfo.index()] =
            vec![NativeSelector::Text { key: "IART".into() }];
        registry.roles.artist = Some(artist);
        registry.roles.lyrics = Some(lyrics);
        settings.metadata = settings::MetadataSettings::from_registry(registry).unwrap();
        settings::save_settings(&root.paths, &settings).unwrap();
        for (index, name) in ["A", "B", "C"].iter().enumerate() {
            let path = root
                .paths
                .root()
                .join(format!("{}.wav", name.to_ascii_lowercase()));
            wave(
                &path,
                &format!("Title {name}"),
                48000,
                2,
                16384 + index as u32,
            );
            // Fixture construction finishes before identification/import/pinning.
            let mut bytes = std::fs::read(&path).unwrap();
            let mut info = Vec::new();
            let stored = if label == "metadata-composed-external-switch" {
                format!("Stored {name}")
            } else {
                format!("[00:01.00]Stored {name}")
            };
            for (key, value) in [(b"IPRD", format!("Display {name}")), (b"IART", stored)] {
                let mut text = value.into_bytes();
                text.push(0);
                info.extend(key);
                info.extend((text.len() as u32).to_le_bytes());
                info.extend(&text);
                if text.len() % 2 != 0 {
                    info.push(0);
                }
            }
            assert_eq!(&bytes[36..40], b"LIST");
            let old = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
            bytes[40..44].copy_from_slice(&((old + info.len()) as u32).to_le_bytes());
            bytes.splice(44 + old..44 + old, info);
            let size = (bytes.len() - 8) as u32;
            bytes[4..8].copy_from_slice(&size.to_le_bytes());
            std::fs::write(&path, bytes).unwrap();
            std::fs::write(
                path.with_extension("lrc"),
                format!("[00:00.50]Sidecar {name}"),
            )
            .unwrap();
        }
        let mut owner = super::super::tests::owner(&root);
        owner.view.metadata.saved = Arc::new(settings.metadata.clone());
        owner.view.audio.session = settings::audio::AudioSession::new(settings.audio).unwrap();
        owner
            .initialize_eq_coordinator(settings.eq.clone())
            .unwrap();
        owner.enable_queue_boundary_runtime();
        owner.view.gain = 0.0;
        owner.view.presentation_ready = true;
        owner.query = Query::new("", Direction::Ascending).unwrap();
        owner.token = owner.library.select_query(owner.query.clone()).unwrap();
        owner.view.query_generation = owner.token.generation();
        let simulation = Arc::new(Simulation::default());
        simulation.buffer_frames.store(2048, Ordering::Release);
        let sink = simulation.clone();
        owner.playback_factory = Some(Box::new(move |engine, request| {
            create_playback(sink.clone(), engine, request)
        }));
        let app = Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        };
        let mut h = Self {
            owner,
            app,
            simulation,
            root,
            artist,
            lyrics,
        };
        h.wait(|h| h.owner.view.fields.actions_current());
        for name in ["a", "b", "c"] {
            h.send(Command::Import(
                h.root.paths.root().join(format!("{name}.wav")),
            ));
            let request = h.owner.library.import_progress().request_id;
            assert_ne!(request, 0);
            h.wait(|h| {
                let p = h.owner.library.import_progress();
                p.request_id == request && p.finished() && p.completion_fence
            });
            assert_eq!(h.owner.library.import_progress().errors, 0);
        }
        h.settle();
        h
    }
    fn tick(&mut self) {
        self.owner.refresh_playback_snapshot();
        self.owner.queue_restart_tick();
        for _ in 0..8 {
            if let Some(result) = self.owner.library.try_result() {
                self.owner.result(result);
            }
        }
        let prepared = self.owner.preparation.results.lock().unwrap().take();
        if let Some(p) = prepared {
            self.owner.prepared(p);
        }
        self.owner.poll_retirement();
        self.owner.retries();
        self.owner.eq_tick();
        self.owner.collection_tick();
        self.owner.refresh_playback_snapshot();
        self.owner.metadata_tick();
        self.owner.lyrics_tick();
        self.owner.publish();
        let v = self.app.snapshot().unwrap();
        if let Some(track) = v.playing {
            if let Some(registry) = &v.fields.registry {
                let name = match track.get() {
                    1 => "A",
                    2 => "B",
                    3 => "C",
                    _ => panic!("unexpected generated track"),
                };
                let expected = match registry.roles.artist {
                    None => ARTIST_DISABLED.into(),
                    Some(id) if id == self.artist => format!("Display {name}"),
                    Some(FieldId::TITLE) => format!("Title {name}"),
                    _ => String::new(),
                };
                assert!(
                    v.playing_artist.is_empty() || v.playing_artist.as_ref() == expected,
                    "Incorrect published artist: {:?}, expected {:?}",
                    v.playing_artist,
                    expected
                );
            }
        }
    }
    #[track_caller]
    fn wait(&mut self, mut predicate: impl FnMut(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            self.tick();
            if predicate(self) {
                return;
            }
            assert!(
                Instant::now() < end,
                "Metadata composition timeout: {:?}",
                self.owner.view
            );
            thread::yield_now();
        }
    }
    fn settle(&mut self) {
        self.wait(|h| !h.owner.view.queues.busy);
    }
    fn send(&mut self, command: Command) {
        self.app.admit_command(command, true).unwrap();
        loop {
            let next = self.owner.shared.commands.lock().unwrap().pop_front();
            let Some((action, command)) = next else {
                break;
            };
            self.owner.process_command(action, command);
        }
    }
    fn queue(&mut self, command: QueueCommand) {
        self.send(Command::Queue(command));
        self.settle();
    }
    fn stamp(&self, id: QueueId) -> CollectionStamp {
        self.owner
            .view
            .queues
            .rows
            .iter()
            .find(|r| r.stamp.id == CollectionId::Queue(id))
            .unwrap()
            .stamp
    }
    fn named(&mut self) -> QueueId {
        self.queue(QueueCommand::Create(
            CollectionName::new("Generated metadata queue").unwrap(),
        ));
        let id = match self
            .owner
            .view
            .queues
            .rows
            .iter()
            .find(|r| r.name.as_ref() == "Generated metadata queue")
            .unwrap()
            .stamp
            .id
        {
            CollectionId::Queue(id) => id,
            _ => panic!(),
        };
        for i in 1..=3 {
            self.queue(QueueCommand::Append {
                stamp: self.stamp(id),
                track: TrackId::new(i).unwrap(),
            });
            self.queue(QueueCommand::Refresh);
        }
        self.queue(QueueCommand::Select(id));
        id
    }
    fn playing(&mut self, track: i64) {
        self.wait(|h| {
            h.owner.view.playing == Some(TrackId::new(track).unwrap())
                && h.owner.view.playback.as_ref().is_some_and(|p| {
                    p.source_session > 0
                        && matches!(p.state, DeviceState::Playing | DeviceState::Draining)
                })
        });
    }
    fn save(&mut self, edit: impl FnOnce(&mut FieldRegistry)) {
        self.wait(|h| h.owner.view.fields.actions_current());
        let baseline = self.owner.view.metadata.saved.registry().unwrap();
        let mut draft = baseline.clone();
        edit(&mut draft);
        let request = self.app.allocate_settings_request().unwrap();
        let proof = self.owner.view.fields.action_proof().unwrap();
        self.app
            .try_save_fields_with_proof(draft, baseline, request, proof)
            .unwrap();
        self.wait(|h| {
            h.owner.view.metadata.save_request == request
                && !h.owner.view.metadata.save_pending
                && h.owner.view.fields.actions_current()
        });
        assert!(
            self.owner.view.metadata.save_durable,
            "{}",
            self.owner.view.metadata.save_message
        );
    }
    fn artist_ready(&mut self, text: &str) {
        self.wait(|h| h.owner.view.playing_artist.as_ref() == text);
    }
    fn lyrics_ready(&mut self, text: &str) {
        self.wait(|h| {
            h.owner
                .view
                .lyrics
                .payload
                .as_ref()
                .is_some_and(|p| p.document.rows.iter().any(|r| r.text == text))
        });
    }
    fn reread(&mut self) {
        self.wait(|h| {
            h.owner
                .view
                .library_read
                .pending_fields
                .is_some_and(|n| n > 0)
        });
        let old = self.owner.view.metadata.refresh.request_id;
        self.send(Command::LibraryRead(
            crate::application::library_maintenance::LibraryReadIntent::ApplyPending(
                self.owner.view.library_read.pending_token,
            ),
        ));
        self.wait(|h| {
            let progress = h.owner.view.metadata.refresh;
            progress.request_id != old && progress.retired && progress.finished()
        });
        assert_eq!(self.owner.view.metadata.refresh.errors, 0);
    }
    fn close(mut self) {
        self.owner.shared.closing.store(true, Ordering::Release);
        self.owner.run();
        assert!(
            self.owner.view.shutdown_error.is_none(),
            "{:?}",
            self.owner.view.shutdown_error
        );
    }
}

#[test]
fn metadata_composed_artist_initial_temporary_manual_and_eof_handoffs() {
    let mut h = MetadataHarness::new("metadata-composed-artist-handoffs");
    h.owner.view.selected = Some(TrackId::new(1).unwrap());
    h.send(Command::Play);
    h.playing(1);
    h.artist_ready("Display A");
    assert!(h.owner.view.queues.rows.iter().any(|r| r.temporary));
    h.send(Command::Stop);
    h.settle();
    let id = h.named();
    h.send(Command::Play);
    h.playing(1);
    h.artist_ready("Display A");
    h.send(Command::Next);
    h.playing(2);
    h.artist_ready("Display B");
    let stamp = h.stamp(id);
    h.queue(QueueCommand::PlayMember {
        stamp,
        member: CollectionMember {
            track: TrackId::new(1).unwrap(),
            ordinal: 0,
        },
    });
    h.playing(1);
    h.wait(|h| {
        h.simulation.credit.store(128, Ordering::Release);
        h.owner.view.playing == Some(TrackId::new(2).unwrap())
    });
    h.simulation.credit.store(0, Ordering::Release);
    h.artist_ready("Display B");
    h.close();
}

#[test]
fn continuity_configured_artist_survives_transport_refresh_and_clears_empty_role() {
    let mut h = MetadataHarness::new("continuity-configured-artist");
    h.named();
    h.send(Command::Play);
    h.playing(1);
    h.artist_ready("Display A");
    h.wait(|h| {
        h.simulation.credit.store(128, Ordering::Release);
        h.owner
            .view
            .queues
            .current
            .is_some_and(|member| member.track == TrackId::new(1).unwrap())
    });
    h.simulation.credit.store(0, Ordering::Release);
    for stopped in [false, true] {
        h.send(if stopped {
            Command::Stop
        } else {
            Command::Pause
        });
        h.settle();
        let expected_state = if stopped {
            DeviceState::Stopped
        } else {
            DeviceState::Paused
        };
        h.wait(|h| {
            h.owner
                .view
                .playback
                .as_ref()
                .is_some_and(|p| p.state == expected_state && p.worker_completed)
        });
        assert_eq!(h.owner.view.playing_artist.as_ref(), "Display A");
        h.send(Command::Play);
        let mut observed = 0;
        h.wait(|h| {
            observed += 1;
            assert_eq!(
                h.owner.view.playing_artist.as_ref(),
                "Display A",
                "Configured same-source text must survive every published start frame"
            );
            !h.owner.view.queues.busy
                && h.owner
                    .view
                    .playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Playing)
        });
        assert!(observed > 1);
        h.wait(|h| {
            h.simulation.credit.store(128, Ordering::Release);
            h.owner
                .view
                .queues
                .current
                .is_some_and(|member| member.track == TrackId::new(1).unwrap())
        });
        h.simulation.credit.store(0, Ordering::Release);
    }
    // IPRD also populates the default Album field in this WAV fixture. Date has
    // no input tag, so it is the independent authoritative-empty control.
    h.save(|r| r.roles.artist = Some(FieldId::DATE));
    h.artist_ready("");
    for _ in 0..20 {
        h.tick();
        assert!(
            h.owner.view.playing_artist.is_empty(),
            "Authoritative empty must replace the previous configured text"
        );
    }
    h.save(|r| r.roles.artist = None);
    h.artist_ready(ARTIST_DISABLED);
    h.close();
}

#[test]
fn metadata_composed_artist_live_role_and_null_keep_playback_session() {
    let mut h = MetadataHarness::new("metadata-composed-artist-role");
    h.named();
    h.send(Command::Play);
    h.playing(1);
    h.artist_ready("Display A");
    h.send(Command::Pause);
    h.wait(|h| {
        h.owner
            .view
            .playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Paused && p.worker_completed)
    });
    let before = h.owner.view.playback.as_ref().unwrap().clone();
    let stamp = h.owner.view.fields.stamp;
    let reread = h.owner.view.metadata.refresh.request_id;
    h.save(|r| r.roles.artist = Some(FieldId::TITLE));
    h.artist_ready("Title A");
    h.save(|r| r.roles.artist = None);
    h.artist_ready(ARTIST_DISABLED);
    let artist = h.artist;
    h.save(|r| r.roles.artist = Some(artist));
    h.artist_ready("Display A");
    let after = h.owner.view.playback.as_ref().unwrap();
    assert_eq!(
        (after.generation, after.source_session),
        (before.generation, before.source_session)
    );
    assert_eq!(h.owner.view.fields.stamp, stamp);
    assert_eq!(h.owner.view.metadata.refresh.request_id, reread);
    h.close();
}

fn lyric_policy_race(publish: bool) {
    let mut h = MetadataHarness::new(if publish {
        "metadata-composed-publish-race"
    } else {
        "metadata-composed-read-race"
    });
    h.named();
    h.send(Command::Play);
    h.playing(1);
    h.lyrics_ready("Stored A");
    let old = h.owner.view.lyrics.identity.unwrap();
    let old_payload = h.owner.view.lyrics.payload.clone().unwrap();
    let cue = old_payload.document.cues[0];
    let stale = crate::lyrics_contract::CueAction {
        document: old,
        generation: h.owner.view.playback.as_ref().unwrap().generation,
        cue_id: cue.id,
        effective_ms: cue.effective_ms,
    };
    let before = h.owner.view.playback.as_ref().unwrap().clone();
    let gate = if publish {
        h.owner.lyrics.publish_gate.clone()
    } else {
        h.owner.lyrics.read_gate.clone()
    };
    let held = gate.arm();
    h.save(|r| r.roles.lyrics = Some(FieldId::LYRICS));
    h.wait(|_| gate.reached.load(Ordering::Acquire));
    h.save(|r| r.roles.lyrics = None);
    assert!(h.owner.view.lyrics.payload.is_none());
    assert!(h.owner.view.lyrics.identity.is_none());
    assert_eq!(h.owner.view.lyrics.message.as_ref(), LYRICS_DISABLED);
    assert!(!h.owner.lyric_action_current(stale));
    let lyrics = h.lyrics;
    h.save(|r| r.roles.lyrics = Some(lyrics));
    let fresh = h.owner.view.lyrics.identity.unwrap();
    assert_ne!(fresh, old);
    drop(held);
    h.lyrics_ready("Stored A");
    assert_eq!(h.owner.view.lyrics.identity, Some(fresh));
    assert!(!h.owner.lyric_action_current(stale));
    assert!(
        h.owner
            .view
            .lyrics
            .payload
            .as_ref()
            .unwrap()
            .document
            .rows
            .iter()
            .all(|r| r.text != "Sidecar A")
    );
    let after = h.owner.view.playback.as_ref().unwrap();
    assert_eq!(
        (after.generation, after.source_session),
        (before.generation, before.source_session)
    );
    drop(old_payload);
    assert_eq!(h.owner.view.lyrics.budget.used(), 4 * 1024 * 1024);
    h.close();
}
#[test]
fn metadata_composed_lyrics_null_reenable_while_read_is_held() {
    lyric_policy_race(false);
}
#[test]
fn metadata_composed_lyrics_null_reenable_after_final_sql_reply() {
    lyric_policy_race(true);
}

#[test]
fn metadata_composed_lyrics_external_switch_preserves_selected_plain_priority() {
    let mut h = MetadataHarness::new("metadata-composed-external-switch");
    h.named();
    h.send(Command::Play);
    h.playing(1);
    h.lyrics_ready("Stored A");
    h.save(|r| r.roles.same_folder_lyrics = false);
    h.lyrics_ready("Stored A");
    h.save(|r| r.roles.lyrics = Some(FieldId::LYRICS));
    h.wait(|h| !h.owner.view.lyrics.loading && h.owner.view.lyrics.payload.is_none());
    h.save(|r| r.roles.same_folder_lyrics = true);
    h.lyrics_ready("Sidecar A");
    h.close();
}

#[test]
fn metadata_composed_reread_reloads_only_the_selected_lyrics_field() {
    let mut h = MetadataHarness::new("metadata-composed-scoped-reread");
    h.named();
    h.send(Command::Play);
    h.playing(1);
    h.lyrics_ready("Stored A");
    let before = h.owner.view.playback.as_ref().unwrap().clone();
    let artist = h.artist;
    h.save(|r| {
        r.fields
            .iter_mut()
            .find(|f| f.id == artist)
            .unwrap()
            .selectors[NativeFamily::RiffInfo.index()]
        .push(NativeSelector::Text { key: "INAM".into() });
    });
    // A mapping Save replaces the incompatible registry and can retire the old
    // document. Isolate the subsequent scoped reread from that Save boundary.
    h.lyrics_ready("Stored A");
    let identity = h.owner.view.lyrics.identity;
    let payload = h.owner.view.lyrics.payload.clone().unwrap();
    h.reread();
    assert_eq!(h.owner.view.metadata.refresh.refreshed_lyrics_field, None);
    assert_eq!(h.owner.view.lyrics.identity, identity);
    assert!(Arc::ptr_eq(
        h.owner.view.lyrics.payload.as_ref().unwrap(),
        &payload
    ));
    drop(payload);
    let lyrics = h.lyrics;
    h.save(|r| {
        r.fields
            .iter_mut()
            .find(|f| f.id == lyrics)
            .unwrap()
            .selectors[NativeFamily::RiffInfo.index()] =
            vec![NativeSelector::Text { key: "IPRD".into() }];
    });
    h.lyrics_ready("Stored A");
    let before_selected_read = h.owner.view.lyrics.identity;
    h.reread();
    assert_eq!(
        h.owner.view.metadata.refresh.refreshed_lyrics_field,
        Some(lyrics)
    );
    h.lyrics_ready("Display A");
    assert_ne!(h.owner.view.lyrics.identity, before_selected_read);
    let after = h.owner.view.playback.as_ref().unwrap();
    assert_eq!(
        (after.generation, after.source_session),
        (before.generation, before.source_session)
    );
    h.close();
}
