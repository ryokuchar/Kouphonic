#[test]
fn review_explicit_replacement_play_after_retired_device_loss_keeps_new_intent() {
    let sandbox = Sandbox::new("review-loss-replacement");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    simulation
        .review_device_changed
        .store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let s = owner.refresh_playback_snapshot().unwrap();
        if s.state == DeviceState::DeviceLost && s.worker_completed && s.output_stop_acknowledged {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "DeviceChanged precondition did not retire: {s:?}"
        );
        thread::yield_now();
    }
    assert_eq!(owner.playback_intent, PlaybackIntent::Paused);
    let app = fixture_application(&owner);
    fixture_replace_row(&app, &mut owner, 3);
    assert_eq!(
        owner.playback_intent,
        PlaybackIntent::Playing,
        "Explicit Play was accepted"
    );
    intent_drive(&mut owner, |o| {
        o.view.playing == Some(TrackId::new(3).unwrap())
            && o.source.is_none()
            && o.navigation.is_none()
            && o.pending_start.is_none()
            && o.view
                .playback
                .as_ref()
                .is_some_and(|s| s.state == DeviceState::Playing)
    });
    let intent = owner.playback_intent;
    let playing = owner.view.playing;
    let state = owner.view.playback.as_ref().unwrap().state;
    let outputs = simulation.records.lock().unwrap().len();
    println!(
        "REVIEW replacement_after_loss intent={:?} playing={:?} state={:?} outputs={}",
        intent, playing, state, outputs
    );
    boundary_close(owner);
    assert_eq!(
        intent,
        PlaybackIntent::Playing,
        "Old retired DeviceLost snapshot must not revoke a newer accepted replacement Play"
    );
    assert_eq!(playing, Some(TrackId::new(3).unwrap()));
    assert_eq!(state, DeviceState::Playing);
    assert_eq!(outputs, 2);
}
