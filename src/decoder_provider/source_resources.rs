//! Fixed registered-entry backing requests for one persistent provider family.
//! Entry values/Arc handles are already contained by the provider's inline row.
//! Retained diagnostic String payloads have a separate full-slot envelope.
//! Keys, file/cancel backings, runtime and source PCM remain separate.
use super::{Diagnostic, MAX_REGISTERED, OptionalCompletion};
use std::mem::{align_of, size_of};
use std::sync::Mutex;

// These copies keep Unicode and exact source bytes. Their capacity checks run
// before copying; a refusal drops all earlier unpublished preparation normally.
pub(crate) fn clone_observation(s:&super::IdentifiedSource)->super::Result<super::IdentifiedSource>{
    let refused=||super::failure(super::transport::SourceFault::ResourceLimit,super::Cause::Limit,"Source identity copy reservation refused");
    let path = {
        #[cfg(feature = "native-owner-hooks")]
        let _scope = copy_request("path", s.path.as_os_str().len());
        crate::fallible_storage::path(&s.path)
    }.map_err(|_| refused())?;
    let path_bytes = {
        #[cfg(feature = "native-owner-hooks")]
        let _scope = copy_request("bytes", s.path_bytes.len());
        crate::fallible_storage::bytes(&s.path_bytes)
    }.map_err(|_| refused())?;
    let path_key = {
        #[cfg(feature = "native-owner-hooks")]
        let _scope = copy_request("key", s.path_key.len());
        crate::fallible_storage::bytes(&s.path_key)
    }.map_err(|_| refused())?;
    Ok(super::IdentifiedSource{path,path_bytes,path_key,size:s.size,mtime_ns:s.mtime_ns})
}
pub(super) fn clone_segment(s:&super::worker::Segment)->super::Result<super::worker::Segment>{
    let id = {
        #[cfg(feature = "native-owner-hooks")]
        let _scope = copy_request("endpoint", s.decision.endpoint.id.len());
        crate::fallible_storage::text(&s.decision.endpoint.id)
    }
        .map_err(|_|super::failure(super::transport::SourceFault::ResourceLimit,super::Cause::Limit,"Source endpoint copy reservation refused"))?;
    let d=&s.decision;
    Ok(super::worker::Segment{spec:s.spec,identity:s.identity,membership_revision:s.membership_revision,query_revision:s.query_revision,lossless_integer:s.lossless_integer,decode_generation:s.decode_generation,
        decision:super::policy::Decision{endpoint:super::policy::EndpointKey{id,generation:d.endpoint.generation},mode:d.mode,source:d.source,requested:d.requested,processing_precision:d.processing_precision,wire:d.wire,mapping:d.mapping,active_channels:d.active_channels,resample:d.resample}})
}
#[cfg(feature="native-owner-hooks")]
fn copy_request(site:&str,bytes:usize)->Option<crate::native_owner_allocation::Request>{
    (bytes!=0).then(||crate::native_owner_allocation::copy_request(std::alloc::Layout::array::<u8>(bytes).expect("Existing input extent"),super::ffmpeg::native_final::continuation::copy_null(site)))
}

