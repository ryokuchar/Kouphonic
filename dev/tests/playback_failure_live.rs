// GPL-3.0-only. Actual provider/facade retirement controls with deterministic output.
#[test]
fn failure_fix_completed_loss_survives_pause_and_pending_resume() {
    use kouphonic::playback::{
        decoder::DecoderFormat,
        device::{DevicePlayback, DeviceState, EndpointPolicy},
    };
    // Completed loss wins over same-source controls; only a later explicit Resume recovers.
    for resume in [false, true] {
        let f = Fixture::frames(256);
        let library = LibraryWorker::start(f.paths.clone()).unwrap();
        let mut engine = app_engine::start_with_output::<output::Factory>(
            library.playback_authority(),
            p::OptionalRuntime::unavailable("Cross-layer synthetic notification ordering"),
        )
        .unwrap();
        library
            .install_technical_probe(engine.handle().probe())
            .unwrap();
        let source = imported(&library, &f);
        let trace = std::sync::Arc::new(output::Trace::default());
        trace.hold.store(true, Ordering::Release);
        trace.notification_after.store(16, Ordering::Release);
        // Existing helper releases a held halt on unwind, before player Drop joins.
        let sink = trace.clone();
        let mut player = DevicePlayback::with_output_factory(
            engine.handle(),
            EndpointPolicy::Default,
            Box::new(move |_, generation| {
                Ok((
                    output::Factory {
                        trace: sink.clone(),
                        generation,
                    },
                    output::signals(),
                ))
            }),
        )
        .unwrap();
        let release = output::Release(trace.clone());
        player.set_gain(0.1).unwrap();
        player
            .play_source(
                &source,
                DecoderFormat {
                    sample_rate: 48000,
                    channels: 2,
                    bits_per_sample: 64,
                    total_frames: 256,
                },
                library.database_generation(),
                1,
            )
            .unwrap();
        // Output wait has returned actual DeviceChanged; quiesce is held before
        // original task retirement. There is no sleep standing in for completion.
        until(|| trace.entered.load(Ordering::Acquire).then_some(()));
        let old = player.snapshot().generation;
        let pause = player.pause().unwrap();
        assert!(pause > old);
        let pending = if resume {
            Some(player.resume().unwrap())
        } else {
            None
        };
        drop(release);
        let settled = until(|| {
            let s = player.snapshot();
            (s.worker_completed && s.output_stop_acknowledged && s.state == DeviceState::DeviceLost)
                .then_some(s)
        });
        let detail = player.failure_detail().unwrap();
        let sessions = trace.sessions.lock().unwrap().len();
        println!(
            "FIXED queued_resume={resume} old={old} pause={pause} pending={pending:?} final={:?} failure={:?} sessions={sessions} detail={detail}",
            settled.state, settled.failure
        );
        assert!(detail.contains("DeviceChanged"));
        assert_eq!(
            settled.failure,
            Some(kouphonic::playback::device::DeviceFailure::Native(
                kouphonic::playback::device::NativeError::DeviceLost
            ))
        );
        let event = player.terminal_failure().unwrap();
        assert_eq!(event.generation, old);
        assert_eq!(event.failure, settled.failure.unwrap());
        assert_eq!(sessions, 1);
        trace.notification_after.store(0, Ordering::Release);
        player.resume().unwrap();
        let recovered = until(|| {
            let s = player.snapshot();
            (s.state == DeviceState::Ended && s.worker_completed).then_some(s)
        });
        assert!(recovered.failure.is_none());
        assert_eq!(trace.sessions.lock().unwrap().len(), 2);
        assert_eq!(trace.active.load(Ordering::Acquire), 0);
        drop(player);
        library.request_shutdown();
        engine.request_close();
        library.shutdown().unwrap();
        assert!(engine.join());
        assert_eq!(std::fs::read(&f.path).unwrap(), f.bytes);
    }
}

