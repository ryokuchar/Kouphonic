//! App-owned notification lifetime around the accepted typed native adapter.
//! Callbacks publish scalar flags and wake only; COM setup/release stays on the
//! original output owner. No device/default/volume/security setting is changed.
use super::output_query::DEFAULT_RENDER_ROLE;
use crate::playback::{session as s, typed_transport as t};
use std::{
    marker::PhantomData,
    mem::ManuallyDrop,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicI32, AtomicU32, Ordering},
    },
};
use windows::{
    Win32::{Foundation::PROPERTYKEY, Media::Audio::*, System::Com::*},
    core::{PCWSTR, implement},
};
#[cfg(feature = "native-output-controls")]
#[path = "output_events_controls.rs"]
mod controls;
#[cfg(feature = "native-output-controls")]
pub use controls::{NotificationControl, NotificationEvent};
const LOST: u32 = 1;
const DEFAULT: u32 = 2;
const FORMAT: u32 = 4;
fn error(e: windows::core::Error) -> t::Error {
    t::Error::Device(e.code().0)
}
fn changed() -> t::Error {
    // An app-observed notification fence is not an HRESULT from a native call.
    t::Error::DeviceChanged
}
fn select_endpoint(
    endpoint: Option<&str>,
    default: impl FnOnce(EDataFlow, ERole) -> t::Result<String>,
) -> t::Result<String> {
    match endpoint {
        Some(id) if super::output_query::valid_endpoint_id(id) => {
            crate::fallible_storage::text(id).map_err(|_| t::Error::Capacity)
        }
        Some(_) => Err(t::Error::Capacity),
        None => default(eRender, DEFAULT_RENDER_ROLE),
    }
}
fn admit_endpoint(selected: &str, actual: &str, canceled: bool) -> t::Result<()> {
    if canceled {
        Err(t::Error::Canceled)
    } else if actual == selected {
        Ok(())
    } else {
        Err(changed())
    }
}
// Control-owner fence around a monitor observation. Native failures returned
// by an observation already in progress keep their original identity.
fn current_control(
    canceled: impl Fn() -> bool,
    current: impl FnOnce() -> t::Result<()>,
) -> t::Result<()> {
    if canceled() {
        return Err(t::Error::Canceled);
    }
    current()?;
    if canceled() { Err(t::Error::Canceled) } else { Ok(()) }
}
struct Apartment(PhantomData<Rc<()>>);
impl Apartment {
    fn new() -> t::Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(error)?;
        Ok(Self(PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
// A failed unregister does not prove that Windows released its borrowed
// callback pointer. Preserve the original COM references, callback flags/wake
// and apartment initialization for process lifetime; never retry or reacquire.
static NOTIFICATION_RETIREMENT_FAULT: AtomicI32 = AtomicI32::new(0);
fn notification_admission(fault: &AtomicI32) -> t::Result<()> {
    match fault.load(Ordering::Acquire) {
        0 => Ok(()),
        code => Err(t::Error::Device(code)),
    }
}
trait NotificationRegistration {
    fn unregister(&self) -> Result<(), i32>;
}
#[derive(Clone, Copy)]
enum RegistrationState {
    Registered,
    Unregistered,
    Uncertain(i32),
}
struct RetainedRegistration<'a, R: NotificationRegistration> {
    original: ManuallyDrop<R>,
    state: RegistrationState,
    fault: &'a AtomicI32,
}
impl<'a, R: NotificationRegistration> RetainedRegistration<'a, R> {
    fn new(original: R, fault: &'a AtomicI32) -> Self {
        Self { original: ManuallyDrop::new(original), state: RegistrationState::Registered, fault }
    }
    fn original(&self) -> &R { &self.original }
    fn close(&mut self) -> t::Result<()> {
        match self.state {
            RegistrationState::Unregistered => Ok(()),
            RegistrationState::Uncertain(code) => Err(t::Error::Device(code)),
            RegistrationState::Registered => match self.original.unregister() {
                Ok(()) => { self.state = RegistrationState::Unregistered; Ok(()) }
                Err(code) => {
                    self.state = RegistrationState::Uncertain(code);
                    let _ = self.fault.compare_exchange(0, code, Ordering::AcqRel, Ordering::Acquire);
                    Err(t::Error::Device(code))
                }
            },
        }
    }
}
impl<R: NotificationRegistration> Drop for RetainedRegistration<'_, R> {
    fn drop(&mut self) {
        if self.close().is_ok() {
            // Successful unregistration is the only callback retirement proof.
            // This original is dropped exactly once, including normal Drop-only cleanup.
            unsafe { ManuallyDrop::drop(&mut self.original) };
        }
        // Uncertain registration deliberately retains every original backing.
        // NativeFactory/Monitor admission stays blocked by the first HRESULT.
    }
}
struct ComRegistration {
    callback: IMMNotificationClient,
    enumerator: IMMDeviceEnumerator,
    _apartment: Apartment,
}
impl NotificationRegistration for ComRegistration {
    fn unregister(&self) -> Result<(), i32> {
        unsafe { self.enumerator.UnregisterEndpointNotificationCallback(&self.callback) }
            .map_err(|e| e.code().0)
    }
}
struct Flags {
    bits: AtomicU32,
    selected: Box<[u16]>,
    follows_default: bool,
    wake: Arc<dyn s::Signal>,
}
impl Flags {
    fn matches(&self, id: &PCWSTR) -> bool {
        !id.is_null()
            && self
                .selected
                .iter()
                .enumerate()
                .all(|(i, v)| unsafe { *id.0.add(i) == *v })
    }
    fn publish(&self, flag: u32) {
        // These flags are terminal for this owner and are never consumed/reset.
        // Keep every reason, but only the first transition needs to wake it.
        if self.bits.fetch_or(flag, Ordering::AcqRel) == 0 {
            let _ = self.wake.wake();
        }
    }
    fn check(&self) -> t::Result<()> {
        if self.bits.load(Ordering::Acquire) != 0 {
            Err(changed())
        } else {
            Ok(())
        }
    }
    fn current(
        &self,
        selected: &str,
        default: impl FnOnce(EDataFlow, ERole) -> t::Result<String>,
    ) -> t::Result<()> {
        self.check()?;
        if self.follows_default && default(eRender, DEFAULT_RENDER_ROLE)? != selected {
            return Err(changed());
        }
        self.check()
    }
}
#[implement(IMMNotificationClient)]
struct Callback {
    flags: Arc<Flags>,
}
#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for Callback_Impl {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, state: DEVICE_STATE) -> windows::core::Result<()> {
        if state != DEVICE_STATE_ACTIVE && self.flags.matches(id) {
            self.flags.publish(LOST);
        }
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, id: &PCWSTR) -> windows::core::Result<()> {
        if self.flags.matches(id) {
            self.flags.publish(LOST);
        }
        Ok(())
    }
    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        id: &PCWSTR,
    ) -> windows::core::Result<()> {
        if self.flags.follows_default
            && flow == eRender
            && role == DEFAULT_RENDER_ROLE
            && !self.flags.matches(id)
        {
            self.flags.publish(DEFAULT);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, id: &PCWSTR, key: &PROPERTYKEY) -> windows::core::Result<()> {
        if (*key == PKEY_AudioEngine_DeviceFormat || *key == PKEY_AudioEngine_OEMFormat)
            && self.flags.matches(id)
        {
            self.flags.publish(FORMAT);
        }
        Ok(())
    }
}
struct Monitor {
    registration: RetainedRegistration<'static, ComRegistration>,
    flags: Arc<Flags>,
    selected: String,
}
fn device_id(device: IMMDevice) -> t::Result<String> {
    super::output_query::endpoint_id(&device).map_err(|fault| match fault {
        crate::playback::output_policy::Fault::DeviceInvalidated(code)
        | crate::playback::output_policy::Fault::AccessDenied(code)
        | crate::playback::output_policy::Fault::CompetingSession(code)
        | crate::playback::output_policy::Fault::Resource(code)
        | crate::playback::output_policy::Fault::Com(code)
        | crate::playback::output_policy::Fault::UnexpectedSuccess(code) => t::Error::Device(code),
    })
}
impl Monitor {
    fn acquire(endpoint: Option<&str>, wake: Arc<dyn s::Signal>) -> t::Result<Self> {
        notification_admission(&NOTIFICATION_RETIREMENT_FAULT)?;
        let apartment = Apartment::new()?;
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(error)?;
        let selected = select_endpoint(endpoint, |flow, role| {
            device_id(unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }.map_err(error)?)
        })?;
        let flags = Arc::new(Flags {
            bits: AtomicU32::new(0),
            selected: crate::fallible_storage::terminated_utf16(&selected)
                .map_err(|_| t::Error::Capacity)?
                .into_boxed_slice(),
            follows_default: endpoint.is_none(),
            wake,
        });
        let callback: IMMNotificationClient = Callback {
            flags: flags.clone(),
        }
        .into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&callback) }.map_err(error)?;
        Ok(Self {
            registration: RetainedRegistration::new(
                ComRegistration { callback, enumerator, _apartment: apartment },
                &NOTIFICATION_RETIREMENT_FAULT,
            ),
            flags,
            selected,
        })
    }
    fn current(&self) -> t::Result<()> {
        self.flags.current(&self.selected, |flow, role| {
            device_id(
                unsafe { self.registration.original().enumerator.GetDefaultAudioEndpoint(flow, role) }.map_err(error)?,
            )
        })
    }
    fn close(&mut self) -> t::Result<()> {
        self.registration.close()
    }
}
pub struct NativeFactory {
    inner: s::native::Factory,
    endpoint: Option<String>,
    wake: Arc<dyn s::Signal>,
    #[cfg(feature = "native-output-controls")]
    notification_control: Option<Arc<NotificationControl>>,
}
impl NativeFactory {
    pub fn new(endpoint: Option<String>, generation: u64) -> t::Result<(Self, s::Signals)> {
        notification_admission(&NOTIFICATION_RETIREMENT_FAULT)?;
        // open_checked receives the monitor's exact selected ID. The inner
        // factory needs no duplicate requested-ID allocation or default policy.
        let (inner, signals) = s::native::Factory::new(None, generation)?;
        Ok((
            Self {
                inner,
                endpoint,
                wake: signals.output.clone(),
                #[cfg(feature = "native-output-controls")]
                notification_control: None,
            },
            signals,
        ))
    }
}
pub struct NativeDevice {
    inner: s::native::Device,
    monitor: Monitor,
    retiring: bool,
}
// Native close reports Stop/Reset errors in Cleanup. The notification error is
// retained in primary; Stop/Reset keep their original meaning and HRESULTs.
fn combine(notification: t::Result<()>, native: t::Result<()>) -> t::Result<()> {
    match (notification, native) {
        (Ok(()), result) => result,
        (
            Err(t::Error::Device(code)),
            Err(t::Error::Cleanup {
                primary: None,
                stop,
                reset,
            }),
        ) => Err(t::Error::Cleanup {
            primary: Some(code),
            stop,
            reset,
        }),
        (Err(t::Error::Device(code)), Err(t::Error::Device(stop))) => Err(t::Error::Cleanup {
            primary: Some(code),
            stop: Some(stop),
            reset: None,
        }),
        (Err(error), Ok(())) => Err(error),
        (Err(_), Err(error)) => Err(error),
    }
}
impl t::Device for NativeDevice {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        if !self.retiring {
            self.monitor.flags.check()?;
        }
        t::Device::clock(&mut self.inner)
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> t::Result<()> {
        self.monitor.flags.check()?;
        t::Device::write(&mut self.inner, frames, bytes)
    }
    fn halt(&mut self) -> t::Result<()> {
        self.retiring = true;
        let notification = self.monitor.close();
        let native = t::Device::halt(&mut self.inner);
        combine(notification, native)
    }
}
impl s::Output for NativeDevice {
    fn start(&mut self) -> t::Result<()> {
        self.monitor.flags.check()?;
        s::Output::start(&mut self.inner)?;
        self.monitor.flags.check()
    }
    fn available(&mut self) -> t::Result<usize> {
        self.monitor.flags.check()?;
        s::Output::available(&mut self.inner)
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        self.monitor.flags.check()?;
        let ready = s::Output::wait(&mut self.inner, ms)?;
        self.monitor.flags.check()?;
        Ok(ready)
    }
    fn close(mut self) -> t::Result<()> {
        let notification = self.monitor.close();
        let native = s::Output::close(self.inner);
        combine(notification, native)
    }
}
impl s::OutputFactory for NativeFactory {
    type Device = NativeDevice;
    fn successor_plan(
        previous: &crate::playback::output_policy::Decision,
        source: crate::playback::output_policy::Source,
        cancel: &kouphonic_decoder_core::Cancellation,
    ) -> s::Result<crate::playback::output_policy::Decision> {
        <s::native::Factory as s::OutputFactory>::successor_plan(previous, source, cancel)
    }
    fn open(
        self,
        spec: crate::pcm::StreamSpec,
        settings: crate::settings::audio::AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<NativeDevice>, s::OpenFailure> {
        let fail = |primary| s::OpenFailure {
            primary: s::Fault::Transport(primary),
            cleanup: None,
            close: None,
        };
        // An already canceled output must not begin COM monitoring/acquisition.
        if cancel.requested() {
            return Err(fail(t::Error::Canceled));
        }
        let mut monitor = Monitor::acquire(self.endpoint.as_deref(), self.wake).map_err(fail)?;
        #[cfg(feature = "native-output-controls")]
        if let Some(control) = &self.notification_control {
            if let Err(primary) = control.attach(&monitor.flags) {
                return Err(s::OpenFailure { primary: s::Fault::Transport(primary), cleanup: monitor.close().err(), close: None });
            }
        }
        if let Err(primary) = current_control(|| cancel.requested(), || monitor.current()) {
            return Err(s::OpenFailure {
                primary: s::Fault::Transport(primary),
                cleanup: monitor.close().err(),
                close: None,
            });
        }
        let opened = match self.inner.open_checked(
            spec, settings, cancel, Some(&monitor.selected), || monitor.flags.check(),
        ) {
            Ok(opened) => opened,
            Err(mut failure) => {
                let registration = monitor.close();
                failure.cleanup = combine(registration, failure.cleanup.map_or(Ok(()), Err)).err();
                return Err(failure);
            }
        };
        let decision = opened.decision;
        let mut device = NativeDevice {
            inner: opened.device,
            monitor,
            retiring: false,
        };
        let current = current_control(|| cancel.requested(), || device.monitor.current()).and_then(|()| {
            admit_endpoint(
                &device.monitor.selected,
                &decision.endpoint.id,
                cancel.requested(),
            )
        });
        if let Err(primary) = current {
            let cleanup = t::Device::halt(&mut device).err();
            let close = s::Output::close(device).err();
            return Err(s::OpenFailure {
                primary: s::Fault::Transport(primary),
                cleanup,
                close,
            });
        }
        Ok(s::Opened {
            device,
            decision,
            buffer_frames: opened.buffer_frames,
            period_frames: opened.period_frames,
        })
    }
}

#[cfg(test)]
#[path = "../../dev/tests/support/output_notification_retirement_20261108.rs"]
mod retirement_controls;
#[cfg(test)]
mod tests {
    use super::*;
    struct Wake(AtomicU32);
    impl t::Wake for Wake {
        fn wake(&self) -> t::Result<()> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }
    impl s::Signal for Wake {
        fn wait(&self, _: u32) -> t::Result<bool> {
            panic!("Callback cannot wait")
        }
    }
    fn callback(follows_default: bool) -> (IMMNotificationClient, Arc<Flags>, Arc<Wake>) {
        callback_for("selected endpoint 曲", follows_default)
    }
    fn callback_for(
        selected: &str,
        follows_default: bool,
    ) -> (IMMNotificationClient, Arc<Flags>, Arc<Wake>) {
        let wake = Arc::new(Wake(AtomicU32::new(0)));
        let flags = Arc::new(Flags {
            bits: AtomicU32::new(0),
            selected: selected
                .encode_utf16()
                .chain([0])
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            follows_default,
            wake: wake.clone(),
        });
        (
            Callback {
                flags: flags.clone(),
            }
            .into(),
            flags,
            wake,
        )
    }
    // Inject only native endpoint lookups. Selection, recheck, admission and COM
    // callback filtering below are the same functions used by the native owner.
    fn role_default(flow: EDataFlow, role: ERole) -> String {
        assert_eq!(flow, eRender);
        match role {
            value if value == eConsole => "console A".into(),
            value if value == eMultimedia => "multimedia B 曲".into(),
            value if value == eCommunications => "communications C".into(),
            _ => panic!("Unexpected default role"),
        }
    }
    fn query_selection(endpoint: Option<&str>) -> String {
        super::super::output_query::select_endpoint(
            endpoint,
            |id| Ok(id.to_owned()),
            |flow, role| Ok(role_default(flow, role)),
        )
        .unwrap()
    }
    #[test]
    fn device_role_differing_defaults_admit_the_negotiated_endpoint() {
        let monitored = select_endpoint(None, |flow, role| Ok(role_default(flow, role))).unwrap();
        let negotiated = query_selection(None);
        let (_, flags, _) = callback_for(&monitored, true);
        assert_eq!(negotiated, "multimedia B 曲");
        assert_eq!(
            flags.current(&monitored, |flow, role| Ok(role_default(flow, role))),
            Ok(())
        );
        assert_eq!(admit_endpoint(&monitored, &negotiated, false), Ok(()));
        assert_eq!(monitored, "multimedia B 曲");
    }
    #[test]
    fn device_role_unrelated_callbacks_are_ignored_selected_role_fences() {
        let selected = query_selection(None);
        let (callback, flags, wake) = callback_for(&selected, true);
        let other: Vec<_> = "replacement D".encode_utf16().chain([0]).collect();
        unsafe {
            for role in [eConsole, eCommunications] {
                callback
                    .OnDefaultDeviceChanged(eRender, role, PCWSTR(other.as_ptr()))
                    .unwrap();
                callback
                    .OnDefaultDeviceChanged(eRender, role, PCWSTR::null())
                    .unwrap();
            }
            callback
                .OnDefaultDeviceChanged(eCapture, eMultimedia, PCWSTR(other.as_ptr()))
                .unwrap();
            callback
                .OnDefaultDeviceChanged(eRender, eMultimedia, PCWSTR(flags.selected.as_ptr()))
                .unwrap();
        }
        assert_eq!(flags.check(), Ok(()));
        assert_eq!(wake.0.load(Ordering::Acquire), 0);
        unsafe {
            callback
                .OnDefaultDeviceChanged(eRender, eMultimedia, PCWSTR(other.as_ptr()))
                .unwrap();
        }
        assert_eq!(flags.check(), Err(t::Error::DeviceChanged));
        assert_eq!(wake.0.load(Ordering::Acquire), 1);
        assert_eq!(
            flags.current(&selected, |_, _| panic!("Already fenced")),
            Err(t::Error::DeviceChanged)
        );
    }
    #[test]
    fn device_role_recheck_detects_selected_change_and_preserves_native_errors() {
        let selected = query_selection(None);
        let (_, flags, _) = callback_for(&selected, true);
        assert_eq!(
            flags.current(&selected, |flow, role| {
                assert_eq!((flow, role), (eRender, eMultimedia));
                Ok("replacement D".into())
            }),
            Err(t::Error::DeviceChanged)
        );
        assert_eq!(
            flags.current(&selected, |_, _| Err(t::Error::Device(-77))),
            Err(t::Error::Device(-77))
        );
        assert_eq!(
            flags.current(&selected, |_, _| {
                flags.publish(DEFAULT);
                Ok(selected.clone())
            }),
            Err(t::Error::DeviceChanged),
            "A callback during the recheck remains fenced"
        );
    }
    #[test]
    fn device_role_pinned_selection_ignores_all_defaults_but_rejects_wrong_open() {
        let selected = "pinned endpoint 曲";
        let monitored = select_endpoint(Some(selected), |_, _| panic!("Pinned lookup")).unwrap();
        let negotiated = query_selection(Some(selected));
        let (callback, flags, wake) = callback_for(&monitored, false);
        unsafe {
            for role in [eConsole, eMultimedia, eCommunications] {
                callback
                    .OnDefaultDeviceChanged(eRender, role, PCWSTR::null())
                    .unwrap();
            }
        }
        assert_eq!(
            flags.current(&monitored, |_, _| panic!("Pinned recheck")),
            Ok(())
        );
        assert_eq!(wake.0.load(Ordering::Acquire), 0);
        assert_eq!(admit_endpoint(&monitored, &negotiated, false), Ok(()));
        assert_eq!(
            admit_endpoint(&monitored, "wrong endpoint", false),
            Err(t::Error::DeviceChanged)
        );
        assert_eq!(
            admit_endpoint(&monitored, "wrong endpoint", true),
            Err(t::Error::Canceled)
        );
    }
    #[test]
    fn notifications_bound_selected_identity_default_role_and_format_key() {
        let (callback, flags, wake) = callback(true);
        let selected = flags.selected.as_ptr();
        let other = "other endpoint"
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        unsafe {
            callback.OnDeviceRemoved(PCWSTR(other.as_ptr())).unwrap();
            callback
                .OnDeviceStateChanged(PCWSTR(selected), DEVICE_STATE_ACTIVE)
                .unwrap();
            callback
                .OnDefaultDeviceChanged(eCapture, eMultimedia, PCWSTR(other.as_ptr()))
                .unwrap();
            callback
                .OnDefaultDeviceChanged(eRender, eMultimedia, PCWSTR(selected))
                .unwrap();
        }
        assert_eq!(flags.bits.load(Ordering::Acquire), 0);
        assert_eq!(wake.0.load(Ordering::Acquire), 0);
        unsafe {
            callback
                .OnDefaultDeviceChanged(eRender, eMultimedia, PCWSTR(other.as_ptr()))
                .unwrap();
        }
        assert_eq!(flags.bits.swap(0, Ordering::AcqRel), DEFAULT);
        let irrelevant = PROPERTYKEY {
            fmtid: PKEY_AudioEngine_DeviceFormat.fmtid,
            pid: 1234,
        };
        unsafe {
            callback
                .OnPropertyValueChanged(PCWSTR(selected), irrelevant)
                .unwrap();
            callback
                .OnPropertyValueChanged(PCWSTR(other.as_ptr()), PKEY_AudioEngine_DeviceFormat)
                .unwrap();
        }
        assert_eq!(flags.bits.load(Ordering::Acquire), 0);
        unsafe {
            callback
                .OnPropertyValueChanged(PCWSTR(selected), PKEY_AudioEngine_DeviceFormat)
                .unwrap();
        }
        assert_eq!(flags.bits.swap(0, Ordering::AcqRel), FORMAT);
        unsafe {
            callback.OnDeviceRemoved(PCWSTR(selected)).unwrap();
        }
        assert_eq!(flags.bits.load(Ordering::Acquire), LOST);
        assert_eq!(wake.0.load(Ordering::Acquire), 3);
        assert_eq!(
            flags.check(),
            Err(t::Error::DeviceChanged),
            "Notification must not invent a native HRESULT"
        );
    }
    #[test]
    fn pinned_notifications_ignore_default_change_and_retain_native_cleanup_codes() {
        let (callback, flags, _) = callback(false);
        let other = "other endpoint"
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        unsafe {
            callback
                .OnDefaultDeviceChanged(eRender, eMultimedia, PCWSTR(other.as_ptr()))
                .unwrap();
        }
        assert!(flags.check().is_ok());
        assert_eq!(
            combine(Err(t::Error::Device(-40)), Err(t::Error::Device(-41))),
            Err(t::Error::Cleanup {
                primary: Some(-40),
                stop: Some(-41),
                reset: None
            })
        );
        assert_eq!(
            combine(
                Err(t::Error::Device(-40)),
                Err(t::Error::Cleanup {
                    primary: None,
                    stop: Some(-41),
                    reset: Some(-42)
                })
            ),
            Err(t::Error::Cleanup {
                primary: Some(-40),
                stop: Some(-41),
                reset: Some(-42)
            })
        );
    }

