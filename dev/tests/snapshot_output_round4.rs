//! Shared negotiation data cannot retain output owners or multiply strings.
use super::*;

#[test]
fn snapshot_output_shared_across_application_reads_and_stale_owner_retirement() {
    let sandbox = Sandbox::new("snapshot-output-round4");
    let (path, format) = fixture(&sandbox, 8192, 0);
    let simulation = Arc::new(Simulation::default());
    let mut player = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    player.play(&path, format).unwrap();
    let first = until(&player, |s| {
        matches!(s.state, DeviceState::Playing | DeviceState::Draining)
    });
    let info = first.output.as_ref().unwrap();
    let old = Arc::downgrade(info);
    let application = crate::application::ApplicationSnapshot {
        playback: Some(first.clone()),
        ..Default::default()
    };
    // The original snapshot path cloned this same owned OutputInfo. Preserve
    // the exact deep-clone operation as a deterministic comparison, no timer.
    let (_, old_calls, old_bytes) = crate::performance_support::allocations(|| {
        for _ in 0..1000 {
            std::hint::black_box(info.as_ref().clone());
        }
    });
    assert_eq!(old_calls, 1000);
    assert_eq!(old_bytes, 1000 * info.endpoint_id.len() as u64);
    let (_, calls, bytes) = crate::performance_support::allocations(|| {
        for _ in 0..1000 {
            let device = player.snapshot();
            let frontend = application.clone();
            assert!(Arc::ptr_eq(device.output.as_ref().unwrap(), info));
            assert!(Arc::ptr_eq(
                frontend.playback.as_ref().unwrap().output.as_ref().unwrap(),
                info
            ));
            assert_eq!(
                device.output.as_ref().unwrap().endpoint_id,
                "fake-endpoint-0"
            );
        }
    });
    assert_eq!((calls, bytes), (0, 0));
    println!(
        "snapshot_output: 1000 device/application/frontend cycles; allocation calls={calls}, bytes={bytes}"
    );
    println!("original deep-clone control: allocation calls={old_calls}, bytes={old_bytes}");
    player.stop().unwrap();
    until(&player, |s| {
        s.state == DeviceState::Stopped && s.output_stop_acknowledged
    });
    player.play(&path, format).unwrap();
    let replacement = until(&player, |s| {
        matches!(s.state, DeviceState::Playing | DeviceState::Draining)
            && s.device_generation > first.device_generation
    });
    assert!(!Arc::ptr_eq(replacement.output.as_ref().unwrap(), info));
    assert_eq!(info.endpoint_id, "fake-endpoint-0");
    assert_eq!(
        replacement.output.as_ref().unwrap().endpoint_id,
        "fake-endpoint-1"
    );
    player.join().unwrap();
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.released && r.closes == 1)
    );
    drop(first);
    drop(application);
    assert!(
        old.upgrade().is_none(),
        "replacement retains no stale negotiation info"
    );
    let current = Arc::downgrade(replacement.output.as_ref().unwrap());
    drop(replacement);
    assert!(
        current.upgrade().is_none(),
        "joined owner retains no negotiation info"
    );
}
