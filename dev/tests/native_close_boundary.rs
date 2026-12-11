//! Calls the production native-operation boundary without an audio endpoint.
use super::*;
use windows::core::{Error, HRESULT};

fn result(code: Option<i32>) -> windows::core::Result<()> {
    code.map_or(Ok(()), |code| Err(Error::from_hresult(HRESULT(code))))
}

#[test]
fn native_close_boundary_keeps_order_all_causes_and_single_error_semantics() {
    let stop_error = 0x80070005u32 as i32;
    let reset_error = 0x8889000Bu32 as i32;
    for (stop, reset) in [
        (None, None),
        (Some(stop_error), None),
        (None, Some(reset_error)),
        (Some(stop_error), Some(reset_error)),
        (Some(AUDCLNT_E_DEVICE_INVALIDATED.0), None),
        (None, Some(AUDCLNT_E_UNSUPPORTED_FORMAT.0)),
        (Some(AUDCLNT_E_DEVICE_INVALIDATED.0), Some(reset_error)),
        (Some(stop_error), Some(AUDCLNT_E_DEVICE_INVALIDATED.0)),
    ] {
        // This is a direct close boundary: no preceding halt evidence exists.
        let mut attempts = Vec::new();
        let actual = close_native_operations(
            &mut attempts,
            |attempts| {
                attempts.push("halt");
                result(stop)
            },
            |attempts| {
                attempts.push("reset");
                result(reset)
            },
        );
        assert_eq!(attempts, ["halt", "reset"]);
        match (stop, reset) {
            (None, None) => assert_eq!(actual, Ok(())),
            (Some(stop), Some(reset)) => {
                let error = actual.unwrap_err();
                assert_eq!(error, NativeError::StopAndReset { stop, reset });
                assert_eq!(
                    error.is_device_lost(),
                    stop == AUDCLNT_E_DEVICE_INVALIDATED.0
                );
                let display = error.to_string();
                assert!(display.contains(&stop.to_string()));
                assert!(display.contains(&reset.to_string()));
            }
            (Some(code), None) | (None, Some(code)) => {
                let expected = if code == AUDCLNT_E_DEVICE_INVALIDATED.0 {
                    NativeError::DeviceLost
                } else if code == AUDCLNT_E_UNSUPPORTED_FORMAT.0 {
                    NativeError::UnsupportedFormat
                } else {
                    NativeError::Windows(code)
                };
                assert_eq!(actual, Err(expected));
            }
        }
    }
}
