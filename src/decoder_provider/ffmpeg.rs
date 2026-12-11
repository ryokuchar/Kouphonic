//! Host-only bridge to the exact independently reviewed optional ABI-2 set.
use super::*;
use kouphonic_ffmpeg_abi as abi;
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
};
#[cfg(feature="native-owner-hooks")]
#[path="ffmpeg/native_final.rs"]
pub(crate) mod native_final;
#[path="ffmpeg/source_owner.rs"]
pub(super) mod source_owner;
#[path="ffmpeg/callback_owner.rs"]
mod callback_owner;
#[path="ffmpeg/pcm_storage.rs"]
mod pcm_storage;
#[cfg(all(test, windows))]
#[path = "../../dev/tests/decoder_source_retirement.rs"]
mod source_retirement_controls;
#[cfg(feature="native-owner-hooks")]
#[path="ffmpeg/startup_binding.rs"]
mod startup_binding;
#[cfg(feature="external-lifecycle-verification")]
#[path="ffmpeg/external_lifecycle.rs"]
pub(crate) mod external_lifecycle;
#[cfg(feature="external-startup-verification")]
#[path="ffmpeg/preparation.rs"]
pub mod preparation;
#[cfg(feature="external-lifecycle-verification")]
#[path="ffmpeg/qualification.rs"]
pub(crate) mod qualification;
#[cfg(feature="external-lifecycle-verification")]
#[path="ffmpeg/opus_qualification.rs"]
pub(crate) mod opus_qualification;
#[cfg(not(feature="native-owner-hooks"))]
#[path="ffmpeg/lifecycle.rs"]
pub(crate) mod lifecycle;
#[path="ffmpeg/opus_policy.rs"]
pub(crate) mod opus_policy;
#[path="ffmpeg/opus_seek_policy.rs"]
pub(crate) mod opus_seek_policy;
#[path="ffmpeg/opus_processing_policy.rs"]
pub(crate) mod opus_processing_policy;
#[path="ffmpeg/playback_profile_policy.rs"]
pub(crate) mod playback_profile_policy;
#[path="ffmpeg/playback_profile_successor.rs"]
pub(crate) mod playback_profile_successor;
#[path="ffmpeg/playback_profile_current.rs"]
pub(crate) mod playback_profile_current;
#[path="ffmpeg/playback_profile_1112.rs"]
pub(crate) mod playback_profile_1012;
#[path="ffmpeg/flac_import_policy.rs"]
pub(crate) mod flac_import_policy;
const ACCEPTED_MASK: u64 =
    abi::CAP_ALAC | abi::CAP_AAC | abi::CAP_OPUS | abi::CAP_WAVPACK | abi::CAP_FLAC;
// A FLAC-only source binding grants no Opus header/DSP policy or other codecs.
fn admitted_codecs(full: bool, flac: bool) -> u64 {
    if full { ACCEPTED_MASK } else { abi::CAP_AAC | if flac { abi::CAP_FLAC } else { 0 } }
}
#[cfg(feature="native-owner-hooks")]
pub(super) fn callback_payload_bytes()->usize{size_of::<Callback>()}

