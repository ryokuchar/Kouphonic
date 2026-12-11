//! Matched fixed controls and enforced limits; no complete native-memory claim.
#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
use kouphonic_ffmpeg_abi::*;
#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
use std::mem::{align_of, size_of};

pub(crate) const ALLOCATION_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const METADATA_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const METADATA_ITEMS: u32 = 4096;
pub(crate) const METADATA_DEPTH: u32 = 12;

/// # Safety
/// Caller owns aligned writable storage. No source callback, TLS access or
/// native initialization occurs. Failed requests leave the destination intact.
/// TLS figures describe Rust payload per calling thread, excluding compiler,
/// CRT, FFmpeg, libopus and OS TLS machinery. The singleton is counted once.
#[unsafe(no_mangle)]
#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
pub unsafe extern "C" fn kp_ffmpeg_runtime_limits_v1(version:u32, bytes:u32, out:*mut NativeRuntimeLimitsV1)->u32 {
    crate::boundary(|| {
        if version!=1 || bytes as usize!=size_of::<NativeRuntimeLimitsV1>() || out.is_null()
            || out as usize%align_of::<NativeRuntimeLimitsV1>()!=0 { return INVALID; }
        let Some(end)=(out as usize).checked_add(size_of::<NativeRuntimeLimitsV1>()) else { return INVALID; };
        let owner=&crate::OWNER as *const _ as usize;
        if (out as usize)<owner+size_of::<crate::slot::Slot>() && owner<end { return INVALID; }
        let value=NativeRuntimeLimitsV1 {
            size:size_of::<NativeRuntimeLimitsV1>() as u32, version:1,
            adapter_static_bytes:size_of::<crate::slot::Slot>() as u64,
            lifecycle_static_bytes:crate::external_lifecycle::static_bytes() as u64,
            publication_tls_payload_bytes:crate::source_publication::tls_payload_bytes() as u64,
            lifecycle_tls_payload_bytes:crate::external_lifecycle::tls_payload_bytes() as u64,
            per_allocation_bytes:ALLOCATION_BYTES as u64, metadata_bytes:METADATA_BYTES,
            metadata_items:METADATA_ITEMS, metadata_depth:METADATA_DEPTH,
            source_slots:1, flags:if crate::shared_c_budget::opus_allocator_policy()==1 { RUNTIME_LIBOPUS_AVUTIL_HEAP } else { 0 },
            typed_source_grant_bytes:crate::backing::component_grant().unwrap_or(0) as u64,
        };
        unsafe { out.write(value); } OK
    })
}
