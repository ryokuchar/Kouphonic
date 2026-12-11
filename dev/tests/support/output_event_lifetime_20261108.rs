//! GPL-3.0-only. Real owner/drop paths with mock COM services and a real event.
//! No endpoint is acquired and no audio is played.
use super::*;
use std::sync::Mutex;
use windows::{
    Win32::{Foundation::WAIT_FAILED, System::Threading::WaitForSingleObject},
    core::{GUID, HRESULT, implement},
};

const FAILURE: i32 = 0x80004005u32 as i32;
#[derive(Clone, Copy)]
enum FailAt {
    None,
    EventBinding,
    BufferSize,
}
struct Trace {
    handle: Mutex<Option<usize>>,
    steps: Mutex<Vec<(&'static str, bool)>>,
}
impl Trace {
    fn observe(&self, step: &'static str) {
        let live = self.handle.lock().unwrap().is_some_and(|handle| {
            (unsafe { WaitForSingleObject(HANDLE(handle as *mut _), 0) }) != WAIT_FAILED
        });
        self.steps.lock().unwrap().push((step, live));
    }
}
#[implement(IAudioClient)]
struct Client {
    trace: Arc<Trace>,
    fail: FailAt,
}
impl Drop for Client {
    fn drop(&mut self) {
        self.trace.observe("client-release");
    }
}
#[allow(non_snake_case)]
impl IAudioClient_Impl for Client_Impl {
    fn Initialize(
        &self,
        _: AUDCLNT_SHAREMODE,
        _: u32,
        _: i64,
        _: i64,
        _: *const WAVEFORMATEX,
        _: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn GetBufferSize(&self) -> windows::core::Result<u32> {
        if matches!(self.fail, FailAt::BufferSize) {
            Err(HRESULT(FAILURE).into())
        } else {
            Ok(16)
        }
    }
    fn GetStreamLatency(&self) -> windows::core::Result<i64> {
        unreachable!()
    }
    fn GetCurrentPadding(&self) -> windows::core::Result<u32> {
        Ok(0)
    }
    fn IsFormatSupported(
        &self,
        _: AUDCLNT_SHAREMODE,
        _: *const WAVEFORMATEX,
        _: *mut *mut WAVEFORMATEX,
    ) -> HRESULT {
        unreachable!()
    }
    fn GetMixFormat(&self) -> windows::core::Result<*mut WAVEFORMATEX> {
        unreachable!()
    }
    fn GetDevicePeriod(&self, default: *mut i64, minimum: *mut i64) -> windows::core::Result<()> {
        unsafe {
            *default = 100_000;
            *minimum = 50_000;
        }
        Ok(())
    }
    fn Start(&self) -> windows::core::Result<()> {
        self.trace.observe("start");
        Ok(())
    }
    fn Stop(&self) -> windows::core::Result<()> {
        self.trace.observe("stop");
        Ok(())
    }
    fn Reset(&self) -> windows::core::Result<()> {
        self.trace.observe("reset");
        Ok(())
    }
    fn SetEventHandle(&self, handle: HANDLE) -> windows::core::Result<()> {
        *self.trace.handle.lock().unwrap() = Some(handle.0 as usize);
        self.trace.observe("bind");
        if matches!(self.fail, FailAt::EventBinding) {
            Err(HRESULT(FAILURE).into())
        } else {
            Ok(())
        }
    }
    fn GetService(
        &self,
        id: *const GUID,
        output: *mut *mut core::ffi::c_void,
    ) -> windows::core::Result<()> {
        use windows::core::Interface;
        unsafe {
            if *id == IAudioRenderClient::IID {
                *output = IAudioRenderClient::from(Render {
                    trace: self.trace.clone(),
                })
                .into_raw();
            } else if *id == IAudioClock::IID {
                *output = IAudioClock::from(Clock {
                    trace: self.trace.clone(),
                })
                .into_raw();
            } else {
                unreachable!()
            }
        }
        Ok(())
    }
}
#[implement(IAudioRenderClient)]
struct Render {
    trace: Arc<Trace>,
}
impl Drop for Render {
    fn drop(&mut self) {
        self.trace.observe("render-release");
    }
}
#[allow(non_snake_case)]
impl IAudioRenderClient_Impl for Render_Impl {
    fn GetBuffer(&self, _: u32) -> windows::core::Result<*mut u8> {
        unreachable!()
    }
    fn ReleaseBuffer(&self, _: u32, _: u32) -> windows::core::Result<()> {
        unreachable!()
    }
}
#[implement(IAudioClock)]
struct Clock {
    trace: Arc<Trace>,
}
impl Drop for Clock {
    fn drop(&mut self) {
        self.trace.observe("clock-release");
    }
}
#[allow(non_snake_case)]
impl IAudioClock_Impl for Clock_Impl {
    fn GetFrequency(&self) -> windows::core::Result<u64> {
        Ok(48_000)
    }
    fn GetPosition(&self, position: *mut u64, _: *mut u64) -> windows::core::Result<()> {
        unsafe {
            *position = 0;
        }
        Ok(())
    }
    fn GetCharacteristics(&self) -> windows::core::Result<u32> {
        unreachable!()
    }
}
fn opening(fail: FailAt) -> (Opening, Arc<Trace>) {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .unwrap();
    let trace = Arc::new(Trace {
        handle: Mutex::new(None),
        steps: Mutex::new(Vec::new()),
    });
    let wire = policy::Tuple::new(
        48_000,
        3,
        crate::pcm::Encoding::Float32,
        policy::HeaderForm::Extensible,
    )
    .unwrap()
    .wire();
    let mut decision = policy::shared_decision(
        policy::EndpointKey {
            id: "synthetic endpoint 曲".into(),
            generation: 1,
        },
        policy::Source {
            rate: 48_000,
            layout: wire.tuple().layout(),
            native: crate::pcm::NativeSample::F32,
        },
        policy::Preferences::default(),
        wire,
    )
    .unwrap();
    // Avoid GetMixFormat: this control exercises event ownership, not policy.
    decision.mode = policy::Mode::Exclusive;
    (
        Opening {
            client: Some(
                Client {
                    trace: trace.clone(),
                    fail,
                }
                .into(),
            ),
            device: None,
            enumerator: None,
            event: None,
            apartment: Apartment(PhantomData),
            decision,
            initialized: false,
        },
        trace,
    )
}
fn assert_released(trace: &Trace, expected: &[&str]) {
    let steps = trace.steps.lock().unwrap();
    assert_eq!(
        steps.iter().map(|(step, _)| *step).collect::<Vec<_>>(),
        expected
    );
    assert!(
        steps.iter().all(|(_, live)| *live),
        "Registered event died before its client: {steps:?}"
    );
    let handle = trace.handle.lock().unwrap().unwrap();
    assert_eq!(
        unsafe { WaitForSingleObject(HANDLE(handle as *mut _), 0) },
        WAIT_FAILED,
        "Original event was not closed"
    );
}
#[test]
fn event_survives_post_binding_setup_failure_until_client_release() {
    let (opening, trace) = opening(FailAt::BufferSize);
    let failure = match opening.initialize(None) {
        Err(error) => error,
        Ok(_) => panic!("Expected setup failure"),
    };
    assert_eq!(failure.primary, Error::Device(FAILURE));
    assert!(failure.cleanup.is_none());
    assert_released(&trace, &["bind", "stop", "reset", "client-release"]);
}
#[test]
fn event_survives_failed_binding_until_client_release() {
    let (opening, trace) = opening(FailAt::EventBinding);
    let failure = match opening.initialize(None) {
        Err(error) => error,
        Ok(_) => panic!("Expected binding failure"),
    };
    assert_eq!(failure.primary, Error::Device(FAILURE));
    assert!(failure.cleanup.is_none());
    assert_released(&trace, &["bind", "stop", "reset", "client-release"]);
}
#[test]
fn event_survives_stop_close_and_service_release() {
    let (opening, trace) = opening(FailAt::None);
    let mut output = opening.initialize(None).unwrap();
    output.start().unwrap();
    output.halt().unwrap();
    output.close().unwrap();
    assert_released(
        &trace,
        &[
            "bind",
            "start",
            "stop",
            "stop",
            "reset",
            "render-release",
            "clock-release",
            "client-release",
        ],
    );
}
#[test]
fn event_survives_drop_only_cleanup_and_service_release() {
    let (opening, trace) = opening(FailAt::None);
    let mut output = opening.initialize(None).unwrap();
    output.start().unwrap();
    drop(output);
    assert_released(
        &trace,
        &[
            "bind",
            "start",
            "render-release",
            "clock-release",
            "stop",
            "reset",
            "client-release",
        ],
    );
}