    #[test]
    fn device_admission_notification_burst_is_one_terminal_wake() {
        let (callback, flags, wake) = callback(true);
        let selected = PCWSTR(flags.selected.as_ptr());
        for _ in 0..1000 {
            unsafe {
                callback.OnDeviceRemoved(selected).unwrap();
                callback.OnDeviceStateChanged(selected, DEVICE_STATE_UNPLUGGED).unwrap();
                callback.OnPropertyValueChanged(selected, PKEY_AudioEngine_DeviceFormat).unwrap();
                callback.OnDefaultDeviceChanged(eRender, eMultimedia, PCWSTR::null()).unwrap();
            }
        }
        assert_eq!(flags.bits.load(Ordering::Acquire), LOST | FORMAT | DEFAULT);
        assert_eq!(flags.check(), Err(t::Error::DeviceChanged));
        assert_eq!(wake.0.load(Ordering::Acquire), 1);
    }

    #[test]
    fn canceled_monitor_fence_skips_observation_and_terminal_notification() {
        let (_, flags, _) = callback(true);
        flags.publish(LOST);
        let observations = std::cell::Cell::new(0);
        let result = current_control(|| true, || {
            observations.set(observations.get() + 1);
            flags.check()
        });
        assert_eq!(result, Err(t::Error::Canceled));
        assert_eq!(observations.get(), 0);
        assert_eq!(flags.check(), Err(t::Error::DeviceChanged));
    }

    #[test]
    fn monitor_fence_rechecks_cancellation_after_successful_observation() {
        let canceled = std::cell::Cell::new(false);
        let observations = std::cell::Cell::new(0);
        assert_eq!(current_control(|| canceled.get(), || {
            observations.set(observations.get() + 1);
            canceled.set(true);
            Ok(())
        }), Err(t::Error::Canceled));
        assert_eq!(observations.get(), 1);
    }

    #[test]
    fn monitor_fence_preserves_error_from_observation_already_in_progress() {
        for error in [t::Error::Device(-77), t::Error::DeviceChanged] {
            let canceled = std::cell::Cell::new(false);
            assert_eq!(current_control(|| canceled.get(), || {
                canceled.set(true);
                Err(error)
            }), Err(error));
        }
        assert_eq!(current_control(|| false, || Ok(())), Ok(()));
    }
}

#[cfg(not(any(test, feature = "application-integration-controls")))]
pub type Factory = NativeFactory;
#[cfg(any(test, feature = "application-integration-controls"))]
#[path = "output_events_test.rs"]
mod test_adapter;
#[cfg(any(test, feature = "application-integration-controls"))]
pub use test_adapter::Factory;
#[cfg(test)]
pub use test_adapter::SuccessorPlans;
