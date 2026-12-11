// GPL-3.0-only. Original facade/decoder owners with a held synthetic halt.
use super::*;

#[test]
fn seek_clock_validated_unconsumed_origin_survives_pause_and_queued_resume() {
    for queued_resume in [false, true] {
        for legacy_seek in [false, true] {
            let mut h = Harness::new(&[4093]);
            let target = 1001;
            h.trace
                .freeze_consumption
                .store(!legacy_seek, Ordering::Release);
            if legacy_seek {
                h.trace.consumption_ceiling.store(16, Ordering::Release);
            }
            let initial = h.admit(
                0,
                if legacy_seek { 0 } else { target },
                DesiredState::Playing,
                1,
            );
            h.ready(initial);
            let historical = if legacy_seek {
                until(|| (h.player.snapshot().played_position_frames == 16).then_some(()));
                h.trace.freeze_consumption.store(true, Ordering::Release);
                16
            } else {
                0
            };
            let generation = if legacy_seek {
                h.player.seek(target).unwrap()
            } else {
                initial.generation
            };
            until(|| {
                let snapshot = h.player.snapshot();
                (snapshot.generation == generation && snapshot.state == DeviceState::Playing)
                    .then_some(())
            });
            {
                let state = h.player.state.lock().unwrap();
                assert!(state.live.as_ref().unwrap().port.target_validated());
                assert!(
                    state.control_origin.is_none(),
                    "validation has already retired the requested origin"
                );
            }
            let before = h.player.snapshot();
            assert_eq!(before.position_frames, target);
            assert_eq!(before.played_position_frames, historical);
            assert!(
                !before.clock_available,
                "new output has consumed no content"
            );
            h.trace.hold_close.store(true, Ordering::Release);
            h.player.pause().unwrap();
            until(|| h.trace.close_entered.load(Ordering::Acquire).then_some(()));
            let count = h.trace.sessions.lock().unwrap().len();
            if queued_resume {
                h.player.resume().unwrap();
            }
            let pending = h.player.snapshot();
            assert!(!pending.worker_completed && !pending.output_stop_acknowledged);
            assert_eq!(h.trace.sessions.lock().unwrap().len(), count);
            h.trace.release.store(true, Ordering::Release);
            if !queued_resume {
                until(|| h.player.workers_finished().then_some(()));
                h.player.resume().unwrap();
            }
            until(|| {
                h.player.snapshot();
                (h.trace.sessions.lock().unwrap().len() == count + 1).then_some(())
            });
            until(|| {
                let records = h.trace.sessions.lock().unwrap();
                (!records[count].lock().unwrap().samples.is_empty()).then_some(())
            });
            let first = h.trace.sessions.lock().unwrap()[count]
                .lock()
                .unwrap()
                .samples[0];
            h.player.stop().unwrap();
            until(|| h.player.workers_finished().then_some(()));
            assert_eq!(
                first,
                sample(target as u32 * 2) * 0.5,
                "queued={queued_resume} legacy={legacy_seek}"
            );
        }
    }
}

#[test]
fn seek_clock_final_halt_consumption_and_stop_outrank_validated_origin() {
    for stop in [false, true] {
        let mut h = Harness::new(&[4093]);
        h.trace.freeze_consumption.store(true, Ordering::Release);
        h.trace.hold.store(true, Ordering::Release);
        let stamp = h.admit(0, 1001, DesiredState::Playing, 1);
        h.ready(stamp);
        assert_eq!(h.player.snapshot().played_position_frames, 0);
        h.player.pause().unwrap();
        until(|| h.trace.entered.load(Ordering::Acquire).then_some(()));
        if stop {
            h.player.stop().unwrap();
        }
        h.player.resume().unwrap();
        assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
        h.trace.release.store(true, Ordering::Release);
        until(|| {
            h.player.snapshot();
            (h.trace.sessions.lock().unwrap().len() == 2).then_some(())
        });
        until(|| {
            (!h.trace.sessions.lock().unwrap()[1]
                .lock()
                .unwrap()
                .samples
                .is_empty())
            .then_some(())
        });
        let first = h.trace.sessions.lock().unwrap()[1].lock().unwrap().samples[0];
        h.player.stop().unwrap();
        until(|| h.player.workers_finished().then_some(()));
        assert_eq!(first, sample(if stop { 0 } else { 1025 * 2 }) * 0.5);
    }
}

