//! Version 2 host ABI. This crate has no native dependencies.
//! All pointers are borrowed for the documented call/session lifetime. A caller
//! must supply valid aligned storage; sizes do not validate arbitrary pointers.
use core::ffi::c_void;

pub const ABI_VERSION: u32 = 2;
pub const AUTO: u32 = 0;
pub const MP4: u32 = 2;
pub const ADTS: u32 = 3;
pub const OGG: u32 = 4;
pub const WAVPACK: u32 = 5;
pub const FLAC: u32 = 6;
pub const CODEC_ALAC: u32 = 1;
pub const CODEC_AAC_LC: u32 = 2;
pub const CODEC_OPUS: u32 = 3;
pub const CODEC_WAVPACK: u32 = 4;
pub const CODEC_PCM: u32 = 5;
pub const CODEC_FLAC: u32 = 6;
pub const CAP_ALAC: u64 = 1;
pub const CAP_AAC: u64 = 2;
pub const CAP_OPUS: u64 = 4;
pub const CAP_WAVPACK: u64 = 8;
pub const CAP_FLAC: u64 = 16;
// Exact totals and trim knowledge are independent; zero is a valid known total.
pub const INTEGRITY_NOT_APPLICABLE: u32 = 0;
pub const INTEGRITY_ABSENT: u32 = 1;
pub const INTEGRITY_INCOMPLETE: u32 = 2;
pub const INTEGRITY_VERIFIED: u32 = 3;
pub const INTEGRITY_MISMATCH: u32 = 4;
pub const TOTAL_KNOWN: u32 = 1;
pub const TOTAL_OBSERVED: u32 = 2;
pub const TRIM_KNOWN: u32 = 4;
pub const SEEK_ORIGIN_PREROLL: u32 = 8;
pub const SEEK_INDEXED_PREROLL: u32 = 16;
pub const OK: u32 = 0;
pub const EOF: u32 = 1;
pub const UNSUPPORTED: u32 = 2;
pub const INVALID: u32 = 3;
pub const CAPACITY: u32 = 4;
pub const CANCELED: u32 = 5;
pub const IO: u32 = 6;
pub const INTERNAL: u32 = 7;
pub const BUSY: u32 = 8;
pub const LIMIT: u32 = 9;
pub const POISONED: u32 = 10;
pub const I32: u32 = 1;
pub const F32: u32 = 2;
pub const F64: u32 = 3;
pub const WAV: u32 = 1;
pub const ENTRY: &[u8] = b"kp_ffmpeg_get_api\0";

