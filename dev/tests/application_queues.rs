//! Production application owner + actual collection worker/provider/admission;
//! generated WAV and deterministic output, never a physical device.
#[path = "playback_restore_review.rs"]
mod playback_restore_review;
use super::*;
use crate::{collections::SnapshotOutcome, test_support::Sandbox};
use std::{fs, time::Instant};
#[path = "application_boundary_runtime.rs"]
mod boundary_runtime_tests;
#[cfg(not(feature = "application-queue-tests"))]
#[path = "application_checkpoint_availability.rs"]
mod checkpoint_availability;
#[path = "application_checkpoint_position.rs"]
mod checkpoint_position;
#[path = "application_continuation.rs"]
mod continuation_tests;
#[path = "application_queue_seek.rs"]
mod queue_seek_tests;
#[path = "application_source_disposition.rs"]
mod source_disposition;
#[path = "support/eq_startup_output_20261023.rs"]
mod startup_output;
#[path = "application_successor_presentation.rs"]
mod successor_presentation;
#[path = "application_tuple_notice.rs"]
mod tuple_notice;
#[path = "queue_snapshot_owners.rs"]
mod snapshot_owners;

#[path = "queue_dispatch.rs"]
mod dispatch;
#[path = "media_admission_review.rs"]
mod media_admission_review;

#[test]
fn queue_persistence_new_request_survives_older_checkpoint_acknowledgment() {
    let mut h = Harness::new();
    h.row(1);
    h.send(Command::Pause);
    h.settle();
    h.owner.queue_checkpoint_later();
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(reply.result().unwrap(), S::Done));
    // The original write has completed in SQL, but its acknowledgment has not
    // reached this owner. A newer request still needs its own checkpoint.
    h.owner.queue_checkpoint_later();
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert!(h.owner.queues.checkpoint_due, "an older acknowledgment erased newer work");
    h.settle();
    assert!(!h.owner.queues.checkpoint_due);
    h.close();
}

#[test]
fn queue_persistence_late_checkpoint_after_library_failure_releases_original_reply() {
    let mut h = Harness::new();
    h.row(1);
    h.send(Command::Pause);
    h.settle();
    h.owner.queue_checkpoint_later();
    let (request, phase) = until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), request);
    assert!(matches!(reply.result().unwrap(), S::Done));
    let error: Arc<str> = "Generated fatal library failure after a committed checkpoint".into();
    h.owner.library_terminated(error.clone());
    assert!(h.owner.queues.job.is_none());
    assert_eq!(h.owner.queues.waiting, Some((request, phase)));

    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert!(h.owner.queues.waiting.is_none());
    assert_eq!(h.owner.view.state, ApplicationState::Error);
    assert_eq!(h.owner.view.library_failure.as_ref(), Some(&error));
    assert_eq!(h.owner.view.queues.persistence_error.as_ref(), Some(&error));
    h.close();
}

#[test]
fn queue_persistence_new_request_before_dispatch_retains_followup() {
    let mut h = Harness::new();
    h.row(1);
    h.send(Command::Pause);
    h.settle();
    let snapshot = h.state();
    let cursor = h.owner.queue_checkpoint_cursor(&snapshot).unwrap();
    h.owner.queue_start_job(h.owner.action, Intent::Checkpoint);
    h.owner.queues.job.as_mut().unwrap().old = Some(cursor);
    h.owner.queues.phase = Phase::Checkpoint;
    h.owner.queue_checkpoint_later();
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
    });
    assert!(h.owner.queues.checkpoint_due, "new work predates dispatch but postdates capture");
    let first = h.owner.queues.sequence;
    h.settle();
    assert!(h.owner.queues.sequence > first, "a fresh capture must acknowledge the newer request");
    assert!(!h.owner.queues.checkpoint_due);
    h.close();
}

#[test]
fn queue_persistence_unchanged_timer_skips_work_but_explicit_seek_and_close_persist() {
    let mut h = Harness::new();
    h.row(1);
    h.send(Command::Pause);
    h.settle();
    h.owner.queue_checkpoint_later();
    let observation = until(|| {
        h.tick();
        h.owner.queues.checkpoint_observation
    });
    h.settle();
    let operation = h.owner.queues.sequence;
    for _ in 0..3 {
        h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
        h.tick();
        assert_eq!(h.owner.queues.sequence, operation);
        assert!(h.owner.queues.waiting.is_none());
        assert_eq!(h.owner.queues.checkpoint_observation, Some(observation));
    }
    // An explicit request at the identical observation still reaches SQL.
    h.owner.queue_checkpoint_later();
    until(|| {
        h.tick();
        (h.owner.queues.sequence > operation && !h.owner.queues.checkpoint_due
            && h.owner.queues.phase == Phase::Idle).then_some(())
    });
    assert!(h.owner.queues.sequence > operation);
    let snapshot = h.state();
    h.send(Command::Seek {
        seconds: 0.5,
        track: TrackId::new(1).unwrap(),
        generation: snapshot.generation,
        source_session: snapshot.source_session,
    });
    until(|| {
        h.tick();
        h.owner.queues.checkpoint_observation
            .filter(|observation| observation.frame == 24000)
    });
    h.settle();
    let stamp = h.owner.queues.active.unwrap();
    let saved = h.sql(R::Cursor(stamp), |r| match r {
        S::Cursor(cursor) => cursor.clone().unwrap(),
        _ => panic!("checkpoint cursor response expected"),
    });
    assert_eq!(saved.consumed_frames, 24000);
    let root = h.preserve();
    let mut restored = Harness::reopen(root);
    assert_eq!(restored.state().position_frames, 24000);
    restored.close();
}

#[test]
fn queue_persistence_changed_observation_requires_timed_write() {
    let mut h = Harness::new();
    h.row(1);
    h.send(Command::Pause);
    h.settle();
    h.owner.queue_checkpoint_later();
    until(|| {
        h.tick();
        h.owner.queues.checkpoint_observation
    });
    h.settle();
    for coordinate in 0..5 {
        let mut memo = h.owner.queues.checkpoint_observation.unwrap();
        match coordinate {
            0 => memo.stamp.library_revision += 1,
            1 => memo.track = TrackId::new(2).unwrap(),
            2 => memo.generation += 1,
            3 => memo.source_session += 1,
            4 => memo.frame += 1,
            _ => unreachable!(),
        }
        // Poison only this non-authoritative memo. A mismatch must perform the
        // real checkpoint; it must not manufacture a new source or cursor.
        h.owner.queues.checkpoint_observation = Some(memo);
        let operation = h.owner.queues.sequence;
        h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
        until(|| {
            h.tick();
            h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
        });
        assert!(h.owner.queues.sequence > operation);
        assert!(!h.owner.queues.checkpoint_due);
        h.settle();
        assert_ne!(h.owner.queues.checkpoint_observation, Some(memo));
    }
    h.close();
}

// Compile the actual QueueDisplay with its leaf Slint row type and real private
// SQL fixtures, without pulling unrelated in-progress root interaction wiring.
#[cfg(feature = "application-queue-tests")]
#[path = "support/queue_projection_bridge.rs"]
mod queue_projection_bridge;

struct Harness {
    app: Application,
    owner: Owner,
    simulation: Arc<correction_tests::Simulation>,
    _root: Sandbox,
}

#[test]
fn same_unconsumed_row_preserves_output_while_its_checkpoint_reply_is_held() {
    let mut h = Harness::new();
    h.row(1);
    let track = TrackId::new(1).unwrap();
    let output = until(|| {
        h.tick();
        let snapshot = h.state();
        (snapshot.state == DeviceState::Playing).then_some(snapshot)
    });
    assert_eq!(output.played_position_frames, 0);

    h.owner.queue_checkpoint_later();
    let (request, phase) = until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), request);
    assert!(matches!(reply.result().unwrap(), S::Done));
    let original = h.owner.queues.sequence;
    assert!(h.owner.queues.job.as_ref().unwrap().member.is_none());

    h.owner.queue_activate(track);
    assert!(h.owner.queues.commands.is_empty());
    assert_eq!(h.owner.queues.waiting, Some((request, phase)));
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.settle();
    assert_eq!(h.owner.queues.sequence, original);
    assert_eq!(h.state().generation, output.generation);
    h.close();
}

#[test]
fn same_unconsumed_row_preserves_output_and_retires_old_successor_speculation() {
    let mut h = Harness::new();
    h.row(1);
    let track = TrackId::new(1).unwrap();
    let output = until(|| {
        h.tick();
        let snapshot = h.state();
        (snapshot.state == DeviceState::Playing).then_some(snapshot)
    });
    assert_eq!(output.played_position_frames, 0);
    h.settle();

    let prior = h.owner.action;
    h.owner.queue_start_job(prior, Intent::Successor);
    let (request, phase) = until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::State)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), request);
    assert!(matches!(reply.result().unwrap(), S::State(_)));

    let current = prior + 1;
    h.owner.shared.latest_action.store(current, Ordering::Release);
    h.owner.action = current;
    h.owner.queue_activate(track);
    assert!(h.owner.queues.commands.is_empty());
    assert_eq!(h.owner.queues.waiting, Some((request, phase)));
    assert_eq!(h.owner.queues.job.as_ref().unwrap().action, prior);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(h.owner.queues.phase, Phase::Done);
    h.settle();
    assert_eq!(h.state().generation, output.generation);
    h.close();
}

#[test]
fn application_queues_preparation_fences_original_registration_only_after_admission() {
    use crate::playback::typed_transport::boundary;
    let mut h = Harness::new();
    let session = Arc::new(boundary::Session::new().unwrap());
    session.gate.authorize(1).unwrap();
    let action = h.owner.shared.latest_action.load(Ordering::Acquire);
    let token = h
        .owner
        .shared
        .register_active_boundary(991, action, &session, session.gate.snapshot())
        .unwrap();
    let intent = h
        .app
        .begin_queue_preparation(PreparedDestination::Temporary)
        .unwrap();
    assert_eq!(
        h.owner.shared.latest_action.load(Ordering::Acquire),
        intent.ticket().0
    );
    assert_eq!(session.gate.snapshot().state(), boundary::State::Ineligible);
    assert_eq!(session.gate.snapshot().authorization(), 2);
    assert!(
        session.gate.try_commit(1).is_err(),
        "the third original action store is fenced before return"
    );
    h.drain_commands();
    h.app.finish_retired_queue_preparation(intent).unwrap();
    h.drain_commands();
    h.settle();
    assert!(
        h.owner
            .shared
            .retire_active_boundary(token, 991, action, &session)
    );
    h.close();
}

#[test]
fn application_queues_member_play_exact_zero_without_replacing_selected_queue() {
    for origin in 0..3 {
        let mut h = Harness::new();
        let id = h.create("Member activation", Some(1));
        for track in [2, 3] {
            h.queue(QueueCommand::Append {
                stamp: h.stamp(id),
                track: TrackId::new(track).unwrap(),
            });
        }
        h.queue(QueueCommand::Select(id));
        h.send(Command::Play);
        h.settle();
        if origin == 2 {
            until(|| {
                h.simulation.credit.store(128, Ordering::Release);
                h.tick();
                (h.state().state == DeviceState::Ended).then_some(())
            });
        } else {
            until(|| {
                h.simulation.credit.store(128, Ordering::Release);
                h.tick();
                (h.state().played_position_frames > 0).then_some(())
            });
            if origin == 1 {
                h.send(Command::Pause);
                h.settle();
            }
        }
        h.simulation.credit.store(0, Ordering::Release);
        h.settle();
        let stamp = h.stamp(id);
        let preferences = h.owner.saved_playback_preferences();
        let queues = h.owner.view.queues.rows.len();
        // First, middle, last and same-current activation all use exact members.
        for track in [1, 2, 3, 3] {
            h.queue(QueueCommand::PlayMember {
                stamp,
                member: CollectionMember {
                    track: TrackId::new(track).unwrap(),
                    ordinal: (track - 1) as u64,
                },
            });
            let state = h.state();
            assert_eq!(
                state.state,
                DeviceState::Playing,
                "origin={origin} track={track}"
            );
            assert_eq!(state.position_frames, 0);
            assert_eq!(h.owner.view.queues.selected, Some(id));
            assert_eq!(
                h.owner.view.queues.target,
                Some(TrackId::new(track).unwrap())
            );
            assert_eq!(h.stamp(id), stamp);
            assert_eq!(h.owner.view.queues.rows.len(), queues);
            assert_eq!(h.owner.saved_playback_preferences(), preferences);
            assert!(
                h.owner.queues.current.is_none(),
                "Admission cannot invent consumption"
            );
            assert_eq!(
                h.owner.view.queues.acknowledgment.unwrap().outcome,
                QueueOutcome::Completed
            );
        }
        h.close();
    }
}

#[test]
fn application_queues_member_play_rejects_stale_capture_without_neighbor_fallback() {
    for invalid in 0..3 {
        let mut h = Harness::new();
        let id = h.create("Member rejection", Some(1));
        h.queue(QueueCommand::Append {
            stamp: h.stamp(id),
            track: TrackId::new(2).unwrap(),
        });
        h.queue(QueueCommand::Select(id));
        h.send(Command::Play);
        h.settle();
        let mut stamp = h.stamp(id);
        let mut member = CollectionMember {
            track: TrackId::new(2).unwrap(),
            ordinal: 1,
        };
        match invalid {
            0 => member.ordinal = 0,
            1 => stamp.revision += 1,
            _ => stamp.id = CollectionId::Queue(QueueId::new(id.get() + 100).unwrap()),
        }
        h.send(Command::Queue(QueueCommand::PlayMember { stamp, member }));
        h.settle();
        assert_eq!(h.owner.view.queues.selected, Some(id));
        assert_ne!(h.state().state, DeviceState::Playing);
        assert!(h.owner.view.queues.target.is_none());
        assert!(
            !h.owner.queues.halted,
            "A stale row is not terminal SQL failure"
        );
        assert_eq!(
            h.owner.view.queues.acknowledgment.unwrap().outcome,
            QueueOutcome::Failed
        );
        h.close();
    }
}

