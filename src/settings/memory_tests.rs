use super::*;

/// Run unchanged before and after: capacity belongs to the original attempt,
/// including its aliases, rather than to each handle in the writer protocol.
#[test]
fn original_attempt_capacity_observation() {
    let sandbox = crate::test_support::Sandbox::new("settings-memory-observation");
    let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
    let previous = Settings::default();
    save_settings_owned(&sandbox.paths, &previous, &installation).unwrap();
    let mut candidate = previous.clone();
    candidate.volume_percent = 63;
    let candidate_bytes = serialized_settings_shared(&candidate).unwrap();
    let mut basis = prepare_settings_basis(
        &sandbox.paths,
        &installation,
        &candidate,
        candidate_bytes.clone(),
    )
    .unwrap();
    let previous_capacity = match &basis.previous.raw_basis {
        RawSettingsBasis::Present(raw) => raw.capacity(),
        RawSettingsBasis::Absent => panic!("saved original must be present"),
    };
    let captured_capacity = basis.raw_capacity();
    assert!(matches!(
        save_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
        ConfirmedSave::Durable
    ));
    assert_eq!(Arc::as_ptr(&candidate_bytes), Arc::as_ptr(&basis.candidate));
    assert_eq!(
        fs::read(sandbox.paths.settings_path()).unwrap(),
        candidate_bytes.as_slice()
    );
    assert!(basis.raw_capacity() <= SETTINGS_RAW_CAPACITY_RESERVATION);
    println!(
        "settings_memory candidate_len={} candidate_capacity={} previous_capacity={} captured_capacity={} resolved_retained_capacity={} reservation={}",
        candidate_bytes.as_slice().len(),
        candidate_bytes.capacity(),
        previous_capacity,
        captured_capacity,
        basis.raw_capacity(),
        SETTINGS_RAW_CAPACITY_RESERVATION,
    );
}
