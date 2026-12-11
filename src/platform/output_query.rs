//! Read-only WASAPI format queries. No Initialize/Start/render or settings writes.
//! COM and every interface are created, used and released on this owner thread.
use crate::playback::output_policy::{
    EndpointKey, Error, Fault, FormatQuery, InitFailure, MixQuery, Support, WireFormat,
};
use std::{marker::PhantomData, rc::Rc};
use windows::{
    Win32::{Media::Audio::*, System::Com::*},
    core::{HRESULT, PCWSTR},
};

// Default playback, monitoring and callback filtering share this role.
pub(super) const DEFAULT_RENDER_ROLE: ERole = eMultimedia;
// Application admission limits, not Windows endpoint limits. Refuse the whole
// observation on overflow; never publish a truncated device list.
pub(super) const MAX_ENDPOINT_ID_UNITS: usize = 4096;
const MAX_ENDPOINTS: u32 = 256;
const MAX_ENDPOINT_LIST_UNITS: usize = 65_536;
const INVALID_ID: i32 = 0x80070057_u32 as i32;
const CAPACITY: i32 = 0x8007000e_u32 as i32;

pub(super) fn valid_endpoint_id(id: &str) -> bool {
    !id.is_empty()
        && !id.contains('\0')
        && id.encode_utf16().take(MAX_ENDPOINT_ID_UNITS + 1).count() <= MAX_ENDPOINT_ID_UNITS
}

pub(super) fn select_endpoint<T>(
    id: Option<&str>,
    pinned: impl FnOnce(&str) -> Result<T, Fault>,
    default: impl FnOnce(EDataFlow, ERole) -> Result<T, Fault>,
) -> Result<T, Fault> {
    if let Some(id) = id {
        if !valid_endpoint_id(id) {
            return Err(Fault::Com(INVALID_ID));
        }
        pinned(id)
    } else {
        default(eRender, DEFAULT_RENDER_ROLE)
    }
}

pub fn classify_hresult(code: i32) -> Fault {
    const ACCESS_DENIED: HRESULT = HRESULT(0x80070005_u32 as i32);
    const OUT_OF_MEMORY: HRESULT = HRESULT(0x8007000e_u32 as i32);
    match HRESULT(code) {
        AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_RESOURCES_INVALIDATED => {
            Fault::DeviceInvalidated(code)
        }
        AUDCLNT_E_DEVICE_IN_USE => Fault::CompetingSession(code),
        // E_ACCESSDENIED / E_OUTOFMEMORY.
        ACCESS_DENIED | AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => Fault::AccessDenied(code),
        OUT_OF_MEMORY | AUDCLNT_E_BUFFER_ERROR => Fault::Resource(code),
        _ if code >= 0 => Fault::UnexpectedSuccess(code),
        _ => Fault::Com(code),
    }
}
fn native(error: windows::core::Error) -> Fault {
    classify_hresult(error.code().0)
}

pub fn interpret_exclusive_support(code: i32) -> Result<Support, Fault> {
    if code == 0 {
        Ok(Support::Supported)
    } else if HRESULT(code) == AUDCLNT_E_UNSUPPORTED_FORMAT {
        Ok(Support::Unsupported)
    } else {
        Err(classify_hresult(code))
    }
}

/// Classify a future owner's actual Initialize result without acquiring a stream.
pub fn interpret_initialization_hresult(code: i32) -> Result<(), InitFailure> {
    if code == 0 {
        Ok(())
    } else if HRESULT(code) == AUDCLNT_E_UNSUPPORTED_FORMAT {
        Err(InitFailure::UnsupportedFormat)
    } else if HRESULT(code) == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
        Err(InitFailure::BufferNotAligned)
    } else {
        Err(InitFailure::Native(classify_hresult(code)))
    }
}

#[derive(Debug)]
pub enum QueryError {
    Native(Fault),
    Format(Error),
}
impl From<Fault> for QueryError {
    fn from(value: Fault) -> Self {
        Self::Native(value)
    }
}

struct Com(PhantomData<Rc<()>>);
impl Com {
    fn new() -> Result<Self, Fault> {
        // S_OK and S_FALSE both acquire a matching apartment reference. Changed
        // apartment mode fails; do not uninitialize someone else's reference.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(native)?;
        Ok(Self(PhantomData))
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct TaskMemory(*mut core::ffi::c_void);
impl Drop for TaskMemory {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0)) };
    }
}
pub(super) fn endpoint_id(device: &IMMDevice) -> Result<String, Fault> {
    let id = unsafe { device.GetId() }.map_err(native)?;
    let _memory = TaskMemory(id.0.cast());
    // GetId guarantees a terminated COM allocation. Bound the scan and retain
    // its original allocation through validation and the fallible UTF-8 copy.
    if id.is_null() {
        return Err(Fault::Com(INVALID_ID));
    }
    for index in 0..=MAX_ENDPOINT_ID_UNITS {
        if unsafe { *id.0.add(index) } == 0 {
            let units = unsafe { std::slice::from_raw_parts(id.0, index) };
            return decode_endpoint_id(units);
        }
    }
    Err(Fault::Resource(CAPACITY))
}