#[test]
fn application_queues_member_play_sql_race_rejects_without_poisoning_fresh_intent() {
    let mut h = Harness::new();
    let id = h.create("Member SQL race", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    let stamp = h.stamp(id);
    let member = CollectionMember {
        track: TrackId::new(2).unwrap(),
        ordinal: 1,
    };
    h.send(Command::Queue(QueueCommand::PlayMember { stamp, member }));
    // Reach the actual post-retirement validator and drain its held read reply.
    // Then use the same SQL owner to change membership and revalidate that exact
    // captured tuple. Only a read is repeated; no mutation or owner is replayed.
    let original = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, phase)| *phase == Phase::Ordinal)
    });
    let old_reply = until(|| h.owner.library.poll_collection());
    assert_eq!(old_reply.request_id(), original.0);
    drop(old_reply);
    h.owner.queues.waiting = None;
    h.sql(
        R::RemoveOne {
            stamp,
            track: member.track,
        },
        |_| (),
    );
    let request = h.owner.next_request();
    h.owner
        .library
        .try_collection(
            request,
            R::Ordinal {
                stamp,
                track: member.track,
            },
            Default::default(),
        )
        .unwrap();
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), request);
    assert!(
        reply.result().is_err(),
        "The real SQL owner rejects old content authority"
    );
    h.owner.queue_response(Phase::Ordinal, reply.result());
    drop(reply);
    h.settle();
    assert!(!h.owner.queues.halted);
    assert_eq!(
        h.owner.view.queues.acknowledgment.unwrap().outcome,
        QueueOutcome::Failed
    );
    assert!(h.owner.view.queues.target.is_none());
    h.queue(QueueCommand::PlayMember {
        stamp: h.stamp(id),
        member: CollectionMember {
            track: TrackId::new(1).unwrap(),
            ordinal: 0,
        },
    });
    assert_eq!(h.state().state, DeviceState::Playing);
    assert_eq!(h.state().position_frames, 0);
    assert_eq!(h.owner.view.queues.selected, Some(id));
    h.close();
}
impl Harness {
    fn new() -> Self {
        Self::with_default_processing(false)
    }
    fn with_passthrough() -> Self {
        Self::with_passthrough_frames(48000)
    }
    fn with_passthrough_frames(frames: u32) -> Self {
        use crate::eq_contract as c;
        let mut h = Self::with_fixture_frames(false, false, frames, None);
        let saved = &h.owner.view.eq.saved;
        // Disabled ReplayGain still leaves the no-gain preamp audible.
        // Same-output handoff fixtures require full passthrough.
        let neutral = saved
            .apply_action(&c::ProfileAction::SetPreamp {
                profile: saved.active_profile_id,
                branch: c::PreampBranch::WithoutGain,
                value: c::PreampDb::new(0.0).unwrap(),
            })
            .unwrap();
        assert!(neutral.active_profile().unwrap().is_source_independent_passthrough());
        h.owner.initialize_eq_coordinator(neutral).unwrap();
        h
    }
    fn with_default_processing(default_processing: bool) -> Self {
        Self::with_fixture(default_processing, false)
    }
    fn with_fixture(default_processing: bool, long_native_rate: bool) -> Self {
        Self::with_fixture_frames(default_processing, long_native_rate, 48000, None)
    }
    fn with_fixture_frames(
        default_processing: bool,
        long_native_rate: bool,
        first_frames: u32,
        output_clock: Option<Arc<crate::application::startup_probe::Scenario>>,
    ) -> Self {
        let root = Sandbox::new("application-queues");
        let mut owner = tests::owner(&root);
        let document = crate::eq_contract::EqDocument::default();
        let neutral = document
            .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
                profile: document.active_profile_id,
                mode: crate::eq_contract::ReplayGainMode::Disabled,
            })
            .unwrap();
        owner
            .initialize_eq_coordinator(if default_processing {
                document
            } else {
                neutral
            })
            .unwrap();
        owner.view.gain = 0.0;
        let simulation = Arc::new(correction_tests::Simulation::default());
        let sink = simulation.clone();
        owner.playback_factory = Some(Box::new(move |engine, request| {
            if default_processing {
                let output_clock = output_clock.clone();
                DevicePlayback::with_output_factory(
                    engine,
                    request.endpoint,
                    Box::new(move |_, generation| {
                        let (_, signals) =
                            crate::platform::output_events::Factory::new(None, generation)?;
                        Ok((
                            crate::platform::output_events::Factory::wrap(
                                startup_output::Factory {
                                    generation,
                                    wake: signals.output.clone(),
                                    scenario: output_clock.clone(),
                                    endpoint: "{0.0.0.00000000}.{358b1b1e-4bd2-417c-b141-a41814a7e357}",
                                },
                            ),
                            signals,
                        ))
                    }),
                )
            } else {
                correction_tests::create_playback(sink.clone(), engine, request)
            }
        }));
        for i in 1..=3 {
            let path = root.paths.root().join(format!("generated-{i}.wav"));
            if long_native_rate && i == 1 {
                // Generated seekable 30:02 PCM16/stereo at the exact native rate.
                // Sparse-style file extension avoids materializing 317 MB in RAM.
                use std::io::Write as _;
                let frames = 79_468_200u32;
                let mut header = b"RIFF".to_vec();
                header.extend((36 + frames * 4).to_le_bytes());
                header.extend(b"WAVEfmt ");
                header.extend(16u32.to_le_bytes());
                header.extend(1u16.to_le_bytes());
                header.extend(2u16.to_le_bytes());
                header.extend(44100u32.to_le_bytes());
                header.extend(176400u32.to_le_bytes());
                header.extend(4u16.to_le_bytes());
                header.extend(16u16.to_le_bytes());
                header.extend(b"data");
                header.extend((frames * 4).to_le_bytes());
                let mut file = fs::File::create(&path).unwrap();
                file.write_all(&header).unwrap();
                file.set_len(44 + u64::from(frames) * 4).unwrap();
            } else if default_processing {
                // Signed PCM16 at the native checkpoint's 44.1 kHz / 1.25 s,
                // converted to the adopted 48 kHz Shared output geometry.
                let mut bytes = b"RIFF".to_vec();
                bytes.extend((36 + 55125u32 * 4).to_le_bytes());
                bytes.extend(b"WAVEfmt ");
                bytes.extend(16u32.to_le_bytes());
                bytes.extend(1u16.to_le_bytes());
                bytes.extend(2u16.to_le_bytes());
                bytes.extend(44100u32.to_le_bytes());
                bytes.extend(176400u32.to_le_bytes());
                bytes.extend(4u16.to_le_bytes());
                bytes.extend(16u16.to_le_bytes());
                bytes.extend(b"data");
                bytes.extend((55125u32 * 4).to_le_bytes());
                bytes.resize(44 + 55125 * 4, 0);
                fs::write(&path, bytes).unwrap();
            } else {
                wave(&path, if i == 1 { first_frames } else { 48000 });
            }
            let request = owner.library.try_import(&path).unwrap();
            until(|| {
                while owner.library.try_result().is_some() {}
                let p = owner.library.import_progress();
                (p.request_id == request && p.finished() && p.completion_fence).then_some(())
            });
        }
        let mut h = Self {
            app: Application {
                shared: owner.shared.clone(),
                owner: std::sync::Mutex::new((None, false)),
            },
            owner,
            simulation,
            _root: root,
        };
        h.settle();
        h
    }
    fn tick(&mut self) {
        self.owner.refresh_playback_snapshot();
        self.owner.queue_restart_tick();
        for _ in 0..4 {
            if let Some(r) = self.owner.library.try_result() {
                self.owner.result(r);
            }
        }
        let prepared = self.owner.preparation.results.lock().unwrap().take();
        if let Some(p) = prepared {
            self.owner.prepared(p);
        }
        self.owner.retries();
        self.owner.metadata_save_tick();
        self.owner.eq_tick();
        self.owner.queue_tick();
        self.owner.refresh_playback_snapshot();
    }
    fn consume_to(&mut self, frame: u64) {
        self.simulation.consumption_target.store(frame, Ordering::Release);
        until(|| {
            self.tick();
            (self.state().played_position_frames == frame).then_some(())
        });
        self.simulation.consumption_target.store(0, Ordering::Release);
    }
    fn settle(&mut self) {
        until(|| {
            self.tick();
            assert!(!self.owner.queues.halted, "{:?}", self.owner.view.error);
            (self.owner.queues.phase == Phase::Idle && self.owner.queues.commands.is_empty())
                .then_some(())
        });
    }
    fn send(&mut self, command: Command) {
        if matches!(command, Command::Seek { .. }) {
            // Model run()'s coherent publication before frontend admission.
            self.owner.publish();
        }
        self.app.admit_command(command, true).unwrap();
        self.drain_commands();
    }
    fn expect_stale_seek(&mut self, track: TrackId, snapshot: &DeviceSnapshot) {
        self.owner.publish();
        assert_eq!(
            self.app.admit_command(Command::Seek {
                seconds: 0.1,
                track,
                generation: snapshot.generation,
                source_session: snapshot.source_session,
            }, true),
            Err(CommandAdmission::Superseded)
        );
    }
    fn drain_commands(&mut self) {
        loop {
            let command = self.owner.shared.take_command();
            let Some((action, command)) = command else {
                break;
            };
            self.owner.process_command(action, command);
        }
    }
    fn begin(&mut self, destination: PreparedDestination) -> PreparationIntent {
        let intent = self.app.begin_queue_preparation(destination).unwrap();
        self.drain_commands();
        until(|| {
            self.tick();
            self.owner
                .queue_preparation_ready(intent.ticket())
                .then_some(())
        });
        intent
    }
    fn complete(&mut self, intent: PreparationIntent, prepared: w::actions::PreparedAction) {
        self.app
            .complete_queue_preparation(intent, prepared)
            .unwrap();
        self.drain_commands();
    }
    fn queue(&mut self, command: QueueCommand) {
        self.send(Command::Queue(command));
        self.settle();
    }
    fn row(&mut self, id: i64) {
        self.queue(QueueCommand::PlayRow(TrackId::new(id).unwrap()));
    }
    fn create(&mut self, name: &str, track: Option<i64>) -> QueueId {
        self.queue(QueueCommand::Create(CollectionName::new(name).unwrap()));
        let row = self
            .owner
            .view
            .queues
            .rows
            .iter()
            .find(|r| r.name.as_ref() == name)
            .unwrap()
            .clone();
        let CollectionId::Queue(id) = row.stamp.id else {
            panic!()
        };
        if let Some(track) = track {
            self.queue(QueueCommand::Append {
                stamp: row.stamp,
                track: TrackId::new(track).unwrap(),
            });
            self.queue(QueueCommand::Refresh);
        }
        id
    }
    fn state(&mut self) -> DeviceSnapshot {
        self.owner.refresh_playback_snapshot().unwrap()
    }
    fn sql<T>(&mut self, request: R, project: impl FnOnce(&S) -> T) -> T {
        assert!(self.owner.queues.waiting.is_none());
        let id = self.owner.next_request();
        self.owner
            .library
            .try_collection(id, request, Default::default())
            .unwrap();
        let reply = until(|| self.owner.library.poll_collection());
        assert_eq!(reply.request_id(), id);
        let value = project(reply.result().unwrap());
        drop(reply);
        value
    }
    fn prepared_action(&mut self, track: i64) -> w::actions::PreparedAction {
        self.prepared_action_to(track, w::actions::Destination::Temporary)
    }
    fn prepared_action_to(
        &mut self,
        track: i64,
        destination: w::actions::Destination,
    ) -> w::actions::PreparedAction {
        use w::{actions as act, selection as sel};
        let scope = self.sql(
            R::Selection(sel::Request::OpenScope {
                source: sel::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
                query_epoch: 7,
                display_epoch: 8,
            }),
            |r| match r {
                S::Selection(sel::Response::Scope { token, .. }) => *token,
                _ => panic!(),
            },
        );
        if track == 0 {
            self.sql(R::Selection(sel::Request::BuildScope(scope)), |_| ());
            for id in 1..=3 {
                self.sql(
                    R::Selection(sel::Request::Click {
                        token: scope,
                        track: TrackId::new(id).unwrap(),
                        checked: true,
                        shift: false,
                    }),
                    |_| (),
                );
            }
        }
        let capture = self.sql(
            R::Selection(sel::Request::OpenCapture {
                token: scope,
                kind: if track == 0 {
                    sel::CaptureKind::Checked
                } else {
                    sel::CaptureKind::SingleRow(TrackId::new(track).unwrap())
                },
            }),
            |r| match r {
                S::Selection(sel::Response::Capture(token)) => *token,
                _ => panic!(),
            },
        );
        if track == 0 {
            until(|| {
                self.sql(R::Selection(sel::Request::BuildCapture(capture)), |r| {
                    matches!(r, S::Selection(sel::Response::Progress(p)) if p.complete)
                        .then_some(())
                })
            });
        }
        let action = self.sql(
            R::Action(act::Request::Admit {
                capture,
                destination,
            }),
            |r| match r {
                S::Action(act::Response::Admitted(token)) => *token,
                _ => panic!(),
            },
        );
        for _ in 0..16 {
            let ready = self.sql(R::Action(act::Request::Continue(action)), |r| {
                matches!(
                    r,
                    S::Action(act::Response::Progress {
                        phase: act::Phase::Prepared,
                        ..
                    })
                )
            });
            if ready {
                break;
            }
        }
        let prepared = self.sql(R::Action(act::Request::Prepared(action)), |r| match r {
            S::Action(act::Response::Prepared(value)) => *value,
            _ => panic!("Action did not reach Prepared"),
        });
        // The action owns its transferred capture. Retire this fixture's UI
        // scope so another real action can use the same worker after cleanup.
        self.sql(R::Selection(sel::Request::RetireScope(scope)), |_| ());
        prepared
    }
    fn preferences(&mut self, mode: settings::RepeatMode, autoplay: bool) {
        let mut draft = self.owner.saved_playback_preferences();
        let expected_revision = draft.revision;
        draft.repeat_mode = mode;
        draft.launch_autoplay = autoplay;
        self.send(Command::Queue(QueueCommand::Preferences {
            expected_revision,
            draft,
        }));
        until(|| {
            self.tick();
            (!self.owner.view.queues.preference_pending).then_some(())
        });
        self.settle();
        assert_eq!(self.owner.saved_playback_preferences().repeat_mode, mode);
        assert!(self.owner.view.queues.persistence_error.is_none());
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
    fn preserve(mut self) -> Sandbox {
        // Act as the actual frontend consumer for an already known exceptional
        // original terminal receipt. Unknown/lost cleanup tests use their
        // separate teardown and never fabricate this acknowledgment.
        self.owner.publish();
        if let Some(ticket) = self
            .owner
            .view
            .queues
            .terminal_receipt
            .as_ref()
            .map(|r| r.ticket())
        {
            if let Some(receipt) = self.app.queue_preparation_terminal_receipt(ticket) {
                let receipt = self
                    .app
                    .acknowledge_queue_preparation_terminal_receipt(receipt)
                    .unwrap_err();
                self.tick();
                self.owner.publish();
                self.app
                    .acknowledge_queue_preparation_terminal_receipt(receipt)
                    .unwrap();
            }
        }
        self.owner.shared.closing.store(true, Ordering::Release);
        self.owner.run();
        assert!(
            self.owner.view.shutdown_error.is_none(),
            "{:?}",
            self.owner.view.shutdown_error
        );
        let Self {
            app,
            owner,
            simulation,
            _root,
        } = self;
        drop(app);
        drop(owner);
        drop(simulation);
        _root
    }
    fn close(self) {
        drop(self.preserve());
    }
    fn preserve_lost_reply_failure(
        mut self,
        ticket: QueueTicket,
        token: w::actions::ActionToken,
    ) -> Sandbox {
        // Only these process-loss models discard an actual Published response
        // and force halt. Unresolved preparation must remain a Shutdown error.
        assert!(self.owner.queues.halted);
        let job = self.owner.queues.job.as_ref().unwrap();
        let operation = job.operation;
        assert_eq!(job.ticket, ticket);
        assert!(matches!(job.draft, Some(PreparedDraft::Action(t)) if t == token));
        self.owner.shared.closing.store(true, Ordering::Release);
        self.owner.run();
        assert_eq!(self.owner.view.state, ApplicationState::Closed);
        assert_eq!(
            self.owner.view.shutdown_error.as_deref(),
            Some("Queue preparation: Queue authority terminated before preparation job start.")
        );
        assert!(self.owner.library.shutdown_ready());
        assert!(self.owner.audio_engine.finished());
        assert!(self.owner.preparation.owner.is_none());
        assert!(self.owner.playback.is_none() && self.owner.retiring.is_none());
        assert!(self.owner.playback_join_failures.describe().is_none());
        let job = self.owner.queues.job.as_ref().unwrap();
        assert_eq!(job.operation, operation);
        assert_eq!(job.ticket, ticket);
        assert!(job.preparation && job.failed);
        assert!(matches!(job.draft, Some(PreparedDraft::Action(t)) if t == token));
        assert_eq!(
            *self.app.shared.queue_preparation.lock().unwrap(),
            Some(ticket)
        );
        assert!(self.app.queue_preparation_cleanup_status().is_err());
        eprintln!(
            "T1 original teardown completed with retained Shutdown: ticket={ticket:?} operation={operation} receipt={:?}",
            token.receipt()
        );
        let Self {
            app,
            owner,
            simulation,
            _root,
        } = self;
        drop(app);
        drop(owner);
        drop(simulation);
        _root
    }
    fn reopen(root: Sandbox) -> Self {
        Self::reopen_with_processing(root, false)
    }
    fn reopen_with_processing(root: Sandbox, default_processing: bool) -> Self {
        let mut owner = tests::owner(&root);
        let settings = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        owner.initialize_eq_coordinator(settings.eq).unwrap();
        owner.view.gain = f64::from(settings.volume_percent) / 100.0;
        owner.view.audio.session = settings::audio::AudioSession::new(settings.audio).unwrap();
        let simulation = Arc::new(correction_tests::Simulation::default());
        let sink = simulation.clone();
        owner.playback_factory = Some(Box::new(move |engine, request| {
            if default_processing {
                DevicePlayback::with_output_factory(
                    engine,
                    request.endpoint,
                    Box::new(move |_, generation| {
                        let (_, signals) =
                            crate::platform::output_events::Factory::new(None, generation)?;
                        Ok((
                            crate::platform::output_events::Factory::wrap(
                                startup_output::Factory {
                                    generation,
                                    wake: signals.output.clone(),
                                    scenario: None,
                                    endpoint: "{0.0.0.00000000}.{358b1b1e-4bd2-417c-b141-a41814a7e357}",
                                },
                            ),
                            signals,
                        ))
                    }),
                )
            } else {
                correction_tests::create_playback(sink.clone(), engine, request)
            }
        }));
        let mut h = Self {
            app: Application {
                shared: owner.shared.clone(),
                owner: std::sync::Mutex::new((None, false)),
            },
            owner,
            simulation,
            _root: root,
        };
        h.settle();
        h
    }
}
#[track_caller]
fn until<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "Queue production path timed out");
        thread::sleep(Duration::from_millis(1));
    }
}
fn wave(path: &std::path::Path, frames: u32) {
    let mut b = b"RIFF".to_vec();
    b.extend((36 + frames * 4).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(48000u32.to_le_bytes());
    b.extend(192000u32.to_le_bytes());
    b.extend(4u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend((frames * 4).to_le_bytes());
    for i in 0..frames * 2 {
        b.extend(((i % 1300) as i16 - 650).to_le_bytes());
    }
    fs::write(path, b).unwrap();
}

#[test]
fn application_queues_f4_conflict_retires_before_failed_ack_and_releases_reservation() {
    let acknowledge_retirement = |h: &mut Harness, ticket| {
        h.owner.publish();
        let receipt = h.app.queue_preparation_terminal_receipt(ticket).unwrap();
        assert_eq!(receipt.outcome(), SnapshotOutcome::Retired(None));
        assert_eq!(h.app.queue_preparation_cleanup_status(), Ok(false));
        let original = h.app.acknowledge_queue_preparation_terminal_receipt(receipt).unwrap_err();
        h.tick();
        h.owner.publish();
        h.app.acknowledge_queue_preparation_terminal_receipt(original).unwrap();
        assert_eq!(h.app.queue_preparation_cleanup_status(), Ok(true));
    };
    for primitive in [false, true] {
        let mut h = Harness::new();
        let intent = h.begin(if primitive {
            PreparedDestination::Temporary
        } else {
            PreparedDestination::CreatePlaylist
        });
        let ticket = intent.ticket();
        let receipt = if primitive {
            let token = h.sql(
                R::Begin(SnapshotDestination::ReplaceTemporary),
                |r| match r {
                    S::Draft(token) => *token,
                    _ => panic!(),
                },
            );
            h.sql(
                R::Prepare {
                    token,
                    tracks: w::TrackBatch::new(&[TrackId::new(1).unwrap()]).unwrap(),
                },
                |_| (),
            );
            h.sql(R::Seal(token), |_| ());
            h.app.complete_temporary_preparation(intent, token).unwrap();
            h.drain_commands();
            token.receipt()
        } else {
            let prepared = h.prepared_action_to(
                1,
                w::actions::Destination::CreatePlaylist(
                    CollectionName::new("Must preserve conflict").unwrap(),
                ),
            );
            h.complete(intent, prepared);
            prepared.token.receipt()
        };
        let path = h.owner.queue_journal_path();
        let conflict = b"generated preserved conflict\0\xff";
        fs::write(&path, conflict).unwrap();
        until(|| {
            h.tick();
            (h.owner.queues.phase == Phase::RetireDraft && h.owner.queues.waiting.is_none())
                .then_some(())
        });
        let operation = h.owner.queues.job.as_ref().unwrap().operation;
        assert!(h.owner.queues.job.as_ref().unwrap().failed);
        assert!(h.owner.queues.job.as_ref().unwrap().draft.is_some());
        assert_eq!(
            *h.app.shared.queue_preparation.lock().unwrap(),
            Some(ticket)
        );
        assert_eq!(h.app.queue_preparation_cleanup_status(), Ok(false));
        assert!(h.app.take_queue_acknowledgment().is_none());
        assert_eq!(fs::read(&path).unwrap(), conflict);
        assert!(matches!(
            h.sql(R::RecoverOutcome(receipt), |r| match r {
                S::Outcome(outcome) => *outcome,
                _ => panic!(),
            }),
            SnapshotOutcome::Sealed
        ));
        h.settle();
        let ack = h.app.take_queue_acknowledgment().unwrap();
        assert_eq!(
            ack,
            QueueAcknowledgment {
                ticket,
                operation,
                outcome: QueueOutcome::Failed
            }
        );
        assert_eq!(
            h.sql(R::RecoverOutcome(receipt), |r| match r {
                S::Outcome(outcome) => *outcome,
                _ => panic!(),
            }),
            SnapshotOutcome::Retired(None)
        );
        assert_eq!(
            h.sql(R::State, |r| match r {
                S::State(state) => state.selected_queue,
                _ => panic!(),
            }),
            None
        );
        assert_eq!(fs::read(&path).unwrap(), conflict);
        acknowledge_retirement(&mut h, ticket);
        assert!(h.owner.queues.job.is_none());
        // The same worker must admit another real builder, not merely a new flag.
        let next = h.begin(PreparedDestination::CreatePlaylist);
        let next_ticket = next.ticket();
        let next_prepared = h.prepared_action_to(
            2,
            w::actions::Destination::CreatePlaylist(
                CollectionName::new("Second preserved conflict").unwrap(),
            ),
        );
        h.complete(next, next_prepared);
        h.settle();
        assert_eq!(
            h.app.take_queue_acknowledgment().unwrap().ticket,
            next_ticket
        );
        assert_eq!(
            h.sql(
                R::RecoverOutcome(next_prepared.token.receipt()),
                |r| match r {
                    S::Outcome(outcome) => *outcome,
                    _ => panic!(),
                }
            ),
            SnapshotOutcome::Retired(None)
        );
        assert_eq!(fs::read(&path).unwrap(), conflict);
        acknowledge_retirement(&mut h, next_ticket);
        h.app.begin_collection_close();
        assert!(h.app.collection_close_ready());
        h.close();
    }
}

fn f4_close_with_retained_disposition(mut h: Harness, ticket: QueueTicket) {
    h.owner.publish();
    let error = h.app.queue_preparation_cleanup_status().unwrap_err();
    assert!(!error.is_empty());
    assert_eq!(
        *h.app.shared.queue_preparation.lock().unwrap(),
        Some(ticket)
    );
    h.app.begin_collection_close();
    assert!(!h.app.collection_close_ready());
    // The fallback final close returns Shutdown after original owner joins,
    // rather than spinning, clearing the reservation or replaying a mutation.
    h.owner.shared.closing.store(true, Ordering::Release);
    h.owner.run();
    assert_eq!(h.owner.view.state, ApplicationState::Closed);
    assert!(
        h.owner
            .view
            .shutdown_error
            .as_deref()
            .unwrap()
            .contains("Queue preparation")
    );
    assert!(h.owner.queues.job.is_some() || h.owner.queues.completion.is_some());
    assert_eq!(
        *h.app.shared.queue_preparation.lock().unwrap(),
        Some(ticket)
    );
}

#[test]
fn application_queues_f4_cleanup_failure_keeps_owner_and_returns_bounded_disposition() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::CreatePlaylist);
    let ticket = intent.ticket();
    let prepared = h.prepared_action_to(
        1,
        w::actions::Destination::CreatePlaylist(
            CollectionName::new("Retained cleanup owner").unwrap(),
        ),
    );
    let path = h.owner.queue_journal_path();
    fs::write(&path, b"preserved cleanup conflict").unwrap();
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        (h.owner.queues.phase == Phase::RetireDraft && h.owner.queues.waiting.is_none())
            .then_some(())
    });
    let error =
        crate::worker::LibraryError::Io(io::Error::other("generated permanent retire failure"));
    h.owner.queue_response(Phase::RetireDraft, Err(&error));
    let operation = h.owner.queues.job.as_ref().unwrap().operation;
    assert!(h.owner.queues.halted);
    assert!(h.owner.queues.job.as_ref().unwrap().draft.is_some());
    assert_eq!(
        h.app.take_queue_acknowledgment().unwrap(),
        QueueAcknowledgment {
            ticket,
            operation,
            outcome: QueueOutcome::Failed,
        }
    );
    for _ in 0..50 {
        h.tick();
    }
    assert!(h.owner.queues.waiting.is_none());
    assert_eq!(h.owner.queues.job.as_ref().unwrap().operation, operation);
    assert!(h.app.take_queue_acknowledgment().is_none());
    assert_eq!(fs::read(path).unwrap(), b"preserved cleanup conflict");
    assert_eq!(
        h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
            S::Outcome(outcome) => *outcome,
            _ => panic!(),
        }),
        SnapshotOutcome::Sealed
    );
    f4_close_with_retained_disposition(h, ticket);
}

#[test]
fn application_queues_f4_unresolved_publication_retains_exact_receipt_without_replay() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::CreatePlaylist);
    let ticket = intent.ticket();
    let prepared = h.prepared_action_to(
        1,
        w::actions::Destination::CreatePlaylist(
            CollectionName::new("One publication only").unwrap(),
        ),
    );
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, p)| *p == Phase::Commit)
    });
    let bytes = fs::read(h.owner.queue_journal_path()).unwrap();
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(
        reply.result().unwrap(),
        S::Action(w::actions::Response::Published(_))
    ));
    drop(reply);
    h.owner.queues.waiting = None;
    let error =
        crate::worker::LibraryError::Io(io::Error::other("generated lost publication reply"));
    h.owner.queue_response(Phase::Commit, Err(&error));
    assert_eq!(h.owner.queues.phase, Phase::Outcome);
    h.owner.queue_response(
        Phase::Outcome,
        Ok(&S::Action(w::actions::Response::Outcome(
            SnapshotOutcome::NotRetained,
        ))),
    );
    assert!(h.owner.queues.halted);
    assert!(h.owner.queues.job.as_ref().unwrap().draft.is_some());
    for _ in 0..50 {
        h.tick();
    }
    assert!(h.owner.queues.waiting.is_none());
    assert_eq!(fs::read(h.owner.queue_journal_path()).unwrap(), bytes);
    assert!(matches!(
        h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
            S::Outcome(outcome) => *outcome,
            _ => panic!(),
        }),
        SnapshotOutcome::Published(CollectionId::Playlist(_))
    ));
    let record: RecoveryRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        record.receipt(&h.owner.paths).unwrap(),
        prepared.token.receipt()
    );
    assert_eq!(record.action, ticket.0);
    f4_close_with_retained_disposition(h, ticket);
}

#[test]
fn application_queues_f4_state_failure_retains_transferred_draft_before_first_rpc() {
    for fatal in [false, true] {
        let mut h = Harness::new();
        let intent = h.begin(PreparedDestination::CreatePlaylist);
        let ticket = intent.ticket();
        let prepared = h.prepared_action_to(
            1,
            w::actions::Destination::CreatePlaylist(
                CollectionName::new("State failure owner").unwrap(),
            ),
        );
        h.complete(intent, prepared);
        until(|| {
            h.tick();
            h.owner.queues.waiting.filter(|(_, p)| *p == Phase::State)
        });
        let reply = until(|| h.owner.library.poll_collection());
        assert!(matches!(reply.result().unwrap(), S::State(_)));
        drop(reply);
        h.owner.queues.waiting = None;
        if fatal {
            h.owner
                .queue_library_failure("generated terminal SQL failure".into());
        } else {
            let error =
                crate::worker::LibraryError::Io(io::Error::other("generated State read failure"));
            h.owner.queue_response(Phase::State, Err(&error));
        }
        assert!(h.owner.queues.job.as_ref().unwrap().draft.is_some());
        assert_eq!(
            h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
                S::Outcome(outcome) => *outcome,
                _ => panic!(),
            }),
            SnapshotOutcome::Sealed
        );
        f4_close_with_retained_disposition(h, ticket);
    }
}

#[test]
fn application_queues_f4_nonterminal_retire_response_never_releases_reservation() {
    for outcome in [SnapshotOutcome::Sealed, SnapshotOutcome::NotRetained] {
        let mut h = Harness::new();
        let intent = h.begin(PreparedDestination::CreatePlaylist);
        let ticket = intent.ticket();
        let prepared = h.prepared_action_to(
            1,
            w::actions::Destination::CreatePlaylist(
                CollectionName::new("No terminal acknowledgment").unwrap(),
            ),
        );
        fs::write(h.owner.queue_journal_path(), b"preserved terminal conflict").unwrap();
        h.complete(intent, prepared);
        until(|| {
            h.tick();
            (h.owner.queues.phase == Phase::RetireDraft && h.owner.queues.waiting.is_none())
                .then_some(())
        });
        h.owner.queue_response(
            Phase::RetireDraft,
            Ok(&S::Action(w::actions::Response::Outcome(outcome))),
        );
        assert!(h.owner.queues.halted);
        assert!(h.owner.queues.job.as_ref().unwrap().draft.is_some());
        assert_eq!(
            fs::read(h.owner.queue_journal_path()).unwrap(),
            b"preserved terminal conflict"
        );
        f4_close_with_retained_disposition(h, ticket);
    }
}

#[test]
fn application_queues_f4_changed_journal_after_retire_preserves_committed_outcome() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::CreatePlaylist);
    let ticket = intent.ticket();
    let prepared = h.prepared_action_to(
        1,
        w::actions::Destination::CreatePlaylist(
            CollectionName::new("Committed before changed receipt").unwrap(),
        ),
    );
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, p)| *p == Phase::Commit)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(
        reply.result().unwrap(),
        S::Action(w::actions::Response::Published(_))
    ));
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(h.owner.queues.phase, Phase::RetireDraft);
    fs::write(h.owner.queue_journal_path(), b"changed receipt must remain").unwrap();
    until(|| {
        h.tick();
        h.owner.queues.halted.then_some(())
    });
    // The matching Retire response released the worker token; receipt deletion
    // failed independently. The retained job must not retry a now-stale token.
    assert!(h.owner.queues.job.as_ref().unwrap().draft.is_none());
    assert!(h.owner.queues.job.as_ref().unwrap().committed);
    assert!(h.owner.queues.journal.is_some());
    for _ in 0..50 {
        h.tick();
    }
    assert!(h.owner.queues.waiting.is_none());
    assert_eq!(
        fs::read(h.owner.queue_journal_path()).unwrap(),
        b"changed receipt must remain"
    );
    assert!(matches!(
        h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
            S::Outcome(outcome) => *outcome,
            _ => panic!(),
        }),
        SnapshotOutcome::Published(CollectionId::Playlist(_))
    ));
    f4_close_with_retained_disposition(h, ticket);
}

fn f4_assert_transferred_completion(
    h: &Harness,
    ticket: QueueTicket,
    receipt: crate::collections::MembershipDraft,
) {
    assert!(h.owner.queues.job.is_none());
    let (_, owned_ticket, Intent::Command(QueueCommand::PreparedAction { intent, prepared })) =
        h.owner.queues.completion.as_ref().unwrap()
    else {
        panic!("Original completion owner missing")
    };
    assert_eq!(*owned_ticket, ticket);
    assert_eq!(intent.ticket(), ticket);
    assert_eq!(intent.destination(), PreparedDestination::CreatePlaylist);
    assert!(intent.belongs_to(&h.app.shared));
    assert_eq!(prepared.token.receipt(), receipt);
    assert_eq!(
        *h.app.shared.queue_preparation.lock().unwrap(),
        Some(ticket)
    );
    assert!(h.owner.queues.waiting.is_none());
}

#[test]
fn application_queues_f4_transfer_terminal_before_drain_and_completion_slot() {
    for drained in [false, true] {
        for library_terminal in [false, true] {
            let mut h = Harness::new();
            let intent = h.begin(PreparedDestination::CreatePlaylist);
            let ticket = intent.ticket();
            let prepared = h.prepared_action_to(
                1,
                w::actions::Destination::CreatePlaylist(
                    CollectionName::new("Transferred terminal boundary").unwrap(),
                ),
            );
            assert_eq!(
                h.app.complete_queue_preparation(intent, prepared).unwrap(),
                ticket
            );
            if drained {
                h.drain_commands();
            }
            if library_terminal {
                h.owner
                    .library_terminated("generated terminal across accepted transfer".into());
            } else {
                h.owner
                    .queue_fail("generated queue failure across accepted transfer");
            }
            // Error publication must not destroy an accepted affine command.
            h.owner.publish();
            f4_assert_transferred_completion(&h, ticket, prepared.token.receipt());
            assert!(h.app.queue_preparation_cleanup_status().is_err());
            assert_eq!(
                h.app.take_queue_acknowledgment().unwrap(),
                QueueAcknowledgment {
                    ticket,
                    operation: 0,
                    outcome: QueueOutcome::Failed,
                }
            );
            h.drain_commands();
            for _ in 0..12 {
                h.tick();
            }
            h.owner
                .queue_fail("later failure must not acknowledge the original ticket twice");
            h.owner.publish();
            assert!(h.app.take_queue_acknowledgment().is_none());
            f4_assert_transferred_completion(&h, ticket, prepared.token.receipt());
            assert_eq!(
                h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
                    S::Outcome(outcome) => *outcome,
                    _ => panic!(),
                }),
                SnapshotOutcome::Sealed
            );
            assert!(!h.owner.queue_journal_path().exists());
            f4_close_with_retained_disposition(h, ticket);
        }
    }
}

#[test]
fn application_queues_f4_transfer_after_terminal_survives_error_publication() {
    for drain in [false, true] {
        let mut h = Harness::new();
        let intent = h.begin(PreparedDestination::CreatePlaylist);
        let ticket = intent.ticket();
        let prepared = h.prepared_action_to(
            1,
            w::actions::Destination::CreatePlaylist(
                CollectionName::new("Late accepted transfer").unwrap(),
            ),
        );
        h.owner
            .library_terminated("generated terminal before handoff admission".into());
        assert_eq!(
            h.app.complete_queue_preparation(intent, prepared).unwrap(),
            ticket
        );
        h.owner.publish();
        {
            let commands = h.app.shared.commands.lock().unwrap();
            let (
                retirement_key,
                Command::Queue(QueueCommand::PreparedAction {
                    intent,
                    prepared: owned,
                }),
            ) = commands.front().unwrap()
            else {
                panic!("Error publication dropped the transfer")
            };
            assert_eq!(*retirement_key, 0);
            assert_eq!(intent.ticket(), ticket);
            assert_eq!(owned.token.receipt(), prepared.token.receipt());
        }
        if drain {
            h.drain_commands();
        }
        h.owner.queue_advance();
        h.owner.publish();
        f4_assert_transferred_completion(&h, ticket, prepared.token.receipt());
        assert!(h.app.queue_preparation_cleanup_status().is_err());
        assert_eq!(
            h.app.take_queue_acknowledgment().unwrap(),
            QueueAcknowledgment {
                ticket,
                operation: 0,
                outcome: QueueOutcome::Failed,
            }
        );
        assert_eq!(
            h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
                S::Outcome(outcome) => *outcome,
                _ => panic!(),
            }),
            SnapshotOutcome::Sealed
        );
        f4_close_with_retained_disposition(h, ticket);
    }
}

