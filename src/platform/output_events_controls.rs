//! GPL-3.0-only. Explicit deny-only diagnostic surface. Calls the same COM
//! callback handler with the real monitor's flags; it does not simulate Windows
//! notification delivery, change a device, grant output admission or retain it.
use super::*;
use std::sync::{Mutex, Weak};

#[derive(Clone, Copy, Debug)]
pub enum NotificationEvent { Removed, Format, Default, Unrelated }
#[derive(Default)]
pub struct NotificationControl { current: Mutex<(u64, Weak<Flags>)> }
impl NotificationControl {
    pub(super) fn attach(&self, flags: &Arc<Flags>) -> t::Result<()> {
        let mut current = self.current.lock().map_err(|_| t::Error::Invariant)?;
        if current.1.upgrade().is_some() { return Err(t::Error::Invariant); }
        current.0 = current.0.checked_add(1).ok_or(t::Error::Capacity)?;
        current.1 = Arc::downgrade(flags);
        Ok(())
    }
    pub fn binding(&self) -> Option<u64> {
        let current = self.current.lock().ok()?;
        current.1.upgrade().map(|_| current.0)
    }
    pub fn fire(&self, binding: u64, event: NotificationEvent) -> t::Result<bool> {
        let flags = {
            let current = self.current.lock().map_err(|_| t::Error::Invariant)?;
            if binding != current.0 { return Err(t::Error::Invariant); }
            current.1.upgrade().ok_or(t::Error::Invariant)?
        };
        let callback: IMMNotificationClient = Callback { flags: flags.clone() }.into();
        let other: Vec<u16> = "diagnostic unrelated endpoint".encode_utf16().chain([0]).collect();
        let selected = PCWSTR(flags.selected.as_ptr());
        unsafe {
            match event {
                NotificationEvent::Removed => callback.OnDeviceRemoved(selected),
                NotificationEvent::Format => callback.OnPropertyValueChanged(selected, PKEY_AudioEngine_DeviceFormat),
                NotificationEvent::Default => callback.OnDefaultDeviceChanged(eRender, DEFAULT_RENDER_ROLE, PCWSTR(other.as_ptr())),
                NotificationEvent::Unrelated => callback.OnDeviceRemoved(PCWSTR(other.as_ptr())),
            }
        }.map_err(error)?;
        Ok(flags.bits.load(Ordering::Acquire) != 0)
    }
}
impl NativeFactory {
    pub fn with_notification_control(endpoint: Option<String>, generation: u64, control: Arc<NotificationControl>) -> t::Result<(Self, s::Signals)> {
        let (mut factory, signals) = Self::new(endpoint, generation)?;
        factory.notification_control = Some(control);
        Ok((factory, signals))
    }
}