/// Copied storage facts from the actual initialized source. This carries no
/// native, task, publication, release or resource-admission authority.
#[cfg(feature="native-owner-hooks")]
#[derive(Clone,Copy)]
pub(crate) struct NativeSourceMemory{
    identity:super::pcm::Identity,spec:super::pcm::StreamSpec,decode:u64,membership:u64,query:u64,
    bytes:usize,representation:u32,native:super::native_reservation::Snapshot,geometry:Option<kouphonic_ffmpeg_abi::NativeResourceGeometryV1>,external:Option<[usize;3]>,
}
#[cfg(feature="native-owner-hooks")]
impl NativeSourceMemory{
    pub(super) fn capture(s:&super::worker::Segment,bytes:usize,representation:u32,native_id:u64)->Option<Self>{
        let native=super::native_reservation::snapshot()?;
        if native_id==0||native.native_id!=native_id||!native.quote.native_owner_acquired{return None;}
        Some(Self{identity:s.identity,spec:s.spec,decode:s.decode_generation,membership:s.membership_revision,query:s.query_revision,bytes,representation,native,geometry:None,external:None})
    }
    #[cfg(feature="external-lifecycle-verification")]
    pub(crate) fn with_external(mut self,m:[usize;3])->Self{self.external=Some(m);self}
    pub(crate) fn with_geometry(mut self,g:kouphonic_ffmpeg_abi::NativeResourceGeometryV1)->std::result::Result<Self,&'static str>{
        if g.size as usize!=size_of::<kouphonic_ffmpeg_abi::NativeResourceGeometryV1>()||g.version!=kouphonic_ffmpeg_abi::RESOURCE_GEOMETRY_VERSION||g.source_id!=self.native.native_id||g.flags!=0||g.reserved!=0||g.io_limit!=2||g.scratch_limit!=1||g.io_request_bytes!=944||g.scratch_request_bytes!=32768||g.typed_grant_bytes!=g.io_request_bytes.checked_mul(2).and_then(|v|v.checked_add(g.scratch_request_bytes)).ok_or("Native geometry overflow")?||g.typed_live_bytes>g.typed_peak_bytes||g.typed_peak_bytes>g.typed_grant_bytes||g.adapter_static_bytes!=111184||g.ledger_inline_bytes!=109408||g.source_family_inline_bytes!=568||g.state_inline_bytes!=1656{return Err("Native compiled geometry differs");}
        self.geometry=Some(g);Ok(self)
    }
    pub(crate) fn join(self,base:serde_json::Value,s:&super::worker::Segment,facts:&super::processing::ConversionFacts,outer:usize)->std::result::Result<serde_json::Value,&'static str>{
        let config=facts.config();
        if self.identity!=s.identity||self.spec!=s.spec||self.decode!=s.decode_generation||self.membership!=s.membership_revision||self.query!=s.query_revision||config.identity!=s.identity||config.source!=s.spec||config.explicit_f64_stage!=s.decision.requested.explicit_f64_stage||config.precision!=s.decision.requested.precision||config.include_lfe!=s.decision.requested.include_lfe{return Err("Source/conversion storage identity differs");}
        let width=match self.representation{1|2=>4,3=>8,_=>return Err("Invalid source storage representation")};
        if self.bytes!=super::MAX_CHUNK_FRAMES.checked_mul(s.spec.layout.channels()).and_then(|n|n.checked_mul(width)).ok_or("Source storage overflow")?{return Err("Source storage extent differs");}
        let q=self.native.quote;
        let original=usize::try_from(base["disjoint_requested_envelope_bytes"].as_u64().ok_or("Missing application join")?).map_err(|_|"Application size overflow")?;
        let credit=super::SOURCE_WRAPPER_ROOT_BYTES;
        let source_box=super::ffmpeg::SOURCE_BOX_BYTES;
        // Two retained source leases survive serial decoder A/B retirement.
        // Their nested paths/endpoint strings are explicitly still unjoined.
        let leases=2usize.checked_mul(super::lease_storage::LEASE_BYTES).ok_or("Lease sum overflow")?;
        let external=if cfg!(feature="external-lifecycle-verification"){self.external.ok_or("Original external source memory absent")?}else{[0;3]};
        let external_total=external.into_iter().try_fold(0usize,|a,b|a.checked_add(b).ok_or("External host component overflow"))?;
        let parts=[external_total,source_box,self.bytes,outer,leases,q.host_callback_and_path_bytes,q.host_capture_reserved_bytes,q.host_diagnostic_reservation_bytes,q.host_hash_string_reserved_bytes];
        let additional=parts.into_iter().try_fold(0usize,|a,b|a.checked_add(b).ok_or("Host sum overflow"))?;
        let joined=original.checked_sub(credit).and_then(|n|n.checked_add(additional)).ok_or("Host join overflow/credit")?;
        let components=self.geometry.map(|g|{
            let lifecycle=lifecycle_extra_static();
            if cfg!(feature="external-lifecycle-verification")&&lifecycle!=Some(240){return Err("Native lifecycle controller shape differs");}
            let addition=g.adapter_static_bytes.checked_add(g.typed_grant_bytes).and_then(|v|v.checked_add(lifecycle.unwrap_or(0))).ok_or("Native component sum overflow")?;
            let combined=u64::try_from(joined).map_err(|_|"Host conversion overflow")?.checked_add(addition).ok_or("Host/native sum overflow")?;
            Ok::<_,&'static str>(serde_json::json!({"version":g.version,"size":g.size,"source_id":g.source_id,"compiled_adapter_static":g.adapter_static_bytes,"typed_source_grant":g.typed_grant_bytes,"io_each":g.io_request_bytes,"scratch_each":g.scratch_request_bytes,"io_count":g.io_limit,"scratch_count":g.scratch_limit,"typed_live_observed":g.typed_live_bytes,"typed_peak_observed":g.typed_peak_bytes,"contained_ledger_not_added":g.ledger_inline_bytes,"contained_source_family_not_added":g.source_family_inline_bytes,"contained_state_not_added":g.state_inline_bytes,"disjoint_native_components":addition,"host_plus_native_components":combined,"source_bound_C_query":true,"same_Rust_link":!cfg!(feature="external-lifecycle-verification"),"external_loaded_C_query":cfg!(feature="external-lifecycle-verification"),"disjoint_lifecycle_controller_static":lifecycle,"same_singleton_not_per_source_sum":true,"external_runtime_credentials":false,"complete_native_total":false}))
        }).transpose()?;
        Ok(serde_json::json!({"application_transport_conversion":base,"source_identity":format!("{:?}",s.identity),"decode_generation":self.decode,"membership_revision":self.membership,"query_revision":self.query,"native_serial":self.native.serial,"native_id":self.native.native_id,
            "native_same_link_components":components,"known_host_requested_envelope_bytes":joined,"source_wrapper_root_credit":credit,
            "disjoint_host_additions":{"external_authority_payload":external[0],"external_witness_endpoint_capacity":external[1],"external_registry_singleton_static":external[2],"source_box":source_box,"selected_source_PCM":self.bytes,"continuation_owner":outer,"two_retained_lease_boxes":leases,"native_callback_and_paths":q.host_callback_and_path_bytes,"native_capture":q.host_capture_reserved_bytes,"native_diagnostic_work":q.host_diagnostic_reservation_bytes,"native_hash_strings":q.host_hash_string_reserved_bytes},
            "contained_callback_bytes_not_added_again":super::ffmpeg::callback_payload_bytes(),
            "native_typed_containing_grant_separate":q.typed_source_grant_bytes,"native_Rust_session_inside_typed_not_added":q.native_rust_session_backing_reserved_bytes,"native_IO_inside_typed_not_added":q.native_io_peak_reserved_bytes,
            "native_adapter_static_quote_raw":q.adapter_process_static_bytes,"native_adapter_static_separate":(q.adapter_process_static_bytes!=0).then_some(q.adapter_process_static_bytes),
            "known_host_plus_shared_native_requested_ceiling_bytes":joined.checked_add(kouphonic_ffmpeg_host::storage_policy::REQUESTED_LIMIT).and_then(|n|n.checked_add(q.adapter_process_static_bytes)).ok_or("Known storage sum overflow")?,
            "shared_native_storage_policy":kouphonic_ffmpeg_host::storage_policy::accounting(),
            "shared_native_join_meaning":"Known host requested envelope plus the shared native allocation ceiling once, plus known disjoint native statics once. Native component grants/typed/source geometry are inside that ceiling and are not added again. Other host/runtime/CRT/OS storage remains unjoined; no whole-process RAM admission",
            "native_geometry_quote_present":q.typed_source_grant_bytes.is_some(),"native_geometry_credentials_admitted":false,"native_allocation_total_complete":q.native_allocation_total_complete,
            "external_authority_task_and_transport_backings_are_shared_not_added":self.external.is_some(),
            "unjoined":"External runtime/module/origin/loader/helper backings and other native physical/component grants and inherited6532 qualification; source/lease/outer nested endpoint and identity copies, File/local-cancel/runtime backings, retained inspection/registration work, simultaneous stack/TLS/OS/allocator/process/OOM. Null/absent native groups are unresolved, never zero. Application subreport/native quote are containing or alternative views, not additional sums.",
            "whole_resource_admission":false,"external_admission":false}))
    }
}