#[test]
fn application_queues_f4_transfer_active_job_terminal_control() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::CreatePlaylist);
    let ticket = intent.ticket();
    let prepared = h.prepared_action_to(
        1,
        w::actions::Destination::CreatePlaylist(
            CollectionName::new("Active Job terminal control").unwrap(),
        ),
    );
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, phase)| *phase == Phase::State)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    let operation = h.owner.queues.job.as_ref().unwrap().operation;
    assert_ne!(operation, 0);
    h.owner
        .library_terminated("generated active Job terminal control".into());
    h.owner.publish();
    assert!(h.app.queue_preparation_cleanup_status().is_err());
    assert_eq!(
        h.app.take_queue_acknowledgment().unwrap(),
        QueueAcknowledgment {
            ticket,
            operation,
            outcome: QueueOutcome::Failed,
        }
    );
    h.owner.queue_fail("generated repeated active Job failure");
    assert!(h.app.take_queue_acknowledgment().is_none());
    f4_close_with_retained_disposition(h, ticket);
}

#[test]
fn application_queues_f4_transfer_sequence_exhaustion_returns_to_completion_owner() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::CreatePlaylist);
    let ticket = intent.ticket();
    let prepared = h.prepared_action_to(
        1,
        w::actions::Destination::CreatePlaylist(
            CollectionName::new("Exhausted Job allocation").unwrap(),
        ),
    );
    h.complete(intent, prepared);
    h.owner.queues.sequence = u64::MAX;
    h.owner.queue_advance();
    h.owner.publish();
    f4_assert_transferred_completion(&h, ticket, prepared.token.receipt());
    assert!(h.app.queue_preparation_cleanup_status().is_err());
    assert_eq!(
        h.app.take_queue_acknowledgment().unwrap(),
        QueueAcknowledgment {
            ticket,
            operation: 0,
            outcome: QueueOutcome::Failed,
        }
    );
    assert_eq!(
        h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
            S::Outcome(outcome) => *outcome,
            _ => panic!(),
        }),
        SnapshotOutcome::Sealed
    );
    f4_close_with_retained_disposition(h, ticket);
}

#[test]
fn application_queues_f4_transfer_final_close_catches_unstarted_mailbox() {
    for terminal in [false, true] {
        let mut h = Harness::new();
        let intent = h.begin(PreparedDestination::CreatePlaylist);
        let ticket = intent.ticket();
        let prepared = h.prepared_action_to(
            1,
            w::actions::Destination::CreatePlaylist(
                CollectionName::new("Final close retains accepted handoff").unwrap(),
            ),
        );
        if terminal {
            h.owner
                .library_terminated("generated terminal before final close admission".into());
        }
        h.app.complete_queue_preparation(intent, prepared).unwrap();
        h.owner.publish();
        h.owner.shared.closing.store(true, Ordering::Release);
        h.owner.run();
        assert_eq!(h.owner.view.state, ApplicationState::Closed);
        assert!(
            h.owner
                .view
                .shutdown_error
                .as_deref()
                .unwrap()
                .contains("Queue preparation")
        );
        assert!(h.app.queue_preparation_cleanup_status().is_err());
        f4_assert_transferred_completion(&h, ticket, prepared.token.receipt());
        assert_eq!(
            h.app.take_queue_acknowledgment().unwrap(),
            QueueAcknowledgment {
                ticket,
                operation: 0,
                outcome: QueueOutcome::Failed,
            }
        );
    }
}

#[test]
fn application_queues_f4_transfer_failure_under_command_fence_defers_safe_claim() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::CreatePlaylist);
    let ticket = intent.ticket();
    let prepared = h.prepared_action_to(
        1,
        w::actions::Destination::CreatePlaylist(
            CollectionName::new("Failure under publication fence").unwrap(),
        ),
    );
    h.app.complete_queue_preparation(intent, prepared).unwrap();
    let shared = h.app.shared.clone();
    let fence = shared.commands.lock().unwrap();
    h.owner.queue_fail("generated terminal under command fence");
    assert!(h.owner.queues.completion.is_none());
    assert!(h.app.take_queue_acknowledgment().is_none());
    drop(fence);
    h.owner.view.state = ApplicationState::Error;
    h.owner.publish();
    h.owner.queue_advance();
    h.owner.publish();
    f4_assert_transferred_completion(&h, ticket, prepared.token.receipt());
    assert!(h.app.queue_preparation_cleanup_status().is_err());
    assert_eq!(
        h.app.take_queue_acknowledgment().unwrap(),
        QueueAcknowledgment {
            ticket,
            operation: 0,
            outcome: QueueOutcome::Failed,
        }
    );
    f4_close_with_retained_disposition(h, ticket);
}

#[test]
fn application_queues_row_replacement_and_temporary_switch_delete() {
    let mut h = Harness::new();
    let user = h.create("User", Some(2));
    h.row(1);
    assert_eq!(h.state().state, DeviceState::Playing);
    assert!(h.owner.view.queues.restored);
    assert!(h.owner.view.queues.rows.iter().any(|r| r.temporary));
    h.queue(QueueCommand::Select(user));
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
    assert_eq!(h.state().state, DeviceState::Playing);
    assert!(!h.owner.view.queues.rows.iter().any(|r| r.temporary));
    h.close();
}
#[test]
fn application_queues_fcursor05_playing_seek_pause_switch_return_is_durable() {
    fcursor05_round_trip(false, false);
}
#[test]
fn application_queues_fcursor05_explicit_stop_before_switch_resets_only_a() {
    fcursor05_round_trip(true, false);
}
#[test]
fn application_queues_fcursor05_ui_close_stop_is_a_distinct_zero_origin() {
    fcursor05_round_trip(false, true);
}
fn fcursor05_round_trip(stop_before_switch: bool, close_stop: bool) {
    let mut h = Harness::with_fixture(true, true);
    let a = h.create("A", Some(1));
    let b = h.create("B", Some(2));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    h.simulation.credit.store(128, Ordering::Release);
    until(|| {
        h.tick();
        (h.state().played_position_frames > 0).then_some(())
    });
    let s = h.state();
    h.send(Command::Seek {
        seconds: 1500.0,
        track: TrackId::new(1).unwrap(),
        generation: s.generation,
        source_session: s.source_session,
    });
    until(|| {
        h.tick();
        let s = h.state();
        (h.owner.pending_seek.is_none()
            && s.state == DeviceState::Playing
            && s.requested_position_frames.is_none())
        .then_some(())
    });
    h.simulation.credit.store(128, Ordering::Release);
    until(|| {
        h.tick();
        (h.state().played_position_frames > 66_150_000).then_some(())
    });
    h.send(Command::Pause);
    until(|| {
        h.tick();
        let s = h.state();
        (s.state == DeviceState::Paused && s.output_stop_acknowledged && s.worker_completed)
            .then_some(())
    });
    let paused = h.state();
    eprintln!("F-CURSOR-05 paused={paused:?}");
    if stop_before_switch {
        h.send(Command::Stop);
    }
    h.queue(QueueCommand::Select(b));
    eprintln!(
        "F-CURSOR-05 A retirement={:?}",
        h.owner.view.queues.last_retirement
    );
    let stamp = h.stamp(a);
    let saved = h.sql(R::Cursor(stamp), |r| match r {
        S::Cursor(c) => c.clone().unwrap(),
        _ => panic!(),
    });
    eprintln!("F-CURSOR-05 stored A frame={}", saved.consumed_frames);
    let b_state = h.state();
    // Original A seek coordinates cannot acquire authority over B.
    h.expect_stale_seek(TrackId::new(1).unwrap(), &paused);
    h.tick();
    assert!(h.owner.pending_seek.is_none());
    assert_eq!(h.state().generation, b_state.generation);
    assert_eq!(h.state().position_frames, 0);
    h.queue(QueueCommand::Select(a));
    let returned = h.state();
    eprintln!("F-CURSOR-05 returned={returned:?}");
    if close_stop {
        // Reproduce the separately owned UI close hook's explicit Stop. Its
        // zero is correct Stop semantics, not lost audio/queue provenance.
        h.send(Command::Stop);
    }
    // Close before assertions so a failing regression still joins all owners.
    let root = h.preserve();
    let mut restored = Harness::reopen_with_processing(root, true);
    let stamp = restored.stamp(a);
    let durable = restored.sql(R::Cursor(stamp), |r| match r {
        S::Cursor(c) => c.clone().unwrap(),
        _ => panic!(),
    });
    restored.close();
    assert_eq!(
        returned.state,
        if stop_before_switch {
            DeviceState::Stopped
        } else {
            DeviceState::Paused
        }
    );
    let expected = if stop_before_switch {
        0
    } else {
        paused.position_frames
    };
    assert_eq!(returned.position_frames, expected);
    assert_eq!(saved.consumed_frames, expected);
    assert_eq!(
        durable.consumed_frames,
        if close_stop { 0 } else { expected }
    );
}

#[test]
fn application_queues_switch_preserves_paused_and_stopped_and_same_is_noop() {
    for stopped in [false, true] {
        let mut h = Harness::new();
        let a = h.create("A", Some(1));
        let b = h.create("B", Some(2));
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        h.send(if stopped {
            Command::Stop
        } else {
            Command::Pause
        });
        until(|| {
            h.tick();
            h.owner
                .view
                .playback
                .as_ref()
                .filter(|s| s.worker_completed)
                .map(|_| ())
        });
        h.queue(QueueCommand::Select(b));
        assert_eq!(
            h.state().state,
            if stopped {
                DeviceState::Stopped
            } else {
                DeviceState::Paused
            }
        );
        let generation = h.state().generation;
        h.queue(QueueCommand::Select(b));
        assert_eq!(h.state().generation, generation);
        h.close();
    }
}
#[test]
fn application_queues_inactive_delete_preserves_audio_active_fallback_and_empty() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    let b = h.create("B", Some(2));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    let generation = h.state().generation;
    let stamp = h
        .owner
        .view
        .queues
        .rows
        .iter()
        .find(|r| r.stamp.id == CollectionId::Queue(b))
        .unwrap()
        .stamp;
    h.queue(QueueCommand::Delete(stamp));
    assert_eq!(h.state().generation, generation);
    let empty = h.create("Empty", None);
    let stamp = h
        .owner
        .view
        .queues
        .rows
        .iter()
        .find(|r| r.stamp.id == CollectionId::Queue(a))
        .unwrap()
        .stamp;
    h.queue(QueueCommand::Delete(stamp));
    assert_eq!(h.owner.view.queues.selected, Some(empty));
    assert_eq!(h.owner.view.queues.target, None);
    assert_ne!(h.state().state, DeviceState::Playing);
    h.owner.reconcile_artist_role();
    assert!(h.owner.view.playing_title.is_empty());
    assert!(h.owner.view.playing_artist.is_empty());
    let last=h.owner.view.queues.rows.iter().find(|r|r.stamp.id==CollectionId::Queue(empty)).unwrap().stamp;
    h.queue(QueueCommand::Delete(last));
    h.owner.reconcile_artist_role();
    assert!(h.owner.view.queues.selected.is_none());
    assert!(h.owner.view.playing_title.is_empty());
    assert!(h.owner.view.playing_artist.is_empty());
    h.close();
}

#[test]
fn application_queues_rapid_rows_only_latest_starts_and_mru_is_acknowledged() {
    let mut h = Harness::new();
    for id in 1..=3 {
        h.send(Command::Queue(QueueCommand::PlayRow(
            TrackId::new(id).unwrap(),
        )));
    }
    h.settle();
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(3).unwrap()));
    assert_eq!(h.state().state, DeviceState::Playing);
    assert_eq!(h.owner.view.queues.rows.len(), 1);
    assert_eq!(h.owner.view.queues.rows[0].last_play_sequence, 1);
    assert_eq!(
        h.owner.view.queues.current, None,
        "Prepared audio is not consumption"
    );
    h.close();
}

#[test]
fn application_queues_manual_repeat_boundaries_and_early_successor() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(a),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(a));
    // Set the EOF policy before its first successor decision transfers.
    h.preferences(settings::RepeatMode::One, false);
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.tick();
        h.owner.successor_projection.as_ref().map(|p| {
            assert_eq!(p.source.anchor.id(), TrackId::new(1).unwrap());
        })
    });
    let old = h.state().generation;
    h.send(Command::Next);
    h.settle();
    assert!(h.state().generation > old);
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
    h.send(Command::Previous);
    h.settle();
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
    h.preferences(settings::RepeatMode::Queue, false);
    h.send(Command::Previous);
    h.settle();
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
    h.close();
}

#[test]
fn application_queues_repeat_preserves_accepted_finish_and_current_output() {
    let mut h = Harness::new();
    h.row(1);
    let receipt = until(|| {
        h.tick();
        h.owner.playback.as_ref().unwrap().successor_receipt()
    });
    assert_eq!(receipt.source_session, None);
    let generation = h.state().generation;
    let epoch = h.owner.epoch;
    let opens = h.simulation.first_samples().len();
    for mode in [
        settings::RepeatMode::One,
        settings::RepeatMode::Queue,
        settings::RepeatMode::Off,
    ] {
        h.preferences(mode, false);
        assert_eq!(h.state().generation, generation);
        assert_eq!(h.owner.epoch, epoch);
        assert_eq!(
            h.owner.playback.as_ref().unwrap().successor_receipt(),
            Some(receipt)
        );
        assert_eq!(h.simulation.first_samples().len(), opens);
    }
    h.simulation.credit.store(128, Ordering::Release);
    until(|| {
        h.tick();
        (h.state().played_position_frames > 0).then_some(())
    });
    assert_eq!(h.state().generation, generation);
    h.close();
}

#[test]
fn application_queues_repeat_paused_and_stopped_do_not_acquire_output() {
    let mut h = Harness::new();
    h.row(1);
    for command in [Command::Pause, Command::Stop] {
        h.send(command);
        until(|| {
            h.tick();
            h.state().worker_completed.then_some(())
        });
        h.settle();
        let before = h.state();
        let epoch = h.owner.epoch;
        let opens = h.simulation.first_samples().len();
        for mode in [
            settings::RepeatMode::One,
            settings::RepeatMode::Queue,
            settings::RepeatMode::Off,
        ] {
            h.preferences(mode, false);
            let after = h.state();
            assert_eq!(after.generation, before.generation);
            assert_eq!(
                after.requested_position_frames,
                before.requested_position_frames
            );
            assert_eq!(h.owner.epoch, epoch);
            assert_eq!(h.simulation.first_samples().len(), opens);
            assert!(after.output_stop_acknowledged && after.worker_completed);
        }
    }
    h.close();
}

#[test]
fn application_queues_repeat_discards_pending_decision_before_transfer() {
    let mut h = Harness::new();
    h.send(Command::Queue(QueueCommand::PlayRow(
        TrackId::new(1).unwrap(),
    )));
    until(|| {
        h.tick();
        (h.owner.queues.phase == Phase::Target && h.owner.queues.target.is_some()).then_some(())
    });
    // Hold only coordinator speculation while the actual target/Playing SQL
    // acknowledgment settles. Do not Pause the player or revoke a sent decision.
    h.owner.playback_intent = PlaybackIntent::Paused;
    h.settle();
    h.owner.playback_intent = PlaybackIntent::Playing;
    assert!(h.owner.playback.as_ref().unwrap().needs_successor());
    assert!(h.owner.queues.job.is_none());
    h.owner.queue_start_job(h.owner.action, Intent::Successor);
    h.owner.queue_tick();
    assert!(h.owner.queues.waiting.is_some());
    let generation = h.state().generation;
    let mut draft = h.owner.saved_playback_preferences();
    let expected_revision = draft.revision;
    draft.repeat_mode = settings::RepeatMode::One;
    h.send(Command::Queue(QueueCommand::Preferences {
        expected_revision,
        draft,
    }));
    // Publish the durable save while the original State reply is still owned.
    until(|| {
        h.owner.metadata_save_tick();
        h.owner.queue_advance();
        (!h.owner.view.queues.preference_pending).then_some(())
    });
    assert!(h.owner.queue_successor_job_obsolete());
    until(|| {
        h.tick();
        h.owner.successor_projection.as_ref().map(|next| {
            assert_eq!(next.source.anchor.id(), TrackId::new(1).unwrap());
        })
    });
    assert_eq!(h.state().generation, generation);
    assert_eq!(h.simulation.first_samples().len(), 1);
    h.close();
}

#[test]
fn application_queues_repeat_rejected_uncertain_and_durable_results_preserve_authority() {
    let mut h = Harness::new();
    h.row(1);
    let before = h.state();
    let preferences = h.owner.view.queues.preferences;
    let mut candidate = preferences;
    candidate.repeat_mode = settings::RepeatMode::One;
    candidate = candidate.saved_after(preferences).unwrap();
    for uncertain in [false, true] {
        h.owner.queues.preference_action = Some(90);
        h.owner.view.queues.preference_pending = true;
        let error = io::Error::other("generated preference failure");
        h.owner
            .queue_preferences_saved(settings_writer::PlaybackPreferenceSaveResult {
                request_id: 91,
                candidate,
                outcome: if uncertain {
                    settings::ConfirmedSave::Uncertain(error)
                } else {
                    settings::ConfirmedSave::Rejected(error)
                },
            });
        assert_eq!(h.owner.view.queues.preferences, preferences);
        assert_eq!(
            h.owner.view.queues.preference_readback_request,
            uncertain.then_some(91)
        );
        assert_eq!(
            h.owner.view.queues.acknowledgment.unwrap().outcome,
            QueueOutcome::Failed
        );
        assert_eq!(h.state().generation, before.generation);
        assert!(h.owner.queues.commands.is_empty());
    }
    let failure = h.owner.view.queues.persistence_error.clone();
    h.owner
        .queue_preferences_saved(settings_writer::PlaybackPreferenceSaveResult {
            request_id: 91,
            candidate,
            outcome: settings::ConfirmedSave::Durable,
        });
    assert_eq!(
        h.owner.view.queues.preferences.repeat_mode,
        settings::RepeatMode::One
    );
    assert_eq!(
        h.owner.view.queues.persistence_error, failure,
        "durable publication does not dismiss unrelated persistence feedback"
    );
    assert!(h.owner.view.queues.preference_readback_request.is_none());
    assert_eq!(h.state().generation, before.generation);
    assert!(h.owner.queues.commands.is_empty());
    h.close();
}
#[test]
fn application_queues_repeat_policy_durable_currency_and_idempotent_readback_before_ack() {
    let mut h = Harness::new();
    let policy = h.owner.queue_repeat_policy().unwrap();
    let initial = policy.load();
    h.preferences(settings::RepeatMode::Queue, false);
    let saved = h.owner.saved_playback_preferences();
    assert_eq!(policy.load().mode(), 1);
    assert_eq!(
        policy.saved_revision(policy.load()).unwrap(),
        saved.revision
    );
    assert_eq!(
        h.owner.view.queues.acknowledgment.unwrap().outcome,
        QueueOutcome::Completed
    );
    let queue_word = policy.load();
    assert_eq!(queue_word.ordinal(), initial.ordinal() + 1);
    h.preferences(settings::RepeatMode::Queue, true);
    let autoplay = h.owner.saved_playback_preferences();
    assert_eq!(policy.load().mode(), 1);
    assert_eq!(
        policy.saved_revision(policy.load()).unwrap(),
        autoplay.revision
    );
    assert_eq!(policy.load().ordinal(), queue_word.ordinal() + 1);
    let before = policy.load();
    h.owner
        .queue_preferences_saved(settings_writer::PlaybackPreferenceSaveResult {
            request_id: 999,
            candidate: autoplay,
            outcome: settings::ConfirmedSave::Durable,
        });
    assert_eq!(
        policy.load(),
        before,
        "matching original Durable readback is idempotent"
    );
    assert!(h.owner.queues.commands.is_empty());
    assert!(!h.owner.queues.halted);
    h.close();
}
#[test]
fn application_queues_terminal_receipt_retains_original_ticket_until_exact_consumption() {
    let mut h = Harness::new();
    let mut previous = None;
    for _ in 0..2 {
        let intent = h.begin(PreparedDestination::Temporary);
        let ticket = intent.ticket();
        let prepared = h.prepared_action(2);
        h.send(Command::Stop);
        h.complete(intent, prepared);
        h.settle();
        h.owner.publish();
        let receipt = h
            .app
            .queue_preparation_terminal_receipt(ticket)
            .expect("actual original RetireDraft receipt");
        assert_eq!(receipt.ticket(), ticket);
        assert_eq!(receipt.outcome(), SnapshotOutcome::Retired(None));
        assert_eq!(h.app.queue_preparation_cleanup_status(), Ok(false));
        assert!(
            h.app
                .queue_preparation_terminal_receipt(QueueTicket(ticket.0 + 1))
                .is_none()
        );
        assert!(matches!(
            h.app
                .begin_queue_preparation(PreparedDestination::Temporary),
            Err(CommandAdmission::Busy)
        ));
        if let Some(old) = previous.take() {
            assert!(
                h.app
                    .acknowledge_queue_preparation_terminal_receipt(old)
                    .is_err(),
                "old consumed receipt cannot clear a newer slot"
            );
        }
        let other = Harness::new();
        assert!(
            other
                .app
                .acknowledge_queue_preparation_terminal_receipt(receipt.clone())
                .is_err()
        );
        other.close();
        let lock = h.owner.shared.commands.lock().unwrap();
        assert!(
            h.app
                .acknowledge_queue_preparation_terminal_receipt(receipt.clone())
                .is_err()
        );
        drop(lock);
        assert!(h.app.queue_preparation_terminal_receipt(ticket).is_some());
        assert!(
            h.app
                .acknowledge_queue_preparation_terminal_receipt(receipt.clone())
                .is_err(),
            "first request cannot invent an original-owner consumption ACK"
        );
        assert!(h.app.queue_preparation_terminal_receipt(ticket).is_some());
        h.tick();
        h.owner.publish();
        assert!(h.app.queue_preparation_terminal_receipt(ticket).is_none());
        assert_eq!(h.app.queue_preparation_cleanup_status(), Ok(true));
        h.app
            .acknowledge_queue_preparation_terminal_receipt(receipt.clone())
            .unwrap();
        previous = Some(receipt);
    }
    h.close();
}
#[test]
fn application_queues_terminal_receipt_normal_completed_has_no_exceptional_dependency() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::Temporary);
    let ticket = intent.ticket();
    let prepared = h.prepared_action(2);
    h.complete(intent, prepared);
    h.settle();
    h.owner.publish();
    assert_eq!(
        h.owner.view.queues.acknowledgment.unwrap().outcome,
        QueueOutcome::Completed
    );
    assert!(h.app.queue_preparation_terminal_receipt(ticket).is_none());
    assert_eq!(h.app.queue_preparation_cleanup_status(), Ok(true));
    h.close();
}
#[test]
fn application_queues_cutoff_covered_eof_freezes_saved_mode_then_revalidates_one_fallback() {
    for (mode, stop, expected_track) in [
        (settings::RepeatMode::Queue, false, 1),
        (settings::RepeatMode::One, false, 3),
        (settings::RepeatMode::Queue, true, 3),
    ] {
        let mut h = Harness::new();
        let id = h.create("Terminal boundary", Some(1));
        for track in [2, 3] {
            h.queue(QueueCommand::Append {
                stamp: h.stamp(id),
                track: TrackId::new(track).unwrap(),
            });
        }
        h.queue(QueueCommand::Select(id));
        h.send(Command::Queue(QueueCommand::PlayMember {
            stamp: h.stamp(id),
            member: CollectionMember {
                track: TrackId::new(3).unwrap(),
                ordinal: 2,
            },
        }));
        until(|| {
            h.tick();
            (h.owner.queues.phase == Phase::Target).then_some(())
        });
        let generation = h.state().generation;
        let selected = h.sql(R::State, |reply| match reply {
            S::State(state) => *state,
            _ => panic!("Original state reply"),
        });
        // Stay on this original Target turn until Ready. Advancing Queue's
        // Playing RPC first changes catalog currency and correctly makes the
        // earlier selected-state proof stale at SQL registration.
        let registration = until(|| h.owner.queue_boundary_registration(selected, None).ok());
        assert_eq!(registration.generation, generation);
        assert_eq!(registration.action, h.owner.action);
        assert_eq!(registration.policy_word.mode(), 0);
        h.owner
            .library
            .playback_authority()
            .register_boundary(registration.track, &registration.facts, registration.proof)
            .unwrap();
        let boundary = registration.session;
        assert_eq!(boundary.gate.snapshot(), registration.expected);
        // Explicit component activation only. The production/root action and
        // SQL registration ports are still held for independent review.
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .activate_boundary_policy(generation, registration.policy)
            .unwrap();
        let terminal_hold = boundary.terminal_policy_test_gate.arm();
        h.settle();
        // Normal incremental Shared output has complete A coverage. It can
        // close at consumed EOF without ever entering PolicyDraining.
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            h.tick();
            (h.state().played_position_frames >= 47000).then_some(())
        });
        h.simulation.credit.store(0, Ordering::Release);
        assert!(
            h.owner
                .playback
                .as_ref()
                .unwrap()
                .terminal_boundary_receipt()
                .is_none()
        );
        h.preferences(mode, false);
        assert_eq!(h.state().generation, generation);
        assert!(boundary.observed_terminal_policy().is_none());
        if stop {
            drop(terminal_hold);
            h.send(Command::Stop);
            h.settle();
            until(|| {
                h.tick();
                let snapshot = h.state();
                (snapshot.state == DeviceState::Stopped && snapshot.worker_completed).then_some(())
            });
            assert!(
                h.owner
                    .playback
                    .as_ref()
                    .unwrap()
                    .terminal_boundary_receipt()
                    .is_none()
            );
        } else {
            until(|| {
                h.simulation.credit.store(128, Ordering::Release);
                h.tick();
                boundary.terminal_policy_test_gate.reached.load(Ordering::Acquire).then_some(())
            });
            h.simulation.credit.store(0, Ordering::Release);
            assert_eq!(boundary.gate.snapshot().state(),
                crate::playback::typed_transport::boundary::State::ClosedAtTerminal);
            assert!(boundary.observed_terminal_policy().is_none());
            assert!(!h.state().worker_completed);
            assert!(h.owner.playback.as_ref().unwrap().terminal_boundary_receipt().is_none());
            // The renderer has captured its word and won the exact terminal
            // CAS. A later durable edit belongs to the next boundary.
            h.preferences(if mode == settings::RepeatMode::Queue {
                settings::RepeatMode::One
            } else { settings::RepeatMode::Queue }, false);
            drop(terminal_hold);
            // Poll only the original facade here: keep the application from
            // consuming the terminal receipt until its actual owner has joined.
            let receipt = until(|| {
                let state = h.state();
                (state.worker_completed && state.output_stop_acknowledged)
                    .then(|| h.owner.playback.as_ref().unwrap().terminal_boundary_receipt())
                    .flatten()
            });
            assert_eq!(receipt.policy.mode(), repeat_code(mode));
            assert_eq!(receipt.identity.source_generation,
                h.owner.queues.target.unwrap().source_session);
            assert_eq!(receipt.retirement.consumed_frame, Some(48000));
            assert!(receipt.retirement.reusable && receipt.retirement.io_completed
                && receipt.retirement.output_owner_joined);
            until(|| {
                let old = h.state();
                h.simulation.credit.store(
                    if old.generation == generation && !old.worker_completed {
                        128
                    } else {
                        0
                    },
                    Ordering::Release,
                );
                h.tick();
                let snapshot = h.state();
                (snapshot.generation != generation && snapshot.state == DeviceState::Playing)
                    .then_some(())
            });
            h.simulation.credit.store(0, Ordering::Release);
            h.settle();
            assert_eq!(
                h.owner.view.queues.target,
                Some(TrackId::new(expected_track).unwrap())
            );
            assert_eq!(h.state().position_frames, 0);
            assert_eq!(h.owner.queues.terminal_boundary_used, Some(generation));
            let restarted = h.state().generation;
            for _ in 0..8 {
                h.tick();
            }
            assert_eq!(
                h.state().generation,
                restarted,
                "one terminal cut restarts at most once"
            );
            assert!(
                h.owner.view.queues.persistence_error.is_none(),
                "{:?}",
                h.owner.view.error
            );
        }
        h.close();
    }
}
#[test]
fn application_queues_terminal_receipt_failed_journal_cleanup_keeps_original_outcome_private() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::Temporary);
    let ticket = intent.ticket();
    let prepared = h.prepared_action(2);
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == Phase::RetireDraft)
            .then_some(())
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(
        reply.result().unwrap(),
        S::Action(w::actions::Response::Outcome(
            SnapshotOutcome::Published(_) | SnapshotOutcome::Retired(_)
        ))
    ));
    let journal = h.owner.queue_journal_path();
    fs::write(&journal, b"generated foreign cleanup bytes").unwrap();
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.owner.publish();
    assert!(h.owner.queues.halted);
    assert!(
        h.owner
            .queues
            .job
            .as_ref()
            .unwrap()
            .terminal_candidate
            .is_some()
    );
    assert!(h.app.queue_preparation_terminal_receipt(ticket).is_none());
    assert_eq!(
        fs::read(&journal).unwrap(),
        b"generated foreign cleanup bytes"
    );
    h.owner.shared.closing.store(true, Ordering::Release);
    h.owner.run();
    assert!(h.owner.view.shutdown_error.is_some());
}

