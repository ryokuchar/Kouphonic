//! Deterministic classification and owner-join/report ordering for the probe.
use kouphonic::playback::legacy_device::{
    DeviceControlError, DeviceFailure, DeviceSnapshot, DeviceTeardownFailure, NativeError,
};

#[derive(Debug)]
pub enum WaitError {
    Snapshot {
        failure: Option<DeviceFailure>,
        teardown: Option<DeviceTeardownFailure>,
    },
    Deadline,
}
impl std::fmt::Display for WaitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Device diagnostic failed: {self:?}")
    }
}
impl std::error::Error for WaitError {}

pub fn inspect(snapshot: &DeviceSnapshot) -> Result<(), WaitError> {
    errors(snapshot.failure, snapshot.teardown_failure)
}
fn errors(
    failure: Option<DeviceFailure>,
    teardown: Option<DeviceTeardownFailure>,
) -> Result<(), WaitError> {
    if failure.is_some() || teardown.is_some() {
        Err(WaitError::Snapshot { failure, teardown })
    } else {
        Ok(())
    }
}

pub fn initial_skip(exclusive: bool, error: &WaitError) -> bool {
    use windows::Win32::Media::Audio::{
        AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
    };
    exclusive
        && matches!(error,
        WaitError::Snapshot { failure: Some(DeviceFailure::Native(native)), teardown: None }
        if matches!(native, NativeError::UnsupportedFormat | NativeError::CompetingSessions(_))
            || matches!(native, NativeError::Windows(code) if *code == AUDCLNT_E_DEVICE_IN_USE.0 || *code == AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED.0))
}

pub fn finish<T, E: std::fmt::Display>(
    outcome: Result<T, E>,
    join: impl FnOnce() -> Result<(), DeviceControlError>,
    report: impl FnOnce(T),
) -> Result<(), String> {
    // Consume both owners on every ordinary result, retaining a primary error
    // alongside final teardown/join failure. No successful report precedes join.
    match (outcome, join()) {
        (Ok(value), Ok(())) => {
            report(value);
            Ok(())
        }
        (Ok(_), Err(error)) => Err(error.to_string()),
        (Err(error), Ok(())) => Err(error.to_string()),
        (Err(error), Err(join)) => Err(format!("{error}; final owner join failed: {join}")),
    }
}