fn decode_endpoint_id(units: &[u16]) -> Result<String, Fault> {
    if units.is_empty() || units.len() > MAX_ENDPOINT_ID_UNITS || units.contains(&0) {
        return Err(Fault::Com(INVALID_ID));
    }
    crate::fallible_storage::utf16(units).map_err(|e| match e {
        crate::fallible_storage::Error::InvalidUtf16 => Fault::Com(INVALID_ID),
        crate::fallible_storage::Error::Capacity => Fault::Resource(CAPACITY),
    })
}

fn collect_endpoints(
    count: u32,
    mut get: impl FnMut(u32) -> Result<String, Fault>,
) -> Result<Vec<String>, Fault> {
    if count > MAX_ENDPOINTS {
        return Err(Fault::Resource(CAPACITY));
    }
    let mut ids = Vec::new();
    ids.try_reserve_exact(count as usize)
        .map_err(|_| Fault::Resource(CAPACITY))?;
    let mut units = 0;
    for index in 0..count {
        let id = get(index)?;
        if !valid_endpoint_id(&id) {
            return Err(Fault::Com(INVALID_ID));
        }
        units += id.encode_utf16().count();
        if units > MAX_ENDPOINT_LIST_UNITS {
            return Err(Fault::Resource(CAPACITY));
        }
        ids.push(id);
    }
    Ok(ids)
}

/// No stream is initialized. The adapter is intentionally !Send/!Sync. Field
/// order releases clients/devices/enumerator before its COM apartment guard.
pub struct QueryEndpoint {
    client: IAudioClient,
    _device: IMMDevice,
    _enumerator: IMMDeviceEnumerator,
    key: EndpointKey,
    _com: Com,
}
impl QueryEndpoint {
    /// None selects the current default multimedia render endpoint. A pinned ID
    /// is exact, with no fallback if it vanished. Generation belongs to caller.
    pub fn open(id: Option<&str>, generation: u64) -> Result<Self, Fault> {
        let com = Com::new()?;
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(native)?;
        let device = select_endpoint(
            id,
            |id| {
                let wide = crate::fallible_storage::terminated_utf16(id)
                    .map_err(|_| Fault::Resource(CAPACITY))?;
                unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }.map_err(native)
            },
            |flow, role| unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }.map_err(native),
        )?;
        let key = EndpointKey {
            id: endpoint_id(&device)?,
            generation,
        };
        let client = unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(native)?;
        Ok(Self {
            client,
            _device: device,
            _enumerator: enumerator,
            key,
            _com: com,
        })
    }
    pub fn key(&self) -> &EndpointKey {
        &self.key
    }
    /// The original format allocation is always freed, including parse failure.
    pub fn mix_format(&mut self) -> Result<WireFormat, QueryError> {
        let raw = unsafe { self.client.GetMixFormat() }.map_err(native)?;
        let _memory = TaskMemory(raw.cast());
        if raw.is_null() {
            return Err(QueryError::Format(Error::InvalidFormat));
        }
        // API allocation contains WAVEFORMATEX and cbSize extra bytes. Refuse
        // unknown extensions before constructing the bounded borrowed slice.
        let extra = unsafe { (*raw).cbSize } as usize;
        if !matches!(extra, 0 | 22) {
            return Err(QueryError::Format(Error::InvalidFormat));
        }
        let bytes = unsafe { std::slice::from_raw_parts(raw.cast::<u8>(), 18 + extra) };
        WireFormat::parse(bytes).map_err(QueryError::Format)
    }
    /// Enumerate IDs only. No session acquisition, endpoint volume or OS policy.
    pub fn active_render_endpoints() -> Result<Vec<String>, Fault> {
        let _com = Com::new()?;
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(native)?;
        let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
            .map_err(native)?;
        let count = unsafe { collection.GetCount() }.map_err(native)?;
        collect_endpoints(count, |i| {
            let device = unsafe { collection.Item(i) }.map_err(native)?;
            endpoint_id(&device)
        })
    }
}
impl FormatQuery for QueryEndpoint {
    fn endpoint(&self) -> &EndpointKey {
        &self.key
    }
    fn exclusive_support(&mut self, wire: &WireFormat) -> Result<Support, Fault> {
        // Both Windows types are packed(1). Copy into the full zeroed native
        // struct so the backing allocation is always sufficient for either form.
        let mut native = WAVEFORMATEXTENSIBLE::default();
        unsafe {
            std::ptr::copy_nonoverlapping(
                wire.as_bytes().as_ptr(),
                (&mut native as *mut WAVEFORMATEXTENSIBLE).cast::<u8>(),
                wire.as_bytes().len(),
            );
        }
        let result = unsafe {
            self.client
                .IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &native.Format, None)
        };
        interpret_exclusive_support(result.0)
    }
}

impl MixQuery for QueryEndpoint {
    fn shared_mix(&mut self) -> Result<WireFormat, Error> {
        self.mix_format().map_err(|e| match e {
            QueryError::Native(fault) => Error::Native(fault),
            QueryError::Format(error) => error,
        })
    }
}

#[cfg(test)]
#[path = "../../dev/tests/support/output_device_admission_20261109.rs"]
mod device_admission_tests;