#[test]
fn application_queues_repeat_preserves_transferred_next_and_discards_obsolete_source_check() {
    let mut h = Harness::new();
    h.preferences(settings::RepeatMode::One, false);
    h.row(1);
    let accepted = until(|| {
        h.tick();
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_receipt()
            .filter(|r| r.source_session.is_some())
    });
    let generation = h.state().generation;
    h.preferences(settings::RepeatMode::Off, false);
    assert_eq!(
        h.owner.playback.as_ref().unwrap().successor_receipt(),
        Some(accepted)
    );
    assert_eq!(h.state().generation, generation);
    assert!(h.owner.successor_projection.is_some());
    // An obsolete source-check completion must not become a new playback error
    // or pause the output. The transferred successor above remains owned.
    h.owner.successor = Some(PendingSuccessor {
        action: h.owner.action,
        epoch: h.owner.epoch,
        request: 1000,
        track: Some(TrackId::new(1).unwrap()),
        retry: false,
    });
    h.owner.queues.successor_repeat_mode = Some(settings::RepeatMode::One);
    let error = h.owner.view.error.clone();
    h.owner.prepared(Prepared {
        epoch: h.owner.epoch,
        revision: h.owner.library.database_generation(),
        result: Err("obsolete source-check error"),
    });
    assert!(h.owner.successor.is_none());
    assert_eq!(h.owner.view.error, error);
    assert!(h.owner.successor_projection.is_some());
    assert_eq!(h.state().generation, generation);
    h.close();
}

#[test]
fn application_queues_append_retires_accepted_finish_and_preserves_track() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.tick();
        h.owner
            .playback
            .as_ref()
            .and_then(|p| p.successor_receipt())
            .map(|r| {
                assert_eq!(r.source_session, None);
            })
    });
    let generation = h.state().generation;
    h.queue(QueueCommand::Append {
        stamp: h.stamp(a),
        track: TrackId::new(2).unwrap(),
    });
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
    assert!(h.state().generation > generation);
    until(|| {
        h.tick();
        h.owner.successor_projection.as_ref().map(|p| {
            assert_eq!(p.source.anchor.id(), TrackId::new(2).unwrap());
        })
    });
    h.close();
}

#[test]
fn application_queues_stop_and_accepted_paused_seek_checkpoint_precedence() {
    for stopped in [false, true] {
        let mut h = Harness::new();
        let a = h.create("A", Some(1));
        let b = h.create("B", Some(2));
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        h.simulation.credit.store(128, Ordering::Release);
        until(|| {
            h.tick();
            (h.state().position_frames > 0).then_some(())
        });
        h.send(Command::Pause);
        until(|| {
            h.tick();
            h.owner
                .view
                .playback
                .as_ref()
                .filter(|s| s.worker_completed)
                .map(|_| ())
        });
        let snapshot = h.state();
        h.send(Command::Seek {
            seconds: 0.5,
            track: TrackId::new(1).unwrap(),
            generation: snapshot.generation,
            source_session: snapshot.source_session,
        });
        h.tick();
        if stopped {
            h.send(Command::Stop);
        }
        h.queue(QueueCommand::Select(b));
        h.queue(QueueCommand::Select(a));
        assert_eq!(h.state().position_frames, if stopped { 0 } else { 24000 });
        assert_eq!(
            h.state().state,
            if stopped {
                DeviceState::Stopped
            } else {
                DeviceState::Paused
            }
        );
        h.close();
    }
}

#[test]
fn application_queues_actual_prepared_action_publication_and_retirement() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::Temporary);
    let prepared = h.prepared_action(2);
    let action = prepared.token;
    h.complete(intent, prepared);
    h.settle();
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
    assert_eq!(h.state().state, DeviceState::Playing);
    let outcome = h.sql(R::RecoverOutcome(action.receipt()), |r| match r {
        S::Outcome(value) => *value,
        _ => panic!(),
    });
    assert!(matches!(
        outcome,
        SnapshotOutcome::Published(_) | SnapshotOutcome::Retired(Some(_))
    ));
    h.close();
}

#[test]
fn application_queues_restart_revalidates_saved_frame_with_autoplay_off_and_on() {
    for autoplay in [false, true] {
        let mut h = Harness::new();
        h.row(1);
        h.send(Command::Pause);
        until(|| {
            h.tick();
            h.owner
                .view
                .playback
                .as_ref()
                .filter(|s| s.worker_completed)
                .map(|_| ())
        });
        let snapshot = h.state();
        h.send(Command::Seek {
            seconds: 0.5,
            track: TrackId::new(1).unwrap(),
            generation: snapshot.generation,
            source_session: snapshot.source_session,
        });
        h.tick();
        h.preferences(settings::RepeatMode::Off, autoplay);
        let root = h.preserve();
        let mut restored = Harness::reopen(root);
        assert!(restored.owner.view.queues.restored);
        assert_eq!(restored.state().position_frames, 24000);
        assert_eq!(
            restored.state().state,
            if autoplay {
                DeviceState::Playing
            } else {
                DeviceState::Stopped
            }
        );
        assert_eq!(restored.owner.view.queues.current, None);
        restored.close();
    }
}

#[test]
fn application_queues_preserves_existing_recovery_record_on_publication_failure() {
    let mut h = Harness::new();
    let path = h.owner.queue_journal_path();
    fs::write(&path, b"existing-unresolved-record").unwrap();
    h.send(Command::Queue(QueueCommand::PlayRow(
        TrackId::new(1).unwrap(),
    )));
    until(|| {
        h.tick();
        h.owner.queues.halted.then_some(())
    });
    assert_eq!(fs::read(&path).unwrap(), b"existing-unresolved-record");
    assert!(!h.owner.view.queues.restored);
    assert!(h.owner.view.queues.persistence_error.is_some());
    let selected = h.sql(R::State, |r| match r {
        S::State(state) => state.selected_queue,
        _ => panic!(),
    });
    assert_eq!(selected, None);
    h.close();
}

#[test]
fn application_queues_recovery_record_checked_roundtrip_rejects_invalid_identity() {
    let h = Harness::new();
    for generation in [0, u64::MAX] {
        let mut receipt = b"KPMD\x01\x01".to_vec();
        receipt.extend(generation.to_le_bytes());
        receipt.extend(0u32.to_le_bytes());
        let record = RecoveryRecord {
            schema: 1,
            receipt,
            operation: 1,
            action: 1,
        };
        let bytes = serde_json::to_vec(&record).unwrap();
        let decoded: RecoveryRecord = serde_json::from_slice(&bytes).unwrap();
        assert!(decoded.receipt(&h.owner.paths).is_err());
    }
    assert!(
        serde_json::from_slice::<RecoveryRecord>(br#"{"generation":9223372036854775808}"#).is_err()
    );
    h.close();
}

#[test]
fn application_queues_superseded_prepared_action_never_publishes() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::Temporary);
    let prepared = h.prepared_action(2);
    h.complete(intent, prepared);
    h.send(Command::Stop);
    h.settle();
    let selected = h.sql(R::State, |r| match r {
        S::State(state) => state.selected_queue,
        _ => panic!(),
    });
    assert_eq!(selected, None);
    let outcome = h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
        S::Outcome(v) => *v,
        _ => panic!(),
    });
    assert_eq!(outcome, SnapshotOutcome::Retired(None));
    assert!(h.owner.playback.is_none());
    assert!(!h.owner.queue_journal_path().exists());
    assert_eq!(
        h.owner.view.queues.acknowledgment.unwrap().outcome,
        QueueOutcome::Superseded
    );
    h.close();
}

#[test]
fn application_queues_encoded_record_survives_lost_committed_reply_and_reopen() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::Temporary);
    let ticket = intent.ticket();
    let prepared = h.prepared_action(2);
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, phase)| *phase == Phase::Commit)
            .map(|_| ())
    });
    let path = h.owner.queue_journal_path();
    let bytes = fs::read(&path).unwrap();
    let record: RecoveryRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        record.receipt(&h.owner.paths).unwrap(),
        prepared.token.receipt()
    );
    // Read the actual commit receipt without delivering it to the queue owner.
    // No publication retry or reconstructed worker token is used after reopen.
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(
        reply.result().unwrap(),
        S::Action(w::actions::Response::Published(_))
    ));
    drop(reply);
    h.owner.queues.halted = true;
    let root = h.preserve_lost_reply_failure(ticket, prepared.token);
    assert_eq!(
        fs::read(root.paths.data_dir().join("queue-operation.json")).unwrap(),
        bytes
    );
    let mut restored = Harness::reopen(root);
    assert!(!restored.owner.queue_journal_path().exists());
    assert_eq!(
        restored.owner.view.queues.target,
        Some(TrackId::new(2).unwrap())
    );
    assert_eq!(restored.state().state, DeviceState::Stopped);
    assert!(restored.owner.view.queues.restored);
    eprintln!(
        "T1 temporary lost-reply reopen assertions completed: original receipt recovered, journal cleared, target2 validated Stopped"
    );
    restored.close();
}

#[test]
fn application_queues_library_failure_safe_stops_and_clears_restore_claim() {
    let mut h = Harness::new();
    h.row(1);
    h.owner.library.inject_fault(1);
    h.owner.library.try_count(&h.owner.token).unwrap();
    until(|| {
        h.tick();
        h.owner.view.library_failure.as_ref().map(|_| ())
    });
    assert!(!h.owner.view.queues.restored);
    assert!(h.owner.view.queues.persistence_error.is_some());
    until(|| {
        h.tick();
        (h.state().worker_completed).then_some(())
    });
    assert_ne!(h.state().state, DeviceState::Playing);
    h.owner.shared.closing.store(true, Ordering::Release);
    h.owner.run();
    assert_eq!(h.owner.view.state, ApplicationState::Closed);
}

#[test]
fn application_queues_destination_master_gain_is_applied_once() {
    let mut h = Harness::with_passthrough();
    let user = h.create("User", Some(2));
    h.simulation.allow_nonzero.store(true, Ordering::Release);
    h.send(Command::Gain(0.5));
    h.row(1);
    h.queue(QueueCommand::Select(user));
    let samples = h.simulation.first_samples();
    assert_eq!(samples.len(), 2);
    // The first output frame applies one step of the 20 ms ramp from mute.
    let ramp_frames = 48_000.0f32 / 50.0;
    let expected = -650.0f32 / 32768.0 * 0.5 / ramp_frames;
    assert!(
        samples
            .iter()
            .all(|sample| (*sample - expected).abs() < 1e-10),
        "{samples:?}"
    );
    h.close();
}

#[test]
fn application_queues_switch_retains_admitted_eq_after_deferred_saved_edit() {
    use crate::eq_contract as c;
    let mut h = Harness::new();
    let user = h.create("User", Some(2));
    h.row(1);
    let app = Application {
        shared: h.owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let before = h.owner.view.eq.saved.revision;
    let profile = h.owner.view.eq.saved.active_profile_id;
    h.owner.eq_test_refuse_next_live_update(c::LiveDeferralReason::ResourceLimit);
    app.try_eq_action(
        c::ProfileAction::SetPreamp {
            profile,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-3.0).unwrap(),
        },
        before,
    )
    .unwrap();
    until(|| {
        h.tick();
        (h.owner.view.eq.saved.revision > before && h.owner.view.eq.deferred.is_some())
            .then_some(())
    });
    h.queue(QueueCommand::Select(user));
    assert_eq!(h.state().state, DeviceState::Playing);
    assert!(h.owner.view.queues.restored);
    assert_eq!(
        h.owner.view.eq.saved.active_profile().unwrap().preamp_without_db.get(),
        -3.0
    );
    assert!(h.owner.view.eq.deferred.is_some());
    h.close();
    drop(app);
}

#[test]
fn application_queues_actual_application_loop_routes_transport_and_queue_ticket() {
    for autoplay in [false, true] {
        let mut h = Harness::new();
        let user = h.create("User", Some(2));
        h.row(1);
        h.preferences(settings::RepeatMode::Off, autoplay);
        let root = h.preserve();
        let simulation = Arc::new(correction_tests::Simulation::default());
        let sink = simulation.clone();
        let factory_calls = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let calls = factory_calls.clone();
        let app = Application::spawn_with_factory(root.paths.clone(), move |engine, request| {
            calls.fetch_add(1, Ordering::AcqRel);
            correction_tests::create_playback(sink.clone(), engine, request)
        })
        .unwrap();
        until(|| {
            app.snapshot()
                .filter(|v| v.queues.restored && !v.queues.busy)
        });
        if autoplay {
            until(|| {
                app.snapshot().filter(|v| {
                    v.playback
                        .as_ref()
                        .is_some_and(|p| p.state == DeviceState::Playing)
                })
            });
        } else {
            let audit = simulation.output_audit();
            // Original atomic restore validates its target with a retained pre-Start
            // task. Opening for validation is distinct from audible Start/consumption.
            assert_eq!(
                (audit.2, audit.3, audit.4),
                (0, 0, 0),
                "Stopped restore must not Start, submit audio or consume content"
            );
            assert_eq!(
                app.snapshot().unwrap().playback.as_ref().unwrap().state,
                DeviceState::Stopped
            );
            println!(
                "ACTIVATED_DEFAULT_STOPPED_RESTORE facade_creations={} audit={audit:?} starts=0 submitted=0 consumed=0",
                factory_calls.load(Ordering::Acquire)
            );
        }
        until(|| match app.try_command(Command::Play) {
            Ok(()) => Some(()),
            Err(CommandAdmission::Busy) => None,
            v => panic!("{v:?}"),
        });
        until(|| {
            app.snapshot().filter(|v| {
                v.playback
                    .as_ref()
                    .is_some_and(|s| s.state == DeviceState::Playing)
            })
        });
        let generation = app
            .snapshot()
            .unwrap()
            .playback
            .as_ref()
            .unwrap()
            .generation;
        until(|| (app.test_active_boundary_generation() == Some(generation)).then_some(()));
        println!(
            "ACTIVATED_DEFAULT_RESTORE autoplay={autoplay} generation={generation} original_registration=true"
        );
        let ticket = until(|| match app.try_queue_command(QueueCommand::Select(user)) {
            Ok(ticket) => Some(ticket),
            Err(CommandAdmission::Busy) => None,
            v => panic!("{v:?}"),
        });
        let view = until(|| {
            app.snapshot().filter(|v| {
                v.queues.acknowledgment.is_some_and(|ack| {
                    ack.ticket == ticket && ack.outcome == QueueOutcome::Completed
                })
            })
        });
        assert_eq!(view.queues.target, Some(TrackId::new(2).unwrap()));
        assert_eq!(view.playback.as_ref().unwrap().state, DeviceState::Playing);
        assert!(!view.queues.rows.iter().any(|r| r.temporary));
        app.request_close();
        until(|| app.is_finished().then_some(()));
        app.join().unwrap();
        let audit = simulation.output_audit();
        assert_eq!(
            audit.1, audit.5,
            "All original fake output owners must release through actual Close"
        );
    }
}

#[test]
fn application_queues_late_preparation_and_seek_cannot_replace_current_target() {
    let mut h = Harness::new();
    h.row(1);
    let old_epoch = h.owner.epoch;
    let old = h.state();
    h.row(2);
    let current = h.state();
    h.owner.prepared(Prepared {
        epoch: old_epoch,
        revision: h.owner.library.database_generation(),
        result: Err("obsolete preparation"),
    });
    h.expect_stale_seek(TrackId::new(1).unwrap(), &old);
    h.tick();
    assert_eq!(h.state().generation, current.generation);
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
    h.close();
}

#[test]
fn application_queues_consumed_successor_membership_and_repeat_off_eof() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(a),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        h.owner
            .queues
            .current
            .filter(|m| m.track == TrackId::new(2).unwrap())
            .map(|_| ())
    });
    assert_eq!(h.owner.view.playing, Some(TrackId::new(2).unwrap()));
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.state().state == DeviceState::Ended).then_some(())
    });
    assert_eq!(
        h.owner.queues.current.unwrap().track,
        TrackId::new(2).unwrap()
    );
    assert!(h.owner.successor_projection.is_none());
    h.close();
}

#[test]
fn application_queues_default_processing_short_successor_reaches_clean_eof() {
    let mut h = Harness::with_default_processing(true);
    h.owner.enable_queue_boundary_runtime();
    let intent = h.begin(PreparedDestination::Temporary);
    let prepared = h.prepared_action(0);
    h.complete(intent, prepared);
    h.settle();
    let deadline = Instant::now() + Duration::from_secs(10);
    let final_state = loop {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        let state = h.state();
        if state.state == DeviceState::Error
            || (state.state == DeviceState::Ended
                && h.owner
                    .queues
                    .current
                    .is_some_and(|m| m.track == TrackId::new(3).unwrap()))
            || Instant::now() >= deadline
        {
            break state;
        }
        thread::sleep(Duration::from_millis(1));
    };
    let current = h.owner.queues.current;
    let error = h.owner.view.error.clone();
    let terminal = h.owner.playback.as_ref().and_then(|p| p.terminal_failure());
    eprintln!(
        "default processing final={final_state:?} current={current:?} error={error:?} terminal={terminal:?}"
    );
    h.close();
    assert_eq!(final_state.state, DeviceState::Ended, "{error:?}");
    assert_eq!(current.unwrap().track, TrackId::new(3).unwrap());
}

#[test]
fn application_queues_default_processing_drain_obeys_later_pause_stop_and_play() {
    for control in 0..3 {
        let clock = crate::application::startup_probe::Scenario::new(false);
        // With no consumed clock, the current output cannot qualify for a
        // processed live successor. Hold that fact until drain is admitted.
        clock.clock_ceiling.store(0, Ordering::Release);
        let mut h = Harness::with_fixture_frames(true, false, 48_000, Some(clock.clone()));
        let intent = h.begin(PreparedDestination::Temporary);
        let prepared = h.prepared_action(0);
        h.complete(intent, prepared);
        h.settle();
        until(|| {
            h.tick();
            assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
            h.owner.successor_projection.as_ref().map(|_| ())
        });
        assert!(h.owner.eq_successor_requires_drain());
        clock.clock_ceiling.store(u64::MAX, Ordering::Release);
        // Harvest the original output's real drain result without running the
        // Application queue turn that would automatically admit its successor.
        until(|| {
            let player = h.owner.playback.as_ref().unwrap();
            let snapshot = player.snapshot();
            assert!(snapshot.failure.is_none(), "{snapshot:?}");
            player.handoff_interruption().map(|reason| {
                assert_eq!(reason, crate::playback::typed_transport::Error::HandoffNotReady);
                assert!(snapshot.output_stop_acknowledged && snapshot.worker_completed);
            })
        });
        clock.clock_ceiling.store(0, Ordering::Release);
        let action = h.owner.action;
        let queued = h.owner.queues.commands.len();
        // Registration supersedes the original action before owner processing.
        h.app
            .admit_command(
                match control {
                    0 => Command::Pause,
                    1 => Command::Stop,
                    _ => Command::Queue(QueueCommand::PlayRow(TrackId::new(3).unwrap())),
                },
                true,
            )
            .unwrap();
        assert_ne!(action, h.owner.shared.latest_action.load(Ordering::Acquire));
        h.owner.queue_restart_tick();
        assert_eq!(h.owner.queues.commands.len(), queued);
        h.drain_commands();
        let queued = h.owner.queues.commands.len();
        h.owner.queue_restart_tick();
        assert_eq!(h.owner.queues.commands.len(), queued);
        h.settle();
        let state = until(|| {
            h.tick();
            let state = h.state();
            (!matches!(state.state, DeviceState::StoppingIO | DeviceState::Opening))
                .then_some(state)
        });
        assert_eq!(
            state.state,
            match control {
                0 => DeviceState::Paused,
                1 => DeviceState::Stopped,
                _ => DeviceState::Playing,
            }
        );
        assert_eq!(
            h.owner.view.queues.target,
            Some(TrackId::new(if control == 2 { 3 } else { 1 }).unwrap())
        );
        if control == 1 {
            assert_eq!(state.position_frames, 0);
        }
        assert!(state.failure.is_none(), "{state:?}");
        assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
        h.close();
    }
}

#[test]
fn application_queues_stale_inactive_edit_rejects_without_affecting_playback() {
    let mut h = Harness::new();
    let user = h.create("User", Some(2));
    h.row(1);
    let stale = h.stamp(user);
    let generation = h.state().generation;
    h.queue(QueueCommand::Append {
        stamp: stale,
        track: TrackId::new(3).unwrap(),
    });
    h.queue(QueueCommand::Delete(stale));
    assert_eq!(h.state().generation, generation);
    assert_eq!(h.state().state, DeviceState::Playing);
    assert!(h.owner.view.queues.restored);
    assert_eq!(
        h.owner.view.queues.acknowledgment.unwrap().outcome,
        QueueOutcome::Failed
    );
    h.close();
}

