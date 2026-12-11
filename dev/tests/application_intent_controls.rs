// GPL-3.0-only. Finite intent model, actual owner/provider and deterministic output.
#[derive(Clone, Copy, Debug)]
enum IntentOp {
    Pause,
    Seek(u32),
    Resume,
    Stop,
}
struct IntentCase {
    name: &'static str,
    ops: &'static [IntentOp],
    cross: bool,
    playing: bool,
    target: Option<u64>,
    stopped: bool,
}
#[test]
fn intent_model_halting_sequences_preserve_user_intent_and_count_acquisitions() {
    use IntentOp::*;
    let cases = [
        IntentCase {
            name: "pause-seek",
            ops: &[Pause, Seek(1)],
            cross: false,
            playing: false,
            target: Some(480),
            stopped: false,
        },
        IntentCase {
            name: "pause-seek-seek",
            ops: &[Pause, Seek(1), Seek(2)],
            cross: false,
            playing: false,
            target: Some(960),
            stopped: false,
        },
        IntentCase {
            name: "playing-seek-seek",
            ops: &[Seek(1), Seek(2)],
            cross: false,
            playing: true,
            target: Some(960),
            stopped: false,
        },
        IntentCase {
            name: "seek-pause-seek",
            ops: &[Seek(1), Pause, Seek(2)],
            cross: false,
            playing: false,
            target: Some(960),
            stopped: false,
        },
        IntentCase {
            name: "pause-seek-pause",
            ops: &[Pause, Seek(1), Pause],
            cross: false,
            playing: false,
            target: None,
            stopped: false,
        },
        IntentCase {
            name: "seek-stop",
            ops: &[Seek(1), Stop],
            cross: false,
            playing: false,
            target: None,
            stopped: true,
        },
        IntentCase {
            name: "pause",
            ops: &[Pause],
            cross: false,
            playing: false,
            target: None,
            stopped: false,
        },
        IntentCase {
            name: "playing-seek",
            ops: &[Seek(1)],
            cross: false,
            playing: true,
            target: Some(480),
            stopped: false,
        },
        IntentCase {
            name: "pause-rejected-resume-seek",
            ops: &[Pause, Resume, Seek(1)],
            cross: false,
            playing: false,
            target: Some(480),
            stopped: false,
        },
        IntentCase {
            name: "cross-pause-seek-seek",
            ops: &[Pause, Seek(1), Seek(2)],
            cross: true,
            playing: false,
            target: None,
            stopped: false,
        },
        IntentCase {
            name: "cross-playing-seek-seek",
            ops: &[Seek(1), Seek(2)],
            cross: true,
            playing: false,
            target: None,
            stopped: false,
        },
        IntentCase {
            name: "cross-pause-stop",
            ops: &[Pause, Stop],
            cross: true,
            playing: false,
            target: None,
            stopped: true,
        },
    ];
    for case in cases {
        let sandbox = Sandbox::new(case.name);
        let (mut owner, simulation, bsession, frames) = boundary_pair(&sandbox, false);
        let a = boundary_before_cross(&mut owner, &simulation, frames);
        let hold = simulation.halt_gate.arm();
        // Independent command model: Seek leaves this bit unchanged. A Resume
        // rejected by existing StoppingIO admission is not an accepted intent.
        let mut model_playing = true;
        for op in case.ops {
            match *op {
                Pause => {
                    owner.command(Command::Pause);
                    model_playing = false;
                }
                Stop => {
                    owner.command(Command::Stop);
                    model_playing = false;
                }
                Resume => {
                    assert_eq!(
                        owner.tracked_play_pause(false, true),
                        TransportOutcome::Rejected(TransportRejection::Unavailable)
                    );
                }
                Seek(step) => {
                    let stamp = owner.refresh_playback_snapshot().unwrap();
                    owner.command(Command::Seek {
                        seconds: f64::from(step) / 100.0,
                        track: owner.view.playing.unwrap(),
                        generation: stamp.generation,
                        source_session: stamp.source_session,
                    });
                    let seek = owner
                        .pending_seek
                        .as_ref()
                        .expect("Stamped seek actually admitted");
                    assert_eq!(seek.resume, model_playing, "{}: {op:?}", case.name);
                }
            }
            assert_eq!(
                owner.playback_intent == PlaybackIntent::Playing,
                model_playing,
                "{}: {op:?}",
                case.name
            );
            assert_eq!(simulation.records.lock().unwrap().len(), 1);
        }
        if case.cross {
            boundary_cross_during_halt(&simulation, frames);
        }
        drop(hold);
        boundary_wait(&mut owner, |s| {
            s.worker_completed && s.output_stop_acknowledged
        });
        owner.retries();
        let settled = boundary_wait(&mut owner, |s| {
            !matches!(s.state, DeviceState::Opening | DeviceState::StoppingIO)
        });
        let outputs = simulation.records.lock().unwrap().len();
        println!(
            "INTENT {} ops={:?} cross={} intent={:?} state={:?} outputs={} target={:?}",
            case.name,
            case.ops,
            case.cross,
            owner.playback_intent,
            settled.state,
            outputs,
            settled.requested_position_frames
        );
        assert_eq!(
            owner.playback_intent == PlaybackIntent::Playing,
            case.playing,
            "{}",
            case.name
        );
        assert_eq!(outputs, if case.playing { 2 } else { 1 }, "{}", case.name);
        assert_eq!(
            settled.state,
            if case.playing {
                DeviceState::Playing
            } else if case.stopped {
                DeviceState::Stopped
            } else {
                DeviceState::Paused
            },
            "{}",
            case.name
        );
        assert_eq!(
            settled.source_session,
            if case.cross {
                bsession
            } else {
                a.source_session
            }
        );
        if case.playing {
            assert_eq!(settled.position_frames, case.target.unwrap());
        } else {
            assert_eq!(settled.requested_position_frames, case.target);
        }
        if case.cross {
            assert_eq!(owner.view.playing, Some(TrackId::new(2).unwrap()));
        }
        boundary_close(owner);
    }
}
#[test]
fn intent_model_opening_resume_seek_and_pause_seek_keep_distinct_intents() {
    for pause_opening in [false, true] {
        let sandbox = Sandbox::new("intent-opening");
        let (mut owner, simulation, _, frames) = boundary_pair(&sandbox, false);
        let app = Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        };
        boundary_before_cross(&mut owner, &simulation, frames);
        boundary_command(&app, &mut owner, Command::Pause);
        boundary_wait(&mut owner, |s| {
            s.state == DeviceState::Paused && s.worker_completed
        });
        let hold = simulation.setup_gate.arm();
        assert_eq!(boundary_play(&app, &mut owner), TransportOutcome::Accepted);
        // Wait for actual target admission while setup remains held.
        intent_drive(&mut owner, |o| {
            o.view
                .playback
                .as_ref()
                .is_some_and(|p| p.state == DeviceState::Opening)
                && simulation.setup_gate.reached.load(Ordering::Acquire)
        });
        assert!(simulation.setup_gate.reached.load(Ordering::Acquire));
        let opening = owner.refresh_playback_snapshot().unwrap();
        assert_eq!(opening.state, DeviceState::Opening);
        if pause_opening {
            boundary_command(&app, &mut owner, Command::Pause);
        }
        let stamp = owner.refresh_playback_snapshot().unwrap();
        let track = owner.view.playing.unwrap();
        boundary_command(
            &app,
            &mut owner,
            Command::Seek {
                seconds: 0.02,
                track,
                generation: stamp.generation,
                source_session: stamp.source_session,
            },
        );
        assert_eq!(owner.pending_seek.as_ref().unwrap().resume, !pause_opening);
        assert_eq!(simulation.records.lock().unwrap().len(), 1);
        drop(hold);
        boundary_wait(&mut owner, |s| {
            s.worker_completed && s.output_stop_acknowledged
        });
        owner.retries();
        let settled = boundary_wait(&mut owner, |s| {
            s.state
                == if pause_opening {
                    DeviceState::Paused
                } else {
                    DeviceState::Playing
                }
        });
        assert_eq!(
            settled.state,
            if pause_opening {
                DeviceState::Paused
            } else {
                DeviceState::Playing
            }
        );
        assert_eq!(
            simulation.records.lock().unwrap().len(),
            if pause_opening { 1 } else { 2 }
        );
        assert_eq!(
            owner.playback_intent == PlaybackIntent::Playing,
            !pause_opening
        );
        if pause_opening {
            assert_eq!(settled.requested_position_frames, Some(960));
        } else {
            assert_eq!(settled.position_frames, 960);
        }
        println!(
            "INTENT opening pause={} state={:?} outputs={}",
            pause_opening,
            settled.state,
            simulation.records.lock().unwrap().len()
        );
        boundary_close(owner);
    }
}
fn intent_drive(owner: &mut Owner, predicate: impl Fn(&Owner) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !predicate(owner) {
        boundary_turn(owner);
        owner.refresh_playback_snapshot();
        assert!(Instant::now() < deadline, "{:?}", owner.view);
        thread::yield_now();
    }
}
fn fixture_application(owner: &Owner) -> Application {
    Application {
        shared: owner.shared.clone(),
        owner: Mutex::new((None, false)),
    }
}
fn fixture_replace_row(app: &Application, owner: &mut Owner, track: i64) {
    let track = TrackId::new(track).unwrap();
    boundary_command(app, owner, Command::Queue(QueueCommand::PlayRow(track)));
}
#[test]
fn intent_model_replacement_pause_cancels_target_without_relabel_or_reopen() {
    for prepared_target in [false, true] {
        let sandbox = Sandbox::new("intent-replacement-pause");
        let (mut owner, simulation, bsession, frames) = boundary_pair(&sandbox, false);
        let app = fixture_application(&owner);
        boundary_before_cross(&mut owner, &simulation, frames);
        owner.view.selected = Some(TrackId::new(3).unwrap());
        let hold = simulation.halt_gate.arm();
        fixture_replace_row(&app, &mut owner, 3);
        if prepared_target {
            intent_drive(&mut owner, |o| {
                o.view.queues.busy && simulation.halt_gate.reached.load(Ordering::Acquire)
            });
        }
        boundary_command(&app, &mut owner, Command::Pause);
        assert_eq!(owner.playback_intent, PlaybackIntent::Paused);
        assert!(owner.pending_start.is_none() && owner.source.is_none());
        boundary_cross_during_halt(&simulation, frames);
        drop(hold);
        intent_drive(&mut owner, |o| {
            o.retiring.is_none()
                && o.view.playing == Some(TrackId::new(2).unwrap())
                && o.view.playback.as_ref().is_none_or(|s| s.worker_completed)
        });
        assert_eq!(owner.view.selected, Some(TrackId::new(3).unwrap()));
        if let Some(snapshot) = &owner.view.playback {
            assert_eq!(snapshot.source_session, bsession);
        }
        assert_eq!(simulation.records.lock().unwrap().len(), 1);
        assert_eq!(owner.playback_intent, PlaybackIntent::Paused);
        fixture_replace_row(&app, &mut owner, 3);
        intent_drive(&mut owner, |o| {
            o.view.playing == Some(TrackId::new(3).unwrap())
                && o.view
                    .playback
                    .as_ref()
                    .is_some_and(|s| s.state == DeviceState::Playing)
        });
        assert_eq!(simulation.records.lock().unwrap().len(), 2);
        println!(
            "INTENT replacement prepared={} final=Playing(C) outputs=2 after explicit Play",
            prepared_target
        );
        boundary_close(owner);
    }
}
#[test]
fn intent_model_ended_seek_admission_and_paused_seek_require_explicit_resume() {
    let sandbox = Sandbox::new("intent-ended");
    let (mut owner, simulation, bsession, _) = boundary_pair(&sandbox, false);
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut finish_sent = false;
    let ended = loop {
        let s = owner.refresh_playback_snapshot().unwrap();
        if s.source_session == bsession && !finish_sent {
            owner
                .playback
                .as_ref()
                .unwrap()
                .queue_successor(None, owner.library.database_generation(), 1)
                .unwrap();
            finish_sent = true;
        }
        if s.state == DeviceState::Ended {
            break s;
        }
        assert!(s.failure.is_none(), "{s:?}");
        simulation.credit.store(128, Ordering::Release);
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(3));
    };
    let track = owner.view.playing.unwrap();
    owner.publish();
    assert_eq!(
        app.try_command(Command::Seek {
            seconds: 0.01,
            track,
            generation: ended.generation,
            source_session: bsession,
        }),
        Err(CommandAdmission::Superseded)
    );
    assert!(owner.pending_seek.is_none());
    assert_eq!(simulation.records.lock().unwrap().len(), 1);
    boundary_command(&app, &mut owner, Command::Pause);
    let paused = boundary_wait(&mut owner, |s| s.state == DeviceState::Paused);
    boundary_command(
        &app,
        &mut owner,
        Command::Seek {
            seconds: 0.01,
            track,
            generation: paused.generation,
            source_session: bsession,
        },
    );
    owner.retries();
    assert_eq!(
        owner
            .view
            .playback
            .as_ref()
            .unwrap()
            .requested_position_frames,
        Some(480)
    );
    assert_eq!(owner.playback_intent, PlaybackIntent::Paused);
    assert_eq!(simulation.records.lock().unwrap().len(), 1);
    assert_eq!(boundary_play(&app, &mut owner), TransportOutcome::Accepted);
    let resumed = boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    assert_eq!(resumed.position_frames, 480);
    assert_eq!(simulation.records.lock().unwrap().len(), 2);
    println!(
        "INTENT Ended->Seek rejected; Pause->Seek stays Paused(1); explicit Resume Playing(2)"
    );
    boundary_close(owner);
}
#[test]
fn intent_model_paused_navigation_changes_target_without_start_permission() {
    let sandbox = Sandbox::new("intent-paused-navigation");
    let (mut owner, simulation, _, frames) = boundary_pair(&sandbox, false);
    boundary_before_cross(&mut owner, &simulation, frames);
    owner.command(Command::Pause);
    boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Paused && s.worker_completed
    });
    owner.command(Command::Next);
    intent_drive(&mut owner, |o| {
        !o.view.queues.busy
            && o.view.queues.target == Some(TrackId::new(2).unwrap())
            && o.view.playback.as_ref().is_some_and(|s| s.state == DeviceState::Paused)
    });
    assert_eq!(owner.view.selected, Some(TrackId::new(1).unwrap()));
    assert_eq!(owner.playback_intent, PlaybackIntent::Paused);
    assert_eq!(simulation.records.lock().unwrap().iter().map(|r| r.starts).sum::<u64>(), 1);
    assert_eq!(owner.play_selected_outcome(), TransportOutcome::Accepted);
    intent_drive(&mut owner, |o| {
        o.view.playing == Some(TrackId::new(2).unwrap())
            && o.view
                .playback
                .as_ref()
                .is_some_and(|s| s.state == DeviceState::Playing)
    });
    assert_eq!(simulation.records.lock().unwrap().iter().map(|r| r.starts).sum::<u64>(), 2);
    println!("INTENT paused Next targets B without Start; explicit Play starts B");
    boundary_close(owner);
}