/// Opt-in synthetic pipeline check. This does not open files, spawn playback
/// owners or acquire an endpoint; its report is explicitly separate from a
/// physical-output result. It exercises the executable's real Result exit path.
pub fn probe(case: &str) -> Result<(), String> {
    use kouphonic::playback::PlaybackFailure;
    use serde_json::json;
    let teardown = DeviceTeardownFailure {
        stream_generation: 1,
        halt_error: None,
        clock_error: None,
        close_error: Some(NativeError::WaitFailed),
    };
    let error = match case {
        "pass" | "join" => None,
        "unsupported" | "unsupported-join" => Some(WaitError::Snapshot {
            failure: Some(DeviceFailure::Native(NativeError::UnsupportedFormat)),
            teardown: None,
        }),
        "busy" => Some(WaitError::Snapshot {
            failure: Some(DeviceFailure::Native(NativeError::CompetingSessions(1))),
            teardown: None,
        }),
        "timeout" => Some(WaitError::Deadline),
        "source" | "source-join" => Some(WaitError::Snapshot {
            failure: Some(DeviceFailure::Source(PlaybackFailure::Storage)),
            teardown: None,
        }),
        "transport" => Some(WaitError::Snapshot {
            failure: Some(DeviceFailure::Transport),
            teardown: None,
        }),
        "conversion" => Some(WaitError::Snapshot {
            failure: Some(DeviceFailure::Conversion),
            teardown: None,
        }),
        "wait" => Some(WaitError::Snapshot {
            failure: Some(DeviceFailure::Native(NativeError::WaitFailed)),
            teardown: None,
        }),
        "teardown" => Some(WaitError::Snapshot {
            failure: None,
            teardown: Some(teardown),
        }),
        "unsupported-teardown" => Some(WaitError::Snapshot {
            failure: Some(DeviceFailure::Native(NativeError::UnsupportedFormat)),
            teardown: Some(teardown),
        }),
        _ => return Err("Unknown synthetic policy probe case".into()),
    };
    let outcome = match error {
        None => Ok(json!({"status":"passed","simulation":true})),
        Some(error) if initial_skip(true, &error) => {
            Ok(json!({"status":"unsupported_or_busy","simulation":true}))
        }
        Some(error) => Err(error),
    };
    finish(
        outcome,
        || {
            println!("M2B_POLICY_JOIN {}", json!({"simulation":true}));
            if case.ends_with("join") {
                Err(DeviceControlError::Teardown(teardown))
            } else {
                Ok(())
            }
        },
        |report| println!("M2B_POLICY_REPORT {report}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kouphonic::playback::PlaybackFailure;
    use std::cell::RefCell;

    #[test]
    fn snapshot_inspection_rejects_teardown_without_primary_failure() {
        let teardown = DeviceTeardownFailure {
            stream_generation: 9,
            halt_error: None,
            clock_error: None,
            close_error: Some(NativeError::WaitFailed),
        };
        assert!(errors(None, None).is_ok());
        assert!(
            matches!(errors(None, Some(teardown)), Err(WaitError::Snapshot { failure: None, teardown: Some(t) }) if t == teardown)
        );
    }

    #[test]
    fn exclusive_skip_is_limited_to_explicit_unsupported_or_busy_without_teardown() {
        for native in [
            NativeError::UnsupportedFormat,
            NativeError::CompetingSessions(1),
            NativeError::Windows(0x8889000Au32 as i32),
            NativeError::Windows(0x8889000Eu32 as i32),
        ] {
            let error = WaitError::Snapshot {
                failure: Some(DeviceFailure::Native(native)),
                teardown: None,
            };
            assert!(initial_skip(true, &error));
            assert!(!initial_skip(false, &error));
        }
        for failure in [
            DeviceFailure::Native(NativeError::Windows(-1)),
            DeviceFailure::Native(NativeError::WaitFailed),
            DeviceFailure::Native(NativeError::DeviceLost),
            DeviceFailure::Native(NativeError::InvalidFormat),
            DeviceFailure::Native(NativeError::InvalidBuffer),
            DeviceFailure::Source(PlaybackFailure::FormatMismatch),
            DeviceFailure::Conversion,
            DeviceFailure::Transport,
            DeviceFailure::WorkerPanicked,
        ] {
            assert!(
                !initial_skip(
                    true,
                    &WaitError::Snapshot {
                        failure: Some(failure),
                        teardown: None
                    }
                ),
                "{failure:?}"
            );
        }
        assert!(!initial_skip(true, &WaitError::Deadline));
        let teardown = DeviceTeardownFailure {
            stream_generation: 1,
            halt_error: Some(NativeError::WaitFailed),
            clock_error: None,
            close_error: None,
        };
        assert!(!initial_skip(
            true,
            &WaitError::Snapshot {
                failure: Some(DeviceFailure::Native(NativeError::UnsupportedFormat)),
                teardown: Some(teardown)
            }
        ));
    }

    #[test]
    fn report_follows_successful_join_and_failures_preserve_both_errors() {
        let events = RefCell::new(Vec::new());
        finish(
            Ok::<_, &str>("passed"),
            || {
                events.borrow_mut().push("join");
                Ok(())
            },
            |v| events.borrow_mut().push(v),
        )
        .unwrap();
        assert_eq!(*events.borrow(), ["join", "passed"]);
        events.borrow_mut().clear();
        assert!(
            finish(
                Ok::<_, &str>("passed"),
                || Err(DeviceControlError::WorkerPanicked),
                |v| events.borrow_mut().push(v)
            )
            .is_err()
        );
        assert!(events.borrow().is_empty());
        let error = finish(
            Err::<(), _>("source failure"),
            || Err(DeviceControlError::WorkerPanicked),
            |_| panic!("failed runs must not report PASS"),
        )
        .unwrap_err();
        assert!(error.contains("source failure") && error.contains("WorkerPanicked"));
        let error = finish(Err::<(), _>("deadline"), || Ok(()), |_| panic!()).unwrap_err();
        assert!(error.contains("deadline"));
    }
}