#[test]
fn application_queues_preference_ticket_acknowledges_durable_or_rejected_owner_result() {
    let mut h = Harness::new();
    let app = Application {
        shared: h.owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let original = h.owner.saved_playback_preferences();
    let mut draft = original;
    draft.repeat_mode = settings::RepeatMode::Queue;
    let ticket = app
        .try_queue_command(QueueCommand::Preferences {
            expected_revision: original.revision,
            draft,
        })
        .unwrap();
    let (action, command) = h.owner.shared.commands.lock().unwrap().pop_front().unwrap();
    h.owner.process_command(action, command);
    until(|| {
        h.tick();
        h.owner
            .view
            .queues
            .acknowledgment
            .filter(|ack| ack.ticket == ticket)
            .map(|ack| assert_eq!(ack.outcome, QueueOutcome::Completed))
    });
    assert_eq!(
        h.owner.saved_playback_preferences().repeat_mode,
        settings::RepeatMode::Queue
    );
    let rejected = app
        .try_queue_command(QueueCommand::Preferences {
            expected_revision: original.revision,
            draft: original,
        })
        .unwrap();
    let (action, command) = h.owner.shared.commands.lock().unwrap().pop_front().unwrap();
    h.owner.process_command(action, command);
    assert_eq!(h.owner.view.queues.acknowledgment.unwrap().ticket, rejected);
    assert_eq!(
        h.owner.view.queues.acknowledgment.unwrap().outcome,
        QueueOutcome::Failed
    );
    h.close();
    drop(app);
}

#[test]
fn application_queues_delayed_prepared_completion_preserves_original_stop_next_and_new_play() {
    for control in 0..4 {
        let mut h = Harness::new();
        let a = h.create("A", Some(1));
        h.queue(QueueCommand::Append {
            stamp: h.stamp(a),
            track: TrackId::new(3).unwrap(),
        });
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        let intent = h.begin(PreparedDestination::Temporary);
        let ticket = intent.ticket();
        let prepared = h.prepared_action(2);
        h.send(match control {
            0 => Command::Stop,
            1 => Command::Next,
            2 => Command::Play,
            _ => Command::Queue(QueueCommand::PlayRow(TrackId::new(3).unwrap())),
        });
        // A new row must wait for the original builder's retirement, rather
        // than collide with its one retained SQL draft.
        if control == 0 {
            h.settle();
        } else {
            h.tick();
        }
        let latest = h.owner.shared.latest_action.load(Ordering::Acquire);
        h.complete(intent, prepared);
        assert_eq!(h.owner.shared.latest_action.load(Ordering::Acquire), latest);
        if control == 3 {
            until(|| {
                h.tick();
                h.owner
                    .queues
                    .waiting
                    .filter(|(_, p)| *p == Phase::RetireDraft)
            });
            let reply = until(|| h.owner.library.poll_collection());
            assert!(matches!(
                reply.result().unwrap(),
                S::Action(w::actions::Response::Outcome(SnapshotOutcome::Retired(
                    None
                )))
            ));
            assert!(h.owner.queue_consume_collection_reply(&reply));
            drop(reply);
        }
        h.settle();
        let outcome = h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
            S::Outcome(o) => *o,
            _ => panic!(),
        });
        if control == 3 {
            assert!(matches!(
                outcome,
                SnapshotOutcome::Retired(None) | SnapshotOutcome::NotRetained
            ));
        } else {
            assert_eq!(outcome, SnapshotOutcome::Retired(None));
        }
        assert_ne!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
        if control == 0 {
            assert_eq!(h.state().state, DeviceState::Stopped);
        }
        if control == 1 || control == 3 {
            assert_eq!(h.owner.view.queues.target, Some(TrackId::new(3).unwrap()));
        }
        if control != 3 {
            assert_eq!(h.owner.view.queues.acknowledgment.unwrap().ticket, ticket);
            assert_eq!(
                h.owner.view.queues.acknowledgment.unwrap().outcome,
                QueueOutcome::Superseded
            );
        }
        h.close();
    }
}

#[test]
fn application_queues_neutral_edits_preserve_switch_at_each_sql_and_source_boundary() {
    for boundary in [
        Phase::State,
        Phase::Inspect,
        Phase::Commit,
        Phase::Reload,
        Phase::Destination,
        Phase::Cursor,
        Phase::Ordinal,
        Phase::Pin,
        Phase::Admit,
        Phase::Target,
    ] {
        for neutral in 0..3 {
            let mut h = Harness::new();
            let a = h.create("A", Some(1));
            let b = h.create("B", Some(2));
            // Give B a real saved cursor, so Ordinal is exercised as well.
            h.queue(QueueCommand::Select(b));
            h.send(Command::Play);
            h.settle();
            h.send(Command::Pause);
            h.settle();
            h.queue(QueueCommand::Select(a));
            h.send(Command::Play);
            h.settle();
            h.send(Command::Queue(QueueCommand::Select(b)));
            until(|| {
                h.tick();
                (h.owner
                    .queues
                    .waiting
                    .is_some_and(|(_, phase)| phase == boundary)
                    || matches!(boundary, Phase::Admit | Phase::Target)
                        && h.owner.queues.phase == boundary)
                    .then_some(())
            });
            let action = h.owner.shared.latest_action.load(Ordering::Acquire);
            h.send(Command::Queue(match neutral {
                0 => QueueCommand::Refresh,
                1 => QueueCommand::Rename {
                    stamp: h.stamp(a),
                    name: CollectionName::new("Renamed A").unwrap(),
                },
                _ => QueueCommand::Create(CollectionName::new("Catalog update").unwrap()),
            }));
            assert_eq!(h.owner.shared.latest_action.load(Ordering::Acquire), action);
            h.settle();
            assert_eq!(
                h.owner.view.queues.selected,
                Some(b),
                "{boundary:?}/{neutral}"
            );
            assert_eq!(
                h.owner.view.queues.target,
                Some(TrackId::new(2).unwrap()),
                "{boundary:?}/{neutral}"
            );
            assert!(h.owner.view.queues.restored, "{boundary:?}/{neutral}");
            assert_eq!(
                h.state().state,
                DeviceState::Playing,
                "{boundary:?}/{neutral}"
            );
            h.close();
        }
    }
}

#[test]
fn application_queues_committed_switch_reconciles_stop_pause_and_next_without_old_cursor() {
    for boundary in [Phase::Reload, Phase::Admit, Phase::Target] {
        for control in 0..3 {
            let mut h = Harness::new();
            let a = h.create("A", Some(1));
            let b = h.create("B", Some(2));
            h.queue(QueueCommand::Append {
                stamp: h.stamp(b),
                track: TrackId::new(3).unwrap(),
            });
            h.queue(QueueCommand::Select(a));
            h.send(Command::Play);
            h.settle();
            h.send(Command::Queue(QueueCommand::Select(b)));
            let ticket = QueueTicket(h.owner.action);
            until(|| {
                h.tick();
                (h.owner
                    .queues
                    .waiting
                    .is_some_and(|(_, phase)| phase == boundary)
                    || matches!(boundary, Phase::Admit | Phase::Target)
                        && h.owner.queues.phase == boundary)
                    .then_some(())
            });
            h.send(match control {
                0 => Command::Stop,
                1 => Command::Pause,
                _ => Command::Next,
            });
            h.settle();
            assert_eq!(h.owner.view.queues.selected, Some(b));
            assert_ne!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
            assert!(
                h.owner.view.queues.restored,
                "{boundary:?}/{control}: {:?}",
                h.owner.view.error
            );
            if control < 2 {
                assert_eq!(
                    h.state().state,
                    if control == 0 {
                        DeviceState::Stopped
                    } else {
                        DeviceState::Paused
                    }
                );
            }
            assert_eq!(h.owner.view.queues.acknowledgment.unwrap().ticket, ticket);
            assert_eq!(
                h.owner.view.queues.acknowledgment.unwrap().outcome,
                QueueOutcome::Superseded
            );
            let root = h.preserve();
            let h = Harness::reopen(root);
            assert_eq!(h.owner.view.queues.selected, Some(b));
            assert_ne!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
            h.close();
        }
    }
}

#[test]
fn application_queues_prepared_append_preserves_active_cursor_state_and_recomputes_finish_next() {
    for paused in [false, true] {
        for next in [false, true] {
            let mut h = Harness::new();
            let a = h.create("A", Some(1));
            if next {
                h.queue(QueueCommand::Append {
                    stamp: h.stamp(a),
                    track: TrackId::new(2).unwrap(),
                });
            }
            h.queue(QueueCommand::Select(a));
            h.send(Command::Play);
            h.settle();
            until(|| {
                h.tick();
                h.owner
                    .playback
                    .as_ref()
                    .and_then(|p| p.successor_receipt())
            });
            h.simulation.credit.store(128, Ordering::Release);
            until(|| {
                h.tick();
                (h.state().position_frames > 0).then_some(())
            });
            if paused {
                h.send(Command::Pause);
                until(|| {
                    h.tick();
                    h.state().worker_completed.then_some(())
                });
                let s = h.state();
                h.send(Command::Seek {
                    seconds: 0.5,
                    track: TrackId::new(1).unwrap(),
                    generation: s.generation,
                    source_session: s.source_session,
                });
                h.tick();
            }
            let generation = h.state().generation;
            let stamp = h.stamp(a);
            let intent = h.begin(PreparedDestination::Append(stamp));
            let prepared = h.prepared_action_to(3, w::actions::Destination::Append(stamp));
            h.complete(intent, prepared);
            h.settle();
            assert_eq!(h.owner.view.queues.selected, Some(a));
            assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
            assert_eq!(
                h.state().state,
                if paused {
                    DeviceState::Paused
                } else {
                    DeviceState::Playing
                }
            );
            assert!(h.state().generation > generation);
            if paused {
                assert_eq!(h.state().position_frames, 24000);
            }
            assert!(h.owner.view.queues.restored);
            assert_eq!(
                h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
                    S::Outcome(v) => *v,
                    _ => panic!(),
                }),
                SnapshotOutcome::Published(CollectionId::Queue(a))
            );
            if !paused {
                until(|| {
                    h.tick();
                    h.owner.successor_projection.as_ref().map(|p| {
                        assert_eq!(
                            p.source.anchor.id(),
                            TrackId::new(if next { 2 } else { 3 }).unwrap()
                        )
                    })
                });
            }
            h.close();
        }
    }
}

#[test]
fn application_queues_prepared_inactive_append_keeps_output_and_receipt_retires() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    let b = h.create("B", Some(2));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    let generation = h.state().generation;
    let stamp = h.stamp(b);
    let intent = h.begin(PreparedDestination::Append(stamp));
    let prepared = h.prepared_action_to(3, w::actions::Destination::Append(stamp));
    h.complete(intent, prepared);
    h.settle();
    assert_eq!(h.state().generation, generation);
    assert_eq!(h.state().state, DeviceState::Playing);
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
    assert_eq!(
        h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
            S::Outcome(o) => *o,
            _ => panic!(),
        }),
        SnapshotOutcome::Published(CollectionId::Queue(b))
    );
    h.close();
}

#[test]
fn application_queues_prepared_append_publication_wins_later_controls_and_cancel_before_dispatch() {
    for committed in [false, true] {
        for control in 0..3 {
            let mut h = Harness::new();
            let a = h.create("A", Some(1));
            h.queue(QueueCommand::Select(a));
            h.send(Command::Play);
            h.settle();
            let stamp = h.stamp(a);
            let intent = h.begin(PreparedDestination::Append(stamp));
            let ticket = intent.ticket();
            let prepared = h.prepared_action_to(3, w::actions::Destination::Append(stamp));
            h.complete(intent, prepared);
            let boundary = if committed {
                Phase::Commit
            } else {
                Phase::CommitState
            };
            until(|| {
                h.tick();
                h.owner.queues.waiting.filter(|(_, p)| *p == boundary)
            });
            h.send(match control {
                0 => Command::Stop,
                1 => Command::Pause,
                _ => Command::Next,
            });
            h.settle();
            let outcome = h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
                S::Outcome(o) => *o,
                _ => panic!(),
            });
            assert_eq!(
                outcome,
                if committed {
                    SnapshotOutcome::Published(CollectionId::Queue(a))
                } else {
                    SnapshotOutcome::Retired(None)
                }
            );
            assert_eq!(h.owner.view.queues.acknowledgment.unwrap().ticket, ticket);
            assert_eq!(
                h.owner.view.queues.acknowledgment.unwrap().outcome,
                QueueOutcome::Superseded
            );
            if control < 2 {
                assert_eq!(
                    h.state().state,
                    if control == 0 {
                        DeviceState::Stopped
                    } else {
                        DeviceState::Paused
                    }
                );
            }
            if committed && control == 2 {
                assert_eq!(h.owner.view.queues.target, Some(TrackId::new(3).unwrap()));
            }
            h.close();
        }
    }
}

#[test]
fn application_queues_prepared_append_lost_reply_recovers_original_cursor_without_replay() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    h.send(Command::Pause);
    until(|| {
        h.tick();
        h.state().worker_completed.then_some(())
    });
    let s = h.state();
    h.send(Command::Seek {
        seconds: 0.5,
        track: TrackId::new(1).unwrap(),
        generation: s.generation,
        source_session: s.source_session,
    });
    h.tick();
    let stamp = h.stamp(a);
    let intent = h.begin(PreparedDestination::Append(stamp));
    let ticket = intent.ticket();
    let prepared = h.prepared_action_to(3, w::actions::Destination::Append(stamp));
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, p)| *p == Phase::Commit)
    });
    let bytes = fs::read(h.owner.queue_journal_path()).unwrap();
    let record: RecoveryRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        record.receipt(&h.owner.paths).unwrap(),
        prepared.token.receipt()
    );
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(
        reply.result().unwrap(),
        S::Action(w::actions::Response::Published(_))
    ));
    drop(reply);
    h.owner.queues.halted = true;
    let root = h.preserve_lost_reply_failure(ticket, prepared.token);
    assert_eq!(
        fs::read(root.paths.data_dir().join("queue-operation.json")).unwrap(),
        bytes
    );
    let mut h = Harness::reopen(root);
    assert!(!h.owner.queue_journal_path().exists());
    assert_eq!(h.owner.view.queues.selected, Some(a));
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
    assert_eq!(h.state().position_frames, 24000);
    assert_eq!(h.state().state, DeviceState::Stopped);
    eprintln!(
        "T1 append lost-reply reopen assertions completed: original receipt recovered, journal cleared, original queue/track validated at frame24000 Stopped"
    );
    h.close();
}

#[test]
fn application_queues_preparation_router_checks_destination_and_preserves_affine_retry() {
    let mut h = Harness::new();
    let b = h.create("B", Some(2));
    let intent = h.begin(PreparedDestination::Append(h.stamp(b)));
    assert_eq!(
        h.app
            .begin_queue_preparation(PreparedDestination::Temporary)
            .unwrap_err(),
        CommandAdmission::Busy
    );
    let prepared = h.prepared_action(3); // Deliberately wrong destination.
    let (error, command) = h
        .app
        .complete_queue_preparation(intent, prepared)
        .unwrap_err();
    assert_eq!(error, CommandAdmission::Invalid);
    let QueueCommand::PreparedAction { intent, prepared } = *command else {
        panic!()
    };
    h.sql(
        R::Action(w::actions::Request::Retire(prepared.token)),
        |_| (),
    );
    let ticket = intent.ticket();
    let guard = h.owner.shared.commands.lock().unwrap();
    let (error, command) = h.app.finish_retired_queue_preparation(intent).unwrap_err();
    assert_eq!(error, CommandAdmission::Busy);
    drop(guard);
    assert_eq!(h.app.retry_queue_preparation(*command).unwrap(), ticket);
    h.drain_commands();
    h.settle();
    assert_eq!(
        h.owner.view.queues.acknowledgment.unwrap().outcome,
        QueueOutcome::Superseded
    );
    h.close();
}

#[test]
fn audio_apply_now_keeps_a_new_stop_after_checkpoint_dispatch() {
    let mut h = Harness::new();
    let queue = h.create("Apply and stop", Some(1));
    h.queue(QueueCommand::Select(queue));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.simulation.credit.store(64, Ordering::Release);
        h.tick();
        (h.state().played_position_frames >= 64).then_some(())
    });
    let output_attempts = h.simulation.output_audit().0;
    apply_test_settings(&mut h);
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), h.owner.queues.waiting.unwrap().0);
    assert!(matches!(reply.result(), Ok(S::Done)));
    assert!(h.owner.queues.job.as_ref().unwrap().old.as_ref().unwrap().consumed_frames > 0);
    h.send(Command::Stop);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(h.owner.queues.phase, Phase::Checkpoint);
    assert_eq!(h.owner.queues.job.as_ref().unwrap().old.as_ref().unwrap().consumed_frames, 0);
    h.settle();
    let stamp = h.stamp(queue);
    let saved_position = h.sql(R::Cursor(stamp), |reply| match reply {
        S::Cursor(Some(cursor)) => cursor.consumed_frames,
        _ => panic!("missing cursor: {reply:?}"),
    });
    assert_eq!(saved_position, 0);
    assert_eq!(h.simulation.output_audit().0, output_attempts);
    h.close();
}

fn apply_test_settings(h: &mut Harness) {
    let target = save_apply_test_settings(h);
    h.send(Command::ApplyAudio(target));
}

#[test]
fn audio_apply_now_keeps_the_first_queued_request_when_the_saved_revision_changes() {
    let mut h = Harness::new();
    h.row(1);
    let first = save_apply_test_settings(&mut h);
    h.app.try_apply_audio(first).unwrap();

    let mut next = h.owner.view.audio.session.saved();
    next.config.fixed_rate_hz = 44100;
    h.app.try_save_audio(next, next.revision, 2).unwrap();
    let newer = until(|| {
        // The user clicked after the mailbox drain, while the owner was
        // publishing the result of a subsequent save.
        h.tick();
        h.owner.publish();
        h.app.snapshot()?.audio.apply_target.filter(|target| target.revision > first.revision)
    });
    assert_eq!(newer.with_revision(()), first.with_revision(()));
    assert_eq!(h.app.try_apply_audio(newer), Err(CommandAdmission::Busy));
    let (action, command) = h.owner.shared.take_command().unwrap();
    assert!(matches!(command, Command::ApplyAudio(target) if target == first));
    assert_eq!(h.app.try_apply_audio(newer), Err(CommandAdmission::Superseded));
    h.owner.process_command(action, command);
    h.owner.publish();
    assert_eq!(h.app.snapshot().unwrap().audio.apply_target, Some(newer));
    h.app.try_apply_audio(newer).unwrap();
    h.drain_commands();
    h.settle();
    assert_eq!(h.owner.view.audio.session.active().unwrap().revision, newer.revision);
    h.close();
}

#[test]
fn audio_apply_now_close_honors_stop_still_in_the_command_mailbox() {
    let mut h = Harness::new();
    let queue = h.create("Apply, stop, and close", Some(1));
    h.queue(QueueCommand::Select(queue));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.simulation.credit.store(64, Ordering::Release);
        h.tick();
        (h.state().played_position_frames >= 64).then_some(())
    });
    apply_test_settings(&mut h);
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
    });
    assert!(h.owner.queues.job.as_ref().unwrap().old.as_ref().unwrap().consumed_frames > 0);
    // Close may seal the owner before its next mailbox drain, even after
    // Stop has returned successful admission to the frontend.
    h.app.try_command(Command::Stop).unwrap();
    h.app.request_close();
    let root = h.preserve();

    let mut reopened = Harness::reopen(root);
    let stamp = reopened.stamp(queue);
    let saved_position = reopened.sql(R::Cursor(stamp), |reply| match reply {
        S::Cursor(Some(cursor)) => cursor.consumed_frames,
        _ => panic!("missing cursor: {reply:?}"),
    });
    assert_eq!(saved_position, 0);
    assert_eq!(reopened.simulation.output_audit().2, 0);
    reopened.close();
}

#[test]
fn audio_apply_now_keeps_the_active_revision_when_a_newer_save_commits_during_halt() {
    let mut h = Harness::new();
    h.row(1);
    let previous = h.owner.view.audio.session.active().unwrap();
    let original = h.state().generation;
    let halt = h.simulation.halt_gate.clone();
    let held = halt.arm();
    apply_test_settings(&mut h);
    until(|| {
        h.tick();
        halt.reached.load(Ordering::Acquire).then_some(())
    });

    let mut next = h.owner.view.audio.session.saved();
    next.config.fixed_rate_hz = 44100;
    h.app.try_save_audio(next, next.revision, 2).unwrap();
    until(|| {
        h.tick();
        let saved = h.owner.view.audio.session.saved();
        (saved.revision > next.revision && saved.config == next.config).then_some(())
    });
    drop(held);
    h.settle();
    let after = h.state();
    assert_ne!(after.generation, original);
    assert_eq!(after.state, DeviceState::Playing);
    assert_eq!(h.owner.view.audio.session.active(), Some(previous));
    assert!(h.owner.view.audio.session.pending());
    h.owner.publish();
    assert_eq!(h.app.snapshot().unwrap().audio.apply_target.unwrap().revision, next.revision + 1);
    h.close();
}

#[test]
fn eq_apply_now_restarts_at_consumed_position_with_saved_processing_only() {
    let mut h = Harness::new();
    h.row(1);
    h.simulation.credit.store(64, Ordering::Release);
    let before = until(|| {
        h.tick();
        let playback = h.state();
        (playback.state == DeviceState::Playing && playback.played_position_frames > 0)
            .then_some(playback)
    });
    let audio_before = h.owner.view.audio.session.active().unwrap();
    let pending_audio = save_apply_test_settings(&mut h);
    let (target, eq_before) = defer_eq_apply_test_settings(&mut h);
    let stale = target.with_revision(eq_before);
    assert_eq!(h.app.try_apply_eq(stale), Err(CommandAdmission::Superseded));
    h.simulation.halt_credit.store(24, Ordering::Release);
    h.app.try_apply_eq(target).unwrap();
    h.app.admit_command(Command::Gain(0.0), true).unwrap();
    h.app.try_apply_eq(target).unwrap();
    assert_eq!(h.app.try_apply_audio(pending_audio), Err(CommandAdmission::Busy));
    let (action, command) = h.owner.shared.take_command().unwrap();
    assert!(matches!(command, Command::ApplyEq(original) if original == target));
    assert_eq!(h.app.try_apply_audio(pending_audio), Err(CommandAdmission::Superseded));
    assert_eq!(h.app.try_apply_eq(target), Err(CommandAdmission::Superseded));
    h.owner.process_command(action, command);
    h.drain_commands();
    until(|| {
        h.tick();
        let playback = h.state();
        assert_ne!(playback.state, DeviceState::Error, "{playback:?}");
        (playback.generation != target.generation && playback.state == DeviceState::Playing
            && h.owner.view.eq.processing_applied.is_some_and(|receipt| {
                receipt.intent().stamp().document == target.revision
            })).then_some(())
    });
    let after = h.state();
    let retirement = h.owner.view.queues.last_retirement.unwrap();
    let consumed = retirement.consumed_frame.unwrap();
    assert!(retirement.output_stop_acknowledged && retirement.output_owner_joined);
    assert_eq!(consumed, before.played_position_frames + 24);
    assert_eq!(after.position_frames, consumed);
    assert_eq!(h.owner.view.playing, Some(TrackId::new(1).unwrap()));
    assert_eq!(after.source_session, target.source_session);
    assert_eq!(h.owner.view.audio.session.active(), Some(audio_before));
    assert_eq!(h.owner.view.audio.session.saved().revision, pending_audio.revision);
    assert!(h.owner.view.audio.session.pending());
    assert!(h.owner.view.eq.deferred.is_none());
    h.close();
}

fn defer_eq_apply_test_settings(
    h: &mut Harness,
) -> (EqApplyTarget, crate::eq_contract::DocumentRevision) {
    use crate::eq_contract as c;
    let eq_before = h.owner.view.eq.saved.revision;
    let profile = h.owner.view.eq.saved.active_profile_id;
    // Force the live resource refusal only. Restart still has to qualify,
    // open and publish the new processing through the actual startup path.
    h.owner.eq_test_refuse_next_live_update(c::LiveDeferralReason::ResourceLimit);
    h.app.try_eq_action(
        c::ProfileAction::SetPreamp {
            profile,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-4.0).unwrap(),
        },
        eq_before,
    ).unwrap();
    until(|| {
        h.tick();
        h.owner.view.eq.deferred.filter(|status| status.document > eq_before)
    });
    h.owner.publish();
    let target = h.app.snapshot().unwrap().eq.apply_target.unwrap();
    (target, eq_before)
}