/// Immutable early admission result. No native module is ever unloaded here.
pub struct OptionalRuntime {
    api: Option<abi::Api>,
    capabilities: abi::Capabilities,
    set_id: String,
    unavailable: String,
    poisoned: AtomicBool,
    header_policy: Option<crate::eq_contract::RuntimePolicyIdentity>,
    #[cfg(not(feature="native-owner-hooks"))]
    admitted_codecs:u64,
}
impl OptionalRuntime {
    pub fn unavailable(reason: &str) -> Arc<Self> {
        Arc::new(Self {
            api: None,
            capabilities: Default::default(),
            set_id: String::new(),
            unavailable: reason.chars().take(512).collect(),
            poisoned: AtomicBool::new(false),
            header_policy: None,
            #[cfg(not(feature="native-owner-hooks"))]
            admitted_codecs:abi::CAP_AAC,
        })
    }
    /// # Safety
    /// Original serial startup owner only, before COM/UI/third-party loaders,
    /// with no eager FFmpeg imports or concurrent private loader. The legacy
    /// main does not meet this precondition until its native consumers are removed.
    #[cfg(all(windows,not(feature="native-owner-hooks")))]
    pub unsafe fn initialize_startup() -> Arc<Self> {
        let result = (|| {
            unsafe {kouphonic_ffmpeg_host::lifecycle::initialize(lifecycle::descriptor,lifecycle::released)}?;
            let api=kouphonic_ffmpeg_host::lifecycle::api();
            let mut c=abi::Capabilities{size:size_of::<abi::Capabilities>()as u32,..Default::default()};
            if unsafe{api.capabilities.unwrap()(&mut c)}!=abi::OK{return Err("Optional capability query failed".into());}
            let opus=playback_profile_1012::identity();
            let flac=flac_import_policy::identity();
            Ok(Self {
                api: Some(api),
                capabilities: c,
                set_id: kouphonic_ffmpeg_host::lifecycle::set_id().into(),
                unavailable: String::new(),
                poisoned: AtomicBool::new(false),
                header_policy: opus,
            #[cfg(not(feature="native-owner-hooks"))]
            admitted_codecs:admitted_codecs(opus.is_some(), flac.is_some()),
            })
        })();
        Arc::new(result.unwrap_or_else(|e: String| Self {
            api: None,
            capabilities: Default::default(),
            set_id: String::new(),
            unavailable: e.chars().take(512).collect(),
            poisoned: AtomicBool::new(false),
            header_policy: None,
            #[cfg(not(feature="native-owner-hooks"))]
            admitted_codecs:abi::CAP_AAC,
        }))
    }
    #[cfg(all(windows,feature="native-owner-hooks"))]
    pub unsafe fn initialize_startup()->Arc<Self>{Self::unavailable("Explicit diagnostic builds do not initialize ordinary playback")}
    /// Compatibility entry for structural qualification drivers. It uses the
    /// same narrowly bound policy/admission as ordinary startup, never an old
    /// policy identity or a broader codec/processing permission.
    /// # Safety
    /// Same original startup/loader preconditions as initialize_startup.
    #[cfg(all(windows,not(feature="native-owner-hooks")))]
    pub unsafe fn initialize_opus_qualification_startup()->Arc<Self>{
        let mut runtime=unsafe{Self::initialize_startup()};
        if let Some(r)=Arc::get_mut(&mut runtime){r.header_policy=playback_profile_1012::identity();r.admitted_codecs=admitted_codecs(r.header_policy.is_some(),flac_import_policy::identity().is_some());}
        runtime
    }
    pub fn available(&self) -> bool {
        self.api.is_some() && !self.poisoned.load(Ordering::Acquire)
    }
    #[cfg(not(feature="native-owner-hooks"))]
    fn uses_ordinary_lifecycle(&self) -> bool {
        #[cfg(all(test, windows))]
        if self.api.as_ref().is_some_and(native_owner_controls::is_fake_api) {
            return false;
        }
        true
    }
    pub fn production_mask(&self) -> u64 {
        #[cfg(not(feature="native-owner-hooks"))]
        {self.capabilities.production_codecs & self.admitted_codecs}
        #[cfg(feature="native-owner-hooks")]
        {self.capabilities.production_codecs}
    }
    /// Verifies the installed runtime has every native profile required for local evaluation.
    pub fn check_evaluation_profiles(&self) -> std::result::Result<(), String> {
        if !self.available() {
            return Err(format!("Optional decoder unavailable: {}", self.unavailable_reason()));
        }
        if self.header_gain_policy().is_none() || self.production_mask() != ACCEPTED_MASK {
            return Err(format!(
                "Native decoder profile binding is incomplete (mask {:#x}, expected {ACCEPTED_MASK:#x}); review the active source binding and runtime",
                self.production_mask()
            ));
        }
        Ok(())
    }
    pub fn set_id(&self) -> &str {
        &self.set_id
    }
    pub fn unavailable_reason(&self) -> &str {
        &self.unavailable
    }
    /// Exact numerically qualified header policy, never a version-only guess.
    pub fn header_gain_policy(&self) -> Option<crate::eq_contract::RuntimePolicyIdentity> {
        self.available().then_some(self.header_policy).flatten()
    }
    fn allocation_policy(&self) -> Option<crate::eq_contract::RuntimePolicyIdentity> {
        // The separate FLAC-only mask selects its bound allocation geometry;
        // header_policy retains its original Opus/DSP meaning and layout.
        #[cfg(not(feature="native-owner-hooks"))]
        if self.admitted_codecs == (abi::CAP_AAC | abi::CAP_FLAC) {
            return flac_import_policy::identity();
        }
        self.header_policy
    }
    pub(super) fn safe_admission(&self) -> Result<()> {
        if self.poisoned.load(Ordering::Acquire) {
            Err(failure(
                transport::SourceFault::Internal,
                Cause::Backend,
                "Previous optional decoder could not safely retire; restart required",
            ))
        } else {
            Ok(())
        }
    }
    pub(super) fn require(&self) -> Result<abi::Api> {
        self.safe_admission()?;
        self.api.ok_or_else(|| {
            failure(
                transport::SourceFault::RuntimeUnavailable,
                Cause::CapabilityPending,
                format_args!("Optional FFmpeg unavailable: {}", self.unavailable),
            )
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeDiagnostic {
    pub status: u32,
    pub native_code: i32,
    pub source_cause: u64,
    pub integrity: u32,
    pub text: String,
}
impl NativeDiagnostic {
    fn bridge(&self) -> Error {
        use transport::SourceFault as F;
        let (fault, cause) = match self.status {
            abi::UNSUPPORTED => (F::Unsupported, Cause::Unsupported),
            abi::INVALID => (F::Malformed, Cause::Malformed),
            abi::CANCELED => (F::Canceled, Cause::Canceled),
            abi::IO => (
                if self.source_cause == 0 {
                    F::Internal
                } else {
                    F::ReadIo(self.source_cause as u32 as i32)
                },
                Cause::Io,
            ),
            abi::CAPACITY | abi::LIMIT => (F::ResourceLimit, Cause::Limit),
            _ => (F::Internal, Cause::Backend),
        };
        let mut e = failure(
            fault,
            cause,
            format_args!(
                "FFmpeg status={} native={} source={} integrity={}: {}",
                self.status, self.native_code, self.source_cause, self.integrity, self.text
            ),
        );
        if self.status == abi::IO && self.source_cause != 0 {
            e.diagnostic.os_code = Some(self.source_cause as u32 as i32);
        }
        e
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptionalFacts {
    pub seek_supported:bool,
    pub container: u32,
    pub codec: u32,
    pub profile: u32,
    pub stream_index: u32,
    pub stream_count: u32,
    pub default_audio_count: u32,
    pub native: pcm::NativeSample,
    pub rate: u32,
    pub mask: u32,
    pub exact_total: Option<u64>,
    pub trim_known: bool,
    pub timebase: pcm::Rational,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptionalCompletion {
    pub observed_presentation_frames: u64,
    pub trim_known: bool,
    pub integrity_status: u32,
    pub native_segment_revision: u64,
}
impl OptionalFacts {
    fn from_abi(i: abi::StreamInfo, s: abi::Spec, r: &OptionalRuntime) -> Result<Self> {
        #[cfg(not(feature="native-owner-hooks"))]
        if r.admitted_codecs!=ACCEPTED_MASK
            && !(r.admitted_codecs & abi::CAP_FLAC != 0 && i.container==abi::FLAC && i.codec==abi::CODEC_FLAC)
            && !(i.container==abi::MP4&&i.codec==abi::CODEC_AAC_LC&&i.profile==1&&s.sample_rate==8000&&s.speaker_mask==4&&s.channels==1&&s.representation==abi::F32&&s.valid_bits==32&&i.stream_count==1&&i.stream_index==0&&i.default_audio_count<=1) {
            return Err(failure(transport::SourceFault::Unsupported,Cause::Unsupported,"Optional profile awaits application qualification"));
        }
        let bit = match (i.container, i.codec) {
            (abi::MP4, abi::CODEC_ALAC) => abi::CAP_ALAC,
            (abi::MP4 | abi::ADTS, abi::CODEC_AAC_LC) if i.profile == 1 => abi::CAP_AAC,
            (abi::OGG, abi::CODEC_OPUS) => abi::CAP_OPUS,
            (abi::WAVPACK, abi::CODEC_WAVPACK) => abi::CAP_WAVPACK,
            (abi::FLAC, abi::CODEC_FLAC) => abi::CAP_FLAC,
            _ => {
                return Err(failure(
                    transport::SourceFault::Unsupported,
                    Cause::Unsupported,
                    "Unreviewed optional container/codec/profile",
                ));
            }
        };
        if r.production_mask() & bit == 0
            || i.stream_count == 0
            || i.stream_count > 32
            || i.default_audio_count > 1
            || i.stream_index >= i.stream_count
            || !pcm::sample_rate_supported(s.sample_rate)
            || s.speaker_mask > u64::from(u32::MAX)
        {
            return Err(stale());
        }
        let native = match s.representation {
            abi::I32 => pcm::NativeSample::Integer(
                pcm::IntegerSpec::new(
                    32,
                    u8::try_from(s.valid_bits).map_err(|_| stale())?,
                    true,
                    pcm::Alignment::Left,
                )
                .map_err(|_| stale())?,
            ),
            abi::F32 if s.valid_bits == 32 => pcm::NativeSample::F32,
            abi::F64 if s.valid_bits == 64 => pcm::NativeSample::F64,
            _ => return Err(stale()),
        };
        let mask = s.speaker_mask as u32;
        if pcm::Layout::from_mask(mask)
            .map_err(|_| stale())?
            .channels()
            != s.channels as usize
        {
            return Err(stale());
        }
        Ok(Self {
            seek_supported:i.flags&(abi::SEEK_ORIGIN_PREROLL|abi::SEEK_INDEXED_PREROLL)!=0,
            container: i.container,
            codec: i.codec,
            profile: i.profile,
            stream_index: i.stream_index,
            stream_count: i.stream_count,
            default_audio_count: i.default_audio_count,
            native,
            rate: s.sample_rate,
            mask,
            exact_total: (i.flags & abi::TOTAL_KNOWN != 0).then_some(i.total_frames),
            trim_known: i.flags & abi::TRIM_KNOWN != 0,
            timebase: pcm::Rational::new(u64::from(i.timebase_num), u64::from(i.timebase_den))
                .map_err(|_| stale())?,
        })
    }
    pub fn spec(self) -> Result<pcm::StreamSpec> {
        Ok(pcm::StreamSpec {
            rate: self.rate,
            layout: pcm::Layout::from_mask(self.mask).map_err(|_| stale())?,
            native: self.native,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: self.exact_total,
            trim_owner: pcm::TrimOwner::Ffmpeg,
            // ABI 2 exposes knowledge, not original encoder delay/padding counts.
            // Keep those numeric facts unavailable rather than inventing zero.
            // The native decoder already owns all presentation trimming once;
            // OptionalFacts/OptionalCompletion retain its actual knowledge flags.
            trim: pcm::TrimStatus::Unavailable,
            timebase: self.timebase,
            revision: 1,
        })
    }
    pub fn lossless_integer(self) -> bool {
        matches!(
            self.codec,
            abi::CODEC_ALAC | abi::CODEC_WAVPACK | abi::CODEC_FLAC
        ) && matches!(self.native, pcm::NativeSample::Integer(_))
    }
}
struct Callback {
    source: io::FileSource,
    cancel: decode::Cancellation,
    origin: header_gain::Origin,
    adts_capture: Option<adts_envelope::Capture>,
    pce_capture: Option<adts_pce_capture::Capture>,
    fault: Option<Error>,
    // Last field: original source/capture/error values are destroyed before the
    // admission slot returns. None exists only in callback-only unit fixtures.
    resources: Option<native_reservation::Reservation<'static>>,
}
fn reservation_error(error: native_reservation::Error) -> Error {
    let (fault, cause) = match error {
        native_reservation::Error::Busy | native_reservation::Error::Overflow => {
            (transport::SourceFault::ResourceLimit, Cause::Limit)
        }
        _ => (transport::SourceFault::Internal, Cause::Backend),
    };
    failure(
        fault,
        cause,
        format_args!("Original native owner reservation: {error:?}"),
    )
}
impl Callback {
    fn resources(&mut self) -> Result<&mut native_reservation::Reservation<'static>> {
        self.resources.as_mut().ok_or_else(stale)
    }
}
/// Owns the original callback across lazy-open, initialization errors and panic.
/// It never frees Source.context until the exact native close has confirmed it.
struct Opening {
    runtime: Arc<OptionalRuntime>,
    api: abi::Api,
    id: u64,
    callback: Option<Box<Callback>>,
}
impl Opening {
    fn allocate(runtime:Arc<OptionalRuntime>,api:abi::Api,source:io::FileSource,cancel:decode::Cancellation,
        expected_adts:Option<adts_envelope::Observation>,expected_pce:Option<adts_pce_capture::Expected>,kind:native_reservation::Kind)->Result<Self>{
        let path_bytes = source
            .observation
            .path
            .capacity()
            .checked_add(source.observation.path_bytes.capacity())
            .and_then(|n| n.checked_add(source.observation.path_key.capacity()))
            .ok_or_else(|| reservation_error(native_reservation::Error::Overflow))?;
        let resources = native_reservation::Reservation::reserve(
            kind,
            native_reservation::HostLayout {
                callback_box_bytes: size_of::<Callback>(),
                source_owned_path_bytes: path_bytes,
            },
            header_gain::owner_geometry(runtime.allocation_policy()),
        )
        .map_err(reservation_error)?;
        // Original phase ownership precedes every callback/capture allocation.
        let callback_storage=callback_owner::CallbackStorage::reserve()?;
        let mut opening = Self {
            runtime: runtime.clone(),
            api,
            id: 0,
            callback: Some(callback_storage.initialize(Callback {
                source,
                cancel,
                origin: Default::default(),
                adts_capture: expected_adts.map(adts_envelope::Capture::new),
                pce_capture: expected_pce.map(adts_pce_capture::Capture::new),
                fault: None,
                resources: Some(resources),
            })),
        };
        opening
            .callback
            .as_mut()
            .unwrap()
            .resources()?
            .callback_allocated()
            .map_err(reservation_error)?;
        #[cfg(feature="native-owner-hooks")]
        native_final::continuation::callback_stage("initialized");
        Ok(opening)
    }
    fn original_source(&mut self)->abi::Source{
        let source=abi::Source {
            size: size_of::<abi::Source>() as u32,
            flags: 0,
            context: (&mut **self.callback.as_mut().unwrap() as *mut Callback).cast(),
            read_at: Some(read_at),
            length: self.callback.as_ref().unwrap().source.observation.size,
        };
        #[cfg(feature="external-lifecycle-verification")]external_lifecycle::bind_callback(source,self.callback.as_ref().unwrap());
        #[cfg(not(feature="native-owner-hooks"))]
        if self.runtime.uses_ordinary_lifecycle() {
            lifecycle::bind_callback(source, self.callback.as_ref().unwrap());
        }
        source
    }
    fn close(&mut self) -> Result<()> {
        if self.id == 0 {
            return Ok(());
        }
        let callback = self.callback.as_mut().ok_or_else(stale)?;
        callback
            .resources()?
            .begin_close()
            .map_err(reservation_error)?;
        let status = unsafe { self.api.close.unwrap()(self.id) };
        if status != abi::OK {
            callback.resources()?.pin_failed_close();
            self.runtime.poisoned.store(true, Ordering::Release);
            // The original pointer can still be used by native state. Pin the
            // whole source/capture/token, including on unwind, and never retry.
            std::mem::forget(self.callback.take());
            self.id = 0;
            return Err(failure(
                transport::SourceFault::Internal,
                Cause::Backend,
                format_args!("FFmpeg boundary close failed: {status}"),
            ));
        }
        let retired = self.id;
        self.id = 0; // Native destruction succeeded; never repeat it on host failure.
        if let Err(error) = callback.resources()?.native_closed(retired) {
            callback.resources()?.pin_failed_close();
            self.runtime.poisoned.store(true, Ordering::Release);
            std::mem::forget(self.callback.take());
            return Err(reservation_error(error));
        }
        #[cfg(feature="native-owner-hooks")]
        if native_final::publication::active(){return native_final::publication::closed(retired,self.callback.take(),self.runtime.clone());}
        #[cfg(feature="native-owner-hooks")]
        if native_final::continuation::active(){return native_final::continuation::closed(retired,self.callback.take(),self.runtime.clone());}
        #[cfg(not(feature="native-owner-hooks"))]
        if self.runtime.uses_ordinary_lifecycle() {
            return lifecycle::closed(retired, self.callback.take(), self.runtime.clone());
        }
        Ok(())
    }
}
impl Drop for Opening {
    fn drop(&mut self) {
        if self.close().is_err() && self.id != 0 {
            self.runtime.poisoned.store(true, Ordering::Release);
            if let Some(callback) = self.callback.as_mut() {
                if let Some(resources) = callback.resources.as_mut() {
                    resources.pin_failed_close();
                }
            }
            std::mem::forget(self.callback.take());
        }
    }
}
#[cfg(test)]
thread_local! { static D09_ORIGINAL_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
impl Callback {
    fn check(&self) -> Result<()> {
        if let Some(error) = &self.fault {
            return Err(error.clone());
        }
        self.origin.check()?;
        if let Some(capture) = &self.adts_capture {
            adts_envelope::check(capture)?;
        }
        if let Some(capture) = &self.pce_capture {
            capture.check().map_err(adts_envelope::pce_error)?;
        }
        Ok(())
    }
    fn reject(&mut self, error: Error) -> u32 {
        let status = match error.diagnostic.cause {
            Cause::Canceled => abi::CANCELED,
            Cause::Limit => abi::LIMIT,
            Cause::Unsupported => abi::UNSUPPORTED,
            Cause::Io => abi::IO,
            _ => abi::INVALID,
        };
        if self.fault.is_none() {
            self.fault = Some(error);
        }
        status
    }
}
unsafe extern "C" fn read_at(
    context: *mut c_void,
    offset: u64,
    dst: *mut u8,
    capacity: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        if context.is_null()
            || actual.is_null()
            || cause.is_null()
            || (capacity != 0 && dst.is_null())
        {
            return abi::INVALID;
        }
        unsafe {
            *actual = 0;
            *cause = 0;
        }
        let c = unsafe { &mut *context.cast::<Callback>() };
        #[cfg(feature="native-owner-hooks")]native_final::observed_read();
        #[cfg(feature="external-startup-verification")]preparation::diagnostic::before_read(&c.cancel);
        if let Err(e) = c.check() {
            return c.reject(e);
        }
        if capacity > decode::MAX_READ_BYTES as u32 || offset > c.source.observation.size {
            return abi::INVALID;
        }
        if c.cancel.is_requested() {
            return abi::CANCELED;
        }
        if offset == c.source.observation.size {
            #[cfg(test)]
            D09_ORIGINAL_READS.with(|n| n.set(n.get() + 1));
            #[cfg(windows)]
            match c.source.verify_physical_eof(&c.cancel) {
                Ok(()) => return abi::EOF,
                Err(e) => {
                    unsafe {
                        *cause = e.raw_os_error().unwrap_or(0) as u32 as u64;
                    }
                    let error = if e.raw_os_error().is_none()
                        && e.kind() == std::io::ErrorKind::Interrupted
                        && c.cancel.is_requested()
                    {
                        failure(
                            transport::SourceFault::Canceled,
                            Cause::Canceled,
                            "Canceled original EOF",
                        )
                    } else {
                        io_error(e)
                    };
                    return c.reject(error);
                }
            }
            #[cfg(not(windows))]
            return abi::IO;
        }
        let n = u64::from(capacity).min(c.source.observation.size - offset) as usize;
        if n == 0 {
            return abi::INVALID;
        }
        let bytes = unsafe { std::slice::from_raw_parts_mut(dst, n) };
        #[cfg(test)]
        D09_ORIGINAL_READS.with(|n| n.set(n.get() + 1));
        match c.source.read_exact_at(offset, bytes, &c.cancel) {
            Ok(()) => {
                if let Err(e) = c.origin.observe(offset, bytes) {
                    return c.reject(e);
                }
                if let Some(capture) = c.adts_capture.as_mut()
                    && let Err(error) = capture.observe(offset, bytes)
                {
                    return c.reject(adts_envelope::error(error));
                }
                if let Some(capture) = c.pce_capture.as_mut()
                    && let Err(error) = capture.observe(offset, bytes)
                {
                    return c.reject(adts_envelope::pce_error(error));
                }
                unsafe {
                    *actual = n as u32;
                }
                abi::OK
            }
            Err(e) => {
                // Completed original I/O wins over a subsequently observed cancel.
                let interrupted = e.raw_os_error().is_none()
                    && e.kind() == std::io::ErrorKind::Interrupted
                    && c.cancel.is_requested();
                unsafe {
                    *cause = e.raw_os_error().unwrap_or(0) as u32 as u64;
                }
                let error = if interrupted {
                    failure(
                        transport::SourceFault::Canceled,
                        Cause::Canceled,
                        "Canceled original read",
                    )
                } else {
                    io_error(e)
                };
                c.reject(error)
            }
        }
    }))
    .unwrap_or(abi::INTERNAL)
}
pub(super) struct Session {
    runtime: Arc<OptionalRuntime>,
    api: abi::Api,
    id: u64,
    callback: Option<Box<Callback>>,
    pub facts: OptionalFacts,
    pub revision: u64,
    pub integrity: u32,
    pub observed: Option<u64>,
    pub trim_known: bool,
    pub header_gain: Option<crate::eq_contract::HeaderGainFacts>,
    close_status: u32, // Fixed failure published before any diagnostic allocation.
    close_error: Option<Error>,
}
fn opening_cleanup_error(mut primary: Error, cleanup: Error) -> Error {
    // Cleanup still poisons/pins through the original Opening owner. Keep the
    // initiating fault/cause/OS code when adding its bounded cleanup context.
    let detail = diagnostic_text::bounded(format_args!(
        "{}; cleanup {:?} ({:?}): {}",
        primary.diagnostic.detail, cleanup.fault, cleanup.diagnostic.os_code, cleanup.diagnostic.detail,
    ));
    if !detail.is_empty() {
        primary.diagnostic.detail = detail;
    }
    primary
}
#[cfg(test)]
#[path="../../dev/tests/support/ffmpeg_opening_error_20261108.rs"]
mod opening_error_controls;
impl Session {
    /// Moves the actual original successful Opening; no new callback or native ID.
    fn adopt_opening(mut opening:Opening,facts:OptionalFacts,i:abi::StreamInfo,
        header_gain:Option<crate::eq_contract::HeaderGainFacts>)->Self {
        let id=opening.id;let callback=opening.callback.take();opening.id=0;
        Self{runtime:opening.runtime.clone(),api:opening.api,id,callback,facts,revision:i.segment_revision,
            integrity:i.integrity_status,observed:(i.flags&abi::TOTAL_OBSERVED!=0).then_some(i.total_frames),
            trim_known:facts.trim_known,header_gain,close_status:abi::OK,close_error:None}
    }
    #[cfg(any(test, feature="native-owner-hooks", feature="external-lifecycle-verification"))]
    pub fn open(
        runtime: Arc<OptionalRuntime>,
        source: io::FileSource,
        cancel: decode::Cancellation,
        format: OptionalFormat,
        expected_adts: Option<adts_envelope::Observation>,
    ) -> Result<Self> {
        Self::open_with_pce(runtime, source, cancel, format, expected_adts, None)
    }
    fn open_with_pce(
        runtime: Arc<OptionalRuntime>,
        source: io::FileSource,
        cancel: decode::Cancellation,
        format: OptionalFormat,
        expected_adts: Option<adts_envelope::Observation>,
        expected_pce: Option<adts_pce_capture::Expected>,
    ) -> Result<Self> {
        let api = runtime.require()?;
        // Container recognition is not constructor admission. Refuse entire
        // unqualified families before allocating Opening/native source state;
        // Mp4Audio still needs the original selected AAC profile validation.
        #[cfg(not(feature="native-owner-hooks"))]
        if !match format {
            OptionalFormat::Mp4Audio => runtime.production_mask() & (abi::CAP_AAC|abi::CAP_ALAC) != 0,
            OptionalFormat::OggOpus => runtime.production_mask() & abi::CAP_OPUS != 0,
            OptionalFormat::NativeFlac => runtime.production_mask() & abi::CAP_FLAC != 0,
            OptionalFormat::WavPack => runtime.production_mask() & abi::CAP_WAVPACK != 0,
            OptionalFormat::AdtsAac => runtime.admitted_codecs==ACCEPTED_MASK,
        } {
            return Err(failure(transport::SourceFault::RuntimeUnavailable,Cause::CapabilityPending,
                "Optional container awaits application constructor qualification"));
        }
        if (format == OptionalFormat::AdtsAac) != expected_adts.is_some() {
            return Err(failure(
                transport::SourceFault::SourceChanged,
                Cause::ConfigurationChanged,
                "Missing or mismatched original ADTS inspection",
            ));
        }
        if let Some(origin) = expected_adts {
            let header = adts_framing::header(origin.first_header())
                .map_err(|e| adts_envelope::pce_error(adts_pce_capture::Error::Parse(e)))?;
            if header.needs_pce() != expected_pce.is_some()
                || expected_pce.is_some_and(|expected| {
                    adts_pce_capture::Expected::new(origin, *expected.pce()) != Ok(expected)
                })
            {
                return Err(failure(
                    transport::SourceFault::SourceChanged,
                    Cause::ConfigurationChanged,
                    "Missing or mismatched original PCE descriptor",
                ));
            }
        } else if expected_pce.is_some() {
            return Err(stale());
        }
        let kind = match format {
            OptionalFormat::Mp4Audio => native_reservation::Kind::Mp4,
            OptionalFormat::AdtsAac => native_reservation::Kind::Adts,
            OptionalFormat::OggOpus => native_reservation::Kind::Ogg,
            OptionalFormat::WavPack => native_reservation::Kind::WavPack,
            OptionalFormat::NativeFlac => native_reservation::Kind::Flac,
        };
        let mut opening=Opening::allocate(runtime.clone(),api,source,cancel,expected_adts,expected_pce,kind)?;
        let src=opening.original_source();
        let status = unsafe { api.open.unwrap()(&src, abi::AUTO, &mut opening.id) };
        let id = opening.id;
        if id != 0 {
            opening
                .callback
                .as_mut()
                .unwrap()
                .resources()?
                .native_opened(id)
                .map_err(reservation_error)?;
        }
        #[cfg(feature="native-owner-hooks")]
        if native_final::publication::active()&&id!=0{native_final::publication::opened(id,src,&opening.callback.as_ref().unwrap().source.file)?;}
        #[cfg(feature="native-owner-hooks")]
        if native_final::continuation::active()&&id!=0{native_final::continuation::opened(id,src,&opening.callback.as_ref().unwrap().source.file)?;}
        #[cfg(not(feature="native-owner-hooks"))]
        if id != 0 && runtime.uses_ordinary_lifecycle() {
            lifecycle::opened(id, src, &opening.callback.as_ref().unwrap().source.file)?;
        }
        if status != abi::OK || id == 0 {
            let resource = matches!(status, abi::LIMIT | abi::CAPACITY);
            return Err(failure(
                if resource {
                    transport::SourceFault::ResourceLimit
                } else {
                    transport::SourceFault::Internal
                },
                if resource {
                    Cause::Limit
                } else {
                    Cause::Backend
                },
                format_args!("FFmpeg boundary open failed: {status}"),
            ));
        }
        let mut i = abi::StreamInfo {
            size: size_of::<abi::StreamInfo>() as u32,
            ..Default::default()
        };
        let mut s = abi::Spec {
            size: size_of::<abi::Spec>() as u32,
            ..Default::default()
        };
        // ABI open is lazy and owns no codec/read operation. Allocate capture only
        // after owner acquisition, before stream_info can issue original reads.
        let capture = if format == OptionalFormat::OggOpus {
            header_gain::Origin::enabled().and_then(|origin| {
                let callback = opening.callback.as_mut().unwrap();
                callback.origin = origin;
                callback
                    .resources()?
                    .capture_allocated()
                    .map_err(reservation_error)
            })
        } else {
            Ok(())
        };
        let status = if capture.is_ok() {
            opening
                .callback
                .as_mut()
                .unwrap()
                .resources()?
                .begin_initialization()
                .map_err(reservation_error)?;
            unsafe { api.stream_info.unwrap()(id, &mut i, &mut s) }
        } else {
            abi::LIMIT
        };
        #[cfg(feature="native-owner-hooks")]
        if native_final::publication::active()&&status==abi::OK{native_final::publication::metadata_observed(id,api,i,s);}
        #[cfg(feature="native-owner-hooks")]
        if native_final::continuation::active()&&status==abi::OK{native_final::continuation::metadata_observed(id,api,i,s);}
        let callback = opening.callback.as_mut().unwrap();
        let result = capture.and_then(|()| callback.check()).and_then(|()| {
            if status == abi::OK {
                if let Some(capture) = callback.adts_capture.as_mut() {
                    capture.finish().map_err(adts_envelope::error)?;
                }
                if let Some(capture) = callback.pce_capture.as_mut() {
                    capture.finish().map_err(adts_envelope::pce_error)?;
                }
                OptionalFacts::from_abi(i, s, &runtime).and_then(|facts| {
                    if let (Some(origin), Some(expected)) = (expected_adts, expected_pce) {
                        let mut framing = adts_framing::Framing::with_pce(
                            origin.view().logical_length(),
                            Some(expected.pce().facts()),
                        );
                        framing.update(0, &origin.first_header()).map_err(|e| {
                            adts_envelope::pce_error(adts_pce_capture::Error::Parse(e))
                        })?;
                        let configuration = framing.configuration().ok_or_else(stale)?;
                        if facts.codec != abi::CODEC_AAC_LC
                            || facts.container != abi::ADTS
                            || facts.rate != configuration.rate()
                            || u64::from(facts.mask) != configuration.speaker_mask()
                            || facts.native != pcm::NativeSample::F32
                        {
                            return Err(stale());
                        }
                    }
                    let header = header_gain::capture(
                        &callback.origin,
                        facts,
                        &callback.source.observation,
                        runtime.header_gain_policy(),
                    )?;
                    if format == OptionalFormat::OggOpus && callback.origin.summary()?.is_none() {
                        return Err(failure(
                            transport::SourceFault::Malformed,
                            Cause::Malformed,
                            "Incomplete original Opus header coverage",
                        ));
                    }
                    Ok((facts, header))
                })
            } else {
                Err(Self::native_error(api, id, status).bridge())
            }
        });
        match result {
            Ok((facts, header_gain)) => {
                callback
                    .resources()?
                    .selected(
                        facts.codec,
                        facts.mask.count_ones() as usize,
                        if facts.native == pcm::NativeSample::F64 {
                            8
                        } else {
                            4
                        },
                    )
                    .map_err(reservation_error)?;
                Ok(Self::adopt_opening(opening,facts,i,header_gain))
            }
            Err(e) => {
                if let Err(close) = opening.close() {
                    return Err(opening_cleanup_error(e, close));
                }
                Err(e)
            }
        }
    }
    fn native_error(api: abi::Api, id: u64, status: u32) -> NativeDiagnostic {
        let mut i = abi::ErrorInfo {
            size: size_of::<abi::ErrorInfo>() as u32,
            ..Default::default()
        };
        let mut text = [0; 2048];
        let _ =
            unsafe { api.last_error.unwrap()(id, &mut i, text.as_mut_ptr(), text.len() as u32) };
        NativeDiagnostic {
            status,
            native_code: i.native_code,
            source_cause: i.source_cause,
            integrity: i.integrity_status,
            text: crate::fallible_storage::lossy_utf8(
                &text[..(i.required_text_bytes as usize).min(text.len())],
            )
            .unwrap_or_default(),
        }
    }
    pub fn diagnostic(&self, status: u32) -> NativeDiagnostic {
        Self::native_error(self.api, self.id, status)
    }
    fn callback_check(&self) -> Result<()> {
        self.callback.as_ref().ok_or_else(stale)?.check()
    }
    fn origin(&self) -> Result<Option<header_gain::Observation>> {
        self.callback.as_ref().ok_or_else(stale)?.origin.summary()
    }
    fn adts_origin(&self) -> Result<Option<adts_envelope::Observation>> {
        self.callback
            .as_ref()
            .ok_or_else(stale)?
            .adts_capture
            .as_ref()
            .map(adts_envelope::observation)
            .transpose()
    }
    fn refresh(&mut self) -> Result<()> {
        self.callback_check()?;
        let mut i = abi::StreamInfo {
            size: size_of::<abi::StreamInfo>() as u32,
            ..Default::default()
        };
        let mut s = abi::Spec {
            size: size_of::<abi::Spec>() as u32,
            ..Default::default()
        };
        let status = unsafe { self.api.stream_info.unwrap()(self.id, &mut i, &mut s) };
        self.callback_check()?;
        if status != abi::OK {
            return Err(self.diagnostic(status).bridge());
        }
        let mut facts = OptionalFacts::from_abi(i, s, &self.runtime)?;
        // Opus presentation trim/total can be verified only at actual EOF.
        // Keep captured segment facts immutable and retain new terminal facts
        // separately. Known facts may not disappear or change.
        if self
            .facts
            .exact_total
            .is_some_and(|n| facts.exact_total != Some(n))
            || (self.trim_known && !facts.trim_known)
        {
            return Err(stale());
        }
        self.trim_known = facts.trim_known;
        facts.exact_total = self.facts.exact_total;
        facts.trim_known = self.facts.trim_known;
        if facts != self.facts {
            return Err(failure(
                transport::SourceFault::SourceChanged,
                Cause::ConfigurationChanged,
                format_args!(
                    "Optional facts changed at refresh: {:?} -> {:?}",
                    self.facts, facts
                ),
            ));
        }
        if self.header_gain.is_some()
            && header_gain::capture(
                &self.callback.as_ref().ok_or_else(stale)?.origin,
                self.facts,
                &self.callback.as_ref().ok_or_else(stale)?.source.observation,
                self.runtime.header_gain_policy(),
            )? != self.header_gain
        {
            return Err(stale());
        }
        self.revision = i.segment_revision;
        self.integrity = i.integrity_status;
        self.observed = (i.flags & abi::TOTAL_OBSERVED != 0).then_some(i.total_frames);
        Ok(())
    }
    pub fn seek(&mut self, target: u64) -> Result<()> {
        self.callback_check()?;
        if self.facts.exact_total.is_some_and(|total| target > total) {
            return Err(failure(
                transport::SourceFault::SeekLimit,
                Cause::Seek,
                "Seek exceeds exact presentation extent",
            ));
        }
        let old = self.revision;
        let resources = self.callback.as_mut().ok_or_else(stale)?.resources()?;
        // D32 ALAC end positioning reconstructs an unpublished native owner,
        // retaining old frame/packet/Io even without an earlier origin seek.
        let _phase =
            if self.facts.codec == abi::CODEC_ALAC && self.facts.exact_total == Some(target) {
                resources.end_seek_scope()
            } else {
                resources.seek_scope(
                    target == 0
                        || (self.facts.codec == abi::CODEC_WAVPACK
                            && header_gain::owner_geometry(self.runtime.allocation_policy())
                                .wv_all_seeks_reconstruct()),
                )
            }
            .map_err(reservation_error)?;
        // Ordinary initial anchoring prerolls the same pristine constructor:
        // retain its already authenticated PCE bytes, including AVIO prefetch.
        // Legacy diagnostic seeking actually reconstructs a native incarnation
        // and must observe complete replacement coverage independently.
        #[cfg(feature="native-owner-hooks")]
        if let Some(capture) = self
            .callback
            .as_mut()
            .ok_or_else(stale)?
            .pce_capture
            .as_mut()
        {
            capture
                .begin_reconstruction()
                .map_err(adts_envelope::pce_error)?;
        }
        let status = unsafe { self.api.seek.unwrap()(self.id, target) };
        self.callback_check()?;
        if status != abi::OK {
            let mut error = self.diagnostic(status).bridge();
            if status == abi::LIMIT {
                error.fault = transport::SourceFault::SeekLimit;
                error.diagnostic.cause = Cause::Seek;
            }
            return Err(error);
        }
        if let Some(capture) = self
            .callback
            .as_mut()
            .ok_or_else(stale)?
            .pce_capture
            .as_mut()
        {
            capture.finish().map_err(adts_envelope::pce_error)?;
        }
        self.refresh()?;
        if self.revision <= old {
            return Err(stale());
        }
        Ok(())
    }
    // Caller owns initialized aligned storage for the complete declared extent.
    pub unsafe fn read(&mut self, data: *mut u8, bytes: usize, requested: u32) -> Result<abi::Pcm> {
        self.callback_check()?;
        let _phase = self
            .callback
            .as_mut()
            .ok_or_else(stale)?
            .resources()?
            .read_scope()
            .map_err(reservation_error)?;
        let mut p = abi::Pcm {
            size: size_of::<abi::Pcm>() as u32,
            reserved: requested,
            data,
            capacity_bytes: bytes as u64,
            frames: 0,
            representation: 0,
            start_frame: 0,
        };
        let mut s = abi::Spec {
            size: size_of::<abi::Spec>() as u32,
            ..Default::default()
        };
        let status = unsafe { self.api.read.unwrap()(self.id, &mut p, &mut s) };
        self.callback_check()?;
        if status != abi::OK && status != abi::EOF {
            return Err(self.diagnostic(status).bridge());
        }
        if (status == abi::EOF) != (p.frames == 0)
            || s.sample_rate != self.facts.rate
            || s.channels != self.facts.mask.count_ones()
            || s.speaker_mask != u64::from(self.facts.mask)
            || match self.facts.native {
                pcm::NativeSample::Integer(i) => {
                    s.representation != abi::I32 || s.valid_bits != u32::from(i.valid_bits())
                }
                pcm::NativeSample::F32 => s.representation != abi::F32 || s.valid_bits != 32,
                pcm::NativeSample::F64 => s.representation != abi::F64 || s.valid_bits != 64,
            }
        {
            return Err(failure(
                transport::SourceFault::SourceChanged,
                Cause::ConfigurationChanged,
                format_args!(
                    "Optional read inconsistent: status={status} frames={} rate={} channels={} mask={} repr={} bits={}, expected={:?}",
                    p.frames,
                    s.sample_rate,
                    s.channels,
                    s.speaker_mask,
                    s.representation,
                    s.valid_bits,
                    self.facts
                ),
            ));
        }
        if status == abi::EOF {
            self.refresh()?;
        }
        Ok(p)
    }
    pub fn close(&mut self) -> Result<()> {
        let original=self.id;
        self.close_native()?;
        #[cfg(feature="native-owner-hooks")]
        if native_final::publication::active()&&original!=0{return native_final::publication::closed(original,self.callback.take(),self.runtime.clone());}
        #[cfg(feature="native-owner-hooks")]
        if native_final::continuation::active()&&original!=0{return native_final::continuation::closed(original,self.callback.take(),self.runtime.clone());}
        #[cfg(not(feature="native-owner-hooks"))]
        if original != 0 && self.runtime.uses_ordinary_lifecycle() {
            return lifecycle::closed(original, self.callback.take(), self.runtime.clone());
        }
        self.callback.take();
        Ok(())
    }
    fn close_native(&mut self) -> Result<()> {
        if let Some(error) = &self.close_error {
            return Err(error.clone());
        }
        if self.close_status != abi::OK {
            return Err(failure(
                transport::SourceFault::Internal,
                Cause::Backend,
                "Original native close failed; owner pinned",
            ));
        }
        if self.id == 0 {
            return Ok(());
        }
        if let Some(resources) = self.callback.as_mut().and_then(|c| c.resources.as_mut()) {
            resources.begin_close().map_err(reservation_error)?;
        }
        let status = unsafe { self.api.close.unwrap()(self.id) };
        if status != abi::OK {
            self.pin_close(status);
            #[cfg(test)]
            s1a_close_tests::before_diagnostic();
            let error = self.diagnostic(status).bridge();
            self.close_error = Some(error.clone());
            return Err(error);
        }
        let retired = self.id;
        self.id = 0;
        if let Some(resources) = self.callback.as_mut().and_then(|c| c.resources.as_mut()) {
            if let Err(error) = resources.native_closed(retired) {
                self.pin_close(abi::POISONED);
                let error = reservation_error(error);
                self.close_error = Some(error.clone());
                return Err(error);
            }
        }
        Ok(())
    }
    fn pin_close(&mut self, status: u32) {
        self.close_status = status;
        self.runtime.poisoned.store(true, Ordering::Release);
        if let Some(resources) = self.callback.as_mut().and_then(|c| c.resources.as_mut()) {
            resources.pin_failed_close();
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if (self.close_status != abi::OK || self.close().is_err())
            && let Some(callback) = self.callback.take()
        {
            self.runtime.poisoned.store(true, Ordering::Release);
            let mut callback = callback;
            if let Some(resources) = callback.resources.as_mut() {
                resources.pin_failed_close();
            }
            std::mem::forget(callback);
        }
    }
}

pub(super) fn matches_format(f: OptionalFacts, format: OptionalFormat) -> bool {
    f.container
        == match format {
            OptionalFormat::NativeFlac => abi::FLAC,
            OptionalFormat::Mp4Audio => abi::MP4,
            OptionalFormat::AdtsAac => abi::ADTS,
            OptionalFormat::OggOpus => abi::OGG,
            OptionalFormat::WavPack => abi::WAVPACK,
        }
}

pub(super) fn resource_accounting() -> serde_json::Value {
    let active = native_reservation::snapshot();
    let quote = active.map(|s| {
        let q = s.quote;
        serde_json::json!({
            "serial":s.serial,"native_id":s.native_id,
            "kind":format!("{:?}",s.kind),"phase":format!("{:?}",s.phase),
            "host_callback_and_original_path_bytes":q.host_callback_and_path_bytes,
            "host_capture_reserved_bytes":q.host_capture_reserved_bytes,
            "host_diagnostic_reserved_bytes":q.host_diagnostic_reservation_bytes,
            "host_hash_string_reserved_bytes":q.host_hash_string_reserved_bytes,
            "adapter_process_static_bytes":q.adapter_process_static_bytes,
            "adapter_mov_stream_private_physical_root_grant_bytes":q.adapter_mov_stream_private_grant_bytes_v1,
            "adapter_mov_stream_private_physical_root_scope":"32 original physical MOV contexts; one pending inside the same bound. 1656+48 per request; old52992 transfers once to54528. Aliases and contents retirement grant no physical credit. Unbound source candidate; metadata/aggregate/total/global remain open.",
            "adapter_format_url_child_grant_bytes":q.adapter_format_url_grant_bytes_v1,
            "adapter_format_url_scope":"One original fixed empty input URL request1. Unbound source; general metadata quotas remain unadopted.",
            "adapter_format_default_child_grant_bytes":q.adapter_format_default_grant_bytes_v1,
            "adapter_format_default_child_scope":"One original three-byte constructor dump_separator request, separate constructor/work authority and physical free-before-credit. Unbound source; general metadata limits remain unadopted.",
            "adapter_format_private_containing_root_grant_bytes":q.adapter_format_private_grant_bytes_v1,
            "adapter_format_private_containing_root_scope":"One original MOV568, FLAC80 or WavPack160 request including immutable48-byte ticket suffix; prior520/32/112 transferred once. Ogg owner and all variable children remain separate. Unbound source geometry; aggregate/native total remains incomplete.",
            "adapter_format_Packet_object_grant_bytes":q.adapter_format_packet_grant_bytes_v1,
            "adapter_format_Packet_object_scope":"Two original constructor-owned Packet104 objects. Existing208 transferred once from fixed controls; Family264 and native registry152 added once to process static. Payload/property/codec Packet roots stay separate; total native admission remains open.",
            "adapter_WavPack_extended_array_grant_bytes":q.adapter_wavpack_arrays_grant_bytes_v1,
            "adapter_WavPack_extended_array_scope":"Original selected arrays, clone/move and realloc successors. Three per kind, one pending, grant672; native lookup registry496 included once in process static. Prior two-frame224 terms transferred once. Generic COW successors remain separate; total native admission open.",
            "adapter_FLAC_PCM_data_and_metadata_grant_bytes":q.adapter_flac_pcm_grant_bytes_v1,
            "adapter_FLAC_PCM_controls_grant_bytes":q.adapter_flac_controls_grant_bytes_v1,
            "adapter_FLAC_FramePool_grant_bytes":q.adapter_flac_framepool_grant_bytes_v1,
            "adapter_WavPack_PCM_data_and_metadata_grant_bytes":q.adapter_wavpack_pcm_grant_bytes_v1,
            "adapter_WavPack_PCM_scope":"Two frame payloads transferred once;36 data requests include immutable56-byte footers,3 pool metadata owners56 each. Constant overlap grant reserved before callbacks; generic pool/Buffer/Ref/COW controls remain separate. Not total native admission.",
            "adapter_WavPack_original_table_grant_bytes":q.adapter_wavpack_table_grant_bytes_v1,
            "adapter_WavPack_original_table_scope":"Original selected pointer-table serials, old136 plus new144 inside280; transferred once from frame envelope. Failed realloc successors preserve children until original close. Not full native admission.",
            "adapter_WavPack_original_block_grant_bytes":q.adapter_wavpack_block_grant_bytes_v1,
            "adapter_WavPack_original_block_scope":"Original selected block contexts68464 count18; one pending is inside18. Transferred once from fdec envelope; pointer growth280 has its disjoint table grant; PCM data has its separate grant; generic controls/references remain unadmitted. No total native admission.",
            "typed_source_grant_bytes_includes_Io_and_scratch":q.typed_source_grant_bytes,
            "adapter_FLAC_MD5_source_grant_bytes":q.adapter_md5_source_grant_bytes,
            "adapter_frame_root_reservation":q.adapter_frame_roots.map(|r|serde_json::json!({
                "root_requested":r.root_requested(),"capacity":r.capacity(),"grant_requested":r.grant_requested(),
                "phase_count":r.phase_count(),"phase_requested":r.phase_requested(),
                "meaning":"One original grant with alternative phase projection. Frame416 transferred from legacy wrappers/each WV unit, never added twice. Codec-internal buffer_frame controls remain separate. Not all native Frame children or native total admission."
            })),
            "native_preflight_payload_bytes":q.native_preflight_payload_bytes,
            "native_avio_payload_bytes":q.native_avio_payload_bytes,
            "native_ogg_buffer_envelope":q.native_ogg_buffers.map(|b| serde_json::json!({
                "assembly_retained_requested":b.maximum_assembly_requested,
                "assembly_moving_reallocation_peak_requested":b.assembly_move_peak_requested,
                "single_saved_scan_assembly_moving_peak_requested":b.saved_assembly_move_peak_requested,
                "avio_retained_requested":b.avio_retained_requested,
                "avio_moving_peak_requested":b.avio_move_peak_requested,
                "meaning":"Ogg-only disjoint assembly/save and AVIO envelopes under existing8MiB per allocation. AVIO moving peak is already native_avio_payload_bytes, do not add it twice. Saved depth1/current geometry never shrinks inside a saved scan. Packet copies, metadata, format/stream controls, frames and allocator/OS costs remain separate. Not a full native total."
            })),
            "native_selected_packet_payload_limit":q.native_selected_packet_payload_limit,
            "native_selected_frame_payload_limit":q.frames.legacy_parts().map(|p|p.selected_payload),
            "native_origin_seek_residual_reserved_bytes":q.frames.legacy_parts().map(|p|p.residual_payload),
            "native_probe_codec_slots_reserved":q.native_probe_codec_slots_reserved,
            "native_selected_constructor_component_phase_upper":q.native_selected_component_phase_upper,
            "native_selected_constructor_component_meaning":"Exact selected-only MOV model reserves one alternative LC/ALAC constructor component phase before callbacks. Retained transforms are already inside the LC constructor peak. Unopened32stream roots, variable demux/properties/frames/source/caller and allocator costs remain separate; this is not a full native total.",
            "opus_state_witness_upper_bytes":q.opus_state_witness_upper_bytes,
            "opus_decode_stack_payload_bytes":q.opus_decode_stack_payload_bytes,
            "alac_probe_scratch_component_upper_bytes":q.alac_probe_scratch_component_upper_bytes,
            "guarded_wavpack_full_frame_envelope":match q.frames {
                native_reservation::FrameReservation::GuardedWv(parts)=>Some(serde_json::json!({
                    "native_channels_bound":parts.native_channels_bound,"native_samples_bound":parts.native_samples_bound,
                    "one_full_frame_pool_unit_requested":parts.unit_requested,
                    "fdec_and_pointer_growth_requested":parts.fdec_and_pointer_growth_requested,
                    "origin_reserved":parts.origin_reserved,"old_encoded_packet_payload_reserved":parts.old_packet_payload,
                    "frame_context_packet_controls_phase_upper":parts.frame_context_packet_controls_peak(),
                    "meaning":"WV frame/pointer envelope replaces legacy frame payload/AVFrame terms; separately admitted block/table owners use adapter_WavPack_original_block_grant_bytes and adapter_WavPack_original_table_grant_bytes; selected PCM data uses adapter_WavPack_PCM_data_and_metadata_grant_bytes. Encoded packet payload, staging, demux/properties and app PCM remain separate. One/two frame units are phase alternatives; one heavy codec tree across destructive origin reconstruction. Not full native/process memory."
                })),
                native_reservation::FrameReservation::LegacyPartial(_) | native_reservation::FrameReservation::OwnedFlac(_) | native_reservation::FrameReservation::OwnedMovAudio(_)=>None,
            },
            "native_rust_original_session_backing_bytes":q.native_rust_session_backing_reserved_bytes,
            "native_rust_current_and_origin_residual_io_peak_bytes":q.native_io_peak_reserved_bytes,
            "native_fixed_containing_control_requested_upper":q.native_fixed_control_requested_upper,
            "native_origin_seek_residual_wrapper_bytes":q.frames.legacy_parts().map(|p|p.residual_wrappers),
            "native_rust_layout_basis":format!("Source-bound original Session/cancellation backing request{} and old/new Io peak{}. Session contains State/Option<Decoder>/Fault once; exact model/layout provenance is in the compiled runtime credential basis. Arc clones add no new payload allocation. Candidate Decoder/frame/packet residual owners and constructor stacks remain separate; this is not a complete native total.",q.native_rust_session_backing_reserved_bytes,q.native_io_peak_reserved_bytes),
            "matched_dynamic_codec_components":{
                "scope":"One available codec's joined components; alternatives are maxima. Not a full native codec total.",
                "aac_extended_elements_once":q.joined_codec_components.aac_extended_elements,
                "aac_containing_context_once":q.joined_codec_components.aac_context,
                "aac_lc_qualified_retained_tx_capacity_upper":q.joined_codec_components.aac_lc_retained_tx_capacity_upper,
                "aac_lc_source_constructor_requested_peak_upper":q.joined_codec_components.aac_lc_transform_constructor_peak_upper,
                "aac_lc_selected_requested_component_phase_upper":q.joined_codec_components.selected_lc_requested_component_peak_upper(),
                "aac_lc_constructor_scope":"Conservative source-only67749110 includes completed transforms plus current partial tree/matcher/moving-realloc/map phases at256 element slots. It replaces, rather than adds, the retained TX row in the selected-LC phase sum. No smaller conditional4911910 or arbitrary-probe/whole-native total claim.",
                "aac_lc_tx_scope":"Retained children only:90736+4352*256; matched source/config/current x64 codelet observations. Excludes containing context/element containers/floatDSP and constructor transients. Not added to arbitrary generic-probe component maxima or asserted as a complete initialization bound.",
                "aac_float_dsp":q.joined_codec_components.aac_float_dsp,
                "flac_fast_scratch_alternative_maximum":q.joined_codec_components.flac_fast_scratch,
                "alac_scratch_alternative_maximum":q.joined_codec_components.alac_scratch,
                "one_codec_joined_component_maximum":q.joined_codec_components.maximum_joined_codec_components,
                "probe_joined_components_upper":q.joined_probe_components_upper_bytes,
                "wavpack_block_control_each_unjoined_count":q.joined_codec_components.wavpack_block_control,
                "tx_context_each_unjoined_plans":q.joined_codec_components.tx_context_control,
                "selected_and_probe_heavy_lifetime":"Probe heavy states retire before selected heavy opens; unopened descriptor controls persist. Origin old frame/packet/Io residual is separate.",
                "unjoined":"Generic-probe codec/profile children; non-WV frame/pool generations; variable MOV/demux tables/properties/dictionaries and packet queues; source/caller overlap and native/OS allocator controls. Guarded WV and Ogg byte-buffer rows are reported separately. Selected-LC constructor phase is distinct; no missing row is zero or a complete admission."
            },
            "callback_allocated":q.callback_allocated,"capture_allocated":q.capture_allocated,
            "native_owner_acquired":q.native_owner_acquired,"actual_codec":q.actual_codec,
            "native_allocation_total_complete":q.native_allocation_total_complete
        })
    });
    serde_json::json!({
        "shared_native_storage_policy":kouphonic_ffmpeg_host::storage_policy::accounting(),
        "original_owner_capacity":1,"reserved_before_callback_allocation":true,
        "static_ledger_bytes":native_reservation::STATIC_LEDGER_BYTES,
        "compiled_adapter_geometry":header_gain::compiled_adapter_layout(),
        "callback_box_inline_bytes":size_of::<Callback>(),
        "adts_control_layouts":{
            "observation_inline_bytes":size_of::<adts_envelope::Observation>(),
            "optional_observation_inline_bytes":size_of::<Option<adts_envelope::Observation>>(),
            "capture_inline_bytes":size_of::<adts_envelope::Capture>(),
            "optional_capture_inside_callback_bytes":size_of::<Option<adts_envelope::Capture>>(),
            "capture_state_value_bytes":size_of::<decode::source_envelope::State>(),
            "parsed_pce_inline_bytes":size_of::<adts_framing::Pce>(),
            "expected_original_pce_inline_bytes":size_of::<adts_pce_capture::Expected>(),
            "optional_expected_pce_in_inspection_and_source_each_bytes":size_of::<Option<adts_pce_capture::Expected>>(),
            "pce_capture_inline_bytes":size_of::<adts_pce_capture::Capture>(),
            "optional_pce_capture_inside_callback_bytes":size_of::<Option<adts_pce_capture::Capture>>(),
            "pce_recognition_prefix_stack_bytes":adts_framing::MAX_PCE_BYTES,
            "inspection_inline_bytes":size_of::<super::Inspection>(),
            "provider_entry_inline_bytes":size_of::<super::Entry>(),
            "bounded_provider_entry_array_inline_bytes":size_of::<[Option<super::Entry>;super::MAX_REGISTERED]>(),
            "meaning":"Actual compiled containing layouts, not separate allocations. Both callback capture Options are inside callback_box_inline_bytes and precharged before Box construction. Every Inspection/entry/source contains its distinct original descriptor once; the entry array is inside the provider. The bitmap has zero coverage at construction and resets only for a fresh actual reconstruction. Descriptor returns/copies and the263-byte parser prefix have separate bounded stack/owner scopes; they are not independent heap allocations. No tag/comment body copy or invented heap charge."
        },
        "token_inline_bytes_already_inside_callback":size_of::<native_reservation::Reservation<'static>>(),
        "active":quote,
        "meaning":"Original optional native slot includes provisional unattached opens; native close plus original callback destruction returns capacity. Poison retains same owner. Component rows exclude unjoined private codec/demux and OS allocator costs; not complete native memory admission."
    })
}

#[cfg(all(test, windows))]
#[path = "../../dev/tests/support/native_owner_host_20261102.rs"]
mod native_owner_controls;
pub(super) fn probe_with_pce(
    runtime: Arc<OptionalRuntime>,
    source: io::FileSource,
    cancel: decode::Cancellation,
    format: OptionalFormat,
    expected_adts: Option<adts_envelope::Observation>,
    expected_pce: Option<adts_pce_capture::Expected>,
) -> Result<(
    OptionalFacts,
    Option<crate::eq_contract::HeaderGainFacts>,
    Option<header_gain::Observation>,
    Option<adts_envelope::Observation>,
)> {
    #[cfg(feature="native-owner-hooks")]
    let _inspection=native_final::publication::inspection_scope();
    #[cfg(feature="native-owner-hooks")]
    let _native_inspection=native_final::continuation::inspection_scope();
    let mut s = Session::open_with_pce(
        runtime,
        source,
        cancel.clone(),
        format,
        expected_adts,
        expected_pce,
    )?;
    let facts = s.facts;
    let header_gain = s.header_gain.clone();
    let origin = s.origin()?;
    let adts_origin = s.adts_origin()?;
    let result = s.close();
    result?;
    if cancel.is_requested() {
        return Err(failure(
            transport::SourceFault::Canceled,
            Cause::Canceled,
            "Canceled optional probe",
        ));
    }
    Ok((facts, header_gain, origin, adts_origin))
}

enum Storage {
    I32(Box<[i32]>),
    F32(Box<[f32]>),
    F64(Box<[f64]>),
}
impl Storage {
    #[cfg(feature="native-owner-hooks")]
    fn new(s:&worker::Segment)->Result<Self>{StoragePlan::new(s)?.allocate(s)}
    fn release(&mut self) {
        match self {
            Self::I32(v) => *v = Box::default(),
            Self::F32(v) => *v = Box::default(),
            Self::F64(v) => *v = Box::default(),
        }
    }
    fn representation(s: &worker::Segment) -> Result<u32> {
        let t = s.decision.wire.tuple();
        let p = s.decision.requested;
        let matrix = s.decision.matrix::<f64>().map_err(|_| stale())?;
        let bypass = !p.explicit_f64_stage
            && pcm::integer_bypass(
                s.spec.native,
                &matrix,
                t.encoding(),
                pcm::Gain::new(1.0, false).map_err(|_| stale())?,
                pcm::BypassConditions {
                    lossless_integer_decoder: s.lossless_integer,
                    policy: p.precision,
                    source_rate: s.spec.rate,
                    output_rate: t.rate(),
                    mutating_dsp: false,
                    ramp_active: false,
                },
            );
        if !bypass && p.precision.select(s.spec.native, p.explicit_f64_stage) == pcm::Precision::F64
        {
            return Ok(abi::F64);
        }
        Ok(match s.spec.native {
            pcm::NativeSample::Integer(_) => abi::I32,
            pcm::NativeSample::F32 => abi::F32,
            pcm::NativeSample::F64 => abi::F64,
        })
    }
    fn descriptor(&mut self) -> (*mut u8, usize, u32, u32) {
        match self {
            Self::I32(v) => (v.as_mut_ptr().cast(), v.len() * 4, 0, abi::I32),
            Self::F32(v) => (v.as_mut_ptr().cast(), v.len() * 4, 0, abi::F32),
            Self::F64(v) => (v.as_mut_ptr().cast(), v.len() * 8, abi::F64, abi::F64),
        }
    }
    fn samples(&self, n: usize) -> processing::SuppliedSamples<'_> {
        match self {
            Self::I32(v) => processing::SuppliedSamples::I32(pcm::Samples::Interleaved(&v[..n])),
            Self::F32(v) => processing::SuppliedSamples::F32(pcm::Samples::Interleaved(&v[..n])),
            Self::F64(v) => processing::SuppliedSamples::F64(pcm::Samples::Interleaved(&v[..n])),
        }
    }
}
#[derive(Clone,Copy,Debug)]
struct StoragePlan {
 identity:pcm::Identity,spec:pcm::StreamSpec,decode_generation:u64,membership_revision:u64,query_revision:u64,lossless_integer:bool,
 source:crate::playback::output_policy::Source,wire:crate::playback::output_policy::WireFormat,preferences:crate::playback::output_policy::Preferences,
 representation:u32,elements:usize,
 #[cfg(feature="native-owner-hooks")]
 bytes:usize,
}
impl StoragePlan {
 fn new(s:&worker::Segment)->Result<Self> {
  let representation=Storage::representation(s)?;
  let elements=MAX_CHUNK_FRAMES.checked_mul(s.spec.layout.channels()).ok_or_else(||failure(transport::SourceFault::ResourceLimit,Cause::Limit,"PCM frame/channel extent overflow"))?;
  let width=if representation==abi::F64{8}else{4};
  let _bytes=elements.checked_mul(width).filter(|b|*b<=isize::MAX as usize).ok_or_else(||failure(transport::SourceFault::ResourceLimit,Cause::Limit,"PCM storage extent overflow"))?;
  Ok(Self{identity:s.identity,spec:s.spec,decode_generation:s.decode_generation,membership_revision:s.membership_revision,query_revision:s.query_revision,lossless_integer:s.lossless_integer,
   source:s.decision.source,wire:s.decision.wire,preferences:s.decision.requested,representation,elements,
   #[cfg(feature="native-owner-hooks")]
   bytes:_bytes})
 }
 fn matches(&self,s:&worker::Segment)->bool {self.identity==s.identity&&self.spec==s.spec&&self.decode_generation==s.decode_generation&&self.membership_revision==s.membership_revision&&self.query_revision==s.query_revision&&self.lossless_integer==s.lossless_integer&&self.source==s.decision.source&&self.wire==s.decision.wire&&self.preferences==s.decision.requested}
 fn allocate(&self,s:&worker::Segment)->Result<Storage> {
  if !self.matches(s){return Err(stale());}
  match self.representation {
   abi::I32=>Ok(Storage::I32(pcm_storage::selected(s,self.elements,0_i32,abi::I32)?)),
   abi::F32=>Ok(Storage::F32(pcm_storage::selected(s,self.elements,0.0_f32,abi::F32)?)),
   abi::F64=>Ok(Storage::F64(pcm_storage::selected(s,self.elements,0.0_f64,abi::F64)?)),_=>Err(stale())
  }
 }
}
struct FfmpegSource<A: Authority> {
    runtime: Arc<OptionalRuntime>,
    session: Option<Session>,
    pending: Option<io::FileSource>,
    guard: SourceGuard<A>,
    facts: OptionalFacts,
    storage: Storage,
    completion: Arc<Mutex<Option<decode::End>>>,
    optional_completion: Arc<Mutex<Option<OptionalCompletion>>>,
    header_gain: Arc<Mutex<Option<crate::eq_contract::HeaderGainFacts>>>,
    expected_header_gain: Option<crate::eq_contract::HeaderGainFacts>,
    expected_origin: Option<header_gain::Observation>,
    expected_adts: Option<adts_envelope::Observation>,
    expected_pce: Option<adts_pce_capture::Expected>,
    format: OptionalFormat,
    cursor: u64,
    sought: bool,
    _permit: Permit,
}
pub(super) const SOURCE_BOX_BYTES: usize =
    std::mem::size_of::<FfmpegSource<super::symphonia::LayoutAuthority>>();
impl<A: Authority> FfmpegSource<A> {
    /// Same native/terminal retirement, optionally carrying the actual closed
    /// callback to the original Entry protocol. No membership is reacquired.
    fn retire_closed_callback(&mut self)->std::result::Result<Option<Box<Callback>>,transport::SourceFault>{
        self.guard.local_cancel().request();
        if let Some(session)=self.session.as_mut(){
            if let Err(error)=session.close_native(){return Err(self.fail(error));}
        }
        let callback=self.session.as_mut().and_then(|session|session.callback.take());
        self.session.take();self.pending.take();
        // Serial reads and successful native close have returned. This caller-
        // owned PCM scratch cannot serve another span after terminal retirement.
        // Release it even if output teardown must still retain the source Box;
        // callback/File/permit ownership and their later receipts stay separate.
        self.storage.release();
        *self.header_gain.lock().unwrap_or_else(|e|e.into_inner())=None;
        self.guard.mark_terminal();Ok(callback)
    }
    fn fail(&mut self, e: Error) -> transport::SourceFault {
        self.guard.mark_terminal();
        *self.header_gain.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.guard.fail(e)
    }
    fn guard(&self) -> Result<()> {
        self.guard.publication_check(
            "Optional source canceled",
            "Optional source canceled at publication",
        )
    }
    fn check(&mut self, f: SourceFence) -> std::result::Result<(), transport::SourceFault> {
        self.guard.check_fence(f)?;
        self.guard().map_err(|e| self.fail(e))
    }
    fn initialize(&mut self, anchor: Option<u64>) -> Result<()> {
        let source = self.pending.take().ok_or_else(stale)?;
        #[cfg(feature="native-owner-hooks")]
        let _registered=native_final::publication::registered_scope(self.guard.segment());
        #[cfg(feature="native-owner-hooks")]
        let _native_registered=native_final::continuation::registered_scope(self.guard.segment());
        #[cfg(not(feature="native-owner-hooks"))]
        let _registered=lifecycle::registered_scope(self.guard.segment());
        let mut session = Session::open_with_pce(
            self.runtime.clone(),
            source,
            self.guard.local_cancel().clone(),
            self.format,
            self.expected_adts,
            self.expected_pce,
        )?;
        if session.adts_origin()? != self.expected_adts {
            return Err(failure(
                transport::SourceFault::SourceChanged,
                Cause::ConfigurationChanged,
                "Original ADTS envelope changed on reopen",
            ));
        }
        if session.facts != self.facts
            || session.header_gain != self.expected_header_gain
            || session.origin()? != self.expected_origin
        {
            return Err(failure(
                transport::SourceFault::SourceChanged,
                Cause::ConfigurationChanged,
                format_args!(
                    "Optional facts changed on reopen: {:?} -> {:?}",
                    self.facts, session.facts
                ),
            ));
        }
        if let Some(target) = anchor {
            session.seek(target)?;
            #[cfg(feature="external-lifecycle-verification")]native_final::continuation::seek_anchored(session.id,session.api,target,session.revision);
        }
        self.guard()?;
        *self.header_gain.lock().unwrap_or_else(|e| e.into_inner()) = session.header_gain.clone();
        self.cursor = anchor.unwrap_or(0);
        self.sought = anchor.is_some();
        self.session = Some(session);
        Ok(())
    }
}
impl<A: Authority> worker::Source for FfmpegSource<A> {
    fn decode_generation(&self) -> u64 {
        self.guard.segment().decode_generation
    }
    fn consume(
        &mut self,
        f: SourceFence,
        sink: &mut dyn ChunkConsumer,
    ) -> std::result::Result<ReadStatus, ReadFailure> {
        self.check(f).map_err(ReadFailure::Source)?;
        #[cfg(feature="native-owner-hooks")]
        if native_final::task::active(){return Err(ReadFailure::Source(transport::SourceFault::RuntimeUnavailable));}
        if self.session.is_none()
            && let Err(e) = self.initialize(None)
        {
            return Err(ReadFailure::Source(self.fail(e)));
        }
        let (ptr, bytes, request, representation) = self.storage.descriptor();
        #[cfg(feature="native-owner-hooks")]
        native_final::continuation::source_memory(self.guard.segment(),bytes,representation,self.session.as_ref().unwrap().id);
        let result = unsafe { self.session.as_mut().unwrap().read(ptr, bytes, request) };
        let p = match result {
            Ok(p) => p,
            Err(e) => return Err(ReadFailure::Source(self.fail(e))),
        };
        if let Err(e) = self.guard() {
            return Err(ReadFailure::Source(self.fail(e)));
        }
        if p.start_frame != self.cursor
            || p.frames as usize > MAX_CHUNK_FRAMES
            || (p.frames != 0 && p.representation != representation)
        {
            return Err(ReadFailure::Source(self.fail(failure(transport::SourceFault::SourceChanged, Cause::ConfigurationChanged,
                format_args!("Optional span changed: start={} cursor={} frames={} representation={} expected={representation}", p.start_frame, self.cursor, p.frames, p.representation)))));
        }
        if p.frames == 0 {
            let s = self.session.as_ref().unwrap();
            if s.observed != Some(self.cursor)
                || self
                    .guard
                    .segment()
                    .spec
                    .exact_presentation_total
                    .is_some_and(|n| n != self.cursor)
            {
                return Err(ReadFailure::Source(self.fail(failure(
                    transport::SourceFault::SourceChanged,
                    Cause::ConfigurationChanged,
                    format_args!(
                        "Optional terminal extent changed: observed={:?}, cursor={}, declared={:?}",
                        s.observed,
                        self.cursor,
                        self.guard.segment().spec.exact_presentation_total
                    ),
                ))));
            }
            let verification = if s.integrity == abi::INTEGRITY_VERIFIED {
                decode::Verification::Verified
            } else if self.sought {
                decode::Verification::NotWholeStreamAfterSeek
            } else {
                decode::Verification::Unavailable
            };
            let end = decode::End {
                segment: decode::Segment {
                    source_generation: f.identity.source_generation,
                    decode_generation: f.decode_generation,
                    track_segment: f.identity.segment,
                    handoff_ticket: (f.identity.handoff_ticket != 0)
                        .then_some(f.identity.handoff_ticket),
                },
                observed_frames: self.cursor,
                verification,
            };
            *self.completion.lock().unwrap_or_else(|e| e.into_inner()) = Some(end);
            *self
                .optional_completion
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(OptionalCompletion {
                observed_presentation_frames: self.cursor,
                trim_known: s.trim_known,
                integrity_status: s.integrity,
                native_segment_revision: s.revision,
            });
            return Ok(ReadStatus::VerifiedEnd {
                source_end: self.cursor,
            });
        }
        #[cfg(feature="external-lifecycle-verification")]native_final::continuation::seek_after_read(self.session.as_ref().unwrap().id,self.session.as_ref().unwrap().api,self.session.as_ref().unwrap().revision,p.frames);
        let frames = p.frames as usize;
        let n = frames * self.guard.segment().spec.layout.channels();
        let result = sink.push(processing::Input {
            samples: self.storage.samples(n),
            frames,
            source_start: p.start_frame,
            spec: self.guard.segment().spec,
            identity: f.identity,
        });
        self.cursor = match self.cursor.checked_add(u64::from(p.frames)) {
            Some(cursor) => cursor,
            None => {
                return Err(ReadFailure::Source(self.fail(failure(
                    transport::SourceFault::ResourceLimit,
                    Cause::Limit,
                    "Optional cursor overflow after native read",
                ))));
            }
        };
        if let Err(e) = result {
            self.fail(failure(
                transport::SourceFault::Internal,
                Cause::Consumer,
                "Consumer rejected advanced optional span",
            ));
            return Err(ReadFailure::Consumer(e));
        }
        if let Err(e) = self.guard() {
            return Err(ReadFailure::Source(self.fail(e)));
        }
        Ok(ReadStatus::Chunk)
    }
    fn seek(
        &mut self,
        f: SourceFence,
        target: u64,
    ) -> std::result::Result<(), transport::SourceFault> {
        self.check(f)?;
        if self.session.is_some() {
            return Err(stale().fault);
        }
        self.initialize(Some(target)).map_err(|e| self.fail(e))
    }
    fn retire(&mut self) -> std::result::Result<(), transport::SourceFault> {
        let callback=self.retire_closed_callback()?;
        #[cfg(feature="native-owner-hooks")]
        if native_final::continuation::active(){return native_final::continuation::closed_registered(self.guard.segment(),callback,self.runtime.clone()).map_err(|e|e.fault);}
        #[cfg(feature="native-owner-hooks")]
        if native_final::publication::active(){return native_final::publication::closed_registered(self.guard.segment(),callback,self.runtime.clone()).map_err(|e|e.fault);}
        #[cfg(feature="native-owner-hooks")]
        if native_final::task::active(){return native_final::task::closed(self.guard.segment(),callback).map_err(|e|e.fault);}
        #[cfg(not(feature="native-owner-hooks"))]
        return lifecycle::closed_registered(self.guard.segment(),callback,self.runtime.clone()).map_err(|e|e.fault);
        #[cfg(feature="native-owner-hooks")]
        {drop(callback);Ok(())}
    }
}
pub(super) struct SourceBinding<A: Authority> {
    pub runtime: Arc<OptionalRuntime>,
    pub segment: worker::Segment,
    pub facts: OptionalFacts,
    pub cancel: transport::Cancellation,
    pub authority: Rc<RefCell<A>>,
    pub diagnostic: Arc<Mutex<Option<Diagnostic>>>,
    pub completion: Arc<Mutex<Option<decode::End>>>,
    pub optional_completion: Arc<Mutex<Option<OptionalCompletion>>>,
    pub header_gain: Arc<Mutex<Option<crate::eq_contract::HeaderGainFacts>>>,
    pub expected_header_gain: Option<crate::eq_contract::HeaderGainFacts>,
    pub expected_origin: Option<header_gain::Observation>,
    pub expected_adts: Option<adts_envelope::Observation>,
    pub format: OptionalFormat,
    pub permit: Permit,
}
#[cfg(feature="native-owner-hooks")]
pub(super) fn open_source_with_pce<A: Authority + 'static>(
    source: io::FileSource,
    binding: SourceBinding<A>,
    expected_pce: Option<adts_pce_capture::Expected>,
) -> Result<Box<dyn worker::Source>> {
    binding.runtime.require()?;
    source_owner::SourceReservation::<A>::reserve(&binding.segment,false)?.open(source,binding,expected_pce)
}
fn construct_source_with_pce<A:Authority+'static>(source:io::FileSource,binding:SourceBinding<A>,expected_pce:Option<adts_pce_capture::Expected>,storage:Storage)->Result<FfmpegSource<A>> {
    assert_eq!(std::mem::size_of::<FfmpegSource<A>>(), SOURCE_BOX_BYTES);
    let SourceBinding {
        runtime,
        segment,
        facts,
        cancel,
        authority,
        diagnostic,
        completion,
        optional_completion,
        header_gain,
        expected_header_gain,
        expected_origin,
        expected_adts,
        format,
        permit,
    } = binding;
    *header_gain.lock().unwrap_or_else(|e| e.into_inner()) = None;
    runtime.require()?;
    Ok(FfmpegSource {
        runtime,
        session: None,
        pending: Some(source),
        guard: SourceGuard::new(segment, cancel, authority, diagnostic),
        facts,
        storage,
        completion,
        optional_completion,
        header_gain,
        expected_header_gain,
        expected_origin,
        expected_adts,
        format,
        cursor: 0,
        expected_pce,
        sought: false,
        _permit: permit,
    })
}

#[cfg(test)]
#[path = "../../dev/tests/support/decoder_provider_adts_envelope_callback_20261102.rs"]
mod d12_callback;
#[cfg(test)]
#[path = "../../dev/tests/support/decoder_provider_pce_capture_20261102.rs"]
mod pce_provider_controls;

#[cfg(all(test, not(feature = "native-owner-hooks")))]
#[path = "../../dev/tests/support/decoder_provider_inspection_authority.rs"]
mod inspection_authority_controls;

#[cfg(test)]
mod d09_callback {
    use super::*;
    static CLOSES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    unsafe extern "C" fn close(id: u64) -> u32 {
        assert_eq!(id, 9329);
        CLOSES.fetch_add(1, Ordering::Relaxed);
        abi::OK
    }
    #[test]
    fn d09_original_callback_conflict_precedes_success_and_pcm_seek() {
        let sandbox = crate::test_support::Sandbox::new("opus-callback-conflict");
        let path = sandbox.paths.root().join("original.bin");
        // A conflicting first byte is enough. This control never enters native decode.
        std::fs::write(&path, [b'O'; 47]).unwrap();
        let observation = import_source::identify(&path).unwrap();
        let file = Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
        let mut callback = Box::new(Callback {
            source: io::FileSource::new(file, observation, None).unwrap(),
            cancel: decode::Cancellation::default(),
            origin: header_gain::Origin::enabled().unwrap(),
            adts_capture: None,
            pce_capture: None,
            fault: None,
            resources: None,
        });
        callback.origin.observe(0, b"X").unwrap();
        let mut dst = [0x5a; 47];
        let mut actual = 77;
        let mut cause = 99;
        let before = D09_ORIGINAL_READS.with(std::cell::Cell::get);
        let status = unsafe {
            read_at(
                (&mut *callback as *mut Callback).cast(),
                0,
                dst.as_mut_ptr(),
                47,
                &mut actual,
                &mut cause,
            )
        };
        assert_eq!((status, actual, cause), (abi::INVALID, 0, 0));
        assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before + 1);
        let error = callback.check().unwrap_err();
        assert_eq!(error.fault, transport::SourceFault::SourceChanged);
        assert_eq!(error.diagnostic.cause, Cause::ConfigurationChanged);
        callback.cancel.request();
        dst.fill(0x5a);
        let status = unsafe {
            read_at(
                (&mut *callback as *mut Callback).cast(),
                0,
                dst.as_mut_ptr(),
                47,
                &mut actual,
                &mut cause,
            )
        };
        assert_eq!((status, actual), (abi::INVALID, 0));
        assert_eq!(dst, [0x5a; 47]);
        assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before + 1);
        let facts = OptionalFacts {
            seek_supported:false,
            container: abi::OGG,
            codec: abi::CODEC_OPUS,
            profile: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            native: pcm::NativeSample::F32,
            rate: 48000,
            mask: 3,
            exact_total: None,
            trim_known: false,
            timebase: pcm::Rational::new(1, 48000).unwrap(),
        };
        // Absent read/seek function pointers deliberately prove the sticky host
        // guard runs before native entry or caller storage mutation.
        let mut session = Session {
            runtime: OptionalRuntime::unavailable("unit"),
            api: abi::Api {
                close: Some(close),
                ..Default::default()
            },
            id: 9329,
            callback: Some(callback),
            facts,
            revision: 7,
            integrity: 0,
            observed: None,
            trim_known: false,
            header_gain: None,
            close_status: abi::OK,
            close_error: None,
        };
        let mut pcm = [0x5a5a5a5a5a5a5a5au64; 32];
        let e =
            match unsafe { session.read(pcm.as_mut_ptr().cast(), std::mem::size_of_val(&pcm), 16) }
            {
                Err(e) => e,
                Ok(_) => panic!("conflict published PCM"),
            };
        assert_eq!(e.fault, transport::SourceFault::SourceChanged);
        assert!(pcm.iter().all(|v| *v == 0x5a5a5a5a5a5a5a5a));
        assert_eq!(
            session.seek(0).unwrap_err().fault,
            transport::SourceFault::SourceChanged
        );
        assert_eq!(session.revision, 7);
        assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before + 1);
        let closes = CLOSES.load(Ordering::Relaxed);
        // The synthetic callback has no lifecycle receipt from the native host.
        session.close_native().unwrap();
        session.close_native().unwrap();
        session.close().unwrap();
        assert_eq!(CLOSES.load(Ordering::Relaxed), closes + 1);
        println!(
            "D09_HOST_CALLBACK actual_reads=1 after_conflict_reads=0 actual=0 sticky_source_changed=true unchanged_pcm_and_revision=true original_close_once=true Callback_bytes={}",
            size_of::<Callback>()
        );
    }
}