#[test]
fn failure_fix_initial_wake_error_returns_original_retirement_port() {
    use kouphonic::{
        pcm,
        playback::{output_policy as policy, typed_transport as t},
        settings::audio::AudioSettings,
    };
    use std::sync::Arc;
    struct Authority;
    impl p::Authority for Authority {
        fn validate(&mut self, _: &t::worker::Segment) -> p::Result<()> {
            Ok(())
        }
    }
    struct Wake {
        signal: output::Signal,
        first: AtomicBool,
        opened: Arc<AtomicBool>,
        trace: Arc<output::Trace>,
    }
    impl t::Wake for Wake {
        fn wake(&self) -> t::Result<()> {
            t::Wake::wake(&self.signal)?;
            if self.first.swap(false, Ordering::AcqRel) {
                until(|| self.opened.load(Ordering::Acquire).then_some(()));
                until(|| {
                    self.trace
                        .sessions
                        .lock()
                        .unwrap()
                        .first()
                        .is_some_and(|s| s.lock().unwrap().starts != 0)
                        .then_some(())
                });
                return Err(t::Error::Device(-77));
            }
            Ok(())
        }
    }
    impl session::Signal for Wake {
        fn wait(&self, ms: u32) -> t::Result<bool> {
            session::Signal::wait(&self.signal, ms)
        }
    }
    struct Factory {
        inner: output::Factory,
        opened: Arc<AtomicBool>,
        fail_cleanup: bool,
    }
    struct Device(output::Device, bool);
    impl t::Device for Device {
        fn clock(&mut self) -> t::Result<(u64, u64)> {
            t::Device::clock(&mut self.0)
        }
        fn write(&mut self, n: usize, b: &[u8]) -> t::Result<()> {
            t::Device::write(&mut self.0, n, b)
        }
        fn halt(&mut self) -> t::Result<()> {
            t::Device::halt(&mut self.0)?;
            if self.1 {
                Err(t::Error::Device(-88))
            } else {
                Ok(())
            }
        }
    }
    impl session::Output for Device {
        fn start(&mut self) -> t::Result<()> {
            session::Output::start(&mut self.0)
        }
        fn available(&mut self) -> t::Result<usize> {
            session::Output::available(&mut self.0)
        }
        fn wait(&mut self, ms: u32) -> t::Result<bool> {
            session::Output::wait(&mut self.0, ms)
        }
        fn close(self) -> t::Result<()> {
            session::Output::close(self.0)
        }
    }
    impl session::OutputFactory for Factory {
        type Device = Device;
        fn open(
            self,
            spec: pcm::StreamSpec,
            settings: AudioSettings,
            cancel: &session::Cancellation,
        ) -> Result<session::Opened<Device>, session::OpenFailure> {
            let opened = session::OutputFactory::open(self.inner, spec, settings, cancel)?;
            self.opened.store(true, Ordering::Release);
            Ok(session::Opened {
                device: Device(opened.device, self.fail_cleanup),
                decision: opened.decision,
                period_frames: opened.period_frames,
                buffer_frames: opened.buffer_frames,
            })
        }
    }
    for fail_cleanup in [false, true] {
        let f = Fixture::frames(4096);
        let observation = import_source::identify(&f.path).unwrap();
        let inspection = p::inspect(observation.clone(), Default::default()).unwrap();
        let facts = session::source::facts(&observation, &inspection).unwrap();
        drop(inspection);
        let opened = Arc::new(AtomicBool::new(false));
        let trace = Arc::new(output::Trace::default());
        let wake = Arc::new(Wake {
            signal: Default::default(),
            first: AtomicBool::new(true),
            opened: opened.clone(),
            trace: trace.clone(),
        });
        let mut engine = session::engine::Engine::<Factory>::spawn(
            || {
                (
                    session::source::Owner::new(
                        Authority,
                        p::OptionalRuntime::unavailable("Cross-layer wake order"),
                    ),
                    |_| Ok(()),
                )
            },
            wake,
        )
        .unwrap();
        let input = session::engine::Input {
            track: 1,
            observation,
            facts,
            request: session::Request {
                stamp: p::Stamp {
                    source_generation: 1,
                    session: 1,
                    output_epoch: 100,
                    device_generation: 100,
                    settings_revision: 1,
                    track_segment: 100,
                    handoff_ticket: 0,
                    decode_generation: 1,
                    membership_revision: 1,
                    query_revision: 1,
                },
                settings: AudioSettings::default(),
                target: None,
                gain: 0.0,
                muted: false,
            },
        };
        let result = engine.handle().start(
            input,
            Factory {
                inner: output::Factory {
                    trace: trace.clone(),
                    generation: 100,
                },
                opened: opened.clone(),
                fail_cleanup,
            },
            output::signals(),
        );
        let receipt = result.unwrap();
        assert_eq!(receipt.notification_error, Some(t::Error::Device(-77)));
        let mut port = receipt.port;
        port.request_stop().unwrap();
        let report = until(|| port.poll_retirement().unwrap());
        assert_eq!(report.reusable(), !fail_cleanup);
        assert_eq!(
            report.output.as_ref().and_then(|failure| failure.cleanup),
            fail_cleanup.then_some(t::Error::Device(-88))
        );
        // Failed halt denies the ACK and therefore positive source retirement.
        assert_eq!(report.source_retired, !fail_cleanup);
        assert_eq!(report.output_released, !fail_cleanup);
        println!("Original accepted retirement: {report:?}");
        assert!(
            opened.load(Ordering::Acquire),
            "Actual job opened output before the enqueue caller returned its receipt"
        );
        if fail_cleanup {
            until(|| engine.handle().failed().then_some(()));
        }
        assert_eq!(trace.sessions.lock().unwrap().len(), 1);
        assert_eq!(trace.active.load(Ordering::Acquire), 0);
        assert_eq!(engine.join(), !fail_cleanup);
        println!(
            "FIXED initial_start=Accepted notification=Device(-77) acquired_outputs=1 port_returned=true cleanup_failed={fail_cleanup}"
        );
        assert_eq!(std::fs::read(&f.path).unwrap(), f.bytes);
        let _ = std::mem::size_of::<policy::Mode>();
    }
    // The actual facade must retain the accepted port before publishing failure.
    let f = Fixture::frames(4096);
    let library = LibraryWorker::start(f.paths.clone()).unwrap();
    let opened = Arc::new(AtomicBool::new(false));
    let trace = Arc::new(output::Trace::default());
    let wake = Arc::new(Wake {
        signal: Default::default(),
        first: AtomicBool::new(false),
        opened: opened.clone(),
        trace: trace.clone(),
    });
    let mut engine = session::engine::Engine::<Factory>::spawn(
        || {
            (
                session::source::Owner::new(
                    Authority,
                    p::OptionalRuntime::unavailable("Facade wake control"),
                ),
                |_| Ok(()),
            )
        },
        wake.clone(),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let source = imported(&library, &f);
    wake.first.store(true, Ordering::Release);
    let sink = trace.clone();
    let acquired = opened.clone();
    let mut player = playback::device::DevicePlayback::with_output_factory(
        engine.handle(),
        playback::device::EndpointPolicy::Default,
        Box::new(move |_, generation| {
            Ok((
                Factory {
                    inner: output::Factory {
                        trace: sink.clone(),
                        generation,
                    },
                    opened: acquired.clone(),
                    fail_cleanup: true,
                },
                output::signals(),
            ))
        }),
    )
    .unwrap();
    let generation = player
        .play_source(
            &source,
            playback::decoder::DecoderFormat {
                sample_rate: 48000,
                channels: 2,
                bits_per_sample: 64,
                total_frames: 4096,
            },
            library.database_generation(),
            1,
        )
        .unwrap();
    let failed = until(|| {
        let s = player.snapshot();
        (s.worker_completed && s.teardown_failure.is_some()).then_some(s)
    });
    assert_eq!(
        failed.teardown_failure.unwrap().stream_generation,
        generation
    );
    assert_eq!(player.terminal_failure().unwrap().generation, generation);
    let detail = player.terminal_failure().unwrap().detail.unwrap();
    assert!(detail.contains("-77") && detail.contains("-88"), "{detail}");
    assert_eq!(trace.sessions.lock().unwrap().len(), 1);
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    drop(player);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(!engine.join());
    assert_eq!(std::fs::read(&f.path).unwrap(), f.bytes);
}

#[test]
fn failure_fix_loss_stop_seek_and_explicit_replacement() {
    use kouphonic::playback::{
        decoder::DecoderFormat,
        device::{DevicePlayback, DeviceState, EndpointPolicy},
    };
    for action in ["stop", "seek", "replacement"] {
        let f = Fixture::frames(256);
        let g = Fixture::frames(128);
        let library = LibraryWorker::start(f.paths.clone()).unwrap();
        let mut engine = app_engine::start_with_output::<output::Factory>(
            library.playback_authority(),
            p::OptionalRuntime::unavailable("Synthetic failure controls"),
        )
        .unwrap();
        library
            .install_technical_probe(engine.handle().probe())
            .unwrap();
        let source = imported(&library, &f);
        let replacement = imported_track(&library, &g, 2);
        let trace = std::sync::Arc::new(output::Trace::default());
        trace.hold.store(true, Ordering::Release);
        trace.notification_after.store(16, Ordering::Release);
        let sink = trace.clone();
        let mut player = DevicePlayback::with_output_factory(
            engine.handle(),
            EndpointPolicy::Default,
            Box::new(move |_, generation| {
                Ok((
                    output::Factory {
                        trace: sink.clone(),
                        generation,
                    },
                    output::signals(),
                ))
            }),
        )
        .unwrap();
        let release = output::Release(trace.clone());
        let format = DecoderFormat {
            sample_rate: 48000,
            channels: 2,
            bits_per_sample: 64,
            total_frames: 256,
        };
        player
            .play_source(&source, format, library.database_generation(), 1)
            .unwrap();
        until(|| trace.entered.load(Ordering::Acquire).then_some(()));
        let old = player.snapshot().generation;
        match action {
            "stop" => {
                player.stop().unwrap();
            }
            "seek" => {
                player.seek(100).unwrap();
            }
            _ => {
                player
                    .play_source(&replacement, format, library.database_generation(), 1)
                    .unwrap();
            }
        }
        trace.notification_after.store(0, Ordering::Release);
        drop(release);
        let settled = until(|| {
            let s = player.snapshot();
            (s.worker_completed
                && if action == "replacement" {
                    s.state == DeviceState::Ended
                } else {
                    s.state == DeviceState::DeviceLost
                })
            .then_some(s)
        });
        assert_eq!(player.terminal_failure().unwrap().generation, old);
        assert!(
            player
                .terminal_failure()
                .unwrap()
                .detail
                .unwrap()
                .contains("DeviceChanged")
        );
        assert_eq!(
            trace.sessions.lock().unwrap().len(),
            if action == "replacement" { 2 } else { 1 }
        );
        if action == "replacement" {
            assert!(settled.failure.is_none());
            assert_eq!(settled.played_position_frames, 128);
        } else {
            assert!(settled.failure.is_some());
            if action == "stop" {
                assert_eq!(settled.requested_position_frames, Some(0));
            }
        }
        drop(player);
        library.request_shutdown();
        engine.request_close();
        library.shutdown().unwrap();
        assert!(engine.join());
        assert_eq!(std::fs::read(&f.path).unwrap(), f.bytes);
        assert_eq!(std::fs::read(&g.path).unwrap(), g.bytes);
    }
}

#[test]
fn failure_fix_initial_rejection_has_no_accepted_owner() {
    use kouphonic::{pcm, playback::typed_transport as t, settings::audio::AudioSettings};
    use std::sync::Arc;
    struct Authority;
    impl p::Authority for Authority {
        fn validate(&mut self, _: &t::worker::Segment) -> p::Result<()> {
            Ok(())
        }
    }
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let f = Fixture::frames(64);
    let observation = import_source::identify(&f.path).unwrap();
    let inspection = p::inspect(observation.clone(), Default::default()).unwrap();
    let facts = session::source::facts(&observation, &inspection).unwrap();
    drop(inspection);
    let input = || session::engine::Input {
        track: 1,
        observation: observation.clone(),
        facts: facts.clone(),
        request: session::Request {
            stamp: p::Stamp {
                source_generation: 1,
                session: 1,
                output_epoch: 1,
                device_generation: 1,
                settings_revision: 1,
                track_segment: 1,
                handoff_ticket: 0,
                decode_generation: 1,
                membership_revision: 1,
                query_revision: 1,
            },
            settings: AudioSettings::default(),
            target: None,
            gain: 0.0,
            muted: false,
        },
    };
    let release = Arc::new(AtomicBool::new(false));
    let owner_release = release.clone();
    let mut engine = session::engine::Engine::<output::Factory>::spawn(
        move || {
            while !owner_release.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            (
                session::source::Owner::new(
                    Authority,
                    p::OptionalRuntime::unavailable("Rejected setup control"),
                ),
                |_| Ok(()),
            )
        },
        Arc::new(output::Signal::default()),
    )
    .unwrap();
    let hold = Release(release);
    let trace = Arc::new(output::Trace::default());
    let make = || output::Factory {
        trace: trace.clone(),
        generation: 1,
    };
    let accepted = engine
        .handle()
        .start(input(), make(), output::signals())
        .unwrap();
    assert!(accepted.notification_error.is_none());
    assert!(matches!(
        engine.handle().start(input(), make(), output::signals()),
        Err(session::Fault::Transport(t::Error::Busy))
    ));
    engine.request_close();
    assert!(matches!(
        engine.handle().start(input(), make(), output::signals()),
        Err(session::Fault::Disconnected)
    ));
    drop(hold);
    let mut port = accepted.port;
    let report = until(|| port.poll_retirement().unwrap());
    assert!(report.reusable());
    assert!(matches!(
        report.decoder,
        Some(session::Fault::Transport(t::Error::Canceled))
    ));
    assert!(trace.sessions.lock().unwrap().is_empty());
    assert!(engine.join());
    let _ = std::mem::size_of::<pcm::Identity>();
}