#[test]
fn eq_apply_now_keeps_the_previous_processing_when_a_newer_save_is_queued_at_admission() {
    use crate::eq_contract as c;
    let mut h = Harness::new();
    h.row(1);
    let (target, previous) = defer_eq_apply_test_settings(&mut h);
    h.send(Command::ApplyEq(target));
    until(|| {
        h.tick();
        (h.owner.queues.phase == Phase::Admit).then_some(())
    });
    // Collect the original source preparation, leaving the queue at the
    // admission transition until a newer EQ operation has entered its mailbox.
    until(|| {
        if let Some(reply) = h.owner.library.try_result() {
            h.owner.result(reply);
        }
        h.owner.retries();
        let prepared = h.owner.preparation.results.lock().unwrap().take();
        if let Some(prepared) = prepared {
            h.owner.prepared(prepared);
        }
        h.owner.queues.prepared.is_some().then_some(())
    });

    let writer = h.owner.shared.metadata_write_gate.clone();
    let writing = writer.arm();
    h.owner.eq_test_refuse_next_live_update(c::LiveDeferralReason::ResourceLimit);
    h.app.try_eq_action(
        c::ProfileAction::SetPreamp {
            profile: h.owner.view.eq.saved.active_profile_id,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-2.0).unwrap(),
        },
        target.revision,
    ).unwrap();
    assert_eq!(h.owner.view.eq.saved.revision, target.revision);
    assert_eq!(h.owner.view.eq.desired.revision, target.revision);
    // The edit has been accepted since the last EQ owner tick. Saved and
    // Desired cannot expose it yet, but it already fences this restart.
    h.owner.queue_tick();
    assert_eq!(h.owner.queues.phase, Phase::Target);
    until(|| {
        h.tick();
        writer.reached.load(Ordering::Acquire).then_some(())
    });
    h.settle();
    let after = h.state();
    assert_eq!(after.state, DeviceState::Playing);
    assert_ne!(after.generation, target.generation);
    until(|| {
        h.tick();
        h.owner.view.eq.processing_applied
            .filter(|receipt| receipt.content().identity().output_epoch == after.generation)
            .map(|receipt| assert_eq!(receipt.intent().stamp().document, previous))
    });
    drop(writing);
    until(|| {
        h.tick();
        h.owner.view.eq.deferred.filter(|status| status.document > target.revision)
    });
    h.close();
}

#[test]
fn eq_apply_now_reports_setup_failure_for_the_saved_attempt() {
    use crate::eq_contract::{DeferredStartState, DspReason};
    let mut h = Harness::new();
    h.row(1);
    let (target, _) = defer_eq_apply_test_settings(&mut h);
    let previous_gain = h.owner.view.gain;
    h.owner.view.gain = f64::NAN; // Refuse master setup before a target can be admitted.
    h.send(Command::ApplyEq(target));
    h.settle();
    let status = h.owner.view.eq.deferred.unwrap();
    assert_eq!(status.document, target.revision);
    assert!(matches!(status.start, DeferredStartState::StartupFailed {
        intent, reason: DspReason::NumericalFault,
    } if intent.document == target.revision));
    assert_eq!(h.owner.view.eq.saved.revision, target.revision);
    assert!(!h.owner.view.eq.processing_applied.is_some_and(|receipt| {
        receipt.intent().stamp().document == target.revision
    }));
    h.owner.view.gain = previous_gain;
    h.close();
}

#[test]
fn eq_apply_now_stop_during_open_retires_the_pending_notice_without_applied() {
    use crate::eq_contract::DeferredStartState;
    let mut h = Harness::new();
    h.row(1);
    h.simulation.credit.store(64, Ordering::Release);
    until(|| {
        h.tick();
        (h.state().played_position_frames > 0).then_some(())
    });
    let (target, _) = defer_eq_apply_test_settings(&mut h);
    let gate = h.simulation.setup_gate.clone();
    let held = gate.arm();
    h.app.try_apply_eq(target).unwrap();
    h.drain_commands();
    until(|| {
        h.tick();
        gate.reached.load(Ordering::Acquire).then_some(())
    });
    let pending = h.owner.view.eq.deferred.unwrap();
    assert!(matches!(pending.start, DeferredStartState::StartupPending(_)));
    h.send(Command::Stop);
    drop(held);
    h.settle();
    until(|| {
        h.tick();
        let status = h.owner.view.eq.deferred?;
        matches!(status.start, DeferredStartState::StartupInterrupted(_)).then_some(())
    });
    assert_eq!(h.state().state, DeviceState::Stopped);
    assert_eq!(h.owner.view.eq.saved.revision, target.revision);
    assert!(!h.owner.view.eq.processing_applied.is_some_and(|receipt| {
        receipt.intent().stamp().document == target.revision
    }));
    h.close();
}

#[test]
fn eq_apply_now_resume_acknowledges_the_interrupted_intent_when_it_is_written() {
    use crate::eq_contract::DeferredStartState;
    let mut h = Harness::new();
    h.row(1);
    let (target, _) = defer_eq_apply_test_settings(&mut h);
    let gate = h.simulation.setup_gate.clone();
    let held = gate.arm();
    h.send(Command::ApplyEq(target));
    until(|| {
        h.tick();
        gate.reached.load(Ordering::Acquire).then_some(())
    });
    h.send(Command::Pause);
    drop(held);
    h.settle();
    let interrupted = until(|| {
        h.tick();
        match h.owner.view.eq.deferred?.start {
            DeferredStartState::StartupInterrupted(intent) => Some(intent),
            _ => None,
        }
    });
    assert_eq!(interrupted.document, target.revision);
    assert_eq!(h.state().state, DeviceState::Paused);

    h.send(Command::Play);
    h.settle();
    let output = h.state().generation;
    let write = until(|| {
        h.tick();
        h.owner.view.eq.processing_applied.filter(|write| {
            write.content().identity().output_epoch == output
        })
    });
    assert_eq!(write.intent().stamp(), interrupted);
    assert!(h.owner.view.eq.deferred.is_none());
    h.close();
}

fn save_apply_test_settings(h: &mut Harness) -> AudioApplyTarget {
    let mut audio = h.owner.view.audio.session.saved();
    audio.config.fixed_rate_hz = 96000;
    h.app.try_save_audio(audio, audio.revision, 1).unwrap();
    until(|| {
        h.tick();
        (h.owner.view.audio.save_state == AudioSaveState::Committed).then_some(())
    });
    h.owner.publish();
    h.app.snapshot().unwrap().audio.apply_target.unwrap()
}

#[test]
fn audio_apply_now_close_checkpoints_the_restarted_output() {
    let mut h = Harness::new();
    let queue = h.create("Close after apply", Some(1));
    h.queue(QueueCommand::Select(queue));
    h.send(Command::Play);
    h.settle();
    let original = h.state().generation;
    apply_test_settings(&mut h);
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Playing)
    });
    let restarted = h.state();
    assert_ne!(restarted.generation, original);
    assert_eq!(restarted.state, DeviceState::Playing);
    h.simulation.credit.store(64, Ordering::Release);
    let advanced = until(|| {
        let snapshot = h.state();
        (snapshot.played_position_frames >= 64).then_some(snapshot)
    });
    let root = h.preserve();
    let mut reopened = Harness::reopen(root);
    let stamp = reopened.stamp(queue);
    let saved_position = reopened.sql(R::Cursor(stamp), |reply| match reply {
        S::Cursor(Some(cursor)) => cursor.consumed_frames,
        _ => panic!("missing cursor: {reply:?}"),
    });
    assert_eq!(saved_position, advanced.played_position_frames);
    assert_eq!(reopened.simulation.output_audit().2, 0);
    reopened.close();
}

#[test]
fn audio_apply_now_keeps_the_successor_from_the_retirement_receipt_playing() {
    let mut h = Harness::with_passthrough();
    h.owner.enable_queue_boundary_runtime();
    let queue = h.create("Gapless apply", Some(1));
    let second = TrackId::new(2).unwrap();
    h.queue(QueueCommand::Append { stamp: h.stamp(queue), track: second });
    h.queue(QueueCommand::Select(queue));
    h.send(Command::Play);
    h.settle();
    let active = h.owner.view.audio.session.active().unwrap();
    let successor = until(|| {
        h.tick();
        h.owner
            .playback.as_ref()
            .and_then(|p| p.successor_receipt())
            .and_then(|r| r.source_session)
    });
    let target = save_apply_test_settings(&mut h);
    h.consume_to(48000 - 64);
    until(|| {
        h.tick();
        (h.state().submitted_content_frames > 48000).then_some(())
    });
    assert_eq!(h.owner.view.playing, Some(TrackId::new(1).unwrap()));
    h.owner.publish();
    assert_eq!(h.app.snapshot().unwrap().audio.apply_target, Some(target));
    assert_ne!(target.source_session, successor);
    let output_attempts = h.simulation.output_audit().0;
    h.simulation.halt_credit.store(128, Ordering::Release);
    h.send(Command::ApplyAudio(target));
    h.settle();
    let retirement = h.owner.view.queues.last_retirement.unwrap();
    assert_eq!(retirement.retired_generation, target.generation);
    assert_eq!(retirement.consumed_identity.unwrap().source_generation, successor);
    assert!(retirement.consumed_frame.unwrap() > 0);
    assert_eq!(h.owner.view.playing, Some(second));
    let playing = h.state();
    assert_eq!(playing.state, DeviceState::Playing, "retirement={retirement:?}, error={:?}", h.owner.view.error);
    assert_eq!(playing.position_frames, retirement.consumed_frame.unwrap());
    assert_eq!(h.owner.view.audio.session.active(), Some(active));
    assert!(h.owner.view.audio.session.pending());
    assert_eq!(h.simulation.output_audit().0, output_attempts + 1);
    h.close();
}

#[test]
fn audio_apply_now_keeps_the_gapless_next_when_halt_stops_at_the_predecessor_end() {
    const FRAMES: u64 = 48000;
    let mut h = Harness::with_passthrough();
    h.owner.enable_queue_boundary_runtime();
    let queue = h.create("Apply at the gapless cut", Some(1));
    let second = TrackId::new(2).unwrap();
    h.queue(QueueCommand::Append { stamp: h.stamp(queue), track: second });
    h.queue(QueueCommand::Select(queue));
    h.send(Command::Play);
    h.settle();
    let active = h.owner.view.audio.session.active().unwrap();
    let successor = until(|| {
        h.tick();
        h.owner.playback.as_ref()?.successor_receipt()?.source_session
    });
    let target = save_apply_test_settings(&mut h);
    h.consume_to(FRAMES - 64);
    until(|| {
        h.tick();
        (h.state().submitted_content_frames > FRAMES).then_some(())
    });
    assert_ne!(target.source_session, successor);
    assert_eq!(h.owner.view.playing, Some(TrackId::new(1).unwrap()));
    assert_eq!(h.state().played_position_frames, FRAMES - 64);

    // The accepted gapless Next owns the previous Repeat Off decision.
    h.preferences(settings::RepeatMode::One, false);
    h.simulation.halt_credit.store(64, Ordering::Release);
    h.send(Command::ApplyAudio(target));
    h.settle();
    let retirement = h.owner.view.queues.last_retirement.unwrap();
    assert_eq!(retirement.retired_generation, target.generation);
    assert_eq!(retirement.source_session, target.source_session);
    assert_eq!(retirement.consumed_frame, Some(FRAMES));
    assert_eq!(h.owner.view.playing, Some(second));
    assert_eq!(h.state().state, DeviceState::Playing);
    assert_eq!(h.state().position_frames, 0);
    assert_eq!(h.owner.view.audio.session.active(), Some(active));
    assert!(h.owner.view.audio.session.pending());
    h.close();
}

#[test]
fn audio_apply_now_preserves_the_frozen_natural_end_policy() {
    use settings::RepeatMode;
    for (mode, expected) in [(RepeatMode::Off, 2), (RepeatMode::One, 1)] {
        let mut h = Harness::new(); // Processing requires a new output at the boundary.
        h.owner.enable_queue_boundary_runtime();
        h.preferences(mode, false);
        let queue = h.create("Apply at natural end", Some(1));
        h.queue(QueueCommand::Append { stamp: h.stamp(queue), track: TrackId::new(2).unwrap() });
        h.queue(QueueCommand::Select(queue));
        h.send(Command::Play);
        h.settle();
        let active = h.owner.view.audio.session.active().unwrap();
        let boundary = until(|| {
            h.tick();
            h.owner.queue_boundary_forced_fallback().then(|| {
                h.owner.playback.as_ref().unwrap().boundary_handle().unwrap()
            })
        });
        let target = save_apply_test_settings(&mut h);
        let gate = boundary.terminal_policy_test_gate.clone();
        let publication = gate.arm();
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            gate.reached.load(Ordering::Acquire).then_some(())
        });
        h.simulation.credit.store(0, Ordering::Release);
        h.send(Command::ApplyAudio(target));
        until(|| {
            h.tick();
            h.owner.queues.job.as_ref().and_then(|job| job.retirement)
        });
        drop(publication);
        h.settle();
        assert_eq!(h.state().state, DeviceState::Playing, "{mode:?}");
        assert_eq!(h.owner.view.playing, Some(TrackId::new(expected).unwrap()));
        assert_eq!(h.state().position_frames, 0);
        assert_eq!(h.owner.view.audio.session.active(), Some(active));
        assert!(h.owner.view.audio.session.pending());
        assert_eq!(h.simulation.output_audit().2, 2);
        h.close();
    }
}

#[test]
fn audio_apply_now_uses_natural_next_when_the_last_frames_are_consumed_during_halt() {
    const FRAMES: u64 = 4096;
    let mut h = Harness::with_fixture_frames(false, false, FRAMES as u32, None);
    h.simulation.buffer_frames.store(256, Ordering::Release);
    h.owner.enable_queue_boundary_runtime();
    let queue = h.create("Apply after the last frames", Some(1));
    let second = TrackId::new(2).unwrap();
    h.queue(QueueCommand::Append { stamp: h.stamp(queue), track: second });
    h.queue(QueueCommand::Select(queue));
    h.send(Command::Play);
    h.settle();
    let active = h.owner.view.audio.session.active().unwrap();
    let boundary = until(|| {
        h.tick();
        h.owner.queue_boundary_forced_fallback().then(|| {
            h.owner.playback.as_ref().unwrap().boundary_handle().unwrap()
        })
    });
    let target = save_apply_test_settings(&mut h);
    h.consume_to(FRAMES - 64);
    until(|| {
        h.tick();
        (h.state().submitted_content_frames >= FRAMES).then_some(())
    });

    let halt = h.simulation.halt_gate.clone();
    let held = halt.arm();
    h.simulation.halt_credit.store(128, Ordering::Release);
    h.send(Command::ApplyAudio(target));
    until(|| {
        h.tick();
        halt.reached.load(Ordering::Acquire).then_some(())
    });
    assert!(boundary.observed_terminal_policy().is_none());
    drop(held);
    h.settle();
    let retirement = h.owner.view.queues.last_retirement.unwrap();
    assert_eq!(retirement.retired_generation, target.generation);
    assert_eq!(retirement.consumed_frame, Some(FRAMES));
    assert_eq!(boundary.observed_terminal_policy().map(|policy| policy.mode()), Some(0));
    assert!(retirement.output_stop_acknowledged && retirement.io_completed && retirement.output_owner_joined);
    assert_eq!(h.owner.view.playing, Some(second));
    assert_eq!(h.state().state, DeviceState::Playing);
    assert_eq!(h.state().position_frames, 0);
    assert_eq!(h.owner.view.audio.session.active(), Some(active));
    assert!(h.owner.view.audio.session.pending());
    h.close();
}

#[test]
fn application_queues_prepared_append_reconciles_successor_consumed_during_final_halt() {
    let mut h = Harness::with_passthrough();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(a),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    let successor = until(|| {
        h.tick();
        h.owner
            .playback
            .as_ref()
            .and_then(|p| p.successor_receipt())
            .and_then(|r| r.source_session)
    });
    let stamp = h.stamp(a);
    let intent = h.begin(PreparedDestination::Append(stamp));
    let prepared = h.prepared_action_to(3, w::actions::Destination::Append(stamp));
    h.consume_to(48000 - 64);
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
    until(|| {
        h.tick();
        (h.state().submitted_content_frames > 48000).then_some(())
    });
    h.simulation.halt_credit.store(128, Ordering::Release);
    h.complete(intent, prepared);
    h.settle();
    let retirement = h.owner.view.queues.last_retirement.unwrap();
    assert_eq!(
        retirement.consumed_identity.unwrap().source_generation,
        successor
    );
    assert!(retirement.consumed_frame.unwrap() > 0);
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
    assert_eq!(
        h.state().position_frames,
        retirement.consumed_frame.unwrap()
    );
    h.close();
}

#[test]
fn application_queues_prepared_append_at_eof_preserves_nonplaying_current_and_checkpoint() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.state().state == DeviceState::Ended).then_some(())
    });
    h.tick();
    let stamp = h.stamp(a);
    let intent = h.begin(PreparedDestination::Append(stamp));
    let prepared = h.prepared_action_to(3, w::actions::Destination::Append(stamp));
    h.complete(intent, prepared);
    h.settle();
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
    assert_eq!(h.state().position_frames, 48000);
    assert_ne!(h.state().state, DeviceState::Playing);
    assert_eq!(h.owner.queues.effective, DesiredState::Stopped);
    assert!(h.owner.view.queues.restored);
    h.close();
}

#[test]
fn application_queues_stale_prepared_inactive_destination_preserves_output() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    let b = h.create("B", Some(2));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    let generation = h.state().generation;
    let stamp = h.stamp(b);
    let intent = h.begin(PreparedDestination::Append(stamp));
    let prepared = h.prepared_action_to(3, w::actions::Destination::Append(stamp));
    h.sql(
        R::AppendOne {
            stamp,
            track: TrackId::new(1).unwrap(),
        },
        |_| (),
    );
    h.complete(intent, prepared);
    h.settle();
    assert_eq!(h.state().generation, generation);
    assert_eq!(h.state().state, DeviceState::Playing);
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
    assert_eq!(
        h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
            S::Outcome(o) => *o,
            _ => panic!(),
        }),
        SnapshotOutcome::Retired(None)
    );
    assert_ne!(
        h.owner.view.queues.acknowledgment.unwrap().outcome,
        QueueOutcome::Completed
    );
    assert!(!h.owner.queue_journal_path().exists());
    h.close();
}

#[test]
fn application_queues_neutral_and_stamped_row_admissions_share_order_without_neutral_fence() {
    let mut h = Harness::new();
    let latest = h.owner.shared.latest_action.load(Ordering::Acquire);
    let neutral = h.app.try_queue_command(QueueCommand::Refresh).unwrap();
    assert_eq!(h.owner.shared.latest_action.load(Ordering::Acquire), latest);
    let row = h.app.begin_row(true).unwrap();
    let stamp = PageStamp {
        query_generation: h.owner.view.query_generation,
        db_generation: h.owner.view.database_generation,
    };
    let admitted = h.app.try_row(row, TrackId::new(1).unwrap(), stamp).unwrap();
    assert!(admitted.transport_epoch > neutral.0);
    assert_eq!(
        h.owner.shared.latest_action.load(Ordering::Acquire),
        admitted.transport_epoch
    );
    h.drain_commands();
    assert_eq!(h.owner.action, admitted.transport_epoch);
    h.settle();
    h.close();
}

#[test]
fn application_queues_postcommit_new_play_reconciles_destination_without_starting_obsolete_audio() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    let b = h.create("B", Some(2));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    h.send(Command::Queue(QueueCommand::Select(b)));
    let original = QueueTicket(h.owner.action);
    until(|| {
        h.tick();
        (h.owner.queues.phase == Phase::Admit).then_some(())
    });
    h.send(Command::Queue(QueueCommand::PlayRow(
        TrackId::new(3).unwrap(),
    )));
    h.tick();
    assert_eq!(h.owner.queues.job.as_ref().unwrap().ticket, original);
    assert_eq!(
        h.owner.queues.job.as_ref().unwrap().desired,
        DesiredState::Paused
    );
    until(|| {
        h.tick();
        h.owner
            .view
            .queues
            .acknowledgment
            .filter(|ack| ack.ticket == original && ack.outcome == QueueOutcome::Superseded)
    });
    assert_ne!(h.state().state, DeviceState::Playing);
    h.settle();
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(3).unwrap()));
    assert_eq!(h.state().state, DeviceState::Playing);
    h.close();
}

#[test]
fn application_queues_prepared_append_resolves_uncertain_reply_on_owner_without_publish_retry() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    let stamp = h.stamp(a);
    let intent = h.begin(PreparedDestination::Append(stamp));
    let prepared = h.prepared_action_to(3, w::actions::Destination::Append(stamp));
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, p)| *p == Phase::Commit)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(
        reply.result().unwrap(),
        S::Action(w::actions::Response::Published(_))
    ));
    drop(reply);
    // Model a failed/lost completion after the original SQL owner committed.
    // The application must use indexed Outcome, then Retire, never Publish again.
    h.owner.queues.waiting = None;
    let error =
        crate::worker::LibraryError::Io(io::Error::other("simulated lost publication completion"));
    h.owner.queue_response(Phase::Commit, Err(&error));
    assert_eq!(h.owner.queues.phase, Phase::Outcome);
    h.send(Command::Stop);
    h.settle();
    assert_eq!(
        h.sql(R::RecoverOutcome(prepared.token.receipt()), |r| match r {
            S::Outcome(o) => *o,
            _ => panic!(),
        }),
        SnapshotOutcome::Published(CollectionId::Queue(a))
    );
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
    assert_eq!(h.state().state, DeviceState::Stopped);
    assert!(!h.owner.queue_journal_path().exists());
    h.close();
}

#[test]
fn application_queues_enqueue_rejection_full_acknowledges_admitted_ticket_after_drain() {
    let mut h = Harness::new();
    let intent = h.begin(PreparedDestination::Temporary);
    let preparation = intent.ticket();
    for _ in 0..ACTION_CAPACITY {
        h.app.try_queue_command(QueueCommand::Refresh).unwrap();
        h.drain_commands();
    }
    assert_eq!(h.owner.queues.commands.len(), ACTION_CAPACITY);
    assert!(h.owner.view.queues.acknowledgment.is_none());
    for internal in [
        Intent::Command(QueueCommand::Refresh),
        Intent::Reconcile,
        Intent::Checkpoint,
    ] {
        assert!(!h.owner.queue_enqueue(internal));
        assert!(h.owner.view.queues.acknowledgment.is_none());
    }
    let rejected = h.app.try_queue_command(QueueCommand::Refresh).unwrap();
    h.drain_commands();
    let expected = QueueAcknowledgment {
        ticket: rejected,
        operation: 0,
        outcome: QueueOutcome::Failed,
    };
    assert_eq!(preparation, QueueTicket(1));
    assert_eq!(rejected, QueueTicket(18));
    assert_eq!(h.owner.view.queues.acknowledgment, Some(expected));
    assert!(h.owner.queue_preparation_ready(preparation));
    assert_eq!(
        *h.owner.shared.queue_preparation.lock().unwrap(),
        Some(preparation)
    );
    h.app.finish_retired_queue_preparation(intent).unwrap(); // No builder was opened.
    h.drain_commands();
    h.settle();
    assert_eq!(h.owner.view.queues.acknowledgment, Some(expected));
    h.close();
}

#[test]
fn application_queues_enqueue_rejection_halted_and_library_failure_keep_external_ticket() {
    for library_failure in [false, true] {
        let mut h = Harness::new();
        let intent = h.begin(PreparedDestination::Temporary);
        let preparation = intent.ticket();
        let rejected = h.app.try_queue_command(QueueCommand::Refresh).unwrap();
        // Deterministically change the owner guard after public admission and
        // before draining; this is not a real worker-termination experiment.
        if library_failure {
            h.owner.view.library_failure = Some(Arc::from("injected terminal guard"));
        } else {
            h.owner.queues.halted = true;
        }
        for internal in [
            Intent::Command(QueueCommand::Refresh),
            Intent::Reconcile,
            Intent::Checkpoint,
        ] {
            assert!(!h.owner.queue_enqueue(internal));
            assert!(h.owner.view.queues.acknowledgment.is_none());
        }
        h.drain_commands();
        let expected = QueueAcknowledgment {
            ticket: rejected,
            operation: 0,
            outcome: QueueOutcome::Failed,
        };
        assert_ne!(rejected, preparation);
        assert_eq!(h.owner.view.queues.acknowledgment, Some(expected));
        assert_eq!(
            *h.owner.shared.queue_preparation.lock().unwrap(),
            Some(preparation)
        );
        // Restore only the injected test guard before normal owned teardown.
        h.owner.view.library_failure = None;
        h.owner.queues.halted = false;
        h.app.finish_retired_queue_preparation(intent).unwrap();
        h.drain_commands();
        h.settle();
        assert_eq!(h.owner.view.queues.acknowledgment, Some(expected));
        h.close();
    }
}

#[test]
fn application_queues_enqueue_rejection_internal_success_does_not_publish_external_ack() {
    let mut h = Harness::new();
    assert!(h.owner.view.queues.acknowledgment.is_none());
    assert!(
        h.owner
            .queue_enqueue(Intent::Command(QueueCommand::Refresh))
    );
    h.settle();
    assert!(h.owner.view.queues.acknowledgment.is_none());
    assert_eq!(h.owner.queues.commands.len(), 0);
    h.close();
}

