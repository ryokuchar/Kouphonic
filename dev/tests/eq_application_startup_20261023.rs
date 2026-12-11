//! GPL-3.0-only. Original Application run-loop startup composition.
//! Generated silent WAV only. All native playback is explicitly ignored by default.
use super::*;
use crate::application::startup_probe::{self as probe, Scenario};
use crate::test_support::Sandbox;
use std::fs;
#[path = "support/eq_startup_output_20261023.rs"]
mod output;

struct Fixture {
    app: Option<Application>,
    scenario: Arc<Scenario>,
    sandbox: Sandbox,
    wave: std::path::PathBuf,
    bytes: Vec<u8>,
    paths: crate::storage::AppPaths,
    second: Option<(std::path::PathBuf, Vec<u8>)>,
}
impl Fixture {
    fn new(scenario: Arc<Scenario>, native: bool) -> Self {
        Self::with_frames(scenario, native, None)
    }
    fn with_frames(scenario: Arc<Scenario>, native: bool, normal: Option<(u32, u32)>) -> Self {
        Self::configured(scenario, native, normal, None)
    }
    fn configured(
        scenario: Arc<Scenario>,
        native: bool,
        normal: Option<(u32, u32)>,
        production: Option<bool>,
    ) -> Self {
        Self::configured_with_bits(scenario, native, normal, production, 64, false)
    }
    fn configured_with_bits(
        scenario: Arc<Scenario>,
        native: bool,
        normal: Option<(u32, u32)>,
        production: Option<bool>,
        bits: u16,
        staged_setup: bool,
    ) -> Self {
        Self::configured_source(
            scenario,
            native,
            normal,
            production,
            bits,
            staged_setup,
            false,
            false,
        )
    }
    fn factory_defaults(scenario: Arc<Scenario>, bits: u16, integer: bool) -> Self {
        Self::configured_source(
            scenario,
            false,
            None,
            Some(true),
            bits,
            false,
            true,
            integer,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn configured_source(
        scenario: Arc<Scenario>,
        native: bool,
        normal: Option<(u32, u32)>,
        production: Option<bool>,
        bits: u16,
        staged_setup: bool,
        factory_default: bool,
        integer: bool,
    ) -> Self {
        assert!(if integer {
            bits == 16 || bits == 24 || bits == 32
        } else {
            bits == 32 || bits == 64
        });
        let frame_bytes = u32::from(bits / 8) * 2;
        let sandbox = Sandbox::new("eq-startup-original-loop-20261023");
        let paths = if normal.is_some() {
            crate::storage::AppPaths::from_executable(&std::env::current_exe().unwrap()).unwrap()
        } else {
            sandbox.paths.clone()
        };
        paths.ensure_directories().unwrap();
        let inputs = paths.root().join("generated-input");
        fs::create_dir_all(&inputs).unwrap();
        let wave = inputs.join("a-generated-silence.wav");
        let frames = normal.map_or(96000, |n| n.0);
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + frames * frame_bytes).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend((if integer { 1u16 } else { 3u16 }).to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(48000u32.to_le_bytes());
        bytes.extend((48000 * frame_bytes).to_le_bytes());
        bytes.extend((frame_bytes as u16).to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * frame_bytes).to_le_bytes());
        bytes.resize(44 + frames as usize * frame_bytes as usize, 0);
        fs::write(&wave, &bytes).unwrap();
        let second = normal.map(|(_, frames)| {
            let path = inputs.join("b-generated-silence.wav");
            let mut data = bytes[..44].to_vec();
            data[4..8].copy_from_slice(&(36 + frames * frame_bytes).to_le_bytes());
            data[40..44].copy_from_slice(&(frames * frame_bytes).to_le_bytes());
            data.resize(44 + frames as usize * frame_bytes as usize, 0);
            fs::write(&path, &data).unwrap();
            (path, data)
        });
        let seen = scenario.clone();
        let factory: crate::application::PlaybackFactory = Box::new(move |engine, request| {
            let scenario = seen.clone();
            let playback = DevicePlayback::with_output_factory(
                engine,
                request.endpoint,
                Box::new(move |endpoint, generation| {
                    let endpoint = match endpoint {
                        EndpointPolicy::Default => None,
                        EndpointPolicy::Pinned(id) => Some(id.clone()),
                    };
                    let (native_factory, signals) =
                        crate::platform::output_events::NativeFactory::new(endpoint, generation)?;
                    scenario.keep_wake(signals.output.clone());
                    let erased = if native {
                        crate::platform::output_events::Factory::wrap(probe::ObservedFactory {
                            inner: native_factory,
                            scenario: scenario.clone(),
                            epoch: generation,
                        })
                    } else {
                        drop(native_factory); // OS control events only; no native client was opened.
                        crate::platform::output_events::Factory::wrap(probe::ObservedFactory {
                            inner: output::Factory {
                                generation,
                                wake: signals.output.clone(),
                                scenario: Some(scenario.clone()),
                                endpoint: if production == Some(true) {
                                    admission::REVIEWED_ENDPOINT
                                } else {
                                    "startup qualitative endpoint"
                                },
                            },
                            scenario: scenario.clone(),
                            epoch: generation,
                        })
                    };
                    Ok((erased, signals))
                }),
            )?;
            if staged_setup {
                // An earlier rejected control may retain untransferred setup
                // captures. A later canonical neutral start must replace them.
                playback.capture_output_intent(c::OutputSetupIntent {
                    revision: NonZeroU64::new(1).unwrap(),
                    volume_sequence: 0,
                    target: f64::from(crate::settings::Settings::default().volume_percent) / 100.0,
                })?;
                // The stale setup is the fixture's original default document,
                // including its explicit unchecked bypass and RG preference.
                let earlier_document = c::EqDocument::default();
                let earlier_processing = c::ProcessingIntent::capture(
                    &earlier_document,
                    c::DspRevision::new(1).unwrap(),
                )
                .map_err(|_| crate::playback::device::DeviceControlError::StaleDspIntent)?;
                assert_eq!(
                    earlier_processing.stamp(),
                    c::IntentStamp {
                        revision: c::DspRevision::new(1).unwrap(),
                        document: c::DocumentRevision::new(1).unwrap(),
                        profile: c::ProfileId::new(1).unwrap(),
                        profile_revision: c::ProfileRevision::new(1).unwrap(),
                        target: c::TargetLoudness::Minus18Lufs,
                    }
                );
                let requires_initial_float = !earlier_processing
                    .is_source_independent_passthrough(earlier_document.active_profile().unwrap());
                playback.capture_initial_dsp_intent(earlier_processing, requires_initial_float)?;
            }
            Ok(playback)
        });
        let app = if production.is_some() {
            Application::spawn_inner(Some(paths.clone()), Some(factory)).unwrap()
        } else {
            Application::spawn_with_startup_scenario(paths.clone(), factory, scenario.clone())
                .unwrap()
        };
        let f = Self {
            app: Some(app),
            scenario,
            sandbox,
            wave,
            bytes,
            paths,
            second,
        };
        f.view(|v| v.state == ApplicationState::Ready);
        f.command(|| {
            Command::Import(if f.second.is_some() {
                inputs.clone()
            } else {
                f.wave.clone()
            })
        });
        let expected_rows: u64 = if f.second.is_some() { 2 } else { 1 };
        f.view(|v| {
            v.import.finished()
                && v.import.completion_fence
                && v.import.retired
                && v.count == expected_rows
                && v.page.is_some()
        });
        let v = f.view(|_| true);
        assert_eq!(v.import.errors, 0);
        assert_eq!(v.import.committed, expected_rows);
        assert!(v.import.finished() && v.import.completion_fence && v.import.retired);
        assert_eq!(v.count, expected_rows);
        assert_eq!(v.page.as_ref().unwrap().rows().len() as u64, expected_rows);
        let track = v
            .page
            .as_ref()
            .unwrap()
            .rows()
            .iter()
            .find(|r| r.title().starts_with("a-generated-silence"))
            .unwrap()
            .id();
        f.command(|| Command::Select {
            track,
            query_generation: v.query_generation,
        });
        f.view(|v| v.selected == Some(track));
        if factory_default {
            assert_eq!(*f.view(|_| true).eq.saved, crate::settings::Settings::default().eq);
            return f;
        }
        let profile = f.view(|_| true).eq.saved.active_profile_id;
        f.save(c::ProfileAction::AddPoint { profile });
        let point = f
            .view(|_| true)
            .eq
            .saved
            .active_profile()
            .unwrap()
            .points
            .as_slice()[0]
            .id;
        f.save(c::ProfileAction::SetPoint {
            profile,
            point,
            field: c::PointField::Gain,
            value: -3.0,
        });
        f.save(c::ProfileAction::SetEqEnabled {
            profile,
            enabled: true,
        });
        f.save(c::ProfileAction::SetPreamp {
            profile,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-6.0).unwrap(),
        });
        f
    }
    fn app(&self) -> &Application {
        self.app.as_ref().unwrap()
    }
    #[track_caller]
    fn view(&self, predicate: impl Fn(&ApplicationSnapshot) -> bool) -> ApplicationSnapshot {
        self.scenario.wait_with(
            || self.app().snapshot().filter(|v| predicate(v)),
            || self.app().snapshot().map(|v| {
                (
                    v.state,
                    v.playback,
                    v.error,
                    v.eq.applied.is_some(),
                    v.eq.processing_applied.is_some(),
                    v.eq.deferred,
                    v.queues.terminal_receipt,
                )
            }),
        )
    }
    fn command(&self, make: impl Fn() -> Command) {
        self.scenario.wait(|| match self.app().try_command(make()) {
            Ok(()) => Some(()),
            Err(CommandAdmission::Busy | CommandAdmission::Full) => None,
            Err(e) => panic!("public command refused: {e:?}"),
        });
    }
    fn save(&self, action: c::ProfileAction) -> c::DocumentRevision {
        let revision = self.view(|_| true).eq.saved.revision;
        let token =
            self.scenario.wait(
                || match self.app().try_eq_action(action.clone(), revision) {
                    Ok(t) => Some(t),
                    Err(CommandAdmission::Busy | CommandAdmission::Full) => None,
                    Err(e) => panic!("save admission: {e:?}"),
                },
            );
        let status = self
            .scenario
            .wait(|| match self.app().try_take_eq_result(token) {
                Ok(s) => s,
                Err(CommandAdmission::Busy) => None,
                Err(e) => panic!("save readback: {e:?}"),
            });
        assert!(
            matches!(
                status.phase,
                EqOperationPhase::Saved | EqOperationPhase::NoChange
            ),
            "{status:?}"
        );
        let revision = status.document_revision.unwrap();
        // Durable readback can precede this turn's public snapshot publication.
        // A subsequent action must capture the acknowledged revision, rather
        // than racing a stale profile/point view from the prior publication.
        self.view(|v| v.eq.saved.revision == revision);
        revision
    }
    fn play(&self) {
        self.command(|| Command::Play);
    }
    #[track_caller]
    fn applied(&self, index: usize) -> ApplicationSnapshot {
        self.view(|v| {
            v.eq.applied.as_ref().is_some_and(|a| {
                self.scenario
                    .opens
                    .lock()
                    .unwrap()
                    .get(index)
                    .is_some_and(|o| a.key.identity.output_epoch == o.epoch)
            })
        })
    }
    #[track_caller]
    fn settled_processing(&self, index: usize) -> ApplicationSnapshot {
        self.view(|v| {
            v.eq.processing_applied.is_some_and(|observation| {
                matches!(observation.phase(), c::ProcessingSpanPhase::SettledNewOnly(_))
                    && self.scenario.opens.lock().unwrap().get(index).is_some_and(|o| {
                        observation.content().transaction().output_epoch().get() == o.epoch
                    })
            })
        })
    }
    fn no_start(&self, index: usize) {
        let o = &self.scenario.output[index];
        assert_eq!(o.count(probe::WRITE), 0);
        assert_eq!(o.count(probe::START), 0);
        assert!(self.view(|_| true).eq.applied.is_none());
    }
    #[track_caller]
    fn failed(&self) -> ApplicationSnapshot {
        self.view(|v| {
            v.playback
                .as_ref()
                .is_some_and(|p| p.failure.is_some() && p.worker_completed)
        })
    }
    fn finish(mut self, unsafe_cleanup: bool) {
        self.scenario.release();
        let app = self.app.take().unwrap();
        let shared = app.shared.clone();
        app.request_close();
        if !self.scenario.empirical_live.load(Ordering::Acquire) {
            self.scenario.wait(|| app.is_finished().then_some(()));
        }
        let joined = app.join();
        let end = shared.snapshot.lock().unwrap().clone();
        drop(shared);
        if unsafe_cleanup {
            assert!(joined.is_err());
            assert!(end.shutdown_error.is_some());
        } else {
            joined.unwrap();
            // Production registry controls deliberately attach no admission or
            // compiler probe to Application; join remains the original owner.
            if self.scenario.enabled {
                assert!(self.scenario.compiler_clean.load(Ordering::Acquire));
            }
        }
        assert_eq!(
            fs::read(&self.wave).unwrap(),
            self.bytes,
            "input remains unchanged"
        );
        if let Some((path, bytes)) = &self.second {
            assert_eq!(fs::read(path).unwrap(), *bytes);
        }
        let guard = crate::ownership::InstallationGuard::acquire(&self.paths).unwrap();
        drop(guard);
        for (index, open) in self.scenario.opens.lock().unwrap().iter().enumerate() {
            assert_ne!(open.owner, std::thread::current().id());
            assert_eq!(
                self.scenario.output[index].count(probe::CLOSE),
                1,
                "original consuming close"
            );
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.scenario.release();
        if let Some(app) = self.app.take() {
            app.request_close();
            let _ = app.join();
        }
    }
}
fn order(scenario: &Scenario, index: usize) {
    let o = &scenario.output[index];
    let first = |stage: usize| o.first[stage].load(Ordering::Acquire);
    assert!(first(probe::BARRIER) > 0 && first(probe::BARRIER) < first(probe::WRITE));
    assert!(
        first(probe::WRITE) < first(probe::START) && first(probe::START) < first(probe::REFILL)
    );
    assert_eq!(o.count(probe::BARRIER), 1);
    let refill_write = o.first_refill_write_sequence.load(Ordering::Acquire);
    assert!(first(probe::START) < refill_write && refill_write < first(probe::REFILL));
    assert_eq!(o.count(probe::START), 1);
    assert!(o.count(probe::WRITE) >= 2 && !o.nonzero.load(Ordering::Acquire));
}

#[test]
fn startup_original_pending_completion_then_prefill_start_refill() {
    let scenario = Scenario::new(true);
    scenario.hold_completion.store(true, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    scenario.wait(|| scenario.seen(probe::COMPLETION_HELD).then_some(()));
    f.no_start(0);
    scenario.release();
    let v = f.applied(0);
    scenario.wait(|| (scenario.output[0].count(probe::REFILL) > 0).then_some(()));
    order(&scenario, 0);
    assert_eq!(
        scenario.bindings.lock().unwrap()[0],
        v.eq.applied.unwrap().key
    );
    f.finish(false);
}
#[test]
fn startup_original_submitted_waits_for_native_adoption() {
    let scenario = Scenario::new(true);
    scenario.hold_adoption.store(true, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    scenario.wait(|| scenario.seen(probe::SUBMITTED).then_some(()));
    f.no_start(0);
    // A public no-op query response fences later original owner turns; elapsed
    // sleep alone is not the oracle for the Submitted state.
    let old = f.view(|_| true).query_generation;
    f.command(|| Command::Query(Query::new("", Direction::Ascending).unwrap()));
    f.view(|v| v.query_generation > old);
    f.no_start(0);
    scenario.release();
    f.applied(0);
    f.finish(false);
}
#[test]
fn startup_original_geometry_refusal_never_starts_flat_audio() {
    let scenario = Scenario::new(true);
    scenario.invalid_output_geometry.store(true, Ordering::Release);
    let f = Fixture::new(scenario, false);
    let saved = f.view(|_| true).eq.saved.revision;
    f.play();
    let v = f.failed();
    f.no_start(0);
    assert_eq!(v.eq.saved.revision, saved);
    assert!(v.eq.processing_applied.is_none());
    f.finish(false);
}
#[test]
fn startup_original_stop_retires_held_actual_ready() {
    let scenario = Scenario::new(true);
    scenario.hold_ready.store(true, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    scenario.wait(|| scenario.seen(probe::ACTUAL_READY).then_some(()));
    f.no_start(0);
    f.command(|| Command::Stop);
    f.view(|v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.output_stop_acknowledged && p.worker_completed)
    });
    f.no_start(0);
    assert!(scenario.bindings.lock().unwrap().is_empty());
    f.finish(false);
}
#[test]
fn startup_original_close_cancels_held_completion() {
    let scenario = Scenario::new(true);
    scenario.hold_completion.store(true, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    scenario.wait(|| scenario.seen(probe::COMPLETION_HELD).then_some(()));
    f.no_start(0);
    f.app().request_close();
    scenario.wait(|| f.app().is_finished().then_some(()));
    f.no_start(0);
    f.finish(false);
}
#[test]
fn startup_original_old_ready_is_removed_before_new_epoch() {
    let scenario = Scenario::new(true);
    scenario.hold_ready.store(true, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    scenario.wait(|| scenario.seen(probe::ACTUAL_READY).then_some(()));
    let epoch = scenario.opens.lock().unwrap()[0].epoch;
    f.command(|| Command::Stop);
    f.view(|v| {
        v.queues.last_retirement.is_some_and(|r| {
            r.retired_generation == epoch
                && r.output_stop_acknowledged
                && r.io_completed
                && r.output_owner_joined
                && r.reusable
        })
    });
    // The original output is joined. Release the held Ready so the separate
    // stopped-target validation owner can complete its own queue acknowledgment.
    scenario.check_stale_ack.store(true, Ordering::Release);
    scenario.release();
    f.view(|v| {
        !v.queues.busy
            && v.queues.operation == v.queues.completed
            && v.playback
                .as_ref()
                .is_some_and(|p| p.state == crate::playback::device::DeviceState::Stopped)
    });
    let next_output = scenario.opens.lock().unwrap().len();
    for index in 0..next_output {
        assert_eq!(scenario.output[index].count(probe::START), 0);
    }
    println!(
        "OLD_READY original owner joined; stopped validation retired from queue; explicit next output index={next_output}"
    );
    f.play();
    println!("OLD_READY new Play admitted to command owner");
    let v = f.view(|v| {
        assert!(v.error.is_none(), "old Ready restart error: {v:#?}");
        v.eq.applied.as_ref().is_some_and(|a| {
            scenario
                .opens
                .lock()
                .unwrap()
                .get(next_output)
                .is_some_and(|o| a.key.identity.output_epoch == o.epoch)
        })
    });
    println!("OLD_READY second output Applied; checking old ACK refusal");
    let key = &v.eq.applied.as_ref().unwrap().key;
    scenario.wait(|| scenario.seen(probe::STALE_ACK_REFUSED).then_some(()));
    assert_ne!(key.identity.output_epoch, epoch);
    assert!(
        scenario
            .bindings
            .lock()
            .unwrap()
            .iter()
            .all(|k| k.identity.output_epoch != epoch)
    );
    assert_eq!(scenario.output[0].count(probe::START), 0);
    f.finish(false);
}
#[test]
fn startup_original_first_write_failure_has_no_applied() {
    let scenario = Scenario::new(true);
    scenario.fail_write.store(true, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    let v = f.failed();
    assert!(v.eq.applied.is_none());
    assert!(scenario.output[0].write_failed.load(Ordering::Acquire));
    assert_eq!(scenario.output[0].count(probe::START), 0);
    f.finish(false);
}
#[test]
fn startup_original_start_failure_preserves_successful_write_truth() {
    let scenario = Scenario::new(true);
    scenario.fail_start.store(true, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    f.failed();
    let v = f.applied(0);
    assert!(v.playback.unwrap().failure.is_some());
    assert!(scenario.output[0].start_failed.load(Ordering::Acquire));
    assert_eq!(scenario.output[0].count(probe::START), 0);
    assert_eq!(scenario.output[0].count(probe::WRITE), 1);
    f.finish(false);
}
#[test]
fn startup_original_cleanup_failure_is_not_reusable() {
    let scenario = Scenario::new(true);
    scenario.fail_close.store(true, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    f.applied(0);
    f.finish(true);
}
#[test]
fn startup_original_saved_deferral_survives_resume_then_explicit_start_selects_saved() {
    let scenario = Scenario::new(true);
    scenario.clock_ceiling.store(4800, Ordering::Release);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    let a = f.applied(0).eq.applied.unwrap().key.clone();
    let profile = f.view(|_| true).eq.saved.active_profile_id;
    scenario.refuse_next_live_save.store(true, Ordering::Release);
    let saved = f.save(c::ProfileAction::SetPreamp {
        profile,
        branch: c::PreampBranch::WithoutGain,
        value: c::PreampDb::new(-9.0).unwrap(),
    });
    f.view(|v| v.eq.deferred.is_some());
    assert_eq!(f.view(|_| true).eq.applied.unwrap().key, a);
    f.command(|| Command::Pause);
    f.view(|v| {
        v.playback.as_ref().is_some_and(|p| {
            p.state == crate::playback::device::DeviceState::Paused && p.worker_completed
        })
    });
    f.play();
    let resumed_view = f.applied(1);
    assert_eq!(resumed_view.eq.saved.revision, saved);
    assert!(resumed_view.eq.deferred.is_some());
    let resumed = resumed_view.eq.applied.unwrap().key.clone();
    assert_eq!(resumed.document_revision, a.document_revision);
    assert_ne!(resumed.document_revision, saved);
    f.command(|| Command::Stop);
    f.view(|v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.output_stop_acknowledged && p.worker_completed)
    });
    f.play();
    let fresh = f.applied(2).eq.applied.unwrap().key.clone();
    assert_eq!(fresh.document_revision, saved);
    f.finish(false);
}
#[test]
fn startup_original_disabled_scenario_uses_factual_processing_without_qualification() {
    let scenario = Scenario::new(false);
    let f = Fixture::new(scenario.clone(), false);
    f.play();
    let applied = f.applied(0);
    assert_eq!(applied.eq.applied.unwrap().key.document_revision, applied.eq.saved.revision);
    scenario.wait(|| (scenario.output[0].count(probe::REFILL) > 0).then_some(()));
    order(&scenario, 0);
    assert!(scenario.bindings.lock().unwrap().is_empty());
    f.finish(false);
}

fn volume_two_and_idle() -> (String, f32) {
    use windows::Win32::{
        Media::Audio::{Endpoints::IAudioEndpointVolume, *},
        System::Com::*,
    };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() }
            }
        }
        let _apartment = Apartment;
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let device = en.GetDefaultAudioEndpoint(eRender, eMultimedia).unwrap();
        let ptr = device.GetId().unwrap();
        let id = ptr.to_string().unwrap();
        CoTaskMemFree(Some(ptr.0.cast()));
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).unwrap();
        let scalar = volume.GetMasterVolumeLevelScalar().unwrap();
        assert!(
            (scalar - 0.02).abs() < 0.000001,
            "system volume must remain 2"
        );
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).unwrap();
        let sessions = manager.GetSessionEnumerator().unwrap();
        let count = sessions.GetCount().unwrap();
        assert!((0..=256).contains(&count));
        for i in 0..count {
            assert_ne!(
                sessions.GetSession(i).unwrap().GetState().unwrap(),
                AudioSessionStateActive,
                "competing session; no native dispatch"
            );
        }
        (id, scalar)
    }
}
#[test]
#[ignore = "one explicitly authorized generated-silence native startup composition; no deadline claim"]
fn startup_native_original_application_silent_prefill_start_refill_cleanup() {
    // No environment selector can admit startup. This exact ignored test alone
    // constructs its per-owner scenario; the environment names an output only.
    let receipt = std::path::PathBuf::from(
        std::env::var_os("KOUPHONIC_STARTUP_RECEIPT").expect("explicit output required"),
    );
    let installation = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(receipt.is_absolute() && receipt.starts_with(installation.join("data")));
    let before = volume_two_and_idle();
    let scenario = Scenario::new(true);
    scenario.trace_native.store(true, Ordering::Release);
    *scenario.expected_endpoint.lock().unwrap() = Some(before.0.clone());
    let f = Fixture::new(scenario.clone(), true);
    f.play();
    let v = f.applied(0);
    scenario.wait(|| (scenario.output[0].count(probe::REFILL) > 0).then_some(()));
    order(&scenario, 0);
    let key = v.eq.applied.as_ref().unwrap().key.clone();
    let accepted = v.eq.applied.as_ref().unwrap().accepted_span;
    assert!(accepted.matches(&key));
    assert_eq!(accepted.span.start, 0);
    assert!(
        accepted.span.frames as u64
            <= scenario.output[0]
                .first_write_frames
                .load(Ordering::Acquire)
    );
    let open = scenario.opens.lock().unwrap();
    assert_eq!(open[0].endpoint, before.0);
    let geometry = (open[0].period, open[0].buffer);
    drop(open);
    let parent = receipt.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    fs::copy(&f.wave, parent.join("generated-silence.wav")).unwrap();
    f.finish(false);
    let after = volume_two_and_idle();
    assert_eq!(before.0, after.0);
    let o = &scenario.output[0];
    let result = serde_json::json!({"scope":"qualitative original Application/SQL/provider/decoder/native startup only","original_application_joined":true,"original_output_close_calls":o.count(probe::CLOSE),"compiler_clean":scenario.compiler_clean.load(Ordering::Acquire),"volume_before":2,"volume_after":2,"endpoint":after.0,"volume_before_scalar":before.1,"volume_after_scalar":after.1,"test_admission":"per-owner qualitative; no timing budgets","production_registries_closed":true,"period_frames":geometry.0,"buffer_frames":geometry.1,"key":format!("{key:?}"),"accepted_span":format!("{accepted:?}"),"barrier_sequence":o.first[probe::BARRIER].load(Ordering::Acquire),"prefill_sequence":o.first[probe::WRITE].load(Ordering::Acquire),"start_sequence":o.first[probe::START].load(Ordering::Acquire),"refill_sequence":o.first[probe::REFILL].load(Ordering::Acquire),"first_refill_write_sequence":o.first_refill_write_sequence.load(Ordering::Acquire),"fixture_frames":96000,"fixture_format":"48000Hz stereo float64 silent WAV","deadline_claim":false,"native_trace":scenario.native_trace_json()});
    fs::write(receipt, serde_json::to_vec_pretty(&result).unwrap()).unwrap();
}

#[path = "eq_normal_qualification_20261023.rs"]
mod normal_qualification;

#[path = "eq_production_activation_20261023.rs"]
mod production_activation;

#[path = "eq_startup_replacement_20261023.rs"]
mod replacement;