/// Called synchronously, serially, outside render/UI. Read at an absolute byte
/// offset into at most 32 KiB; returns actual bytes and the original OS/cause code.
/// EOF is distinct from IO/CANCELED. No unwinding, reentry except cancel, retained
/// buffer pointer, pathname reopening, or detached pending I/O is permitted.
pub type ReadAt = unsafe extern "C" fn(*mut c_void, u64, *mut u8, u32, *mut u32, *mut u64) -> u32;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    pub size: u32,
    pub flags: u32,
    pub context: *mut c_void,
    pub read_at: Option<ReadAt>,
    pub length: u64,
}
// Source.context remains owned and pinned by the host until close returns (also
// after failed/canceled operations). The serial worker may move as one owner.
unsafe impl Send for Source {}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Spec {
    pub size: u32,
    pub sample_rate: u32,
    pub channels: u32,
    pub representation: u32,
    pub valid_bits: u32,
    pub reserved: u32,
    pub speaker_mask: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Pcm {
    pub size: u32,
    /// Input: 0 preserves native PCM, F32/F64 explicitly requests that precision.
    pub reserved: u32,
    pub data: *mut u8,
    pub capacity_bytes: u64,
    pub frames: u32,
    pub representation: u32,
    pub start_frame: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Capabilities {
    pub size: u32,
    pub abi_version: u32,
    pub boundary_codecs: u64,
    pub production_codecs: u64,
    pub avutil_version: u32,
    pub avcodec_version: u32,
    pub avformat_version: u32,
    /// Matched-set exported DATA diagnostic, never an AV* layout for the host.
    pub av_sha_size: u32,
}

/// No native discriminants cross this POD. Profile is an app-defined value
/// (AAC-LC = 1, otherwise 0). raw_pts uses the reported rational timebase;
/// i64::MIN means absent. Segment revision changes after successful seek.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StreamInfo {
    pub size: u32,
    pub container: u32,
    pub codec: u32,
    pub profile: u32,
    pub stream_index: u32,
    pub stream_count: u32,
    pub flags: u32,
    pub default_audio_count: u32,
    pub total_frames: u64,
    pub declared_duration: i64,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub raw_pts: i64,
    pub segment_revision: u64,
    pub integrity_status: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ErrorInfo {
    pub size: u32,
    pub status: u32,
    pub source_cause: u64,
    pub native_code: i32,
    pub required_text_bytes: u32,
    pub integrity_status: u32,
    pub reserved: u32,
}

pub type GetApi = unsafe extern "C" fn(u32, u32, *mut Api) -> u32;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Api {
    pub size: u32,
    pub version: u32,
    pub capabilities: Option<unsafe extern "C" fn(*mut Capabilities) -> u32>,
    // open only creates a boundary owner. Decoder initialization is deferred to
    // read, so a handle exists for cancellation even during first synchronous IO.
    pub open: Option<unsafe extern "C" fn(*const Source, u32, *mut u64) -> u32>,
    pub read: Option<unsafe extern "C" fn(u64, *mut Pcm, *mut Spec) -> u32>,
    // Checked native-anchor/origin-preroll seek; no approximate success.
    pub seek: Option<unsafe extern "C" fn(u64, u64) -> u32>,
    // Drain may only succeed after actual demux EOF; identical output ownership.
    pub drain: Option<unsafe extern "C" fn(u64, *mut Pcm, *mut Spec) -> u32>,
    pub cancel: Option<unsafe extern "C" fn(u64) -> u32>,
    pub close: Option<unsafe extern "C" fn(u64) -> u32>,
    // Text is UTF-8 without NUL. Host allocation, bounded copy, no native pointer.
    pub last_error: Option<unsafe extern "C" fn(u64, *mut ErrorInfo, *mut u8, u32) -> u32>,
    pub stream_info: Option<unsafe extern "C" fn(u64, *mut StreamInfo, *mut Spec) -> u32>,
}

impl Api {
    pub fn complete(&self) -> bool {
        self.size as usize == size_of::<Self>()
            && self.version == ABI_VERSION
            && self.capabilities.is_some()
            && self.open.is_some()
            && self.read.is_some()
            && self.seek.is_some()
            && self.drain.is_some()
            && self.cancel.is_some()
            && self.close.is_some()
            && self.last_error.is_some()
            && self.stream_info.is_some()
    }
}


/// Separate, read-only source geometry extension. Api2 is unchanged. Values
/// are requested Rust components, not a complete native/process memory bound.
pub const RESOURCE_GEOMETRY_VERSION:u32=1;
/// Process-static and per-thread Rust payload components, plus enforced source
/// limits. No complete allocator/TLS/stack/codec/process resource authority.
pub const RUNTIME_LIMITS_ENTRY:&[u8]=b"kp_ffmpeg_runtime_limits_v1\0";
/// Configured libopus explicit heap wrappers use guarded avutil, not raw CRT.
/// This bit grants no profile, source ownership or whole-process memory bound.
pub const RUNTIME_LIBOPUS_AVUTIL_HEAP:u32=1;
#[repr(C)]
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct NativeRuntimeLimitsV1 {
 pub size:u32,pub version:u32,
 pub adapter_static_bytes:u64,pub lifecycle_static_bytes:u64,
 pub publication_tls_payload_bytes:u64,pub lifecycle_tls_payload_bytes:u64,
 pub per_allocation_bytes:u64,pub metadata_bytes:u64,
 pub metadata_items:u32,pub metadata_depth:u32,pub source_slots:u32,pub flags:u32,
 pub typed_source_grant_bytes:u64,
}
pub type GetRuntimeLimitsV1=unsafe extern "C" fn(u32,u32,*mut NativeRuntimeLimitsV1)->u32;
const _:()=assert!(size_of::<NativeRuntimeLimitsV1>()==80);
pub const NATIVE_HEAP_ENTRY:&[u8]=b"kp_ffmpeg_native_heap_v1\0";
pub const NATIVE_BUDGET_ENTRY:&[u8]=b"kp_ffmpeg_metadata_budget_v1\0";
/// Requested Rust native components only; no C heap, allocator, TLS or stack total.
#[repr(C)]#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct NativeHeapV1{
 pub size:u32,pub version:u32,
 pub limit_bytes:u64,pub metadata_bytes:u64,pub live_bytes:u64,pub pending_bytes:u64,pub peak_reserved_bytes:u64,
 pub allocations:u64,pub frees:u64,pub refusals:u64,pub static_bytes:u64,pub last_refused_source:u64,pub active_task_source:u64,pub task_opens:u64,pub task_closes:u64,
 pub live_count:u32,pub pending_count:u32,pub row_limit:u32,pub flags:u32,pub fault_thread:u32,pub last_task_thread:u32,
}
pub type GetNativeHeapV1=unsafe extern "C" fn(u32,u32,*mut NativeHeapV1)->u32;
pub type SetMetadataBudgetV1=unsafe extern "C" fn(u32,u64,u32)->u32;
const _:()=assert!(size_of::<NativeHeapV1>()==136);
pub const RESOURCE_GEOMETRY_ENTRY:&[u8]=b"kp_ffmpeg_resource_geometry_v1\0";
#[repr(C)]
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct NativeResourceGeometryV1{
 pub size:u32,pub version:u32,pub source_id:u64,
 pub adapter_static_bytes:u64,pub typed_grant_bytes:u64,pub io_request_bytes:u64,pub scratch_request_bytes:u64,
 pub typed_live_bytes:u64,pub typed_peak_bytes:u64,
 pub io_limit:u32,pub scratch_limit:u32,pub flags:u32,pub reserved:u32,
 pub ledger_inline_bytes:u64,pub source_family_inline_bytes:u64,pub state_inline_bytes:u64,
}
pub type GetResourceGeometryV1=unsafe extern "C" fn(u32,u64,*const Source,u32,*mut NativeResourceGeometryV1)->u32;
const _:()=assert!(size_of::<NativeResourceGeometryV1>()==104);

/// Captured structural header facts only; no codec/PCM/lifecycle admission.
pub const SOURCE_PREFLIGHT_VERSION:u32=1;
pub const SOURCE_PREFLIGHT_ENTRY:&[u8]=b"kp_ffmpeg_source_preflight_v1\0";
pub const PREFLIGHT_HEADER_ONLY:u32=1;
#[repr(C)]
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct SourcePreflightV1{
 pub size:u32,pub version:u32,pub source_id:u64,pub container:u32,pub flags:u32,
 pub channels:u32,pub mapping_family:u32,pub header_gain_q8:i32,pub pre_skip:u32,
 pub header_read_bytes:u64,pub id_page_bytes:u64,pub header_requests:u32,pub reserved:u32,pub scratch_request_bytes:u64,
}
pub type GetSourcePreflightV1=unsafe extern "C" fn(u32,u64,*const Source,u32,*mut SourcePreflightV1)->u32;
const _:()=assert!(size_of::<SourcePreflightV1>()==72);

pub const LIFECYCLE_ENTRY:&[u8]=b"kp_ffmpeg_lifecycle_v1\0";
#[repr(C)]#[derive(Clone,Copy)]
pub struct HostSourceV1{pub size:u32,pub version:u32,pub context:*mut c_void,pub validate:Option<unsafe extern "C" fn(*mut c_void,*const Source,u32)->u32>,pub kind:u32,pub reserved:u32}
// Unsafe C caller retains its stable context through successful final release.
unsafe impl Send for HostSourceV1{}
#[repr(C)]#[derive(Clone,Copy)]
pub struct FinalChallengeV1{pub size:u32,pub version:u32,pub ticket:u64,pub native_id:u64,pub source:Source,pub host_context:*mut c_void}
#[repr(C)]#[derive(Clone,Copy)]
pub struct HostFinalV1{pub size:u32,pub version:u32,pub context:*mut c_void,pub consume:Option<unsafe extern "C" fn(*mut c_void,*const FinalChallengeV1)->u32>}
#[repr(C)]#[derive(Clone,Copy,Default)]
pub struct LifecycleStateV1{pub size:u32,pub version:u32,pub generation:u64,pub rc:u32,pub work:u32,pub ticket:u64,pub layout:[u64;10],pub extra_static_bytes:u64}
#[repr(C)]#[derive(Clone,Copy,Default)]
pub struct LifecycleV1{pub size:u32,pub version:u32,pub api:Api,pub open_source:Option<unsafe extern "C" fn(*const HostSourceV1,*const Source,u32,*mut u64)->u32>,pub closed:Option<unsafe extern "C" fn(u64,*const Source,*mut u64)->u32>,pub release:Option<unsafe extern "C" fn(u64,*const HostFinalV1)->u32>,pub state:Option<unsafe extern "C" fn(*mut LifecycleStateV1)->u32>}
pub type GetLifecycleV1=unsafe extern "C" fn(u32,u32,*mut LifecycleV1)->u32;
const _:()={assert!(size_of::<HostSourceV1>()==32);assert!(size_of::<FinalChallengeV1>()==64);assert!(size_of::<HostFinalV1>()==24);assert!(size_of::<LifecycleStateV1>()==120);assert!(size_of::<LifecycleV1>()==120);};

/// Requested C allocation family + typed Rust native allocations + libopus outer
/// state only. Group byte totals include pending reservations; live excludes it.
#[repr(C)]#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct SharedHeapV1 {
 pub size:u32,pub version:u32,
 pub limit_bytes:u64,pub live_bytes:u64,pub pending_bytes:u64,pub peak_reserved:u64,pub c_bytes:u64,pub rust_bytes:u64,pub opus_bytes:u64,
 pub commits:u64,pub credits:u64,pub refusals:u64,pub last_refused_bytes:u64,pub last_refused_source:u64,pub active_task:u64,pub static_bytes:u64,
 pub live_count:u32,pub pending_count:u32,pub row_limit:u32,pub flags:u32,pub last_refused_group:u32,pub reserved:u32,
}
pub type GetSharedHeapV1=unsafe extern "C" fn(u32,u32,*mut SharedHeapV1)->u32;
const _:()=assert!(size_of::<SharedHeapV1>()==144);