// Exact source-end cursors are durable positions; only a new explicit Play
// chooses a fresh start. Exercise the actual owner/worker/player admission.
#[test]
fn application_queues_exhausted_explicit_play_restarts_by_repeat_policy() {
    for repeat in [
        settings::RepeatMode::Off,
        settings::RepeatMode::Queue,
        settings::RepeatMode::One,
    ] {
        let mut h = Harness::with_passthrough();
        h.owner.enable_queue_boundary_runtime();
        let a = h.create("Exhausted", Some(1));
        h.queue(QueueCommand::Append {
            stamp: h.stamp(a),
            track: TrackId::new(2).unwrap(),
        });
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            h.tick();
            let state = h.state();
            assert!(state.failure.is_none(), "{state:?}");
            (state.state == DeviceState::Ended
                && h.owner.queues.current.is_some_and(|member| member.track == TrackId::new(2).unwrap()))
                .then_some(())
        });
        h.simulation.credit.store(0, Ordering::Release);
        h.settle();
        assert_eq!(h.state().position_frames, 48000);
        assert_eq!(
            h.owner.queues.current.unwrap().track,
            TrackId::new(2).unwrap()
        );
        h.preferences(repeat, false);
        let settled = h.state();
        assert_ne!(settled.state, DeviceState::Playing);
        assert_eq!(settled.position_frames, 48000);
        let expected = TrackId::new(if repeat == settings::RepeatMode::Queue {
            1
        } else {
            2
        })
        .unwrap();
        h.send(Command::Play);
        let original_action = h.owner.action;
        let operation = until(|| {
            h.tick();
            h.owner
                .queues
                .job
                .as_ref()
                .filter(|job| job.restart_exhausted)
                .map(|job| {
                    assert_eq!(job.action, original_action);
                    job.operation
                })
        });
        h.settle();
        assert_eq!(h.owner.action, original_action);
        assert_eq!(
            h.owner.view.queues.last_retirement.unwrap().stamp.operation,
            operation
        );
        assert_eq!(h.owner.view.queues.target, Some(expected));
        assert_eq!(h.state().state, DeviceState::Playing);
        assert_eq!(h.state().position_frames, 0);
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            h.tick();
            (h.state().position_frames > 0).then_some(())
        });
        h.send(Command::Pause);
        until(|| {
            h.tick();
            h.state().worker_completed.then_some(())
        });
        let frame = h.state().position_frames;
        assert!(frame > 0 && frame < 48000);
        let root = h.preserve();
        let mut restored = Harness::reopen(root);
        assert_eq!(restored.state().position_frames, frame);
        assert_eq!(restored.owner.view.queues.target, Some(expected));
        assert_eq!(restored.state().state, DeviceState::Stopped);
        restored.close();
    }
}

#[test]
fn application_queues_exhausted_pause_near_end_and_stop_keep_current_member() {
    for stopped in [false, true] {
        let mut h = Harness::new();
        h.simulation.allow_nonzero.store(true, Ordering::Release);
        h.send(Command::Gain(0.5));
        let a = h.create("Controls", Some(1));
        h.queue(QueueCommand::Append {
            stamp: h.stamp(a),
            track: TrackId::new(2).unwrap(),
        });
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        h.send(Command::Next);
        h.settle();
        h.send(Command::Pause);
        until(|| {
            h.tick();
            h.state().worker_completed.then_some(())
        });
        let state = h.state();
        h.send(Command::Seek {
            seconds: 0.99,
            track: TrackId::new(2).unwrap(),
            generation: state.generation,
            source_session: state.source_session,
        });
        h.tick();
        h.preferences(settings::RepeatMode::Queue, false);
        // Paused Seek is an accepted request, not consumed audio. Its logical
        // target must survive the durable Repeat save without moving the clock.
        let sought = h.state();
        assert_eq!(sought.requested_position_frames, Some(47520));
        assert_eq!(sought.played_position_frames, 0);
        assert!(!sought.clock_available);
        let PositionPresentation::SettledPaused(position) = h.owner.position_presentation() else {
            panic!("The accepted paused seek has no authenticated presentation");
        };
        assert_eq!(position.origin.frame, 47520);
        assert_eq!(position.track, TrackId::new(2).unwrap());
        if stopped {
            h.send(Command::Stop);
            until(|| {
                h.tick();
                h.state().worker_completed.then_some(())
            });
        }
        h.send(Command::Play);
        h.settle();
        assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
        assert_eq!(h.state().state, DeviceState::Playing);
        let frame = if stopped { 0 } else { 47520 };
        assert_eq!(h.state().position_frames, frame);
        // Check actual decoder output, independently of the displayed/requested
        // position. The generated stereo PCM formula is defined in wave().
        let samples = h.simulation.first_samples();
        assert_eq!(samples.len(), 3);
        assert!(samples[0].is_finite() && samples[0].abs() > 1e-8);
        // Every explicit start uses the same saved gain and startup fade.
        // Normalize that common factor against the known frame-zero sample.
        let source_ratio = ((frame * 2 % 1300) as i16 - 650) as f32 / -650.0;
        let expected = samples[0] * source_ratio;
        assert!((samples[2] - expected).abs() < 1e-9, "{samples:?}");
        h.close();
    }
}

#[test]
fn application_queues_exhausted_restore_is_not_explicit_play_authority() {
    for autoplay in [false, true] {
        let mut h = Harness::new();
        h.row(1);
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            h.tick();
            (h.state().state == DeviceState::Ended).then_some(())
        });
        h.simulation.credit.store(0, Ordering::Release);
        h.preferences(settings::RepeatMode::Queue, autoplay);
        assert_eq!(h.state().position_frames, 48000);
        let root = h.preserve();
        let mut restored = Harness::reopen(root);
        assert_eq!(restored.state().position_frames, 48000);
        assert_ne!(restored.state().state, DeviceState::Playing);
        assert_eq!(restored.owner.view.queues.current, None);
        restored.send(Command::Play);
        restored.settle();
        assert_eq!(restored.state().state, DeviceState::Playing);
        assert_eq!(restored.state().position_frames, 0);
        restored.close();
    }
}

#[test]
fn application_queues_exhausted_play_retains_original_supersession_fence() {
    for stop in [false, true] {
        let mut h = Harness::new();
        h.row(1);
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            h.tick();
            (h.state().state == DeviceState::Ended).then_some(())
        });
        h.simulation.credit.store(0, Ordering::Release);
        h.preferences(settings::RepeatMode::Queue, false);
        h.send(Command::Play);
        // A later registered control invalidates the queued original Play
        // before it may retire/admit a fresh source. No replacement Play is issued.
        h.send(if stop { Command::Stop } else { Command::Pause });
        h.settle();
        assert_ne!(h.state().state, DeviceState::Playing);
        assert_eq!(
            h.owner.queues.control_action,
            Some((
                h.owner.action,
                if stop {
                    DesiredState::Stopped
                } else {
                    DesiredState::Paused
                }
            ))
        );
        eprintln!(
            "EOF supersession stop={stop}: snapshot={:?}, receipt={:?}",
            h.state(),
            h.owner.view.queues.last_retirement
        );
        // The retired snapshot may retain historical EOF consumption. The
        // accepted control action and durable reopen, not that history, prove Stop0.
        let root = h.preserve();
        let mut restored = Harness::reopen(root);
        assert_eq!(
            restored.state().position_frames,
            if stop { 0 } else { 48000 }
        );
        assert_ne!(restored.state().state, DeviceState::Playing);
        restored.close();
    }
}

#[test]
fn application_queues_exhausted_delayed_tail_observation_does_not_restart() {
    let mut h = Harness::new();
    h.row(1);
    h.send(Command::Pause);
    until(|| {
        h.tick();
        h.state().worker_completed.then_some(())
    });
    let state = h.state();
    h.send(Command::Seek {
        seconds: 0.99,
        track: TrackId::new(1).unwrap(),
        generation: state.generation,
        source_session: state.source_session,
    });
    h.tick();
    h.simulation.credit.store(48000, Ordering::Release);
    h.send(Command::Play);
    let admitted = until(|| {
        h.tick();
        (h.owner.queues.phase == Phase::Target).then(|| h.owner.queues.target.unwrap())
    });
    // Deliberately delay only Application's admission observation. The actual
    // player/decoder/render owners consume the remaining tail and finish normally.
    eprintln!(
        "Delayed tail admitted={admitted:?}, origin={}",
        h.owner
            .queues
            .job
            .as_ref()
            .unwrap()
            .cursor
            .as_ref()
            .unwrap()
            .consumed_frames
    );
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.owner.eq_tick();
        let state = h.state(); // Poll only the facade's actual owner.
        if state.state == DeviceState::Ended {
            return Some(());
        }
        let player = h.owner.playback.as_ref().unwrap();
        player.needs_successor().then(|| {
            player.queue_successor(None, 0, 0).unwrap();
        })
    });
    eprintln!("Delayed tail Finish/EOF observed: {:?}", h.state());
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.owner.eq_tick();
        (h.state().state == DeviceState::Ended).then_some(())
    });
    assert_eq!(h.state().position_frames, 48000);
    h.settle();
    assert_eq!(h.state().generation, admitted.generation);
    assert_eq!(h.state().state, DeviceState::Ended);
    h.close();
}

#[path = "queue_logic_repair.rs"]
mod logic_repair;

#[path = "source_recovery_backend.rs"]
mod source_recovery;

fn native_play_failed_import_revision(h: &mut Harness) {
    let old = h.owner.library.database_generation();
    let folder = h._root.paths.root().join("generated-rejected-import");
    fs::create_dir_all(&folder).unwrap();
    for name in ["rejected-a.flac", "rejected-b.flac"] {
        fs::write(
            folder.join(name),
            b"Generated deliberately invalid media fixture",
        )
        .unwrap();
    }
    let request = h.owner.library.try_import(&folder).unwrap();
    eprintln!("catalog probe: failed import admitted request={request}, previous revision={old}");
    let progress = until(|| {
        while h.owner.library.try_result().is_some() {}
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(p)
    });
    assert_eq!(progress.discovered, 2);
    assert_eq!(progress.committed, 0);
    assert_eq!(progress.errors, 2);
    assert_eq!(progress.status, crate::import::ImportStatus::Incomplete);
    assert!(
        !progress.completion_fence,
        "incomplete scan must not gain full-source reconciliation authority"
    );
    assert!(h.owner.library.database_generation() > old);
    eprintln!(
        "catalog probe: failed import complete errors={}, committed={}, revision={}",
        progress.errors,
        progress.committed,
        h.owner.library.database_generation()
    );
    // Same explicit revision observation as Application::run, without a UI loop.
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
}

fn native_play_retire_selected_probe_owner(h: &mut Harness) {
    // Select can retain a stopped source preparation on the serial decoder.
    // These catalog-only fixtures need genuine free probe ownership, rather
    // than the import's correct two-second playback-contention deferral.
    h.send(Command::Stop);
    until(|| {
        h.owner.poll_retirement();
        h.tick();
        let state = h.state();
        (state.state == DeviceState::Stopped && state.worker_completed
            && state.output_stop_acknowledged && h.owner.queues.phase == Phase::Idle)
            .then_some(())
    });
    assert!(h.simulation.first_samples().is_empty());
}

#[test]
fn application_queues_import_begin_preserves_active_output() {
    use crate::import::tests::{ReconciliationBoundary, ReconciliationHold};
    let mut h = Harness::new();
    h.row(1);
    let before = h.state();
    let active = h.owner.queues.active.unwrap();
    let facts = h
        .owner
        .selected_source
        .as_ref()
        .unwrap()
        .0
        .technical
        .clone();
    let calls = h
        .owner
        .audio_engine
        .handle()
        .probe()
        .provider_calls_for_test();
    let folder = h._root.paths.root().join("new-import");
    fs::create_dir(&folder).unwrap();
    wave(&folder.join("new.wav"), 48000);
    let hold = ReconciliationHold::new(&folder, ReconciliationBoundary::BeforeEnumeration);
    let request = h.owner.library.try_import(&folder).unwrap();
    let reached = hold.reached();
    assert_eq!(reached.request_id, request);
    let revision = h.owner.library.database_generation();
    assert!(revision > active.library_revision);
    assert_eq!(h.owner.library.import_progress().committed, 0);
    assert_eq!(
        h.owner
            .audio_engine
            .handle()
            .probe()
            .provider_calls_for_test(),
        calls
    );
    // Reproduce the normal Application revision-observation edge while the
    // original scanner is held after Begin, before enumeration or any probe.
    h.owner.view.database_generation = revision;
    h.owner.queue_library_changed();
    let mut prior = String::new();
    until(|| {
        h.tick();
        let state = h.state();
        let key = format!(
            "{:?}/{}/{:?}",
            h.owner.queues.phase, state.generation, state.state
        );
        if key != prior {
            eprintln!(
                "IMPORT_BEGIN_TRACE phase={:?} revision={} active={:?} generation={} source_session={} state={:?} probe_calls={} committed={}",
                h.owner.queues.phase,
                h.owner.library.database_generation(),
                h.owner.queues.active,
                state.generation,
                state.source_session,
                state.state,
                h.owner
                    .audio_engine
                    .handle()
                    .probe()
                    .provider_calls_for_test(),
                h.owner.library.import_progress().committed
            );
            prior = key;
        }
        (h.owner.queues.phase == Phase::Idle
            && !h.owner.queues.library_dirty
            && !h.owner.queues.catalog_dirty)
            .then_some(())
    });
    let after = h.state();
    let fresh = h.owner.queues.active.unwrap();
    assert_eq!(
        (active.id, active.generation, active.revision),
        (fresh.id, fresh.generation, fresh.revision)
    );
    assert_eq!(h.owner.selected_source.as_ref().unwrap().0.technical, facts);
    assert_eq!(h.owner.library.import_progress().committed, 0);
    assert_eq!(
        h.owner
            .audio_engine
            .handle()
            .probe()
            .provider_calls_for_test(),
        calls
    );
    drop(hold);
    let progress = until(|| {
        let revision = h.owner.library.database_generation();
        if revision != h.owner.view.database_generation {
            h.owner.view.database_generation = revision;
            h.owner.queue_library_changed();
        }
        h.tick();
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(p)
    });
    assert_eq!(progress.status, crate::import::ImportStatus::Deferred);
    assert_eq!(
        progress.probe_stop_reason,
        crate::metadata::technical::ProbeStopReason::AvailabilityExpired
    );
    assert_eq!(
        (progress.parsed, progress.committed, progress.errors),
        (0, 0, 0)
    );
    assert!(!progress.completion_fence && !progress.reconciliation_complete);
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    h.settle();
    assert_eq!(h.state().generation, before.generation);
    h.close();
    assert_eq!(
        after.generation, before.generation,
        "Begin bookkeeping must not retire and re-admit output"
    );
    assert_eq!(after.source_session, before.source_session);
}

fn import_bookkeeping_revision(h: &mut Harness) {
    use crate::import::tests::{ReconciliationBoundary, ReconciliationHold};
    let folder = h._root.paths.root().join("bookkeeping-only");
    fs::create_dir_all(&folder).unwrap();
    let hold = ReconciliationHold::new(&folder, ReconciliationBoundary::BeforeEnumeration);
    let request = h.owner.library.try_import(&folder).unwrap();
    assert_eq!(hold.reached().request_id, request);
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    h.settle();
    drop(hold);
    until(|| {
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(())
    });
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    h.settle();
}

#[test]
fn application_queues_import_preserves_accepted_next_and_finish() {
    for mode in [settings::RepeatMode::Off, settings::RepeatMode::One] {
        let mut h = Harness::new();
        h.preferences(mode, false);
        h.row(1);
        let receipt = until(|| {
            h.tick();
            h.owner.playback.as_ref().unwrap().successor_receipt()
        });
        assert_eq!(
            receipt.source_session.is_some(),
            mode == settings::RepeatMode::One
        );
        let before = h.state();
        let epoch = h.owner.epoch;
        import_bookkeeping_revision(&mut h);
        assert_eq!(h.state().generation, before.generation);
        assert_eq!(h.state().source_session, before.source_session);
        assert_eq!(h.owner.epoch, epoch);
        assert_eq!(
            h.owner.playback.as_ref().unwrap().successor_receipt(),
            Some(receipt)
        );
        h.close();
    }
}

#[test]
fn application_queues_import_stale_checkpoint_receipt_rechecks_without_retirement() {
    use crate::import::tests::{ReconciliationBoundary, ReconciliationHold};
    let mut h = Harness::new();
    h.row(1);
    let before = h.state();
    let active = h.owner.queues.active;
    let folder = h._root.paths.root().join("held-empty-import");
    fs::create_dir(&folder).unwrap();
    let hold = ReconciliationHold::new(&folder, ReconciliationBoundary::BeforeEnumeration);
    let request = h.owner.library.try_import(&folder).unwrap();
    hold.reached();
    h.owner.queue_library_changed();
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == Phase::VerifySource)
            .then_some(())
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(reply.result().unwrap(), S::Done));
    let checked = h
        .owner
        .queues
        .job
        .as_ref()
        .unwrap()
        .destination
        .unwrap()
        .library_revision;
    drop(hold);
    until(|| {
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(())
    });
    assert!(h.owner.library.database_generation() > checked);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(
        h.owner.queues.active, active,
        "stale receipt cannot promote active stamp"
    );
    assert!(h.owner.queues.library_dirty);
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.settle();
    assert_eq!(h.state().generation, before.generation);
    assert_eq!(h.state().source_session, before.source_session);
    assert_eq!(
        h.owner.queues.active.unwrap().library_revision,
        h.owner.library.database_generation()
    );
    h.close();
}

#[test]
fn application_queues_import_changed_collection_keeps_real_reconciliation() {
    let mut h = Harness::new();
    let id = h.create("Mutable source", Some(1));
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    let before = h.state();
    let original = h.owner.queues.active.unwrap();
    // Real SQL content mutation under the existing bounded request. A later
    // library observation must not mistake its changed content for bookkeeping.
    h.sql(
        R::AppendOne {
            stamp: original,
            track: TrackId::new(2).unwrap(),
        },
        |_| (),
    );
    import_bookkeeping_revision(&mut h);
    assert_ne!(h.owner.queues.active.unwrap().revision, original.revision);
    assert!(h.state().generation > before.generation);
    let retirement = h.owner.view.queues.last_retirement.unwrap();
    assert_eq!(retirement.retired_generation, before.generation);
    assert!(
        retirement.io_completed
            && retirement.output_owner_joined
            && retirement.output_stop_acknowledged
    );
    h.close();
}

#[test]
fn application_queues_import_rejects_mismatching_source_cursor() {
    let mut h = Harness::new();
    h.row(1);
    let before = h.state();
    let original = h.owner.queues.active;
    h.owner.queue_start_verification();
    // Exercise actual Checkpoint SQL authentication with a mismatching captured
    // source fingerprint witness; a valid collection stamp alone is insufficient.
    h.owner
        .queues
        .job
        .as_mut()
        .unwrap()
        .old
        .as_mut()
        .unwrap()
        .file_bytes += 1;
    until(|| {
        h.tick();
        (h.owner.queues.phase == Phase::State
            && matches!(
                h.owner.queues.job.as_ref().unwrap().intent,
                Intent::Reconcile
            ))
        .then_some(())
    });
    assert_eq!(h.owner.queues.active, original);
    assert_eq!(h.state().generation, before.generation);
    h.settle();
    assert!(h.state().generation > before.generation);
    assert!(h.owner.view.queues.last_retirement.unwrap().io_completed);
    h.close();
}

#[test]
fn application_queues_import_proof_cannot_override_newer_pause() {
    let mut h = Harness::new();
    h.row(1);
    h.owner.queue_start_verification();
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == Phase::VerifySource)
            .then_some(())
    });
    let reply = until(|| h.owner.library.poll_collection());
    let opens = h.simulation.first_samples().len();
    h.send(Command::Pause);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert!(h.owner.queues.library_dirty);
    h.settle();
    until(|| {
        h.tick();
        let s = h.state();
        (s.state == DeviceState::Paused && s.worker_completed && s.output_stop_acknowledged)
            .then_some(())
    });
    assert_eq!(h.state().state, DeviceState::Paused);
    assert_eq!(h.simulation.first_samples().len(), opens);
    assert_eq!(h.owner.queues.effective, DesiredState::Paused);
    h.close();
}

#[test]
fn application_queues_import_consumed_next_invalidates_old_source_proof() {
    use crate::import::tests::{ReconciliationBoundary, ReconciliationHold};
    let mut h = Harness::with_passthrough();
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Consumed source", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.tick();
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_receipt()
            .filter(|r| r.source_session.is_some())
    });
    let before = h.state();
    let original = h.owner.queues.active.unwrap().library_revision;
    let folder = h._root.paths.root().join("consumption-proof-import");
    fs::create_dir(&folder).unwrap();
    let hold = ReconciliationHold::new(&folder, ReconciliationBoundary::BeforeEnumeration);
    let request = h.owner.library.try_import(&folder).unwrap();
    assert_eq!(hold.reached().request_id, request);
    h.owner.view.database_generation = h.owner.library.database_generation();
    assert!(h.owner.view.database_generation > original);
    h.owner.queue_library_changed();
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == Phase::VerifySource)
            .then_some(())
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(reply.result().unwrap(), S::Done));
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.owner.view.playing == Some(TrackId::new(2).unwrap())).then_some(())
    });
    let consumed = h.state();
    assert_ne!(consumed.source_session, before.source_session);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert!(h.owner.queues.library_dirty);
    h.settle();
    assert_eq!(h.state().generation, before.generation);
    assert_eq!(h.state().source_session, consumed.source_session);
    assert_eq!(
        h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
        TrackId::new(2).unwrap()
    );
    drop(hold);
    until(|| {
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(())
    });
    h.owner.queue_library_changed();
    h.settle();
    assert_eq!(h.state().generation, before.generation);
    h.close();
}

fn verification_close_cursor(phase: Phase, successor: bool, control: u8) {
    let mut h = if successor { Harness::with_passthrough() } else { Harness::new() };
    let id = h.create("Close cursor authority", Some(1));
    if successor {
        h.queue(QueueCommand::Append {
            stamp: h.stamp(id),
            track: TrackId::new(2).unwrap(),
        });
    }
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    if successor {
        until(|| {
            h.tick();
            h.owner
                .playback
                .as_ref()
                .unwrap()
                .successor_receipt()
                .filter(|r| r.source_session.is_some())
        });
    }
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.state().played_position_frames >= 128).then_some(())
    });
    h.settle();
    let initial = h.state();
    h.owner.queue_start_verification();
    let captured = h
        .owner
        .queues
        .job
        .as_ref()
        .unwrap()
        .old
        .as_ref()
        .unwrap()
        .clone();
    assert!(captured.consumed_frames > 0);
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == phase)
            .then_some(())
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), h.owner.queues.waiting.unwrap().0);
    assert!(reply.result().is_ok());
    let track = TrackId::new(if successor { 2 } else { 1 }).unwrap();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        let s = h.state();
        (h.owner.view.playing == Some(track)
            && if successor {
                s.played_position_frames > 0
            } else {
                s.played_position_frames > captured.consumed_frames
            })
        .then_some(())
    });
    let advanced = h.state();
    assert_eq!(advanced.generation, initial.generation);
    if successor {
        assert_ne!(advanced.source_session, initial.source_session);
    }
    if control != 0 {
        h.send(if control == 1 {
            Command::Pause
        } else {
            Command::Stop
        });
        until(|| {
            h.tick();
            let s = h.state();
            (s.state
                == if control == 1 {
                    DeviceState::Paused
                } else {
                    DeviceState::Stopped
                }
                && s.worker_completed
                && s.output_stop_acknowledged)
                .then_some(())
        });
    }
    let opens = h.simulation.first_samples().len();
    h.simulation.halt_credit.store(32, Ordering::Release);
    // Close is admitted while this original SQL reply is still owned. Its
    // disposition must not promote the provisional source/position to final.
    h.owner.shared.closing.store(true, Ordering::Release);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert!(h.owner.queues.job.as_ref().unwrap().verification.is_some());
    h.owner.run();
    let retirement = h.owner.view.queues.last_retirement.unwrap();
    let expected = retirement
        .control_origin
        .map(|o| o.frame)
        .or(retirement.consumed_frame)
        .or(retirement.validated_frame)
        .unwrap();
    let shutdown = h.owner.view.shutdown_error.clone();
    assert_eq!(h.owner.view.state, ApplicationState::Closed);
    assert!(h.owner.library.shutdown_ready() && h.owner.audio_engine.finished());
    assert!(h.owner.preparation.owner.is_none() && h.owner.retiring.is_none());
    assert_eq!(
        h.simulation.first_samples().len(),
        opens,
        "close cannot reopen output"
    );
    let Harness {
        app,
        owner,
        simulation,
        _root,
    } = h;
    drop(app);
    drop(owner);
    drop(simulation);
    // Read durability through a new real worker after all original joins.
    let mut restored = Harness::reopen(_root);
    let saved = restored.sql(R::Cursor(restored.stamp(id)), |r| match r {
        S::Cursor(Some(c)) => c.clone(),
        _ => panic!("final cursor missing"),
    });
    let autoplay = restored.state().state == DeviceState::Playing;
    let reopened_output = restored.simulation.first_samples().len();
    restored.close();
    eprintln!(
        "Q1_CLOSE phase={phase:?} successor={successor} control={control} captured_track={} captured_frame={} final_track={} final_frame={expected} saved_track={} saved_frame={} consumed_session={:?} ack={} io={} joined={}",
        captured.track.get(),
        captured.consumed_frames,
        track.get(),
        saved.track.get(),
        saved.consumed_frames,
        retirement.consumed_identity.map(|i| i.source_generation),
        retirement.output_stop_acknowledged,
        retirement.io_completed,
        retirement.output_owner_joined
    );
    assert!(shutdown.is_none(), "{shutdown:?}");
    assert!(
        retirement.reusable
            && retirement.output_stop_acknowledged
            && retirement.io_completed
            && retirement.output_owner_joined
    );
    assert!(!autoplay && reopened_output == 0);
    if control == 2 {
        assert_eq!(expected, 0);
    } else {
        assert!(expected > 0);
    }
    if successor {
        assert_eq!(
            retirement.consumed_identity.unwrap().source_generation,
            advanced.source_session
        );
    } else if control == 0 {
        assert!(expected > captured.consumed_frames);
    }
    assert_eq!(
        saved.track, track,
        "final retirement source must own close cursor"
    );
    assert_eq!(
        saved.consumed_frames, expected,
        "final retirement frame must own close cursor"
    );
}