#[cfg(test)]
#[path = "../../dev/tests/support/ffmpeg_s1a_host_close_20261103.rs"]
mod s1a_close_tests;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_s1a_closeout_host_20261103.rs"]
mod s1a_closeout_host;

#[cfg(all(test,windows, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_frame_root_host_20261103.rs"]
mod frame_root_host;

#[cfg(all(test,windows, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_md5_host_20261103.rs"]
mod md5_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_avio_host_20261103.rs"]
mod avio_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))] #[path="../../dev/tests/support/ffmpeg_avio_buffer_host_20261103.rs"] mod avio_buffer_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))] #[path="../../dev/tests/support/ffmpeg_format_root_host_20261103.rs"] mod format_root_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))] #[path="../../dev/tests/support/ffmpeg_codec_root_host_20261103.rs"] mod codec_root_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))] #[path="../../dev/tests/support/ffmpeg_opus_state_host_20261103.rs"] mod opus_state_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_common_root_host_20261103.rs"]
mod common_root_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_common_children_host_20261103.rs"]
mod common_children_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_opus_pool_host_20261103.rs"]
mod opus_pool_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_pool_controls_host_20261103.rs"]
mod pool_controls_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_frame_pool_host_20261103.rs"]
mod frame_pool_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_buffer_refs_host_20261103.rs"]
mod buffer_refs_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_cow_host_20261103.rs"]
mod cow_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_packet_payload_host_20261103.rs"]
mod packet_payload_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_packet_successor_host_20261103.rs"]
mod packet_successor_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_ogg_assembly_host_20261103.rs"]
mod ogg_assembly_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_ogg_controls_host_20261103.rs"]
mod ogg_controls_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_ogg_readout_host_20261104.rs"]
mod ogg_readout_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_ogg_structures_host_20261104.rs"]
mod ogg_structures_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_ogg_extradata_host_20261104.rs"]
mod ogg_extradata_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_codec_extradata_host_20261104.rs"]
mod codec_extradata_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_packet_properties_host_20261104.rs"]
mod packet_properties_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_packet_skip_host_20261104.rs"]
mod packet_skip_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_packet_copies_host_20261104.rs"]
mod packet_copies_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_packet_ownerless_host_20261104.rs"]
mod packet_ownerless_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_packet_props_host_20261104.rs"]
mod packet_props_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_frame_descriptor_host_20261104.rs"]
mod frame_descriptor_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_frame_array_host_20261104.rs"]
mod frame_array_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_frame_backing_host_20261104.rs"]
mod frame_backing_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_codec_private_host_20261104.rs"]
mod codec_private_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_aac_elements_host_20261104.rs"]
mod aac_elements_host;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_alac_scratch_host_20261104.rs"]
mod alac_scratch_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_flac_scratch_host_20261104.rs"]
mod flac_scratch_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_wavpack_blocks_host_20261104.rs"]
mod wavpack_blocks_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_wavpack_table_host_20261104.rs"]
mod wavpack_table_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_wavpack_pcm_host_20261104.rs"]
mod wavpack_pcm_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_wavpack_controls_host_20261104.rs"]
mod wavpack_controls_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_wavpack_framepool_host_20261104.rs"]
mod wavpack_framepool_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_wavpack_arrays_host_20261104.rs"]
mod wavpack_arrays_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_flac_framepool_host_20261104.rs"]
mod flac_framepool_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_flac_pcm_host_20261104.rs"]
mod flac_pcm_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_mov_audio_host_20261104.rs"]
mod mov_audio_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_stream_objects_host_20261104.rs"]
mod stream_objects_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_demux_tables_host_20261105.rs"]
mod demux_tables_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_mov_index_host_20261105.rs"]
mod mov_index_host_controls;

#[cfg(all(test, feature = "historical-s1a-host-controls"))]
#[path = "../../dev/tests/support/ffmpeg_aac_tx_host_20261105.rs"]
mod aac_tx_host;

#[cfg(all(test,windows, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_format_packets_host_20261105.rs"]
mod format_packets_host_controls;

#[cfg(all(test,windows, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_format_private_host_20261105.rs"]
mod format_private_host_controls;

#[cfg(all(test,windows, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_mov_stream_private_host_20261105.rs"]
mod mov_stream_private_host_controls;

#[cfg(all(test,windows, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_required_option_host_20261105.rs"]
mod required_option_host_controls;

#[cfg(all(test,windows, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_format_default_host_20261105.rs"]
mod format_default_host_controls;

#[cfg(all(test,windows, feature = "historical-s1a-host-controls"))]
#[path="../../dev/tests/support/ffmpeg_format_url_host_20261105.rs"]
mod format_url_host_controls;