#[cfg(feature="native-owner-hooks")]
pub(super) fn copy_projection_controls()->serde_json::Value{
    let original=super::IdentifiedSource{path:std::path::PathBuf::from("D:\\Unicode-曲\\é.wav"),path_bytes:vec![0,0,255,3,0,127],path_key:vec![0,255,4],size:123,mtime_ns:-4};
    let copy=clone_observation(&original).unwrap();assert_eq!(copy,original);
    assert_ne!(copy.path_bytes.as_ptr(),original.path_bytes.as_ptr());assert_ne!(copy.path_key.as_ptr(),original.path_key.as_ptr());
    let before=crate::native_owner_allocation::diagnostic_report();assert!(super::diagnostic_text::bounded("").is_empty());
    assert_eq!(crate::native_owner_allocation::diagnostic_report().requests,before.requests);
    let input="曲".repeat(513);let prefix=super::diagnostic_text::bounded(&input);assert_eq!(prefix.chars().count(),512);assert_eq!(prefix,"曲".repeat(512));drop(prefix);
    serde_json::json!({"Unicode_identity_copy_exact":true,"independent_copy_storage":true,"empty_diagnostic_has_no_request":true,"Unicode_diagnostic_prefix_scalars":512,"scope":"Pure copied-storage/formatting controls; no source/File/native admission"})
}