#[test]
fn application_queues_verification_close_same_source_final_cursor() {
    for phase in [Phase::VerifyIdentity, Phase::VerifySource] {
        for control in 0..3 {
            verification_close_cursor(phase, false, control);
        }
    }
}

#[test]
fn application_queues_verification_close_consumed_successor_final_cursor() {
    for phase in [Phase::VerifyIdentity, Phase::VerifySource] {
        verification_close_cursor(phase, true, 0);
    }
}

fn native_play_warm_count(h: &mut Harness, id: QueueId) {
    let stamp = h.stamp(id);
    let mut token = h.sql(R::BeginCount(stamp), |r| match r {
        S::Scan(Some(token)) => *token,
        _ => panic!("count did not begin"),
    });
    loop {
        let (next, progress) = h.sql(R::Scan(token), |r| match r {
            S::ScanProgress { token, progress } => (*token, *progress),
            _ => panic!("count did not progress"),
        });
        assert!(progress.inspected <= 128);
        if progress.complete {
            break;
        }
        token = next;
    }
    h.queue(QueueCommand::Refresh);
}

fn native_play_selected_row(h: &Harness) -> &QueueRow {
    h.owner.view.queues.rows.iter().find(|row| {
        matches!(row.stamp.id, CollectionId::Queue(id) if Some(id) == h.owner.view.queues.selected)
    }).unwrap()
}

#[test]
fn application_queues_native_play_catalog_revision_after_zero_commit_failure() {
    let mut h = Harness::new();
    let a = h.create("Count currency", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(a),
        track: TrackId::new(2).unwrap(),
    });
    eprintln!("catalog probe: fixture created");
    native_play_warm_count(&mut h, a);
    eprintln!("catalog probe: count warmed");
    h.queue(QueueCommand::Select(a));
    native_play_retire_selected_probe_owner(&mut h);
    eprintln!("catalog probe: selected before revision change");
    assert_eq!(native_play_selected_row(&h).count, Some(2));
    native_play_failed_import_revision(&mut h);
    eprintln!(
        "catalog probe: revision observation applied, settling phase={:?}",
        h.owner.queues.phase
    );
    h.settle();
    let row = native_play_selected_row(&h);
    assert_eq!(
        row.stamp.library_revision,
        h.owner.library.database_generation(),
        "selected QueueRow must publish current authority after failed import"
    );
    assert_eq!(row.count, Some(2));
    assert_ne!(h.state().state, DeviceState::Playing);
    assert!(h.simulation.first_samples().is_empty());
    h.close();
}

#[test]
fn application_queues_native_play_catalog_normal_same_and_alternate_select_count() {
    let mut h = Harness::new();
    let a = h.create("First count", Some(1));
    let b = h.create("Second count", Some(3));
    // Invalidate mutation-maintained count caches before normal selection.
    native_play_failed_import_revision(&mut h);
    for id in [a, a, b, b] {
        h.queue(QueueCommand::Select(id));
        let row = native_play_selected_row(&h);
        assert_eq!(
            row.stamp.library_revision,
            h.owner.library.database_generation()
        );
        assert_eq!(
            row.count,
            Some(1),
            "ordinary selected queue must settle an unknown authoritative count"
        );
    }
    let generation = h.state().generation;
    h.queue(QueueCommand::Select(b));
    assert_eq!(
        h.state().generation,
        generation,
        "same queue catalog refresh cannot readmit audio"
    );
    assert!(h.simulation.first_samples().is_empty());
    h.close();
}

#[test]
fn application_queues_native_play_catalog_empty_is_known_zero() {
    let mut h = Harness::new();
    let empty = h.create("Empty count", None);
    native_play_failed_import_revision(&mut h);
    h.queue(QueueCommand::Select(empty));
    assert_eq!(native_play_selected_row(&h).count, Some(0));
    assert!(h.simulation.first_samples().is_empty());
    h.close();
}

#[test]
fn application_queues_native_play_catalog_refresh_without_active_transport_is_read_only() {
    let mut h = Harness::new();
    let a = h.create("Selected without transport", Some(1));
    h.queue(QueueCommand::Select(a));
    native_play_retire_selected_probe_owner(&mut h);
    let generation = h.state().generation;
    h.owner.queues.active = None;
    native_play_failed_import_revision(&mut h);
    h.settle();
    let row = native_play_selected_row(&h);
    assert_eq!(
        row.stamp.library_revision,
        h.owner.library.database_generation()
    );
    assert_eq!(row.count, Some(1));
    assert!(
        h.owner.queues.active.is_none(),
        "catalog publication cannot invent active transport authority"
    );
    assert_eq!(h.state().generation, generation);
    assert!(h.simulation.first_samples().is_empty());
    h.close();
}

#[test]
fn application_queues_native_play_catalog_bounded_stale_scan_and_selection_supersession() {
    let mut h = Harness::new();
    let large = h.create("129 available occurrences", Some(1));
    let empty = h.create("Superseding empty", None);
    // AppendOne is idempotent for an existing track. Use distinct generated
    // descriptors to exercise more than128physical membership candidates.
    let folder = h._root.paths.root().join("generated-count-members");
    fs::create_dir(&folder).unwrap();
    for id in 4..=129 {
        wave(&folder.join(format!("member-{id:03}.wav")), 64);
    }
    let request = h.owner.library.try_import(&folder).unwrap();
    until(|| {
        while h.owner.library.try_result().is_some() {}
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then(|| {
            assert_eq!(p.committed, 126);
            assert_eq!(p.errors, 0);
        })
    });
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    h.queue(QueueCommand::Refresh);
    let mut stamp = h.stamp(large);
    for id in 2..=129 {
        stamp = h.sql(
            R::AppendOne {
                stamp,
                track: TrackId::new(id).unwrap(),
            },
            |r| match r {
                S::Stamp(stamp) => *stamp,
                _ => panic!("fixture append did not publish"),
            },
        );
    }
    h.queue(QueueCommand::Refresh);
    native_play_failed_import_revision(&mut h);
    h.send(Command::Queue(QueueCommand::Select(large)));
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, phase)| phase == Phase::CatalogScan)
            .then_some(())
    });
    let reply = until(|| h.owner.library.poll_collection());
    match reply.result().unwrap() {
        S::ScanProgress { progress, .. } => {
            assert_eq!(progress.inspected, 128);
            assert!(!progress.complete);
            assert_eq!(progress.count, 128);
        }
        _ => panic!("first bounded scan response missing"),
    }
    assert_eq!(
        native_play_selected_row(&h).count,
        None,
        "partial scan is not a count witness"
    );
    native_play_failed_import_revision(&mut h);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.send(Command::Queue(QueueCommand::Select(empty)));
    h.settle();
    assert_eq!(h.owner.view.queues.selected, Some(empty));
    assert_eq!(native_play_selected_row(&h).count, Some(0));
    assert!(
        h.owner
            .view
            .queues
            .rows
            .iter()
            .filter(|r| r.stamp.id == CollectionId::Queue(large))
            .all(|r| r.count.is_none()),
        "stale prefix count cannot overwrite a replacement catalog"
    );
    h.queue(QueueCommand::Select(large));
    assert_eq!(native_play_selected_row(&h).count, Some(129));
    assert_eq!(
        native_play_selected_row(&h).stamp.library_revision,
        h.owner.library.database_generation()
    );
    assert!(h.simulation.first_samples().is_empty());
    assert!(!h.owner.queues.halted);
    h.close();
}

// GPL-3.0-only. Parent-authorized isolated discriminator with future public-command control.
#[test]
fn review_switch_import_after_inspect_keeps_queue_available() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    let b = h.create("B", Some(2));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    h.send(Command::Pause);
    h.settle();
    h.send(Command::Queue(QueueCommand::Select(b)));
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, phase)| phase == Phase::Inspect)
            .then_some(())
    });
    // Obtain the old Summary reply before the import. No queue tick occurs
    // while this original reply is borrowed and the library revision advances.
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(reply.result().unwrap(), S::Summary(_)));
    let before = h.owner.library.database_generation();
    let empty = h._root.paths.root().join("unrelated-empty-import");
    fs::create_dir(&empty).unwrap();
    let request = h.owner.library.try_import(&empty).unwrap();
    let progress = until(|| {
        while h.owner.library.try_result().is_some() {}
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(p)
    });
    assert_eq!(progress.status, crate::import::ImportStatus::Completed);
    assert_eq!(
        (progress.discovered, progress.committed, progress.errors),
        (0, 0, 0)
    );
    assert!(h.owner.library.database_generation() > before);
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    until(|| {
        h.tick();
        (h.owner.queues.halted
            || (h.owner.queues.phase == Phase::Idle && h.owner.queues.commands.is_empty()))
        .then_some(())
    });
    let halted = h.owner.queues.halted;
    let error = h.owner.view.queues.persistence_error.clone();
    let selected = h.owner.view.queues.selected;
    eprintln!("switch/import: selected={selected:?}, halted={halted}, error={error:?}");
    // Test a distinct later public queue operation, rather than inferring
    // future unavailability solely from the private halted flag.
    let followup = h.app.try_queue_command(QueueCommand::Select(b)).unwrap();
    h.drain_commands();
    let followup_ack = until(|| {
        h.tick();
        h.owner
            .view
            .queues
            .acknowledgment
            .filter(|ack| ack.ticket == followup)
    });
    eprintln!(
        "followup Select: ticket={:?}, ack={followup_ack:?}, selected={:?}, target={:?}",
        followup, h.owner.view.queues.selected, h.owner.view.queues.target
    );
    assert!(!followup_ack.ticket.0.eq(&0));
    // Original normal shutdown/join before the finding assertion.
    h.close();
    assert!(
        !halted,
        "Unrelated import terminally disabled queue switching: {error:?}; later public Select={followup_ack:?}"
    );
    assert_eq!(
        followup_ack.outcome,
        QueueOutcome::Completed,
        "A fresh explicit queue command must remain available after safe cancellation"
    );
}

// GPL-3.0-only. Focused rejected-switch owner/worker regressions.
fn switch_recovery_empty_import(h: &mut Harness, label: &str) {
    let before = h.owner.library.database_generation();
    let folder = h._root.paths.root().join(label);
    fs::create_dir(&folder).unwrap();
    let request = h.owner.library.try_import(&folder).unwrap();
    let p = until(|| {
        while h.owner.library.try_result().is_some() {}
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(p)
    });
    assert_eq!(p.status, crate::import::ImportStatus::Completed);
    assert_eq!((p.discovered, p.committed, p.errors), (0, 0, 0));
    assert!(h.owner.library.database_generation() > before);
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
}

fn switch_recovery_fixture() -> (Harness, QueueId, QueueId, u64) {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    let b = h.create("B", Some(2));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.state().played_position_frames >= 128).then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    h.send(Command::Pause);
    until(|| {
        h.tick();
        let s = h.state();
        (s.state == DeviceState::Paused && s.output_stop_acknowledged && s.worker_completed)
            .then_some(())
    });
    h.settle();
    let frame = h.state().position_frames;
    assert!(frame > 0);
    (h, a, b, frame)
}

fn switch_recovery_inspect(h: &mut Harness, b: QueueId) -> w::Reply {
    h.send(Command::Queue(QueueCommand::Select(b)));
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, phase)| phase == Phase::Inspect)
            .then_some(())
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(reply.result().unwrap(), S::Summary(_)));
    reply
}

fn switch_recovery_settle(h: &mut Harness) {
    until(|| {
        h.owner.poll_retirement();
        h.tick();
        assert!(!h.owner.queues.halted, "{:?}", h.owner.view.error);
        (h.owner.queues.phase == Phase::Idle
            && h.owner.queues.commands.is_empty()
            && !h.owner.queues.library_dirty
            && !h.owner.queues.catalog_dirty
            && h.owner.retiring.is_none())
        .then_some(())
    });
}

#[test]
fn application_queues_switch_recovery_source_loss_never_admits_another_track() {
    for lost in [1, 2] {
        let (mut h, a, b, _) = switch_recovery_fixture();
        let reply = switch_recovery_inspect(&mut h, b);
        source_disposition::settle_source_maintenance(&mut h);
        h.owner.list_sources(0);
        let page = until(|| h.owner.library.poll_source_result());
        h.owner.source_result(page);
        let id = h
            .owner
            .view
            .sources
            .page
            .as_ref()
            .unwrap()
            .sources
            .iter()
            .find(|s| s.path.ends_with(&format!("generated-{lost}.wav")))
            .unwrap()
            .id;
        h.owner
            .request_source_removal(id, h.owner.view.sources.page_request);
        let token = h.owner.view.sources.confirmation.as_ref().unwrap().token;
        h.owner.confirm_source_removal(token);
        let removed = until(|| h.owner.library.poll_source_result());
        h.owner.view.database_generation = h.owner.library.database_generation();
        h.owner.queue_library_changed();
        h.owner.source_result(removed);
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
        switch_recovery_settle(&mut h);
        assert_eq!(h.owner.view.queues.selected, Some(a));
        assert!(!matches!(
            h.owner.refresh_playback_snapshot().map(|s| s.state),
            Some(DeviceState::Playing | DeviceState::Draining)
        ));
        assert_eq!(
            h.owner.view.queues.acknowledgment.unwrap().outcome,
            QueueOutcome::Failed
        );
        if lost == 1 {
            assert_eq!(h.owner.view.queues.target, None);
            assert_eq!(
                h.sql(R::Cursor(h.stamp(a)), |r| match r {
                    S::Cursor(c) => c.clone(),
                    _ => panic!(),
                }),
                None
            );
        }
        h.queue(QueueCommand::Select(b));
        assert!(!matches!(
            h.owner.refresh_playback_snapshot().map(|s| s.state),
            Some(DeviceState::Playing | DeviceState::Draining)
        ));
        if lost == 2 {
            assert_eq!(h.owner.view.queues.target, None);
        }
        h.close();
    }
}

#[test]
fn application_queues_switch_recovery_newer_controls_keep_authority() {
    for control in 0..4 {
        let (mut h, a, b, frame) = switch_recovery_fixture();
        let c = h.create("C", Some(3));
        let reply = switch_recovery_inspect(&mut h, b);
        let original = h.owner.queues.job.as_ref().unwrap().ticket;
        let operation = h.owner.queues.job.as_ref().unwrap().operation;
        switch_recovery_empty_import(&mut h, "control-import");
        if control == 0 {
            h.send(Command::Stop);
        }
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
        until(|| {
            h.tick();
            h.owner
                .queues
                .waiting
                .is_some_and(|(_, phase)| phase == Phase::Checkpoint)
                .then_some(())
        });
        assert!(h.owner.queues.job.as_ref().unwrap().rejected_switch);
        assert_eq!(h.owner.queues.job.as_ref().unwrap().operation, operation);
        assert_eq!(h.owner.queues.job.as_ref().unwrap().ticket, original);
        let reply = until(|| h.owner.library.poll_collection());
        assert!(matches!(reply.result().unwrap(), S::Done));
        match control {
            1 => {
                h.send(Command::Stop);
                h.send(Command::Pause);
            }
            2 => h.send(Command::Pause),
            3 => h.send(Command::Queue(QueueCommand::Select(c))),
            _ => (),
        }
        let latest = h.owner.shared.latest_action.load(Ordering::Acquire);
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
        switch_recovery_settle(&mut h);
        assert_eq!(h.owner.action, latest);
        assert_eq!(
            h.owner.view.queues.selected,
            Some(if control == 3 { c } else { a })
        );
        assert_ne!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
        assert!(!matches!(
            h.state().state,
            DeviceState::Playing | DeviceState::Draining
        ));
        let saved = h.sql(R::Cursor(h.stamp(a)), |r| match r {
            S::Cursor(c) => c.clone().unwrap(),
            _ => panic!(),
        });
        assert_eq!(saved.consumed_frames, if control < 2 { 0 } else { frame });
        if control == 3 {
            assert_eq!(
                h.owner.view.queues.acknowledgment.unwrap().outcome,
                QueueOutcome::Completed
            );
        } else {
            assert_eq!(h.owner.view.queues.acknowledgment.unwrap().ticket, original);
            assert_eq!(
                h.owner.view.queues.acknowledgment.unwrap().outcome,
                QueueOutcome::Failed
            );
        }
        h.close();
    }
}

#[test]
fn application_queues_switch_recovery_repeated_revision_is_bounded() {
    let (mut h, a, b, _) = switch_recovery_fixture();
    let reply = switch_recovery_inspect(&mut h, b);
    switch_recovery_empty_import(&mut h, "revision-one");
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    for (phase, label) in [
        (Phase::ValidateCursor, "revision-two"),
        (Phase::RefreshMember, "revision-three"),
    ] {
        until(|| {
            h.tick();
            h.owner
                .queues
                .waiting
                .is_some_and(|(_, p)| p == phase)
                .then_some(())
        });
        let reply = until(|| h.owner.library.poll_collection());
        switch_recovery_empty_import(&mut h, label);
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
    }
    switch_recovery_settle(&mut h);
    assert_eq!(h.owner.view.queues.selected, Some(a));
    assert!(!matches!(
        h.state().state,
        DeviceState::Playing | DeviceState::Draining
    ));
    h.queue(QueueCommand::Select(b));
    assert_eq!(
        h.owner.view.queues.acknowledgment.unwrap().outcome,
        QueueOutcome::Completed
    );
    h.close();
}

#[test]
fn application_queues_switch_recovery_close_keeps_final_or_stop_cursor() {
    for stopped in [false, true] {
        let (mut h, a, b, frame) = switch_recovery_fixture();
        let reply = switch_recovery_inspect(&mut h, b);
        switch_recovery_empty_import(&mut h, "close-import");
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
        until(|| {
            h.tick();
            h.owner
                .queues
                .waiting
                .is_some_and(|(_, p)| p == Phase::Checkpoint)
                .then_some(())
        });
        let reply = until(|| h.owner.library.poll_collection());
        assert!(matches!(reply.result().unwrap(), S::Done));
        if stopped {
            h.send(Command::Stop);
        }
        h.owner.shared.closing.store(true, Ordering::Release);
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
        let root = h.preserve();
        let mut reopened = Harness::reopen(root);
        assert_eq!(reopened.owner.view.queues.selected, Some(a));
        let saved = reopened.sql(R::Cursor(reopened.stamp(a)), |r| match r {
            S::Cursor(c) => c.clone().unwrap(),
            _ => panic!(),
        });
        assert_eq!(saved.consumed_frames, if stopped { 0 } else { frame });
        assert_ne!(reopened.state().state, DeviceState::Playing);
        reopened.close();
    }
}

#[test]
fn application_queues_switch_recovery_does_not_mask_backend_or_protocol_failures() {
    for kind in 0..3 {
        let (mut h, _, b, _) = switch_recovery_fixture();
        let reply = switch_recovery_inspect(&mut h, b);
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
        until(|| {
            h.tick();
            h.owner
                .queues
                .waiting
                .is_some_and(|(_, p)| p == Phase::Commit)
                .then_some(())
        });
        // A lost completion can conceal a committed Select. No typed rollback
        // acknowledgment exists, so the original fail-closed policy must remain.
        let reply = until(|| h.owner.library.poll_collection());
        assert!(matches!(reply.result().unwrap(), S::Done));
        drop(reply);
        h.owner.queues.waiting = None;
        let error = match kind {
            0 => {
                crate::worker::LibraryError::Io(io::Error::other("generated unknown Select result"))
            }
            1 => crate::worker::LibraryError::RuntimeCleanup {
                primary: None,
                cleanup: None,
            },
            _ => crate::collections::CollectionError::InvalidPage.into(),
        };
        h.owner.queue_response(Phase::Commit, Err(&error));
        let halted = h.owner.queues.halted;
        assert!(
            !h.owner
                .queues
                .job
                .as_ref()
                .is_some_and(|j| j.rejected_switch)
        );
        h.close();
        assert!(
            halted,
            "unknown backend/protocol outcome was incorrectly recovered: {kind}"
        );
    }
}

// The older boundary tests inject continuous A/B output deliberately. Give that
// output a real current queue before testing the modern asynchronous Resume path.
impl Owner {
    pub(crate) fn queued_row_activation(&self) -> Option<TrackId> {
        let mut candidates = self.queues.commands.iter().filter_map(|(action, ticket, intent)| {
            match intent {
                Intent::Command(QueueCommand::PlayRow(track))
                    if ticket.0 == 0 && *action == self.shared.latest_action.load(Ordering::Acquire) => Some(*track),
                _ => None,
            }
        });
        let candidate = candidates.next();
        assert!(candidates.next().is_none());
        candidate
    }

    pub(crate) fn initialize_boundary_fixture_queue(&mut self) {
        fn sql<T>(owner: &mut Owner, request: R, f: impl FnOnce(&S) -> T) -> T {
            let id = owner.next_request();
            owner
                .library
                .try_collection(id, request, Default::default())
                .unwrap();
            let reply = until(|| owner.library.poll_collection());
            assert_eq!(reply.request_id(), id);
            f(reply.result().unwrap())
        }
        let mut stamp = sql(
            self,
            R::CreateQueue(CollectionName::new("Boundary fixture").unwrap()),
            |r| match r {
                S::Stamp(s) => *s,
                _ => panic!("{r:?}"),
            },
        );
        for track in 1..=3 {
            stamp = sql(
                self,
                R::AppendOne {
                    stamp,
                    track: TrackId::new(track).unwrap(),
                },
                |r| match r {
                    S::Stamp(s) => *s,
                    _ => panic!("{r:?}"),
                },
            );
        }
        let state = sql(self, R::State, |r| match r {
            S::State(s) => *s,
            _ => panic!("{r:?}"),
        });
        sql(
            self,
            R::Select {
                expected: state,
                target: stamp,
                old: None,
            },
            |_| (),
        );
        self.queues.state = Some(sql(self, R::State, |r| match r {
            S::State(s) => *s,
            _ => panic!("{r:?}"),
        }));
        self.queues.active = Some(stamp);
        self.queues.initialized = true;
        self.queues.catalog_dirty = false;
        self.initialize_eq_coordinator(correction_tests::neutral_transport_document())
            .unwrap();
    }
}

#[test]
fn artwork_display_provenance_tracks_committed_paused_zero_and_not_highlight() {
    let mut h = Harness::new();
    let q = h.create("Artwork committed display", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(q),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(q));
    h.send(Command::Play);
    h.settle();
    h.owner.publish();
    let a = h.app.snapshot().unwrap().artwork_target.unwrap();
    assert_eq!(a.track, TrackId::new(1).unwrap());
    assert!(h.owner.queues.current.is_none(), "no consumed marker yet");
    h.owner.view.selected = Some(TrackId::new(2).unwrap());
    h.owner.publish();
    assert_eq!(h.app.snapshot().unwrap().artwork_target.as_ref(), Some(&a));
    h.send(Command::Pause);
    h.settle();
    until(|| {
        h.tick();
        (h.state().state == DeviceState::Paused && h.state().worker_completed).then_some(())
    });
    h.owner.publish();
    assert_eq!(h.app.snapshot().unwrap().artwork_target.as_ref(), Some(&a));
    h.send(Command::Next);
    h.settle();
    h.owner.publish();
    let b = h.app.snapshot().unwrap().artwork_target.unwrap();
    assert_eq!(b.track, TrackId::new(2).unwrap());
    assert_eq!(h.state().state, DeviceState::Paused);
    assert_eq!(h.state().position_frames, 0);
    assert!(h.owner.queues.current.is_none());
    let source = &h.owner.selected_source.as_ref().unwrap().0;
    assert_eq!(b.source.object_key, source.path_key);
    assert_eq!(b.source.size, source.file_bytes);
    assert_eq!(b.source.mtime_ns, source.modified_ns);
    h.owner.view.playing = None;
    h.owner.publish();
    assert!(h.app.snapshot().unwrap().artwork_target.is_none());
    h.close();
}

#[test]
fn artwork_owner_incarnation_records_a_b_a_without_frontend_observation() {
    let mut h = Harness::new();
    h.row(1);
    h.owner.publish();
    let first = h.app.snapshot().unwrap().artwork_target.unwrap();
    h.row(2);
    h.row(1); // Deliberately do not publish or sample the intervening B.
    h.owner.publish();
    let last = h.app.snapshot().unwrap().artwork_target.unwrap();
    assert_eq!(first.track, last.track);
    assert_eq!(first.source, last.source);
    assert!(last.incarnation > first.incarnation);
    let before = last.clone();
    h.owner.view.playing_title = "Configured label update".into();
    h.owner.publish();
    assert_eq!(
        h.app.snapshot().unwrap().artwork_target.as_ref(),
        Some(&before)
    );
    h.close();
}