#[test]
fn seek_clock_empty_eof_telemetry_stays_unconsumed_while_final_receipt_is_pending() {
    struct FixtureAuthority;
    impl crate::decoder_provider::Authority for FixtureAuthority {
        fn validate(
            &mut self,
            _: &playback::typed_transport::worker::Segment,
        ) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    for frames in [0, 4093] {
        let mut h = Harness::new(&[frames]);
        // Source/format facts were obtained by the real library/provider above.
        // A raw source-owner fixture authority isolates telemetry/retirement;
        // this control does not qualify SQL authorization.
        assert!(h.engine.join());
        let gate = Arc::new(DeviceTestGate::default());
        let held = gate.arm();
        let finish_gate = gate.clone();
        let engine = s::engine::Engine::<output::Factory>::spawn_with_hooks(
            move || {
                (
                    s::source::Owner::new(
                        FixtureAuthority,
                        crate::decoder_provider::OptionalRuntime::unavailable(
                            "Synthetic empty EOF control",
                        ),
                    ),
                    move |event: s::engine::Admission<'_>| {
                        if matches!(event, s::engine::Admission::Finished(_)) {
                            finish_gate.pass();
                        }
                        Ok(())
                    },
                )
            },
            output::signals().decoder,
        )
        .unwrap();
        let sink = h.trace.clone();
        h.player = DevicePlayback::with_output_factory(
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
        h.engine = engine;
        h.admit(0, u64::from(frames), DesiredState::Playing, 1);
        until(|| gate.reached.load(Ordering::Acquire).then_some(()));
        let mut coherent = true;
        for _ in 0..64 {
            let snapshot = h.player.snapshot();
            coherent &= !snapshot.clock_available && snapshot.played_position_frames == 0;
            assert_eq!(snapshot.position_frames, u64::from(frames));
            assert!(!snapshot.worker_completed && !snapshot.output_stop_acknowledged);
        }
        {
            let records = h.trace.sessions.lock().unwrap();
            let output = records[0].lock().unwrap();
            assert_eq!(
                (output.starts, output.submitted, output.consumed),
                (0, 0, 0)
            );
            assert!(output.closed);
        }
        drop(held);
        until(|| h.player.workers_finished().then_some(()));
        let final_snapshot = h.player.snapshot();
        assert_eq!(final_snapshot.state, DeviceState::Ended);
        assert!(!final_snapshot.clock_available);
        assert_eq!(final_snapshot.played_position_frames, 0);
        assert!(
            coherent,
            "empty EOF telemetry advertised a consumed clock before final receipt"
        );
    }
}

#[test]
fn seek_position_repeated_resume_preserves_latest_exact_target_until_halt_joins() {
    let mut h = Harness::new(&[4093]);
    h.trace.hold.store(true, Ordering::Release);
    let old = h.admit(0, 0, DesiredState::Playing, 1);
    h.ready(old);
    until(|| (h.player.snapshot().played_position_frames == 16).then_some(()));
    h.player.seek(997).unwrap();
    until(|| h.trace.entered.load(Ordering::Acquire).then_some(()));
    let mut retained = true;
    for _ in 0..64 {
        h.player.resume().unwrap();
        let state = h.player.state.lock().unwrap();
        retained &= matches!(
            state.pending.as_ref().map(|p| &p.target),
            Some(Target::Exact(997))
        );
        assert!(!state.snapshot.worker_completed);
        assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
    }
    // Always release the actual owner before reporting a failed assertion.
    h.trace.freeze_consumption.store(true, Ordering::Release);
    h.trace.release.store(true, Ordering::Release);
    until(|| {
        h.player.snapshot();
        (h.trace.sessions.lock().unwrap().len() == 2).then_some(())
    });
    until(|| {
        let records = h.trace.sessions.lock().unwrap();
        (!records[1].lock().unwrap().samples.is_empty()).then_some(())
    });
    let first = h.trace.sessions.lock().unwrap()[1].lock().unwrap().samples[0];
    h.player.stop().unwrap();
    until(|| h.player.workers_finished().then_some(()));
    assert!(
        retained,
        "Resume replaced an accepted exact seek with historical consumption"
    );
    assert_eq!(first, sample(997 * 2) * 0.5);
}

#[test]
fn seek_position_repeated_pause_preserves_exact_target_and_stop_still_resets() {
    for stop in [false, true] {
        let mut h = Harness::new(&[4093]);
        h.trace.hold.store(true, Ordering::Release);
        let old = h.admit(0, 0, DesiredState::Playing, 1);
        h.ready(old);
        until(|| (h.player.snapshot().played_position_frames == 16).then_some(()));
        h.player.seek(2000).unwrap();
        until(|| h.trace.entered.load(Ordering::Acquire).then_some(()));
        for _ in 0..64 {
            h.player.pause().unwrap();
        }
        if stop {
            h.player.stop().unwrap();
        }
        h.trace.release.store(true, Ordering::Release);
        until(|| h.player.workers_finished().then_some(()));
        assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
        let before = h.player.snapshot();
        assert_eq!(
            before.state,
            if stop {
                DeviceState::Stopped
            } else {
                DeviceState::Paused
            }
        );
        h.trace.freeze_consumption.store(true, Ordering::Release);
        h.player.resume().unwrap();
        until(|| (h.trace.sessions.lock().unwrap().len() == 2).then_some(()));
        until(|| {
            let records = h.trace.sessions.lock().unwrap();
            (!records[1].lock().unwrap().samples.is_empty()).then_some(())
        });
        let first = h.trace.sessions.lock().unwrap()[1].lock().unwrap().samples[0];
        h.player.stop().unwrap();
        until(|| h.player.workers_finished().then_some(()));
        assert_eq!(first, sample(if stop { 0 } else { 2000 * 2 }) * 0.5);
    }
}

#[test]
fn seek_position_legacy_eof_is_validated_position_without_consumed_audio() {
    let mut h = Harness::new(&[4093]);
    h.trace.hold.store(true, Ordering::Release);
    let old = h.admit(0, 0, DesiredState::Playing, 1);
    h.ready(old);
    until(|| (h.player.snapshot().played_position_frames == 16).then_some(()));
    let generation = h.player.seek(4093).unwrap();
    until(|| h.trace.entered.load(Ordering::Acquire).then_some(()));
    h.trace.release.store(true, Ordering::Release);
    until(|| h.player.workers_finished().then_some(()));
    let snapshot = h.player.snapshot();
    assert_eq!(snapshot.generation, generation);
    assert_eq!(snapshot.state, DeviceState::Ended);
    assert_eq!(snapshot.position_frames, 4093);
    assert_eq!(snapshot.duration_frames, Some(4093));
    let records = h.trace.sessions.lock().unwrap();
    assert_eq!(records.len(), 2);
    let output = records[1].lock().unwrap();
    assert_eq!(
        (output.starts, output.submitted, output.consumed),
        (0, 0, 0)
    );
    assert!(output.closed);
    assert!(
        !snapshot.clock_available,
        "seek-to-EOF fabricated a consumed clock"
    );
    assert_eq!(snapshot.played_position_frames, 0);
}
