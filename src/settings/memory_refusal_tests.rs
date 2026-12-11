use super::*;
use crate::owner_oom_support as oom;
use std::alloc::Layout;

fn refuse<T>(bytes: usize, operation: impl FnOnce() -> T) -> T {
    oom::arm_current();
    let audit = oom::transport_scope();
    let result = {
        let _owner = oom::owner_scope(Layout::array::<u8>(bytes).unwrap());
        operation()
    };
    drop(audit);
    let (_, report) = oom::take_report();
    assert_eq!(report.refused, 1, "{report:?}");
    assert_eq!(report.live_bytes, 0, "{report:?}");
    assert_eq!(report.foreign_frees, 0, "{report:?}");
    assert!(!report.overflow && !report.unexpected_null, "{report:?}");
    result
}

#[test]
fn exact_encoded_allocation_refusal_returns_without_a_payload() {
    let value = "x".repeat(513);
    let error = refuse(value.len() + 3, || encoded::document(&value).unwrap_err());
    assert_eq!(error.kind(), io::ErrorKind::OutOfMemory);
    // The failure did not poison subsequent ordinary admission.
    assert_eq!(
        encoded::document(&value).unwrap().capacity(),
        value.len() + 3
    );
}

#[test]
fn readback_scratch_refusal_keeps_original_bytes_and_recovery_identity() {
    let sandbox = crate::test_support::Sandbox::new("settings-scratch-refusal");
    let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
    let previous = Settings::default();
    save_settings_owned(&sandbox.paths, &previous, &installation).unwrap();
    let original = fs::read(sandbox.paths.settings_path()).unwrap();
    let mut candidate = previous.clone();
    candidate.volume_percent = 63;
    let raw = serialized_settings_shared(&candidate).unwrap();
    let mut basis =
        prepare_settings_basis(&sandbox.paths, &installation, &candidate, raw.clone()).unwrap();
    let retained = basis.raw_capacity();
    let previous_capacity = match &basis.previous.raw_basis {
        RawSettingsBasis::Present(raw) => raw.capacity(),
        RawSettingsBasis::Absent => panic!("saved original must be retained"),
    };
    assert_eq!(retained, previous_capacity + raw.capacity());
    let observed = refuse(MAX_SETTINGS_BYTES + 1, || {
        match resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis) {
            ConfirmedSave::Uncertain(error) => error.kind(),
            _ => panic!("allocation refusal cannot confirm durable or rejected bytes"),
        }
    });
    assert_eq!(observed, io::ErrorKind::OutOfMemory);
    assert_eq!(
        basis.byte_evidence,
        Some(crate::eq_contract::SettingsByteEvidence::UncertainReadFailure)
    );
    assert_eq!(basis.raw_capacity(), retained);
    assert_eq!(Arc::as_ptr(&basis.candidate), Arc::as_ptr(&raw));
    assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), original);
    assert!(matches!(
        resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
        ConfirmedSave::Rejected(_)
    ));
    assert!(matches!(
        save_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
        ConfirmedSave::Durable
    ));
    assert!(basis.replacement_acknowledged());
    assert_eq!(basis.raw_capacity(), retained);
    assert_eq!(
        fs::read(sandbox.paths.settings_path()).unwrap(),
        raw.as_slice()
    );
}