const fn arc_request<T>() -> usize {
    let header = 2 * size_of::<usize>();
    let align = align_of::<T>();
    let offset = header.div_ceil(align) * align;
    let allocation_align = if align > align_of::<usize>() {
        align
    } else {
        align_of::<usize>()
    };
    (offset + size_of::<T>()).div_ceil(allocation_align) * allocation_align
}

pub(super) const REGISTERED_ENTRY_BACKING_BYTES: usize = arc_request::<Mutex<Option<Diagnostic>>>()
    + arc_request::<Mutex<Option<crate::decoder_core::End>>>()
    + arc_request::<Mutex<Option<OptionalCompletion>>>()
    + arc_request::<Mutex<Option<crate::eq_contract::HeaderGainFacts>>>();

// register() finds a vacant original slot before these four Arc allocations.
// Precharge all three sets for the provider family's entire lifetime; references
// held by a source do not create new backing allocations or early reuse credit.
pub(super) const REGISTERED_ENTRY_BACKING_ROOT_BYTES: usize =
    MAX_REGISTERED * REGISTERED_ENTRY_BACKING_BYTES;

// SourceGuard::fail moves the first bounded String into the original entry Arc.
// It can survive source/native retirement until unregister or provider drop.
// Precharge all registered slots for the persistent family, including core
// sources without a native reservation. The existing phase-local native error
// and formatting allowance remains separate; it cannot cover this later life.
// Arc aliases share this String. Diagnostic projections return independent
// clones under their caller's transient/message allowances, not this root.
// The production application authority's only direct Diagnostic is a shorter
// static message; arbitrary external Authority implementations are not bounded.
pub(super) const REGISTERED_DIAGNOSTIC_ROOT_BYTES: usize =
    MAX_REGISTERED * super::diagnostic_text::BYTES;

#[cfg(all(test, windows))]
mod controls {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn provider_resource_registered_entry_backings_match_actual_four_arc_requests() {
        let (owners, calls, bytes) = crate::performance_support::allocations(|| {
            (
                Arc::new(Mutex::new(None::<Diagnostic>)),
                Arc::new(Mutex::new(None::<crate::decoder_core::End>)),
                Arc::new(Mutex::new(None::<OptionalCompletion>)),
                Arc::new(Mutex::new(None::<crate::eq_contract::HeaderGainFacts>)),
            )
        });
        std::hint::black_box(&owners);
        assert_eq!(calls, 4);
        assert_eq!(bytes, REGISTERED_ENTRY_BACKING_BYTES as u64);
        assert_eq!(
            REGISTERED_ENTRY_BACKING_ROOT_BYTES,
            MAX_REGISTERED * bytes as usize
        );
        assert_eq!(MAX_REGISTERED, 3);
        if size_of::<usize>() == 8 {
            assert_eq!(bytes, 432);
            assert_eq!(REGISTERED_ENTRY_BACKING_ROOT_BYTES, 1296);
        }
    }
}

#[cfg(feature="native-owner-hooks")]
fn lifecycle_extra_static()->Option<u64>{#[cfg(feature="external-lifecycle-verification")]{Some(kouphonic_ffmpeg_adapter::state().extra_static_bytes)}#[cfg(not(feature="external-lifecycle-verification"))]{None}}
