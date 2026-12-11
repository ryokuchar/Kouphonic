//! Original optional-native owner and phase reservation. No source/DSP grant.
//! One slot mirrors the pinned adapter's one OWNER, including provisional opens.
//! Requested payload rows are not a total of opaque codec/OS allocator memory.

#[cfg(test)]
mod application_geometry_controls {
    use super::*;
    #[test]
    fn current_gate_layout_matches_the_reported_static_budget() {
        assert_eq!(STATIC_LEDGER_BYTES, 1072);
    }

    #[test]
    fn shared_heap_statics_join_once_preserving_all_codec_grants() {
        for kind in [Kind::Mp4,Kind::Adts,Kind::Ogg,Kind::WavPack,Kind::Flac] {
            let old=Gate::new();let current=Gate::new();let host=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};
            let _old=old.reserve_using(kind,host,OwnerGeometry::application1005()).unwrap();
            let _current=current.reserve_using(kind,host,OwnerGeometry::application1005_heap()).unwrap();
            let mut expected=old.snapshot().unwrap().quote;
            assert_eq!(expected.adapter_process_static_bytes,111184);
            expected.adapter_process_static_bytes+=1311272+240;
            assert_eq!(expected.adapter_process_static_bytes,kouphonic_ffmpeg_host::storage_policy::KNOWN_STATIC);
            assert_eq!(current.snapshot().unwrap().quote,expected,"{kind:?}: disjoint heap/lifecycle statics once, all other grants unchanged");
            assert!(!expected.native_allocation_total_complete);
        }
    }
    #[test]
    fn current_static_geometry_preserves_all_codec_grants() {
        for kind in [Kind::Mp4,Kind::Adts,Kind::Ogg,Kind::WavPack,Kind::Flac] {
            let old=Gate::new();let current=Gate::new();
            let host=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};
            let _old=old.reserve_using(kind,host,OwnerGeometry::s1_format_url_r1()).unwrap();
            let _current=current.reserve_using(kind,host,OwnerGeometry::application1005()).unwrap();
            let mut expected=old.snapshot().unwrap().quote;
            assert_eq!(expected.adapter_process_static_bytes,110504);
            expected.adapter_process_static_bytes=111184;
            assert_eq!(current.snapshot().unwrap().quote,expected,"{kind:?}: singleton growth only; no duplicate payload or fabricated complete total");
            assert!(!expected.native_allocation_total_complete);
        }
    }
}
use std::sync::Mutex;

#[path = "native_components.rs"]
mod components;
#[path = "native_controls.rs"]
mod fixed_controls;
#[path = "native_geometry.rs"]
mod geometry;
pub(crate) use geometry::{FrameReservation, OwnerGeometry};

// The adapter also compiles this grammar. Some helpers are only used there.
#[allow(dead_code)]
#[path = "../../native/optional-ffmpeg/adapter/src/opus_header.rs"]
pub(super) mod opus_model;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Mp4,
    Adts,
    Ogg,
    WavPack,
    Flac,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Provisional,
    LazyOwner,
    Initializing,
    Selected,
    Reading,
    OriginSeek,
    EndSeek,
    IndexedSeek,
    Closing,
    NativeClosed,
    Poisoned,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Busy,
    Poisoned,
    Overflow,
    Identity,
    Phase,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HostLayout {
    pub callback_box_bytes: usize,
    /// Original source path buffers, reported separately from shared file/event.
    pub source_owned_path_bytes: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Quote {
    pub host_callback_and_path_bytes: usize,
    pub host_capture_reserved_bytes: usize,
    pub host_diagnostic_reservation_bytes: usize,
    pub host_hash_string_reserved_bytes: usize,
    pub native_preflight_payload_bytes: usize,
    pub native_avio_payload_bytes: usize,
    /// Ogg's original per-allocation guard bounds assembly/save/moving growth.
    /// Packet data, private metadata and frame pools remain separate owners.
    pub native_ogg_buffers: Option<geometry::OggBuffers>,
    pub native_selected_packet_payload_limit: usize,
    pub frames: FrameReservation,
    /// Transferred adapter Frame roots; phase and grant are alternative views.
    pub adapter_frame_roots: Option<geometry::AdapterFrameRoots>,
    /// FLAC adapter hash state only, maximum two original-generation requests.
    pub adapter_md5_source_grant_bytes: Option<usize>,
    /// Fixed FFIOContext request only; resizable buffers remain separate.
    pub adapter_avio_context_grant_bytes: Option<usize>,
    /// Bound custom main/probe/replacement requests, with original tickets.
    pub adapter_avio_buffer_grant_bytes: Option<usize>,
    /// Containing FormatContextInternal only; internal Packet104 rows stay separate.
    pub adapter_opus_state_grant_bytes: Option<usize>,
    pub adapter_opus_control_grant_bytes: Option<usize>,
    pub adapter_codec_root_grant_bytes: Option<usize>,
    /// Exact selected private-state request; MOV reserves the AAC/ALAC alternative maximum before selection.
    pub adapter_codec_private_grant_bytes_v1:Option<usize>,
    /// Original selected floating AAC extended elements; contained storage once.
    pub adapter_aac_elements_grant_bytes_v1:Option<usize>,
    /// Finite selected AAC-LC transform request grant; global proof remains conditional.
    pub adapter_aac_tx_grant_bytes_v2:Option<usize>,
    /// Exact State and controller requests, freed before successful common close.
    pub adapter_aac_tx_metadata_bytes_v2:Option<usize>,
    /// Six original ALAC channel/role scratch slots; alternative selected codec.
    pub adapter_alac_scratch_grant_bytes_v1:Option<usize>,
    pub adapter_flac_scratch_grant_bytes_v1:Option<usize>,
    pub adapter_wavpack_block_grant_bytes_v1:Option<usize>,
    pub adapter_wavpack_table_grant_bytes_v1:Option<usize>,
    pub adapter_wavpack_pcm_grant_bytes_v1:Option<usize>,
    pub adapter_wavpack_pcm_controls_grant_bytes_v1:Option<usize>,
    pub adapter_wavpack_framepool_grant_bytes_v1:Option<usize>,
    pub adapter_flac_framepool_grant_bytes_v1:Option<usize>,
    pub adapter_mov_index_grant_bytes_v1:Option<usize>,
    pub adapter_demux_tables_grant_bytes_v1:Option<usize>,
    pub adapter_stream_objects_grant_bytes_v1:Option<usize>,
    pub adapter_mov_framepool_grant_bytes_v1:Option<usize>,
    pub adapter_mov_pcm_grant_bytes_v1:Option<usize>,
    pub adapter_mov_controls_grant_bytes_v1:Option<usize>,
    pub adapter_flac_pcm_grant_bytes_v1:Option<usize>,
    pub adapter_flac_controls_grant_bytes_v1:Option<usize>,
    pub adapter_wavpack_arrays_grant_bytes_v1:Option<usize>,
    pub adapter_common_decoder_grant_bytes_v1: Option<usize>,
    pub adapter_common_frame_packet_grants_bytes_v1: Option<[usize;4]>,
    /// Two pool owners, two packed native Float32 data entries per pool.
    pub adapter_opus_pool_grant_bytes_v1: Option<usize>,
    pub adapter_format_root_grant_bytes: Option<usize>,
    /// Two original constructor-owned Packet objects; transferred from fixed controls.
    pub adapter_format_packet_grant_bytes_v1: Option<usize>,
    pub adapter_format_private_grant_bytes_v1:Option<usize>,
    pub adapter_format_default_grant_bytes_v1:Option<usize>,
    pub adapter_format_url_grant_bytes_v1:Option<usize>,
    pub adapter_mov_stream_private_grant_bytes_v1:Option<usize>,
    pub adapter_packet_payload_grant_bytes_v1:Option<usize>,
    pub adapter_ogg_assembly_grant_bytes_v1:Option<usize>,
    pub adapter_ogg_control_grant_bytes_v1:Option<usize>,

    /// Matched containing fixed C controls, excluding all separately quoted
    /// variable codec/demux/packet/frame payloads. Reserved before callbacks.
    pub native_fixed_control_requested_upper: Option<usize>,
    pub native_probe_codec_slots_reserved: usize,
    /// Selected LC/ALAC alternative constructor components, not demux/frames.
    /// LC transform peak already includes retained children; never add twice.
    pub native_selected_component_phase_upper: Option<usize>,
    pub opus_state_witness_upper_bytes: Option<usize>,
    pub opus_decode_stack_payload_bytes: usize,
    /// ALAC-only initialization scratch component, not all native allocations.
    pub alac_probe_scratch_component_upper_bytes: Option<usize>,
    /// Original token reserves matched dynamic component geometry before any
    /// native construction. Missing children remain explicitly unjoined.
    pub joined_codec_components: components::KnownComponents,
    pub joined_probe_components_upper_bytes: usize,
    /// Exact authenticated model's canceled and Session Arc requests. Session
    /// already contains State/Option<Decoder>/Fault, including original PCE.
    pub native_rust_session_backing_reserved_bytes: usize,
    /// Model-specific current/old reconstruction Io boxes. They share the
    /// original canceled Arc allocation above under the same original token.
    pub native_io_peak_reserved_bytes: usize,
    /// DLL process-static controls, outside host ROOTS_USED and heap grant.
    pub adapter_process_static_bytes: usize,
    /// Complete typed component grant; includes Io peak and scratch above.
    /// An alternative grouping, never an additional additive allocation row.
    pub typed_source_grant_bytes: Option<usize>,
    pub callback_allocated: bool,
    pub capture_allocated: bool,
    pub native_owner_acquired: bool,
    pub actual_codec: Option<u32>,
    /// Deliberately false until matched private codec/demux/control owner rows
    /// are joined. Ownership admission must not masquerade as complete RAM proof.
    pub native_allocation_total_complete: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub serial: u64,
    pub native_id: u64,
    pub kind: Kind,
    pub phase: Phase,
    pub quote: Quote,
}
#[derive(Default)]
struct Ledger {
    next: u64,
    active: Option<Snapshot>,
    poisoned: bool,
}
pub(crate) struct Gate {
    ledger: Mutex<Ledger>,
}
impl Gate {
    pub(crate) const fn new() -> Self {
        Self {
            ledger: Mutex::new(Ledger {
                next: 0,
                active: None,
                poisoned: false,
            }),
        }
    }
    #[cfg(test)]
    fn reserve(&self, kind: Kind, host: HostLayout) -> Result<Reservation<'_>, Error> {
        self.reserve_using(kind, host, OwnerGeometry::legacy())
    }
    fn reserve_using(
        &self,
        kind: Kind,
        host: HostLayout,
        geometry: OwnerGeometry,
    ) -> Result<Reservation<'_>, Error> {
        let callback = host
            .callback_box_bytes
            .checked_add(host.source_owned_path_bytes)
            .ok_or(Error::Overflow)?;
        let capture = if kind == Kind::Ogg {
            opus_model::MAX_PAGE + opus_model::BITMAP_BYTES
        } else {
            0
        };
        // Stored callback/origin/close errors plus one serial native diagnostic
        // and formatting temporary.512 Unicode chars and2048 lossy input bytes
        // are independent bounds; this is requested growth headroom, not RSS.
        let diagnostic = 3 * 4096 + 8192 + 16384;
        callback
            .checked_add(capture)
            .and_then(|n| n.checked_add(diagnostic))
            .and_then(|n| n.checked_add(128))
            .ok_or(Error::Overflow)?;
        let guarded_wv = kind == Kind::WavPack && geometry.guarded_wv();
        let probes = if kind == Kind::Mp4 && !geometry.selected_mov_only()
            || (kind == Kind::WavPack && !guarded_wv)
        {
            32
        } else {
            0
        };
        let mut frames = if matches!(kind,Kind::Mp4|Kind::Adts)&&geometry.mov_pcm_grant().is_some(){FrameReservation::owned_mov_audio()}else if kind==Kind::Flac&&geometry.flac_pcm_grant().is_some(){FrameReservation::owned_flac()}else if guarded_wv && geometry.wv_150000() {
            if geometry.matched_pool_controls(){FrameReservation::guarded_wv150000_pool112()}else{FrameReservation::guarded_wv150000()}
        } else if guarded_wv {
            FrameReservation::guarded_wv()
        } else {
            FrameReservation::legacy()
        };
        let adapter_opus_pool_grant_bytes_v1=if kind==Kind::Ogg{geometry.opus_pool_grant()}else{None};
        if adapter_opus_pool_grant_bytes_v1.is_some(){if !frames.selected(3,0){return Err(Error::Identity);}}
        let adapter_wavpack_block_grant_bytes_v1=if kind==Kind::WavPack{geometry.wavpack_block_grant()}else{None};
        if adapter_wavpack_block_grant_bytes_v1.is_some(){frames.transfer_wavpack_blocks().ok_or(Error::Identity)?;}
        let adapter_wavpack_table_grant_bytes_v1=if kind==Kind::WavPack{geometry.wavpack_table_grant()}else{None};
        if adapter_wavpack_table_grant_bytes_v1.is_some(){frames.transfer_wavpack_table().ok_or(Error::Identity)?;}
        let adapter_wavpack_pcm_grant_bytes_v1=if kind==Kind::WavPack{geometry.wavpack_pcm_grant()}else{None};
        if adapter_wavpack_pcm_grant_bytes_v1.is_some(){frames.transfer_wavpack_pcm().ok_or(Error::Identity)?;}
        let adapter_wavpack_pcm_controls_grant_bytes_v1=if kind==Kind::WavPack{geometry.wavpack_controls_grant()}else{None};
        if adapter_wavpack_pcm_controls_grant_bytes_v1.is_some(){frames.transfer_wavpack_controls().ok_or(Error::Identity)?;}
        let adapter_wavpack_framepool_grant_bytes_v1=if kind==Kind::WavPack{geometry.wavpack_framepool_grant()}else{None};
        if adapter_wavpack_framepool_grant_bytes_v1.is_some(){frames.transfer_wavpack_framepool().ok_or(Error::Identity)?;}
        let adapter_wavpack_arrays_grant_bytes_v1=if kind==Kind::WavPack{geometry.wavpack_arrays_grant()}else{None};
        if adapter_wavpack_arrays_grant_bytes_v1.is_some(){frames.transfer_wavpack_arrays().ok_or(Error::Identity)?;}
        let adapter_flac_framepool_grant_bytes_v1=if kind==Kind::Flac{geometry.flac_framepool_grant()}else{None};
        // Legacy FLAC frames quote payload plus AVFrame/Packet only, not FramePool.
        // This new containing allocation adds its own bounded grant; PCM stays separate.
        let adapter_flac_pcm_grant_bytes_v1=if kind==Kind::Flac{geometry.flac_pcm_grant()}else{None};
        let adapter_flac_controls_grant_bytes_v1=if kind==Kind::Flac{geometry.flac_controls_grant()}else{None};
        let mov=matches!(kind,Kind::Mp4|Kind::Adts);
        let adapter_mov_framepool_grant_bytes_v1=if mov{geometry.mov_framepool_grant()}else{None};
        let adapter_mov_pcm_grant_bytes_v1=if mov{geometry.mov_pcm_grant()}else{None};
        let adapter_mov_controls_grant_bytes_v1=if mov{geometry.mov_controls_grant()}else{None};
        let adapter_mov_index_grant_bytes_v1=geometry.mov_index_grant(kind==Kind::Mp4);
        let adapter_demux_tables_grant_bytes_v1=geometry.demux_tables_grant(kind==Kind::Mp4);
        let adapter_stream_objects_grant_bytes_v1=geometry.stream_objects_grant();
        let adapter_format_private_grant_bytes_v1=geometry.format_private_grant(kind);
        let adapter_mov_stream_private_grant_bytes_v1=geometry.mov_stream_private_grant(kind);
        let adapter_frame_roots=geometry.adapter_frame_roots();
        if adapter_frame_roots.is_some() { frames.transfer_adapter_root().ok_or(Error::Overflow)?; }
        if let FrameReservation::GuardedWv(parts) = frames {
            parts
                .frame_context_packet_controls_peak()
                .ok_or(Error::Overflow)?;
        }
        let opus_upper = if kind == Kind::Ogg {
            Some(
                usize::try_from(
                    opus_model::Header {
                        version: 1,
                        channels: 1,
                        family: 1,
                        streams: 255,
                        coupled: 0,
                        mapping: [255; 8],
                        pre_skip: 0,
                        gain: 0,
                        packet_bytes: 22,
                    }
                    .state_bytes(),
                )
                .map_err(|_| Error::Overflow)?,
            )
        } else {
            None
        };
        let mut joined_codec_components = components::KnownComponents::all_available();
        let tx=geometry.aac_tx_grants();
        let selected_tx=matches!(kind,Kind::Mp4|Kind::Adts).then_some(tx).flatten();
        if tx.is_some(){joined_codec_components.aac_lc_transform_constructor_peak_upper=0;joined_codec_components.aac_lc_retained_tx_capacity_upper=0;joined_codec_components.tx_context_control=320;}
        let adapter_codec_private_grant_bytes_v1=geometry.codec_private_requests().and_then(|v|match kind{Kind::Mp4=>Some(v[0].max(v[1])),Kind::Adts=>Some(v[0]),Kind::Flac=>Some(v[2]),Kind::WavPack=>Some(v[3]),Kind::Ogg=>None});
        if geometry.codec_private_requests().is_some(){
            // Transfer the selected AAC containing request out of the residual
            // component view. The adapter grant owns it once, including MOV's alternative.
            joined_codec_components.aac_context=0;
        }
        let adapter_aac_elements_grant_bytes_v1=if matches!(kind,Kind::Mp4|Kind::Adts){geometry.aac_element_grant()}else{None};
        if geometry.aac_element_grant().is_some(){
            joined_codec_components.aac_extended_elements=0;
        }
        let adapter_alac_scratch_grant_bytes_v1=if kind==Kind::Mp4{geometry.alac_scratch_grant()}else{None};
        if geometry.alac_scratch_grant().is_some(){joined_codec_components.alac_scratch=0;}
        let adapter_flac_scratch_grant_bytes_v1=if kind==Kind::Flac{geometry.flac_scratch_grant()}else{None};
        if geometry.flac_scratch_grant().is_some(){joined_codec_components.flac_fast_scratch=0;}
        if geometry.wavpack_block_grant().is_some(){joined_codec_components.wavpack_block_control=0;}
        joined_codec_components.recompute_requested_alternative_maximum();
        let mut native_ogg_buffers = if kind == Kind::Ogg {
            Some(geometry::OggBuffers::matched().ok_or(Error::Overflow)?)
        } else {
            None
        };
        if geometry.avio_buffer_grant().is_some() {
            if let Some(b)=native_ogg_buffers.as_mut(){b.avio_retained_requested=0;b.avio_move_peak_requested=0;}
        }
        let joined_probe_components_upper_bytes = joined_codec_components
            .maximum_joined_codec_components
            .checked_mul(probes)
            .ok_or(Error::Overflow)?;
        let native_fixed_control_requested_upper = if geometry.matched_r3_fixed_controls() {
            Some(
                fixed_controls::FixedControls::with_roots(kind,probes,geometry.common_decoder_grant().unwrap_or(208),geometry.format_root_grant().unwrap_or(592))
                    .and_then(|mut controls| {
                        if geometry.avio_context_grant().is_some() { controls.custom_io = 0; }
                        if geometry.format_root_grant().is_some(){controls.format_and_internal_packets-=geometry.format_root_grant().unwrap();}
                        if let Some(bytes)=geometry.format_packet_grant(){controls.format_and_internal_packets=controls.format_and_internal_packets.checked_sub(bytes)?;}
                        if geometry.codec_root_grant().is_some(){controls.selected_codec_common-=864;}
                        if let Some(d)=geometry.common_decoder_grant(){controls.selected_codec_common=controls.selected_codec_common.checked_sub(d)?;}
                        if let Some(rows)=geometry.common_child_grants(){for row in rows{controls.selected_codec_common=controls.selected_codec_common.checked_sub(row)?;}}
                        if geometry.mov_stream_private_grant(kind).is_some(){controls.mov_stream_private=controls.mov_stream_private.checked_sub(32*1656)?;}
                        if let Some(n)=geometry.format_private_grant(kind){controls.format_private=controls.format_private.checked_sub(n-48)?;}
                        if kind==Kind::Ogg && geometry.ogg_control_grant().is_some(){controls.format_private=controls.format_private.checked_sub(40)?;}
                        if geometry.stream_objects_grant().is_some(){controls.stream_roots_and_pointer_move=controls.stream_roots_and_pointer_move.checked_sub(32*(864+176+864+104))?;}
                        if geometry.demux_tables_grant(kind==Kind::Mp4).is_some(){controls.stream_roots_and_pointer_move=controls.stream_roots_and_pointer_move.checked_sub(504)?;}
                        controls.requested_upper()
                    })
                    .ok_or(Error::Overflow)?,
            )
        } else {
            None
        };
        let quote = Quote {
            host_callback_and_path_bytes: callback,
            host_capture_reserved_bytes: capture,
            host_diagnostic_reservation_bytes: diagnostic,
            host_hash_string_reserved_bytes: if kind == Kind::Ogg { 128 } else { 0 },
            native_preflight_payload_bytes: if kind == Kind::Ogg { 32768 } else { 0 },
            native_avio_payload_bytes: if geometry.avio_buffer_grant().is_some(){0}else{native_ogg_buffers
                .map_or(32768, |b| b.avio_move_peak_requested)},
            native_ogg_buffers,
            native_selected_packet_payload_limit: 4 * 1024 * 1024,
            // Reserve the widest host representation and known speaker catalog
            // before facts exist. Refine only after actual selected facts.
            frames,
            adapter_frame_roots,
            adapter_md5_source_grant_bytes:if kind==Kind::Flac {geometry.md5_source_grant()}else{None},
            adapter_avio_context_grant_bytes: geometry.avio_context_grant(),
            adapter_avio_buffer_grant_bytes: geometry.avio_buffer_grant(),
            adapter_format_root_grant_bytes: geometry.format_root_grant(),
            adapter_format_packet_grant_bytes_v1: geometry.format_packet_grant(),
            adapter_packet_payload_grant_bytes_v1:if kind==Kind::Ogg{geometry.packet_grant()}else{None},
            adapter_ogg_assembly_grant_bytes_v1:if kind==Kind::Ogg{geometry.ogg_assembly_grant()}else{None},
            adapter_ogg_control_grant_bytes_v1:if kind==Kind::Ogg{geometry.ogg_control_grant()}else{None},
            adapter_codec_root_grant_bytes: geometry.codec_root_grant(),
            adapter_codec_private_grant_bytes_v1,
            adapter_aac_elements_grant_bytes_v1,
            adapter_aac_tx_grant_bytes_v2:selected_tx.map(|v|v[0]),
            adapter_aac_tx_metadata_bytes_v2:selected_tx.map(|v|v[1]),
            adapter_alac_scratch_grant_bytes_v1,
            adapter_flac_scratch_grant_bytes_v1,
            adapter_wavpack_block_grant_bytes_v1,
            adapter_wavpack_table_grant_bytes_v1,
            adapter_wavpack_pcm_grant_bytes_v1,
            adapter_wavpack_pcm_controls_grant_bytes_v1,
            adapter_wavpack_framepool_grant_bytes_v1,
            adapter_flac_framepool_grant_bytes_v1,
            adapter_mov_index_grant_bytes_v1,
            adapter_demux_tables_grant_bytes_v1,
            adapter_stream_objects_grant_bytes_v1,
            adapter_format_private_grant_bytes_v1,
            adapter_format_default_grant_bytes_v1:geometry.format_default_grant(),
            adapter_format_url_grant_bytes_v1:geometry.format_url_grant(),
            adapter_mov_stream_private_grant_bytes_v1,
            adapter_mov_framepool_grant_bytes_v1,
            adapter_mov_pcm_grant_bytes_v1,
            adapter_mov_controls_grant_bytes_v1,
            adapter_flac_pcm_grant_bytes_v1,
            adapter_flac_controls_grant_bytes_v1,
            adapter_wavpack_arrays_grant_bytes_v1,
            adapter_common_decoder_grant_bytes_v1: geometry.common_decoder_grant(),
            adapter_common_frame_packet_grants_bytes_v1: geometry.common_child_grants(),
            adapter_opus_pool_grant_bytes_v1,
            native_fixed_control_requested_upper,
            native_probe_codec_slots_reserved: probes,
            native_selected_component_phase_upper: if kind == Kind::Mp4
                && geometry.selected_mov_only()
            {
                Some(
                    joined_codec_components
                        .selected_lc_requested_component_peak_upper()
                        .max(
                            joined_codec_components
                                .alac_scratch
                                .checked_add(152)
                                .ok_or(Error::Overflow)?,
                        ),
                )
            } else {
                None
            },
            opus_state_witness_upper_bytes: if geometry.opus_state_grant().is_some(){None}else{opus_upper},
            adapter_opus_state_grant_bytes: if kind==Kind::Ogg{geometry.opus_state_grant()}else{None},
            adapter_opus_control_grant_bytes: if kind==Kind::Ogg && geometry.opus_state_grant().is_some(){Some(56)}else{None},
            opus_decode_stack_payload_bytes: if kind == Kind::Ogg { 46080 } else { 0 },
            alac_probe_scratch_component_upper_bytes: if kind == Kind::Mp4 && probes != 0 {
                Some(probes.checked_mul(50_331_520).ok_or(Error::Overflow)?)
            } else {
                None
            },
            joined_codec_components,
            joined_probe_components_upper_bytes,
            native_rust_session_backing_reserved_bytes: geometry.rust_session_backing(),
            native_io_peak_reserved_bytes: geometry.io_reconstruction_peak(),
            adapter_process_static_bytes: geometry.adapter_static_controls(),
            typed_source_grant_bytes: geometry.typed_source_grant(),
            callback_allocated: false,
            capture_allocated: false,
            native_owner_acquired: false,
            actual_codec: None,
            native_allocation_total_complete: false,
        };
        let mut ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
        if ledger.poisoned {
            return Err(Error::Poisoned);
        }
        if ledger.active.is_some() {
            return Err(Error::Busy);
        }
        let serial = ledger.next.checked_add(1).ok_or(Error::Overflow)?;
        ledger.next = serial;
        ledger.active = Some(Snapshot {
            serial,
            native_id: 0,
            kind,
            phase: Phase::Provisional,
            quote,
        });
        Ok(Reservation { gate: self, serial })
    }
    pub(crate) fn snapshot(&self) -> Option<Snapshot> {
        self.ledger.lock().unwrap_or_else(|e| e.into_inner()).active
    }
}
static GLOBAL: Gate = Gate::new();
#[cfg(test)]
application_reservation_tests! {
    static GLOBAL_TEST_LOCK: Mutex<()> = Mutex::new(());
}
pub(crate) const STATIC_LEDGER_BYTES: usize = std::mem::size_of::<Gate>();
pub(crate) struct Reservation<'a> {
    gate: &'a Gate,
    serial: u64,
}
impl Reservation<'static> {
    pub(crate) fn reserve(
        kind: Kind,
        host: HostLayout,
        geometry: OwnerGeometry,
    ) -> Result<Self, Error> {
        GLOBAL.reserve_using(kind, host, geometry)
    }
    #[cfg(test)]
    pub(crate) fn for_geometry_control(
        gate: &'static Gate,
        kind: Kind,
        host: HostLayout,
        geometry: OwnerGeometry,
    ) -> Result<Self, Error> {
        gate.reserve_using(kind, host, geometry)
    }
    #[cfg(test)]
    pub(crate) fn for_control(
        gate: &'static Gate,
        kind: Kind,
        host: HostLayout,
    ) -> Result<Self, Error> {
        gate.reserve(kind, host)
    }
}
pub(crate) fn snapshot() -> Option<Snapshot> {
    GLOBAL.snapshot()
}
impl<'a> Reservation<'a> {
    fn update(&mut self, f: impl FnOnce(&mut Snapshot) -> Result<(), Error>) -> Result<(), Error> {
        let mut ledger = self.gate.ledger.lock().unwrap_or_else(|e| e.into_inner());
        let current = ledger
            .active
            .as_mut()
            .filter(|s| s.serial == self.serial)
            .ok_or(Error::Identity)?;
        let mut next = *current;
        f(&mut next)?;
        *current = next;
        Ok(())
    }
    pub(crate) fn callback_allocated(&mut self) -> Result<(), Error> {
        self.update(|s| {
            if s.phase != Phase::Provisional {
                return Err(Error::Phase);
            };
            s.quote.callback_allocated = true;
            Ok(())
        })
    }
    pub(crate) fn native_opened(&mut self, id: u64) -> Result<(), Error> {
        self.update(|s| {
            if s.phase != Phase::Provisional || id == 0 {
                return Err(Error::Identity);
            };
            s.native_id = id;
            s.phase = Phase::LazyOwner;
            s.quote.native_owner_acquired = true;
            Ok(())
        })
    }
    pub(crate) fn capture_allocated(&mut self) -> Result<(), Error> {
        self.update(|s| {
            if s.kind != Kind::Ogg || s.phase != Phase::LazyOwner {
                return Err(Error::Phase);
            };
            s.quote.capture_allocated = true;
            Ok(())
        })
    }
    pub(crate) fn begin_initialization(&mut self) -> Result<(), Error> {
        self.update(|s| {
            if s.phase != Phase::LazyOwner {
                return Err(Error::Phase);
            };
            s.phase = Phase::Initializing;
            Ok(())
        })
    }
    pub(crate) fn selected(
        &mut self,
        codec: u32,
        channels: usize,
        width: usize,
    ) -> Result<(), Error> {
        self.update(|s| {
            if !matches!(
                s.phase,
                Phase::Initializing | Phase::Reading | Phase::OriginSeek | Phase::IndexedSeek
            ) {
                return Err(Error::Phase);
            }
            if channels == 0 || channels > 18 || !matches!(width, 4 | 8) {
                return Err(Error::Identity);
            }
            let frames: usize = if s.kind == Kind::Ogg { 5760 } else { 65536 };
            let bytes = frames
                .checked_mul(channels)
                .and_then(|n| n.checked_mul(width))
                .ok_or(Error::Overflow)?;
            if s.quote.adapter_opus_pool_grant_bytes_v1.is_some() && (codec!=3||channels>8){return Err(Error::Identity);}
            if !s.quote.frames.selected(codec, if s.quote.adapter_opus_pool_grant_bytes_v1.is_some(){0}else{bytes}) {
                return Err(Error::Identity);
            }
            s.quote.actual_codec = Some(codec);
            s.phase = Phase::Selected;
            Ok(())
        })
    }
    pub(crate) fn begin_read(&mut self) -> Result<(), Error> {
        self.update(|s| {
            if s.phase != Phase::Selected {
                return Err(Error::Phase);
            };
            s.phase = Phase::Reading;
            Ok(())
        })
    }
    pub(crate) fn read_scope(&mut self) -> Result<Operation<'a>, Error> {
        self.begin_read()?;
        Ok(Operation {
            gate: self.gate,
            serial: self.serial,
            phase: Phase::Reading,
        })
    }
    pub(crate) fn seek_scope(&mut self, origin: bool) -> Result<Operation<'a>, Error> {
        let origin = self.effective_seek_reconstruction(origin)?;
        self.begin_seek(origin)?;
        Ok(Operation {
            gate: self.gate,
            serial: self.serial,
            phase: if origin {
                Phase::OriginSeek
            } else {
                Phase::IndexedSeek
            },
        })
    }
    pub(crate) fn begin_seek(&mut self, origin: bool) -> Result<(), Error> {
        let origin = self.effective_seek_reconstruction(origin)?;
        self.begin_seek_phase(
            origin,
            if origin {
                Phase::OriginSeek
            } else {
                Phase::IndexedSeek
            },
        )
    }
    fn effective_seek_reconstruction(&self, origin: bool) -> Result<bool, Error> {
        let current = self
            .gate
            .snapshot()
            .filter(|s| s.serial == self.serial)
            .ok_or(Error::Identity)?;
        Ok(origin || current.quote.frames.all_seeks_reconstruct())
    }
    pub(crate) fn end_seek_scope(&mut self) -> Result<Operation<'a>, Error> {
        self.begin_seek_phase(true, Phase::EndSeek)?;
        Ok(Operation {
            gate: self.gate,
            serial: self.serial,
            phase: Phase::EndSeek,
        })
    }
    fn begin_seek_phase(&mut self, reconstructs: bool, phase: Phase) -> Result<(), Error> {
        self.update(|s| {
            if s.phase != Phase::Selected {
                return Err(Error::Phase);
            }
            if reconstructs {
                if let Some(roots)=s.quote.adapter_frame_roots.as_mut() { roots.reserve_origin(); }
                s.quote
                    .frames
                    .reserve_origin(if s.quote.adapter_packet_payload_grant_bytes_v1.is_some(){0}else{s.quote.native_selected_packet_payload_limit})
                    .ok_or(Error::Overflow)?;
            }
            // Keep original reconstruction headroom through later failures or
            // indexed requests. Only actual native destruction returns it.
            s.phase = phase;
            Ok(())
        })
    }
    pub(crate) fn begin_close(&mut self) -> Result<(), Error> {
        self.update(|s| {
            if s.phase == Phase::NativeClosed || s.phase == Phase::Poisoned {
                return Err(Error::Phase);
            };
            s.phase = Phase::Closing;
            Ok(())
        })
    }
    pub(crate) fn native_closed(&mut self, id: u64) -> Result<(), Error> {
        #[cfg(test)]
        if S1A_FAIL_NATIVE_CLOSED.with(|v| v.replace(false)) {
            return Err(Error::Identity);
        }

        self.update(|s| {
            if s.phase != Phase::Closing || id == 0 || id != s.native_id {
                return Err(Error::Identity);
            };
            s.native_id = 0;
            s.phase = Phase::NativeClosed;
            s.quote.native_owner_acquired = false;
            Ok(())
        })
    }
    pub(crate) fn pin_failed_close(&mut self) {
        let mut ledger = self.gate.ledger.lock().unwrap_or_else(|e| e.into_inner());
        ledger.poisoned = true;
        if let Some(s) = ledger.active.as_mut().filter(|s| s.serial == self.serial) {
            s.phase = Phase::Poisoned;
        }
    }
}
/// Owns no callback borrow across FFI: the original read callback reborrows it.
/// Returning from an operation changes phase only, never native lifetime truth.
pub(crate) struct Operation<'a> {
    gate: &'a Gate,
    serial: u64,
    phase: Phase,
}
impl Drop for Operation<'_> {
    fn drop(&mut self) {
        let mut ledger = self.gate.ledger.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = ledger.active.as_mut().filter(|s| s.serial == self.serial)
            && s.phase == self.phase
        {
            s.phase = Phase::Selected;
        }
    }
}
impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut ledger = self.gate.ledger.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(current) = ledger.active.filter(|s| s.serial == self.serial) {
            if matches!(current.phase, Phase::Provisional | Phase::NativeClosed) && !ledger.poisoned
            {
                ledger.active = None;
            } else {
                // Caller must pin the entire callback on failed/uncertain close.
                // Never make a second native owner available on mere scope exit.
                ledger.poisoned = true;
                ledger.active.as_mut().unwrap().phase = Phase::Poisoned;
            }
        }
    }
}

#[cfg(test)]
mod controls {
    use super::*;
    fn host() -> HostLayout {
        HostLayout {
            callback_box_bytes: 512,
            source_owned_path_bytes: 384,
        }
    }
    #[test]
    fn reserve_before_callback_refuses_second_provisional_without_construction() {
        let gate = Gate::new();
        let mut first = gate.reserve(Kind::Ogg, host()).unwrap();
        assert_eq!(gate.snapshot().unwrap().phase, Phase::Provisional);
        assert!(!gate.snapshot().unwrap().quote.callback_allocated);
        assert!(matches!(gate.reserve(Kind::Mp4, host()), Err(Error::Busy)));
        first.callback_allocated().unwrap();
        drop(first);
        assert!(gate.snapshot().is_none());
    }
    #[test]
    fn close_request_and_foreign_ack_do_not_return_original_capacity() {
        let gate = Gate::new();
        let mut token = gate.reserve(Kind::Flac, host()).unwrap();
        token.native_opened(19).unwrap();
        token.begin_initialization().unwrap();
        token.selected(6, 2, 4).unwrap();
        token.begin_close().unwrap();
        assert!(matches!(gate.reserve(Kind::Flac, host()), Err(Error::Busy)));
        let before = gate.snapshot();
        assert_eq!(token.native_closed(20), Err(Error::Identity));
        assert_eq!(gate.snapshot(), before);
        token.native_closed(19).unwrap();
        assert!(gate.snapshot().is_some());
        drop(token);
        assert!(gate.snapshot().is_none());
    }
    #[test]
    fn closed_native_keeps_host_capture_until_original_callback_drop() {
        let gate = Gate::new();
        let mut token = gate.reserve(Kind::Ogg, host()).unwrap();
        token.callback_allocated().unwrap();
        token.native_opened(1).unwrap();
        token.capture_allocated().unwrap();
        token.begin_initialization().unwrap();
        token.selected(3, 2, 4).unwrap();
        token.begin_close().unwrap();
        token.native_closed(1).unwrap();
        let s = gate.snapshot().unwrap();
        assert!(s.quote.capture_allocated && !s.quote.native_owner_acquired);
        assert_eq!(s.quote.host_capture_reserved_bytes, 73471);
        drop(token);
        assert!(gate.snapshot().is_none());
    }
    #[test]
    fn failed_close_pins_the_same_owner_and_does_not_reopen_on_drop() {
        let gate = Gate::new();
        let mut token = gate.reserve(Kind::Mp4, host()).unwrap();
        token.native_opened(8).unwrap();
        token.pin_failed_close();
        let serial = gate.snapshot().unwrap().serial;
        drop(token);
        assert_eq!(gate.snapshot().unwrap().serial, serial);
        assert_eq!(gate.snapshot().unwrap().phase, Phase::Poisoned);
        assert!(matches!(
            gate.reserve(Kind::Flac, host()),
            Err(Error::Poisoned)
        ));
    }
    #[test]
    fn origin_seek_reserves_old_frame_packet_and_reuses_original_slot() {
        let gate = Gate::new();
        let mut token = gate.reserve(Kind::Ogg, host()).unwrap();
        token.native_opened(1).unwrap();
        token.begin_initialization().unwrap();
        token.selected(3, 2, 4).unwrap();
        let serial = gate.snapshot().unwrap().serial;
        token.begin_seek(true).unwrap();
        assert_eq!(
            gate.snapshot()
                .unwrap()
                .quote
                .frames
                .legacy_parts()
                .unwrap()
                .residual_payload,
            46080 + 4 * 1024 * 1024
        );
        token.selected(3, 2, 4).unwrap();
        token.begin_read().unwrap();
        token.selected(3, 2, 4).unwrap();
        assert_eq!(gate.snapshot().unwrap().serial, serial);
        token.begin_close().unwrap();
        token.native_closed(1).unwrap();
        drop(token);
    }
    #[test]
    fn first_end_reconstruction_reserves_residual_before_operation_and_retains_it_after_return() {
        let gate = Gate::new();
        let mut token = gate.reserve(Kind::Mp4, host()).unwrap();
        token.native_opened(17).unwrap();
        token.begin_initialization().unwrap();
        token.selected(1, 2, 8).unwrap();
        let before = gate.snapshot().unwrap();
        assert_eq!(
            before.quote.frames.legacy_parts().unwrap().residual_payload,
            0
        );
        let operation = token.end_seek_scope().unwrap();
        let active = gate.snapshot().unwrap();
        assert_eq!(active.serial, before.serial);
        assert_eq!(active.phase, Phase::EndSeek);
        let expected = 65536 * 2 * 8 + 4 * 1024 * 1024;
        assert_eq!(
            active.quote.frames.legacy_parts().unwrap().residual_payload,
            expected
        );
        assert_eq!(
            active
                .quote
                .frames
                .legacy_parts()
                .unwrap()
                .residual_wrappers,
            520
        );
        drop(operation);
        let returned = gate.snapshot().unwrap();
        assert_eq!(returned.phase, Phase::Selected);
        assert_eq!(
            returned
                .quote
                .frames
                .legacy_parts()
                .unwrap()
                .residual_payload,
            expected
        );
        token.begin_seek(false).unwrap();
        token.selected(1, 2, 8).unwrap();
        assert_eq!(
            gate.snapshot()
                .unwrap()
                .quote
                .frames
                .legacy_parts()
                .unwrap()
                .residual_payload,
            expected
        );
        assert!(matches!(gate.reserve(Kind::Mp4, host()), Err(Error::Busy)));
        token.begin_close().unwrap();
        token.native_closed(17).unwrap();
        drop(token);
        assert!(gate.snapshot().is_none());
    }
    #[test]
    fn matched_components_are_distinct_from_complete_native_total() {
        let gate = Gate::new();
        let token = gate.reserve(Kind::Mp4, host()).unwrap();
        let q = gate.snapshot().unwrap().quote;
        assert_eq!(q.native_probe_codec_slots_reserved, 32);
        assert_eq!(q.native_rust_session_backing_reserved_bytes, 936);
        assert_eq!(q.frames.legacy_parts().unwrap().residual_wrappers, 520);
        assert_eq!(q.native_io_peak_reserved_bytes, 1264);
        assert_eq!(q.joined_probe_components_upper_bytes, 4_543_044_608);
        assert_eq!(
            q.alac_probe_scratch_component_upper_bytes,
            Some(1_610_608_640)
        );
        assert!(!q.native_allocation_total_complete);
        drop(token);
        let token = gate.reserve(Kind::Ogg, host()).unwrap();
        let q = gate.snapshot().unwrap().quote;
        assert_eq!(q.opus_state_witness_upper_bytes, Some(4_710_632));
        assert_eq!(q.native_preflight_payload_bytes, 32768);
        assert_eq!(q.native_avio_payload_bytes, 130842);
        drop(token);
    }
    #[test]
    fn checked_reservation_overflow_does_not_claim_a_slot() {
        let gate = Gate::new();
        assert!(matches!(
            gate.reserve(
                Kind::Adts,
                HostLayout {
                    callback_box_bytes: usize::MAX,
                    source_owned_path_bytes: 1
                }
            ),
            Err(Error::Overflow)
        ));
        assert!(gate.snapshot().is_none());
        let token = gate.reserve(Kind::Adts, host()).unwrap();
        drop(token);
    }
    #[test]
    fn an_unconfirmed_acquired_scope_cannot_fake_cleanup_by_dropping() {
        let gate = Gate::new();
        let mut token = gate.reserve(Kind::WavPack, host()).unwrap();
        token.native_opened(99).unwrap();
        drop(token);
        assert_eq!(gate.snapshot().unwrap().phase, Phase::Poisoned);
        assert!(matches!(
            gate.reserve(Kind::WavPack, host()),
            Err(Error::Poisoned)
        ));
    }
    #[test]
    fn operation_return_keeps_same_owner_and_never_releases_capacity() {
        let gate = Gate::new();
        let mut token = gate.reserve(Kind::Flac, host()).unwrap();
        token.native_opened(91).unwrap();
        token.begin_initialization().unwrap();
        token.selected(6, 8, 8).unwrap();
        let serial = gate.snapshot().unwrap().serial;
        {
            let _read = token.read_scope().unwrap();
            assert_eq!(gate.snapshot().unwrap().phase, Phase::Reading);
        }
        assert_eq!(gate.snapshot().unwrap().phase, Phase::Selected);
        {
            let _seek = token.seek_scope(true).unwrap();
            assert_eq!(gate.snapshot().unwrap().phase, Phase::OriginSeek);
        }
        let returned = gate.snapshot().unwrap();
        assert_eq!(returned.serial, serial);
        assert_eq!(returned.phase, Phase::Selected);
        assert_eq!(
            returned
                .quote
                .frames
                .legacy_parts()
                .unwrap()
                .residual_payload,
            65536 * 8 * 8 + 4 * 1024 * 1024
        );
        {
            let _indexed = token.seek_scope(false).unwrap();
            assert_eq!(
                gate.snapshot()
                    .unwrap()
                    .quote
                    .frames
                    .legacy_parts()
                    .unwrap()
                    .residual_payload,
                returned
                    .quote
                    .frames
                    .legacy_parts()
                    .unwrap()
                    .residual_payload
            );
        }
        assert!(matches!(gate.reserve(Kind::Flac, host()), Err(Error::Busy)));
        token.begin_close().unwrap();
        token.native_closed(91).unwrap();
        drop(token);
        assert!(gate.snapshot().is_none());
    }
}

#[cfg(test)]
mod guarded_geometry_controls {
    use super::*;
    #[test]
    fn r80_fixed_control_and_measured_session_quote_precedes_callback_and_survives_seek() {
        let gate = Gate::new();
        let mut token = gate
            .reserve_using(
                Kind::WavPack,
                host(),
                OwnerGeometry::r80_aac_alac_wv18_150000(),
            )
            .unwrap();
        let first = gate.snapshot().unwrap();
        assert_eq!(first.phase, Phase::Provisional);
        assert!(!first.quote.callback_allocated);
        assert_eq!(first.quote.native_rust_session_backing_reserved_bytes, 1400);
        assert_eq!(first.quote.native_io_peak_reserved_bytes, 1856);
        assert_eq!(
            first.quote.native_fixed_control_requested_upper,
            Some(67744)
        );
        assert!(!first.quote.native_allocation_total_complete);
        token.callback_allocated().unwrap();
        token.native_opened(80).unwrap();
        token.begin_initialization().unwrap();
        token.selected(4, 18, 4).unwrap();
        token.begin_seek(false).unwrap();
        let current = gate.snapshot().unwrap();
        assert_eq!(current.serial, first.serial);
        assert_eq!(
            current.quote.native_fixed_control_requested_upper,
            first.quote.native_fixed_control_requested_upper
        );
        let FrameReservation::GuardedWv(frame) = current.quote.frames else {
            panic!()
        };
        assert_eq!(frame.frame_context_packet_controls_peak(), Some(22842856));
        token.selected(4, 18, 4).unwrap();
        token.begin_close().unwrap();
        token.native_closed(80).unwrap();
        assert!(gate.snapshot().is_some());
        drop(token);
        assert!(gate.snapshot().is_none());
    }

    #[test]
    fn r75_full_native_float_or_integer_frame_is_150000_aligned_planes_before_construction() {
        let gate = Gate::new();
        let token = gate
            .reserve_using(Kind::WavPack, host(), OwnerGeometry::r75_wv18_150000())
            .unwrap();
        let original = gate.snapshot().unwrap();
        assert_eq!(original.phase, Phase::Provisional);
        assert!(!original.quote.callback_allocated);
        assert!(original.quote.frames.legacy_parts().is_none());
        let FrameReservation::GuardedWv(parts) = original.quote.frames else {
            panic!()
        };
        assert_eq!(
            (parts.native_channels_bound, parts.native_samples_bound),
            (18, 150000)
        );
        // Independent matched-source plane/pool witness, not app ForceF64 width.
        assert_eq!(18 * 150000usize.div_ceil(32) * 32 * 4, 10_801_152);
        assert_eq!(parts.unit_requested, 10_805_008);
        assert_eq!(parts.fdec_and_pointer_growth_requested, 1_232_632);
        assert_eq!(parts.frame_context_packet_controls_peak(), Some(12_037_744));
        assert!(!original.quote.native_allocation_total_complete);
        drop(token);
    }
    #[test]
    fn r75_nonzero_indexed_intent_still_reserves_full_original_reconstruction_before_io() {
        let gate = Gate::new();
        let mut token = gate
            .reserve_using(Kind::WavPack, host(), OwnerGeometry::r75_wv18_150000())
            .unwrap();
        token.callback_allocated().unwrap();
        token.native_opened(75).unwrap();
        token.begin_initialization().unwrap();
        token.selected(4, 18, 4).unwrap();
        let serial = gate.snapshot().unwrap().serial;
        for _ in 0..3 {
            // A nonzero public seek is not an admission loophole. The typed
            // producer independently forces the original-owner overlap phase.
            let scope = token.seek_scope(false).unwrap();
            let original = gate.snapshot().unwrap();
            assert_eq!(original.serial, serial);
            assert_eq!(original.phase, Phase::OriginSeek);
            let FrameReservation::GuardedWv(parts) = original.quote.frames else {
                panic!()
            };
            assert!(parts.origin_reserved);
            assert_eq!(parts.old_packet_payload, 4 * 1024 * 1024);
            assert_eq!(parts.frame_context_packet_controls_peak(), Some(22_842_856));
            assert_eq!(original.quote.native_io_peak_reserved_bytes, 2 * 928);
            drop(scope);
            assert_eq!(gate.snapshot().unwrap().phase, Phase::Selected);
        }
        token.begin_close().unwrap();
        token.native_closed(75).unwrap();
        drop(token);
        assert!(gate.snapshot().is_none());
    }
    #[test]
    fn r73_original_control_backings_are_reserved_before_any_callback() {
        for kind in [Kind::Adts, Kind::Mp4, Kind::WavPack] {
            let gate = Gate::new();
            let original = gate
                .reserve_using(kind, host(), OwnerGeometry::r73_adts_guarded_wv18_65536())
                .unwrap();
            let before = gate.snapshot().unwrap();
            assert_eq!(before.phase, Phase::Provisional);
            assert!(!before.quote.callback_allocated);
            assert!(!before.quote.native_owner_acquired);
            // Independent actual R11 native C/Rust layout witness, including
            // original Arc headers; Decoder/PCE are already inside Session.
            assert_eq!(
                before.quote.native_rust_session_backing_reserved_bytes,
                24 + 16 + 1232
            );
            assert_eq!(before.quote.native_io_peak_reserved_bytes, 2 * 928);
            assert!(!before.quote.native_allocation_total_complete);
            if kind == Kind::WavPack {
                assert!(matches!(
                    before.quote.frames,
                    FrameReservation::GuardedWv(_)
                ));
            }
            drop(original);
            assert!(gate.snapshot().is_none());
            let legacy = gate
                .reserve_using(kind, host(), OwnerGeometry::guarded_wv18_65536())
                .unwrap();
            let before = gate.snapshot().unwrap();
            assert_eq!(before.quote.native_rust_session_backing_reserved_bytes, 936);
            assert_eq!(before.quote.native_io_peak_reserved_bytes, 2 * 632);
            drop(legacy);
        }
    }
    fn host() -> HostLayout {
        HostLayout {
            callback_box_bytes: 512,
            source_owned_path_bytes: 64,
        }
    }
    #[test]
    fn guarded_wv_geometry_is_reserved_before_callbacks_without_legacy_frame_double_count() {
        let gate = Gate::new();
        let token = gate
            .reserve_using(Kind::WavPack, host(), OwnerGeometry::guarded_wv18_65536())
            .unwrap();
        let snapshot = gate.snapshot().unwrap();
        assert_eq!(snapshot.phase, Phase::Provisional);
        assert!(!snapshot.quote.callback_allocated);
        assert!(!snapshot.quote.native_owner_acquired);
        assert_eq!(snapshot.quote.native_probe_codec_slots_reserved, 0);
        assert_eq!(snapshot.quote.joined_probe_components_upper_bytes, 0);
        assert!(snapshot.quote.frames.legacy_parts().is_none());
        let FrameReservation::GuardedWv(parts) = snapshot.quote.frames else {
            panic!()
        };
        assert_eq!(
            (parts.native_channels_bound, parts.native_samples_bound),
            (18, 65536)
        );
        assert_eq!(parts.unit_requested, 4_722_448);
        assert_eq!(parts.fdec_and_pointer_growth_requested, 1_232_632);
        assert_eq!(parts.frame_context_packet_controls_peak(), Some(5_955_184));
        assert!(matches!(
            gate.reserve(Kind::WavPack, host()),
            Err(Error::Busy)
        ));
        assert!(!snapshot.quote.native_allocation_total_complete);
        drop(token);
        assert!(gate.snapshot().is_none());
        let legacy = gate.reserve(Kind::WavPack, host()).unwrap();
        assert_eq!(
            gate.snapshot()
                .unwrap()
                .quote
                .native_probe_codec_slots_reserved,
            32
        );
        assert!(
            gate.snapshot()
                .unwrap()
                .quote
                .frames
                .legacy_parts()
                .is_some()
        );
        drop(legacy);
        let other = gate
            .reserve_using(Kind::Mp4, host(), OwnerGeometry::guarded_wv18_65536())
            .unwrap();
        assert_eq!(
            gate.snapshot()
                .unwrap()
                .quote
                .native_probe_codec_slots_reserved,
            32
        );
        assert!(
            gate.snapshot()
                .unwrap()
                .quote
                .frames
                .legacy_parts()
                .is_some()
        );
        drop(other);
    }
    #[test]
    fn guarded_wv_origin_phase_keeps_two_frame_envelopes_one_codec_and_original_owner() {
        let gate = Gate::new();
        let mut token = gate
            .reserve_using(Kind::WavPack, host(), OwnerGeometry::guarded_wv18_65536())
            .unwrap();
        token.callback_allocated().unwrap();
        token.native_opened(19).unwrap();
        token.begin_initialization().unwrap();
        assert_eq!(token.selected(2, 18, 8), Err(Error::Identity));
        assert_eq!(gate.snapshot().unwrap().phase, Phase::Initializing);
        token.selected(4, 18, 8).unwrap();
        let serial = gate.snapshot().unwrap().serial;
        token.begin_seek(true).unwrap();
        let FrameReservation::GuardedWv(parts) = gate.snapshot().unwrap().quote.frames else {
            panic!()
        };
        assert_eq!(parts.old_packet_payload, 4 * 1024 * 1024);
        assert_eq!(parts.frame_context_packet_controls_peak(), Some(10_677_736));
        assert!(parts.origin_reserved);
        token.selected(4, 18, 8).unwrap();
        token.begin_seek(false).unwrap();
        token.selected(4, 18, 8).unwrap();
        assert_eq!(
            gate.snapshot().unwrap().quote.frames,
            FrameReservation::GuardedWv(parts)
        );
        assert_eq!(gate.snapshot().unwrap().serial, serial);
        assert!(matches!(
            gate.reserve(Kind::WavPack, host()),
            Err(Error::Busy)
        ));
        token.begin_close().unwrap();
        token.native_closed(19).unwrap();
        assert!(gate.snapshot().is_some());
        drop(token);
        assert!(gate.snapshot().is_none());
    }
}

#[cfg(test)]
mod selected_mov_r84_controls {
    use super::*;
    #[test]
    fn selected_only_mov_reserves_one_constructor_before_callback_and_retains_unopened_roots() {
        let gate = Gate::new();
        let host = HostLayout {
            callback_box_bytes: 848,
            source_owned_path_bytes: 0,
        };
        let token = gate
            .reserve_using(
                Kind::Mp4,
                host,
                OwnerGeometry::r84_selected_mov_wv18_150000(),
            )
            .unwrap();
        let q = gate.snapshot().unwrap().quote;
        assert_eq!(q.native_probe_codec_slots_reserved, 0);
        assert_eq!(q.joined_probe_components_upper_bytes, 0);
        assert_eq!(q.alac_probe_scratch_component_upper_bytes, None);
        assert_eq!(q.native_selected_component_phase_upper, Some(209719254));
        assert_eq!(q.native_fixed_control_requested_upper, Some(121144));
        assert_eq!(q.native_rust_session_backing_reserved_bytes, 1400);
        assert_eq!(q.native_io_peak_reserved_bytes, 1856);
        assert!(
            !q.callback_allocated
                && !q.native_owner_acquired
                && !q.native_allocation_total_complete
        );
        drop(token);
        let old = gate
            .reserve_using(Kind::Mp4, host, OwnerGeometry::r80_aac_alac_wv18_150000())
            .unwrap();
        assert_eq!(
            gate.snapshot()
                .unwrap()
                .quote
                .native_probe_codec_slots_reserved,
            32
        );
        assert_eq!(
            gate.snapshot()
                .unwrap()
                .quote
                .native_selected_component_phase_upper,
            None
        );
        drop(old);
    }
}

#[cfg(test)]
mod selected_mov_wv_preservation_controls {
    use super::*;
    #[test]
    fn selected_mov_model_preserves_wv_preconstruction_and_every_seek_geometry() {
        let gate = Gate::new();
        let host = HostLayout {
            callback_box_bytes: 848,
            source_owned_path_bytes: 0,
        };
        let geometry = OwnerGeometry::r84_selected_mov_wv18_150000();
        assert!(
            geometry.guarded_wv() && geometry.wv_150000() && geometry.wv_all_seeks_reconstruct()
        );
        let mut token = gate.reserve_using(Kind::WavPack, host, geometry).unwrap();
        let initial = gate.snapshot().unwrap();
        assert_eq!(initial.quote.native_probe_codec_slots_reserved, 0);
        assert_eq!(initial.quote.joined_probe_components_upper_bytes, 0);
        assert!(initial.quote.frames.legacy_parts().is_none());
        let FrameReservation::GuardedWv(frame) = initial.quote.frames else {
            panic!("guarded native frame required")
        };
        assert_eq!(frame.native_samples_bound, 150000);
        token.callback_allocated().unwrap();
        token.native_opened(84).unwrap();
        token.begin_initialization().unwrap();
        token.selected(4, 18, 8).unwrap();
        token.begin_seek(false).unwrap();
        let current = gate.snapshot().unwrap();
        assert_eq!(current.serial, initial.serial);
        let FrameReservation::GuardedWv(frame) = current.quote.frames else {
            panic!("original frame geometry lost")
        };
        assert!(frame.origin_reserved);
        assert!(!current.quote.native_allocation_total_complete);
        token.selected(4, 18, 8).unwrap();
        token.begin_close().unwrap();
        token.native_closed(84).unwrap();
        drop(token);
        assert!(gate.snapshot().is_none());
    }
}

#[cfg(test)]
thread_local! { pub(crate) static S1A_FAIL_NATIVE_CLOSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

#[cfg(test)]
mod frame_root_controls {
    use super::*;
    fn host()->HostLayout { HostLayout{callback_box_bytes:512,source_owned_path_bytes:64} }
    #[test]
    fn frame_root_policy23_transfers_legacy_and_wavpack_phase_terms_without_double_counting() {
        let model=OwnerGeometry::s1_frame_r2_root416();
        for kind in [Kind::Mp4,Kind::Adts,Kind::Ogg,Kind::Flac,Kind::WavPack] {
            let old_gate=Gate::new();let old=old_gate.reserve_using(kind,host(),OwnerGeometry::s1a_r2_r15_typed_owner944()).unwrap();
            let oldq=old_gate.snapshot().unwrap().quote;
            let gate=Gate::new();let mut token=gate.reserve_using(kind,host(),model).unwrap();
            let q=gate.snapshot().unwrap().quote;let roots=q.adapter_frame_roots.unwrap();
            assert_eq!((roots.root_requested(),roots.capacity(),roots.grant_requested(),roots.phase_count(),roots.phase_requested()),(416,2,832,1,416));
            assert_eq!(q.adapter_process_static_bytes,1616);assert_eq!(oldq.adapter_process_static_bytes,1552);
            assert_eq!(q.typed_source_grant_bytes,Some(34656));assert!(!q.native_allocation_total_complete);
            assert!(oldq.adapter_frame_roots.is_none());
            assert_eq!(q.native_fixed_control_requested_upper,oldq.native_fixed_control_requested_upper); // codec-owned buffer_frame416 is not transferred.
            match (oldq.frames,q.frames) {
                (FrameReservation::LegacyPartial(a),FrameReservation::LegacyPartial(b)) => assert_eq!((a.residual_wrappers,b.residual_wrappers+roots.phase_requested()),(520,520)),
                (FrameReservation::GuardedWv(a),FrameReservation::GuardedWv(b)) => {
                    assert_eq!(a.unit_requested,b.unit_requested+416);
                    assert_eq!(a.frame_context_packet_controls_peak().unwrap(),b.frame_context_packet_controls_peak().unwrap()+roots.phase_requested());
                },_=>panic!()
            }
            token.native_opened(23).unwrap();token.begin_initialization().unwrap();let codec=if kind==Kind::WavPack {4}else{2};token.selected(codec,2,4).unwrap();
            // Indexed ALAC phase remains one; every WV seek reconstructs regardless of intent.
            {let scope=token.seek_scope(false).unwrap();let q=gate.snapshot().unwrap().quote;
             assert_eq!(q.adapter_frame_roots.unwrap().phase_count(),if kind==Kind::WavPack {2}else{1});drop(scope);}
            {let scope=token.seek_scope(true).unwrap();let q=gate.snapshot().unwrap().quote;let roots=q.adapter_frame_roots.unwrap();
             assert_eq!((roots.phase_count(),roots.phase_requested(),roots.grant_requested()),(2,832,832));
             if let FrameReservation::GuardedWv(mut a)=oldq.frames {a.origin_reserved=true;
               let FrameReservation::GuardedWv(b)=q.frames else{panic!()};
               assert_eq!(a.frame_context_packet_controls_peak().unwrap(),b.frame_context_packet_controls_peak().unwrap()+832);
             } else {assert_eq!(q.frames.legacy_parts().unwrap().residual_wrappers+roots.phase_requested(),104+832);}
             drop(scope);}
            token.begin_close().unwrap();token.native_closed(23).unwrap();drop(token);drop(old);
        }
        println!("FRAME_TRANSFER policy23 Slot1616 root_grant832 count2 legacy520_to104 WV_per_unit_minus416 one_and_two_unit_recombination_equal=true codec_buffer_frame_not_transferred=true old_models_preserved=true");
    }
}

#[cfg(test)]
mod md5_model_controls {
 use super::*;
 #[test]
 fn md5_policy24_grant_is_flac_only_and_other_containing_rows_are_not_duplicated(){
  for kind in [Kind::Flac,Kind::Mp4,Kind::WavPack,Kind::Ogg,Kind::Adts]{
   let a=Gate::new();let b=Gate::new();let host=HostLayout{callback_box_bytes:512,source_owned_path_bytes:64};
   let old=a.reserve_using(kind,host,OwnerGeometry::s1_frame_r2_root416()).unwrap();let new=b.reserve_using(kind,host,OwnerGeometry::s1_md5_r1_root88()).unwrap();
   let mut before=a.snapshot().unwrap().quote;let after=b.snapshot().unwrap().quote;
   assert_eq!(after.adapter_md5_source_grant_bytes,if kind==Kind::Flac{Some(176)}else{None});assert_eq!(before.adapter_md5_source_grant_bytes,None);
   before.adapter_process_static_bytes=1680;before.adapter_md5_source_grant_bytes=after.adapter_md5_source_grant_bytes;assert_eq!(before,after);
   drop(new);drop(old);
  }
 }
}

#[cfg(test)]
mod avio_policy_controls {
    use super::*;
    #[test]
    fn avio_policy25_transfers_original_custom_context_and_preserves_all_other_rows() {
        for kind in [Kind::Mp4,Kind::Adts,Kind::Ogg,Kind::WavPack,Kind::Flac] {
            let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));
            let host=HostLayout{callback_box_bytes:848,source_owned_path_bytes:512};
            let old=a.reserve_using(kind,host,OwnerGeometry::s1_md5_r1_root88()).unwrap();
            let new=b.reserve_using(kind,host,OwnerGeometry::s1_avio_r1_context272()).unwrap();
            let mut expected=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;
            assert_eq!(expected.adapter_process_static_bytes,1680);expected.adapter_process_static_bytes=1744;
            assert_eq!(expected.adapter_avio_context_grant_bytes,None);expected.adapter_avio_context_grant_bytes=Some(272);
            expected.native_fixed_control_requested_upper=Some(expected.native_fixed_control_requested_upper.unwrap()-272);
            assert_eq!(expected,actual);drop(old);drop(new);
        }
        println!("AVIO_TRANSFER policy25 custom_context272 moved_once all_five_codec_quotes_other_rows_equal=true buffers_not_covered=true");
    }
}

#[cfg(test)] mod avio_buffer_policy_controls {
 use super::*;
 #[test] fn avio_buffer_policy26_transfers_all_main_buffer_rows_and_context_metadata_once(){
 for kind in [Kind::Mp4,Kind::Adts,Kind::Ogg,Kind::WavPack,Kind::Flac]{
 let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));
 let h=HostLayout{callback_box_bytes:848,source_owned_path_bytes:512};
 let old=a.reserve_using(kind,h,OwnerGeometry::s1_avio_r1_context272()).unwrap();
 let new=b.reserve_using(kind,h,OwnerGeometry::s1_avio_buffer_r1_context296()).unwrap();
 let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;
 q.adapter_process_static_bytes=1944;q.adapter_avio_context_grant_bytes=Some(296);
 q.adapter_avio_buffer_grant_bytes=Some(3*8*1024*1024);q.native_avio_payload_bytes=0;
 if let Some(ogg)=q.native_ogg_buffers.as_mut(){ogg.avio_retained_requested=0;ogg.avio_move_peak_requested=0;}
 assert_eq!(q,actual);drop(old);drop(new);
 }
 }
}

#[cfg(test)] mod format_root_policy_controls{
 use super::*;
 #[test] fn format_root_policy27_transfers_only_containing592_and_keeps_internal_packets(){
 for kind in [Kind::Mp4,Kind::Adts,Kind::Ogg,Kind::WavPack,Kind::Flac]{
 let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:848,source_owned_path_bytes:512};
 let old=a.reserve_using(kind,h,OwnerGeometry::s1_avio_buffer_r1_context296()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_format_r1_root592()).unwrap();
 let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;
 q.adapter_process_static_bytes=2008;q.adapter_format_root_grant_bytes=Some(592);q.native_fixed_control_requested_upper=Some(q.native_fixed_control_requested_upper.unwrap()-592);
 assert_eq!(q,actual);drop(old);drop(new);
 }
 }
}

#[cfg(test)] mod codec_root_policy_controls {
 use super::*;
 #[test] fn codec_root_policy29_transfers_only_selected864_all_other_rows_preserved() {
 for kind in [Kind::Flac,Kind::Mp4,Kind::Ogg,Kind::Adts,Kind::WavPack] {
 let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};
 let old=a.reserve_using(kind,h,OwnerGeometry::s1_format_r1_root592()).unwrap();
 let new=b.reserve_using(kind,h,OwnerGeometry::s1_codec_r1_root864()).unwrap();
 let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=2080;q.adapter_codec_root_grant_bytes=Some(864);
 q.native_fixed_control_requested_upper=Some(q.native_fixed_control_requested_upper.unwrap()-864);
 assert_eq!(q,actual,"{kind:?}: only selected context root transfers; all other native/Frame/WV rows unchanged");
 assert_eq!(actual.adapter_format_root_grant_bytes,Some(592));drop(old);drop(new);
 }
 }
}

#[cfg(test)] mod opus_state_policy_controls {
 use super::*;
 #[test] fn opus_state_policy30_transfers_selected_witness_and_charges_actual_control_once() {
 for kind in [Kind::Flac,Kind::Mp4,Kind::Ogg,Kind::Adts,Kind::WavPack] {
 let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:848,source_owned_path_bytes:512};
 let old=a.reserve_using(kind,h,OwnerGeometry::s1_codec_r1_root864()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_opus_r1_state4710632()).unwrap();
 let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=2320;
 if kind==Kind::Ogg{assert_eq!(q.opus_state_witness_upper_bytes,Some(4_710_632));q.opus_state_witness_upper_bytes=None;q.adapter_opus_state_grant_bytes=Some(4_710_632);q.adapter_opus_control_grant_bytes=Some(56);}
 assert_eq!(q,actual);drop(old);drop(new);
 }
 }
}

#[cfg(test)] mod common_stage1_transfer {
 use super::*;
 #[test] fn common_stage1_whole_quotes_transfer_only_d240_and_grow_every_probe32(){
  for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{
   let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};
   let old=a.reserve_using(kind,h,OwnerGeometry::s1_opus_r1_state4710632()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_common_r1_decoder240()).unwrap();
   let mut expected=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;let p=expected.native_probe_codec_slots_reserved;
   expected.adapter_process_static_bytes=2528;expected.adapter_common_decoder_grant_bytes_v1=Some(240);
   expected.native_fixed_control_requested_upper=Some(expected.native_fixed_control_requested_upper.unwrap()+p*32-208);
   assert_eq!(expected,actual,"{kind:?}: expand D208 to240 for selected+probes, then transfer full D240 once; Frame/Packet728 retained");
   let controls=fixed_controls::FixedControls::with_decoder_request(kind,p,240).unwrap();assert_eq!(controls.probe_codec_common,p*(240+728));assert_eq!(controls.selected_codec_common-864-240,728);
   drop(old);drop(new);
  }
  println!("COMMON_TRANSFER native_v1_D240=true old_models_D208_preserved=true probe_common_p_times968=true selected_Frame_Packet728_remain=true whole_five_codec_quotes_match=true net_growth32_times_p_plus_one=true");
 }
}

#[cfg(test)] mod common_children_transfer {
 use super::*;
 #[test] fn common_children_exact_whole_quotes_transfer_four_roots_once(){
  for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_common_r1_decoder240()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_common_children_r1_roots728()).unwrap();let mut expected=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;
   expected.adapter_process_static_bytes=2880;expected.adapter_common_frame_packet_grants_bytes_v1=Some([416,104,104,104]);expected.native_fixed_control_requested_upper=Some(expected.native_fixed_control_requested_upper.unwrap()-728);assert_eq!(expected,actual,"{kind:?}: transfer selected Frame416+three Packet104 once; probes/adapter Frame/WavPack units unchanged");assert_eq!(actual.adapter_common_decoder_grant_bytes_v1,Some(240));drop(old);drop(new);
  }
  println!("COMMON_CHILD_TRANSFER all_five_whole_quotes_equal_except_static352_and_selected728_transfer=true probe_p_times968_unchanged=true adapter_Frame_and_WavPack_not_duplicated=true");
 }
}

#[cfg(test)] mod opus_pool_quote_controls {
 use super::*;
 #[test] fn opus_pool_exact_whole_quotes_transfer_native_data_once(){
  for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{
   let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};
   let old=a.reserve_using(kind,h,OwnerGeometry::s1_common_children_r1_roots728()).unwrap();let mut new=b.reserve_using(kind,h,OwnerGeometry::s1_opus_pool_r1()).unwrap();
   let mut expected=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;expected.adapter_process_static_bytes=3392;
   if kind==Kind::Ogg{expected.adapter_opus_pool_grant_bytes_v1=Some(737376);assert!(expected.frames.selected(3,0));}
   assert_eq!(expected,actual,"{kind:?}: only pool grant, transferred native data and static ledger growth");assert!(!actual.native_allocation_total_complete);
   if kind==Kind::Ogg{new.native_opened(35).unwrap();new.begin_initialization().unwrap();new.selected(3,8,8).unwrap();assert_eq!(b.snapshot().unwrap().quote.frames.legacy_parts().unwrap().selected_payload,0);
    {let scope=new.seek_scope(true).unwrap();let q=b.snapshot().unwrap().quote;assert_eq!(q.frames.legacy_parts().unwrap().residual_payload,4*1024*1024);assert_eq!(q.adapter_opus_pool_grant_bytes_v1,Some(737376));drop(scope);}
    new.begin_close().unwrap();new.native_closed(35).unwrap();}
   drop(new);drop(old);
  }
  println!("OPUS_POOL_TRANSFER two_owner48_four_native_data184320_grant737376=true old_selected_and_residual_native_frame_payload_transferred_once=true packet_and_control_witnesses_preserved=true other_four_quotes_only_static_growth512=true");
 }
}

#[cfg(test)]mod pool_controls_quotes{
 use super::*;
 #[test]fn pool_controls_exact_whole_quotes_and_wavpack_growth(){
  for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_opus_pool_r1()).unwrap();let mut new=b.reserve_using(kind,h,OwnerGeometry::s1_pool_controls_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=3760;
   if kind==Kind::Ogg{q.adapter_opus_pool_grant_bytes_v1=Some(737952);}
   if let FrameReservation::GuardedWv(ref mut frame)=q.frames{frame.unit_requested+=8;}
   assert_eq!(q,actual,"{kind:?}: only static368, Ogg controls576, WavPack generic pool pointer8 per unit");assert!(!actual.native_allocation_total_complete);
   if kind==Kind::WavPack{let oldunit=if let FrameReservation::GuardedWv(f)=a.snapshot().unwrap().quote.frames{f.unit_requested}else{panic!()};new.native_opened(37).unwrap();new.begin_initialization().unwrap();new.selected(4,18,8).unwrap();{let scope=new.seek_scope(true).unwrap();let q=b.snapshot().unwrap().quote;let f=if let FrameReservation::GuardedWv(f)=q.frames{f}else{panic!()};assert_eq!(f.unit_requested,oldunit+8);assert!(f.origin_reserved);drop(scope);}new.begin_close().unwrap();new.native_closed(37).unwrap();}
   drop(old);drop(new);
  }
  println!("POOL_CONTROL_QUOTE owned_root112x2_entry88x4_added576_once=true data737376_unchanged=true static368_once=true generic_pool104_to112_WavPack_each_unit_plus8=true other_rows_equal=true");
 }
}

#[cfg(test)]mod frame_pool_quotes{
 use super::*;
 #[test]fn frame_pool_exact_whole_quotes_join_singleton_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_pool_controls_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_frame_pool_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;q.adapter_process_static_bytes=3848;if kind==Kind::Ogg{q.adapter_opus_pool_grant_bytes_v1=Some(738160);}assert_eq!(q,b.snapshot().unwrap().quote,"{kind:?}: FramePool208 singleton joined once, static88; all generic/WavPack witnesses unchanged");drop(new);drop(old);}println!("FRAME_POOL_QUOTES FramePool_prefix64_payload104_footer40_total208_count1=true total738160_joined_once=true static88_once=true all_other_rows_WavPack_unchanged=true");}
}

#[cfg(test)]mod buffer_refs_quotes{use super::*;
#[test]fn buffer_refs_exact_whole_quotes_join_lineage_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_frame_pool_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_buffer_refs_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;q.adapter_process_static_bytes=4552;if kind==Kind::Ogg{q.adapter_opus_pool_grant_bytes_v1=Some(739024);}assert_eq!(q,b.snapshot().unwrap().quote);drop(old);drop(new);}println!("BUFFER_REF_QUOTES cold88x4_ref64x8_added864_once=true total739024=true static704_once=true Entry88_and_other_rows_unchanged=true");}}

#[cfg(test)]mod cow_quotes{use super::*;
#[test]fn cow_exact_whole_quotes_join_payload_and_controls_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_buffer_refs_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_cow_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;q.adapter_process_static_bytes=5592;if kind==Kind::Ogg{q.adapter_opus_pool_grant_bytes_v1=Some(2582880);}assert_eq!(q,b.snapshot().unwrap().quote);drop(old);drop(new);}println!("COW_QUOTES data184320x10_plus_controls1520_joined_once=true total2582880=true static1040_once=true existing_WavPack_other_rows_unchanged=true");}}

#[cfg(test)]mod packet_quotes{use super::*;
#[test]fn packet_exact_whole_quotes_transfer_old_packet_phase_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_cow_r1()).unwrap();let mut new=b.reserve_using(kind,h,OwnerGeometry::s1_packet_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=7160;q.adapter_format_root_grant_bytes=Some(632);if kind==Kind::Ogg{q.adapter_packet_payload_grant_bytes_v1=Some(16778848);}assert_eq!(q,actual,"{kind:?}: static1568, format40, Ogg Packet grant; all other rows unchanged");if kind==Kind::Ogg{new.native_opened(41).unwrap();new.begin_initialization().unwrap();new.selected(3,3,8).unwrap();{let phase=new.seek_scope(true).unwrap();let snap=b.snapshot().unwrap().quote;assert_eq!(snap.frames.legacy_parts().unwrap().residual_payload,0);assert_eq!(snap.native_selected_packet_payload_limit,4*1024*1024);drop(phase);}new.begin_close().unwrap();new.native_closed(41).unwrap();}drop(old);drop(new);}println!("PACKET_QUOTES selected_limit4MiB_retained_old_residual_transfer_once=true packet_data_padding_controls16778848=true all_five_format632_static7160=true other_WavPack_rows_unchanged=true");}}

#[cfg(test)]mod packet_successor_quotes{use super::*;
#[test]fn packet_successor_exact_whole_quotes_transfer_old_packet_grant_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_packet_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_packet_successor_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=8904;if kind==Kind::Ogg{q.adapter_packet_payload_grant_bytes_v1=Some(80220024);}assert_eq!(q,actual,"{kind:?}: only inline1744 and selected Ogg successor grant grow; preserve format/wrappers/common/WavPack rows");drop(old);drop(new);}println!("PACKET_SUCCESSOR_QUOTES nine_total_payload_Buffer_refs_per_lineage_two_units80220024=true previous16778848_transferred_once=true Slot8904_other_rows_unchanged=true");}}

#[cfg(test)]mod ogg_quotes{use super::*;
#[test]fn ogg_assembly_exact_whole_quotes_add_only_assembly_and_static(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_packet_successor_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_ogg_assembly_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=9160;if kind==Kind::Ogg{q.adapter_ogg_assembly_grant_bytes_v1=Some(25165824);}assert_eq!(q,actual,"{kind:?}: only inline256 and Ogg assembly grant; Packet/formats/wrappers/common/WavPack remain unchanged");drop(old);drop(new);}println!("OGG_ASSEMBLY_QUOTES active_saved_replacement_three_requests25165824=true Slot9160=true all_other_rows_unchanged=true");}}

#[cfg(test)]mod ogg_control_quotes{use super::*;
#[test]fn ogg_controls_exact_whole_quotes_transfer_root_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_ogg_assembly_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_ogg_controls_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=9352;if kind==Kind::Ogg{q.adapter_ogg_control_grant_bytes_v1=Some(56);q.native_fixed_control_requested_upper=Some(q.native_fixed_control_requested_upper.unwrap()-40);}assert_eq!(q,actual,"{kind:?}: Ogg root40 transfers once, parser16 added, inline192; all other rows unchanged");drop(old);drop(new);}println!("OGG_CONTROLS_QUOTES root40_transferred_private16_added_grant56=true Slot9352=true Packet_assembly_WavPack_common_other_rows_unchanged=true");}}
#[test]fn ogg_readout_exact_whole_quotes_add_one_bounded_readout(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_ogg_controls_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_ogg_readout_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=9448;if kind==Kind::Ogg{q.adapter_ogg_control_grant_bytes_v1=Some(65081);}assert_eq!(q,actual,"{kind:?}: one readout65025 added; prior root transfer and all other rows unchanged");drop(old);drop(new);}println!("OGG_READOUT_QUOTES grant65081_Slot9448=true all_other_rows_unchanged=true");}
#[test]fn ogg_structures_exact_whole_quotes_add_containing_requests(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_ogg_readout_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_ogg_structures_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=9944;if kind==Kind::Ogg{q.adapter_ogg_control_grant_bytes_v1=Some(67417);}assert_eq!(q,actual,"{kind:?}: add2*448+3*480 once; inline state stream is included in480; all prior rows unchanged");drop(old);drop(new);}println!("OGG_STRUCTURES_QUOTES measured448_480_prefix32_grant2336_added_once=true combined67417_Slot9944=true other_rows_unchanged=true");}



#[cfg(test)]mod ogg_extradata_quotes{use super::*;#[test]fn ogg_extradata_exact_whole_quotes_add_original_header_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_ogg_structures_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_ogg_extradata_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=10040;if kind==Kind::Ogg{q.adapter_ogg_control_grant_bytes_v1=Some(132506);}assert_eq!(q,actual,"{kind:?}: original header max65025+64 counted once; codec copies/properties unclaimed");drop(old);drop(new);}}}

#[cfg(test)]mod codec_extradata_quotes{use super::*;#[test]fn codec_extradata_exact_whole_quotes_add_selected_copy_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_ogg_extradata_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_codec_extradata_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=10144;if kind==Kind::Ogg{q.adapter_ogg_control_grant_bytes_v1=Some(197595);}assert_eq!(q,actual,"{kind:?}: original and copy65089 each once, ledger104, all prior rows unchanged");drop(old);drop(new);}}}

#[cfg(test)]mod packet_properties_quotes{use super::*;#[test]fn packet_properties_exact_whole_quotes_add_arrays_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_codec_extradata_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_packet_properties_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=11640;if kind==Kind::Ogg{q.adapter_ogg_control_grant_bytes_v1=Some(216795);}assert_eq!(q,actual,"{kind:?}: 20 array requests max960 add19200 once; payloads/clones/Frame properties unadmitted");drop(old);drop(new);}}}

#[cfg(test)]mod packet_skip_quotes{use super::*;#[test]fn packet_skip_exact_whole_quotes_add_payloads_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_packet_properties_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_packet_skip_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=13136;if kind==Kind::Ogg{q.adapter_ogg_control_grant_bytes_v1=Some(218275);}assert_eq!(q,actual,"{kind:?}: skip payload74 times20 adds1480 once; arrays and other owners unchanged");drop(old);drop(new);}}}

#[cfg(test)]mod packet_copies_quotes{use super::*;#[test]fn packet_copies_exact_whole_quotes_add_copy_overlap_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_packet_skip_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_packet_copies_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=13296;if kind==Kind::Ogg{q.adapter_ogg_control_grant_bytes_v1=Some(220195);}assert_eq!(q,actual,"{kind:?}: two extra960 array overlap requests add1920 once; payload1480 unchanged");drop(old);drop(new);}}}

#[cfg(test)]mod frame_backing_quotes{use super::*;#[test]fn frame_backing_exact_whole_quotes_add_once(){for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:512,source_owned_path_bytes:100};let old=a.reserve_using(kind,h,OwnerGeometry::s1_frame_array_successor_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_frame_backing_r1()).unwrap();let mut q=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;q.adapter_process_static_bytes=16000+1744+272+448;if kind==Kind::Ogg{q.adapter_ogg_control_grant_bytes_v1=Some(223875);}assert_eq!(q,actual,"{kind:?}: static1568 and selected backing grant1356 added once; other owners unchanged");drop(old);drop(new);}}}

#[cfg(test)]mod codec_private_quotes{use super::*;#[test]fn codec_private_exact_quotes_transfer_aac_once(){for(kind,grant)in[(Kind::Flac,Some(264)),(Kind::Adts,Some(35456)),(Kind::Mp4,Some(35456)),(Kind::Ogg,None),(Kind::WavPack,Some(72))]{let a=Box::leak(Box::new(Gate::new()));let b=Box::leak(Box::new(Gate::new()));let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _old=a.reserve_using(kind,h,OwnerGeometry::s1_frame_backing_r1()).unwrap();let _new=b.reserve_using(kind,h,OwnerGeometry::s1_codec_private_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=18624;expected.adapter_codec_private_grant_bytes_v1=grant;expected.joined_codec_components.aac_context=0;expected.joined_codec_components.maximum_joined_codec_components-=35456;if kind==Kind::Mp4{expected.native_selected_component_phase_upper=Some(expected.native_selected_component_phase_upper.unwrap()-35456);}assert_eq!(b.snapshot().unwrap().quote,expected);assert!(!expected.native_allocation_total_complete);}}}

#[cfg(test)]
mod aac_elements_quotes {
    use super::*;

    #[test]
    fn residual_codec_maximum_preserves_other_codec_alternatives() {
        // Absolute matched-source bounds, independent of a prior quote or of
        // the transfer calculation. Removing AAC cannot remove ALAC/FLAC.
        for kind in [Kind::Flac, Kind::Adts, Kind::Mp4, Kind::Ogg, Kind::WavPack] {
            let gate = Gate::new();
            let _owner = gate.reserve_using(kind, HostLayout {
                callback_box_bytes: 123, source_owned_path_bytes: 456,
            }, OwnerGeometry::s1_aac_elements_r1()).unwrap();
            let q = gate.snapshot().unwrap().quote;
            assert_eq!(q.joined_codec_components.aac_context, 0);
            assert_eq!(q.joined_codec_components.aac_extended_elements, 0);
            assert_eq!(q.joined_codec_components.aac_float_dsp, 96);
            assert_eq!(q.joined_codec_components.alac_scratch, 50_331_520);
            assert_eq!(q.joined_codec_components.flac_fast_scratch, 2_228_256);
            assert_eq!(q.joined_codec_components.maximum_joined_codec_components,
                50_331_520, "{kind:?}: remaining ALAC scratch dominates");
            assert_eq!(q.joined_probe_components_upper_bytes,
                50_331_520 * q.native_probe_codec_slots_reserved);
            assert_eq!(q.native_selected_component_phase_upper,
                if kind == Kind::Mp4 { Some(67_749_206) } else { None });
            assert!(!q.native_allocation_total_complete);
        }
    }

    #[test]
    fn aac_elements_whole_quotes_transfer_contained_storage_once() {
        for kind in [Kind::Flac, Kind::Adts, Kind::Mp4, Kind::Ogg, Kind::WavPack] {
            let a = Gate::new();
            let b = Gate::new();
            let h = HostLayout { callback_box_bytes: 123, source_owned_path_bytes: 456 };
            let _old = a.reserve_using(kind, h, OwnerGeometry::s1_codec_private_r1()).unwrap();
            let _new = b.reserve_using(kind, h, OwnerGeometry::s1_aac_elements_r1()).unwrap();
            let mut expected = a.snapshot().unwrap().quote;
            expected.adapter_process_static_bytes = 33096;
            expected.adapter_aac_elements_grant_bytes_v1 = if matches!(kind, Kind::Mp4 | Kind::Adts) { Some(141934592) } else { None };
            expected.joined_codec_components.aac_extended_elements = 0;
            expected.joined_codec_components.maximum_joined_codec_components = 50_331_520;
            expected.joined_probe_components_upper_bytes = 50_331_520 * expected.native_probe_codec_slots_reserved;
            if kind == Kind::Mp4 {
                expected.native_selected_component_phase_upper = Some(67_749_206);
            }
            assert_eq!(b.snapshot().unwrap().quote, expected);
            assert!(!expected.native_allocation_total_complete);
        }
    }
}

#[cfg(test)]
mod alac_scratch_quotes {
    use super::*;
    #[test]
    fn alac_scratch_whole_quotes_transfer_alternative_once_and_recompute_maximum() {
        for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack] {
            let a=Gate::new();let b=Gate::new();
            let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};
            let _old=a.reserve_using(kind,h,OwnerGeometry::s1_aac_elements_r1()).unwrap();
            let _new=b.reserve_using(kind,h,OwnerGeometry::s1_alac_scratch_r1()).unwrap();
            let mut expected=a.snapshot().unwrap().quote;
            expected.adapter_process_static_bytes=33576;
            expected.adapter_alac_scratch_grant_bytes_v1=if kind==Kind::Mp4{Some(50331520)}else{None};
            expected.joined_codec_components.alac_scratch=0;
            expected.joined_codec_components.maximum_joined_codec_components=2_228_256;
            expected.joined_probe_components_upper_bytes=2_228_256*expected.native_probe_codec_slots_reserved;
            let actual=b.snapshot().unwrap().quote;
            assert_eq!(actual,expected);
            assert_eq!(actual.joined_codec_components.flac_fast_scratch,2_228_256);
            assert_eq!(actual.joined_codec_components.aac_float_dsp,96);
            assert_eq!(actual.native_selected_component_phase_upper,if kind==Kind::Mp4{Some(67_749_206)}else{None});
            assert!(!actual.native_allocation_total_complete);
        }
    }
}

#[cfg(test)]mod flac_scratch_quotes{use super::*;#[test]fn flac_scratch_whole_quotes_transfer_once_and_private_serial_cost(){for kind in[Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_alac_scratch_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_flac_scratch_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=33952;expected.adapter_flac_scratch_grant_bytes_v1=if kind==Kind::Flac{Some(5013600)}else{None};if kind==Kind::Flac{expected.adapter_codec_private_grant_bytes_v1=Some(272);}expected.joined_codec_components.flac_fast_scratch=0;expected.joined_codec_components.maximum_joined_codec_components=96;expected.joined_probe_components_upper_bytes=96*expected.native_probe_codec_slots_reserved;let actual=b.snapshot().unwrap().quote;assert_eq!(actual,expected);assert_eq!(actual.native_selected_component_phase_upper,if kind==Kind::Mp4{Some(67749206)}else{None});assert!(!actual.native_allocation_total_complete);}}}

#[cfg(test)] mod wavpack_blocks_quotes {
 use super::*;
 #[test] fn wavpack_blocks_whole_quotes_transfer_once_and_keep_pointer_growth() {
  for kind in [Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack] {
   let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};
   let _a=a.reserve_using(kind,h,OwnerGeometry::s1_flac_scratch_r1()).unwrap();
   let _b=b.reserve_using(kind,h,OwnerGeometry::s1_wavpack_blocks_r1()).unwrap();
   let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=35096;
   expected.joined_codec_components.wavpack_block_control=0;
   if kind==Kind::WavPack {
    expected.adapter_wavpack_block_grant_bytes_v1=Some(1232352);
    let FrameReservation::GuardedWv(ref mut parts)=expected.frames else {panic!("WavPack envelope absent")};
    let old=parts.frame_context_packet_controls_peak().unwrap();
    parts.fdec_and_pointer_growth_requested-=1232352;
    assert_eq!(parts.fdec_and_pointer_growth_requested,18*8+136);
    assert_eq!(parts.frame_context_packet_controls_peak().unwrap()+1232352,old);
   }
   let actual=b.snapshot().unwrap().quote;assert_eq!(actual,expected,"{kind:?}");
   assert_eq!(actual.joined_codec_components.maximum_joined_codec_components,96);
   assert_eq!(actual.native_selected_component_phase_upper,if kind==Kind::Mp4{Some(67749206)}else{None});
   assert!(!actual.native_allocation_total_complete);
  }
 }
}

#[cfg(test)]mod wavpack_table_quotes{
 use super::*;
 #[test]fn wavpack_table_whole_quotes_transfer_once_and_containing_cost(){
  for kind in[Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_wavpack_blocks_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_wavpack_table_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=35360;
   if kind==Kind::WavPack{expected.adapter_wavpack_table_grant_bytes_v1=Some(280);expected.adapter_codec_private_grant_bytes_v1=Some(80);let FrameReservation::GuardedWv(ref mut p)=expected.frames else{panic!("WavPack frame envelope absent")};let before=p.frame_context_packet_controls_peak().unwrap();assert_eq!(p.fdec_and_pointer_growth_requested,280);p.fdec_and_pointer_growth_requested=0;assert_eq!(p.frame_context_packet_controls_peak().unwrap()+280,before);}
   let actual=b.snapshot().unwrap().quote;assert_eq!(actual,expected,"{kind:?}");assert_eq!(actual.joined_codec_components.maximum_joined_codec_components,96);assert_eq!(actual.native_selected_component_phase_upper,if kind==Kind::Mp4{Some(67749206)}else{None});assert!(!actual.native_allocation_total_complete);
  } }
}

#[cfg(test)]mod wavpack_pcm_quotes{
 use super::*;
 #[test]fn wavpack_pcm_whole_quotes_transfer_payload_and_explicit_overlap_headroom(){
  for kind in[Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_wavpack_table_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_wavpack_pcm_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=38072;
   if kind==Kind::WavPack{expected.adapter_wavpack_pcm_grant_bytes_v1=Some(21604488);let FrameReservation::GuardedWv(ref mut p)=expected.frames else{panic!("WavPack frame envelope absent")};let before=p.frame_context_packet_controls_peak().unwrap();p.unit_requested-=10801152;assert_eq!(p.frame_context_packet_controls_peak().unwrap()+21604488,before+10803336);let mut old=*p;old.unit_requested+=10801152;old.origin_reserved=true;p.origin_reserved=true;assert_eq!(p.frame_context_packet_controls_peak().unwrap()+21604488,old.frame_context_packet_controls_peak().unwrap()+2184);p.origin_reserved=false;}
   let actual=b.snapshot().unwrap().quote;assert_eq!(actual,expected,"{kind:?}");assert_eq!(actual.joined_codec_components.maximum_joined_codec_components,96);assert_eq!(actual.native_selected_component_phase_upper,if kind==Kind::Mp4{Some(67749206)}else{None});assert!(!actual.native_allocation_total_complete);
  } }
}

#[cfg(test)]mod wavpack_control_quotes{
 use super::*;
 #[test]fn wavpack_controls_whole_quotes_transfer_controls_once_and_reserve_overlap(){
  for kind in[Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_wavpack_pcm_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_wavpack_controls_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=51200;
   if kind==Kind::WavPack{expected.adapter_wavpack_pcm_controls_grant_bytes_v1=Some(13896);let FrameReservation::GuardedWv(ref mut p)=expected.frames else{panic!("WavPack frame envelope absent")};let before=p.frame_context_packet_controls_peak().unwrap();p.unit_requested-=2952;assert_eq!(p.frame_context_packet_controls_peak().unwrap()+13896,before+10944);let mut old=*p;old.unit_requested+=2952;old.origin_reserved=true;p.origin_reserved=true;assert_eq!(p.frame_context_packet_controls_peak().unwrap()+13896,old.frame_context_packet_controls_peak().unwrap()+7992);p.origin_reserved=false;assert_eq!(expected.adapter_wavpack_pcm_grant_bytes_v1,Some(21604488));}
   let actual=b.snapshot().unwrap().quote;assert_eq!(actual,expected,"{kind:?}");assert_eq!(actual.joined_codec_components.maximum_joined_codec_components,96);assert_eq!(actual.native_selected_component_phase_upper,if kind==Kind::Mp4{Some(67749206)}else{None});assert!(!actual.native_allocation_total_complete);
  } }
}

#[cfg(test)]mod wavpack_framepool_quotes{
 use super::*;
 #[test]fn wavpack_framepool_whole_quotes_transfer_once_and_reserve_shape_overlap(){
  for kind in[Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_wavpack_controls_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_wavpack_framepool_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=51480;
   if kind==Kind::WavPack{expected.adapter_wavpack_framepool_grant_bytes_v1=Some(432);let FrameReservation::GuardedWv(ref mut p)=expected.frames else{panic!("WavPack frame envelope absent")};let before=p.frame_context_packet_controls_peak().unwrap();p.unit_requested-=168;assert_eq!(p.frame_context_packet_controls_peak().unwrap()+432,before+264);let mut old=*p;old.unit_requested+=168;old.origin_reserved=true;p.origin_reserved=true;assert_eq!(p.frame_context_packet_controls_peak().unwrap()+432,old.frame_context_packet_controls_peak().unwrap()+96);p.origin_reserved=false;assert_eq!(expected.adapter_wavpack_pcm_grant_bytes_v1,Some(21604488));assert_eq!(expected.adapter_wavpack_pcm_controls_grant_bytes_v1,Some(13896));}
   let actual=b.snapshot().unwrap().quote;assert_eq!(actual,expected,"{kind:?}");assert_eq!(actual.joined_codec_components.maximum_joined_codec_components,96);assert_eq!(actual.native_selected_component_phase_upper,if kind==Kind::Mp4{Some(67749206)}else{None});assert!(!actual.native_allocation_total_complete);
  } }
}

#[cfg(test)]mod wavpack_arrays_quotes{
 use super::*;
 #[test]fn wavpack_arrays_whole_quotes_transfer_once_and_keep_other_grants(){
  for kind in[Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{
   let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};
   let _a=a.reserve_using(kind,h,OwnerGeometry::s1_wavpack_framepool_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_wavpack_arrays_r1()).unwrap();
   let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=52632;
   if kind==Kind::WavPack{expected.adapter_wavpack_arrays_grant_bytes_v1=Some(672);let FrameReservation::GuardedWv(ref mut parts)=expected.frames else{panic!("WavPack phase absent")};let old=parts.unit_requested;parts.unit_requested-=224;assert_eq!(parts.unit_requested+224,old);}
   assert_eq!(b.snapshot().unwrap().quote,expected,"{kind:?}");assert!(!expected.native_allocation_total_complete);
   assert_eq!(expected.joined_codec_components.maximum_joined_codec_components,96);assert_eq!(expected.native_selected_component_phase_upper,if kind==Kind::Mp4{Some(67749206)}else{None});
  } }
}

#[cfg(test)]mod flac_framepool_quotes{
 use super::*;
 #[test]fn flac_framepool_whole_quotes_add_only_original_roots_and_keep_pcm_separate(){
  for kind in[Kind::Flac,Kind::Adts,Kind::Mp4,Kind::Ogg,Kind::WavPack]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_wavpack_arrays_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_flac_framepool_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=52912;if kind==Kind::Flac{expected.adapter_flac_framepool_grant_bytes_v1=Some(432);assert!(matches!(expected.frames,FrameReservation::LegacyPartial(_)));assert_eq!(expected.adapter_flac_scratch_grant_bytes_v1,Some(5013600));}assert_eq!(b.snapshot().unwrap().quote,expected,"{kind:?}");assert_eq!(expected.joined_codec_components.maximum_joined_codec_components,96);assert!(!expected.native_allocation_total_complete);}
 }
}

#[cfg(test)]mod flac_pcm_quotes{use super::*;
 #[test]fn flac_pcm_whole_quotes_transfer_selected_and_origin_payload_once(){for kind in[Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_flac_framepool_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_flac_pcm_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=60496;if kind==Kind::Flac{expected.frames=FrameReservation::owned_flac();expected.frames.transfer_adapter_root().unwrap();expected.adapter_flac_pcm_grant_bytes_v1=Some(4195368);expected.adapter_flac_controls_grant_bytes_v1=Some(6376);assert_eq!(expected.adapter_flac_framepool_grant_bytes_v1,Some(432));}assert_eq!(b.snapshot().unwrap().quote,expected,"{kind:?}");assert!(!expected.native_allocation_total_complete);}
 let mut f=FrameReservation::owned_flac();assert!(f.selected(6,123456));f.reserve_origin(777).unwrap();assert_eq!(f.legacy_parts().unwrap(),geometry::LegacyFrame{selected_payload:0,residual_payload:777,residual_wrappers:520});assert!(!f.selected(4,123)); }
}

#[cfg(test)]mod mov_audio_quotes{use super::*;
 #[test]fn mov_audio_whole_quotes_transfer_selected_and_origin_payload_once(){for kind in[Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_flac_pcm_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_mov_audio_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=68360;if matches!(kind,Kind::Mp4|Kind::Adts){expected.frames=FrameReservation::owned_mov_audio();expected.frames.transfer_adapter_root().unwrap();expected.adapter_mov_framepool_grant_bytes_v1=Some(432);expected.adapter_mov_pcm_grant_bytes_v1=Some(4195368);expected.adapter_mov_controls_grant_bytes_v1=Some(6376);}assert_eq!(b.snapshot().unwrap().quote,expected,"{kind:?}");assert!(!expected.native_allocation_total_complete);}
 let mut f=FrameReservation::owned_mov_audio();assert!(f.selected(1,123456));assert!(f.selected(2,123456));f.reserve_origin(777).unwrap();assert_eq!(f.legacy_parts().unwrap(),geometry::LegacyFrame{selected_payload:0,residual_payload:777,residual_wrappers:520});assert!(!f.selected(6,123)); }
}

#[cfg(test)]mod stream_objects_quotes{use super::*;#[test]fn stream_objects_whole_quotes_add_roots_without_duplicate_transfer(){for kind in[Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_mov_audio_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_stream_objects_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=79960;expected.adapter_stream_objects_grant_bytes_v1=Some(70400);expected.native_fixed_control_requested_upper=expected.native_fixed_control_requested_upper.map(|n|n-64256);assert_eq!(b.snapshot().unwrap().quote,expected,"{kind:?}");assert!(!expected.native_allocation_total_complete);}}}

#[cfg(test)]mod demux_tables_quotes{use super::*;#[test]fn demux_tables_whole_quotes_transfer_pointer_overlap_once(){for kind in[Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_stream_objects_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_demux_tables_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=94224;expected.adapter_demux_tables_grant_bytes_v1=Some(if kind==Kind::Mp4{193*8388608+512}else{512});expected.native_fixed_control_requested_upper=expected.native_fixed_control_requested_upper.map(|n|n-504);assert_eq!(b.snapshot().unwrap().quote,expected,"{kind:?}");assert!(!expected.native_allocation_total_complete);}}}

#[cfg(test)]mod aac_tx_quotes{use super::*;
 #[test]fn aac_tx_whole_quotes_transfer_transform_once_and_reserve_metadata(){
  for kind in[Kind::Mp4,Kind::Adts,Kind::Flac,Kind::Ogg,Kind::WavPack]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let old=a.reserve_using(kind,h,OwnerGeometry::s1_mov_index_r1()).unwrap();let new=b.reserve_using(kind,h,OwnerGeometry::s1_mov_aac_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes+=16;expected.adapter_common_decoder_grant_bytes_v1=Some(248);expected.native_fixed_control_requested_upper=Some(expected.native_fixed_control_requested_upper.unwrap()+8*expected.native_probe_codec_slots_reserved);expected.joined_codec_components.aac_lc_transform_constructor_peak_upper=0;expected.joined_codec_components.aac_lc_retained_tx_capacity_upper=0;expected.joined_codec_components.tx_context_control=320;
   if kind==Kind::Mp4{expected.native_selected_component_phase_upper=Some(152);}if matches!(kind,Kind::Mp4|Kind::Adts){expected.adapter_aac_tx_grant_bytes_v2=Some(4360016);expected.adapter_aac_tx_metadata_bytes_v2=Some(895128);}
   assert_eq!(b.snapshot().unwrap().quote,expected,"{kind:?}: old selected transform term transferred once, original containing common expanded8 including probes, all unrelated owners equal");assert!(!expected.native_allocation_total_complete);drop(old);drop(new);
  }println!("AAC_TX_HOST_QUOTE all_five_whole_quotes_equal_with_explicit_delta=true selected_transform4360016_metadata895128_conditional=true containing_D248_probe_delta8=true");
 }
}

#[cfg(test)]mod mov_index_quotes{use super::*;
#[test]fn mov_index_whole_quotes_add_only_new_family_and_static_cost(){for kind in[Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_demux_tables_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_mov_index_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes=107040;expected.adapter_mov_index_grant_bytes_v1=Some(if kind==Kind::Mp4{838860800}else{276824064});assert_eq!(b.snapshot().unwrap().quote,expected);println!("INDEX_QUOTE kind={kind:?} grant={:?} measured_static_delta=12816 earlier_families_unchanged=true FAST_SEEK_policy_unchanged=true",expected.adapter_mov_index_grant_bytes_v1);}}
}

#[cfg(test)]mod format_packets_quotes{
 use super::*;
 #[test]fn format_packets_whole_quotes_transfer_existing208_once_with_only_measured_static_cost(){
  for kind in[Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{
   let a=Gate::new();let b=Gate::new();let host=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};
   let _a=a.reserve_using(kind,host,OwnerGeometry::s1_mov_aac_r1()).unwrap();
   let _b=b.reserve_using(kind,host,OwnerGeometry::s1_format_packets_r1()).unwrap();
   let mut expected=a.snapshot().unwrap().quote;let actual=b.snapshot().unwrap().quote;
   expected.adapter_process_static_bytes+=264+152;
   expected.adapter_format_packet_grant_bytes_v1=Some(208);
   expected.native_fixed_control_requested_upper=expected.native_fixed_control_requested_upper.map(|v|v-208);
   assert_eq!(actual,expected,"{kind:?}: only original208 transfer and measured Family264/native registry152 added");
   assert_eq!(actual.adapter_format_root_grant_bytes,Some(632));assert!(!actual.native_allocation_total_complete);
  }

  println!("FORMAT_PACKETS_QUOTES five_whole_quotes_equal_except208_transfer_and_static416=true total_complete_false=true");
 }
 application_reservation_tests! {
 #[test]fn format_packets_public_accounting_reports_transferred208_without_starting_native(){
  let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
  let token=Reservation::reserve(Kind::Flac,HostLayout{callback_box_bytes:123,source_owned_path_bytes:456},OwnerGeometry::s1_format_packets_r1()).unwrap();
  let report=super::super::ffmpeg::resource_accounting();
  assert_eq!(report["active"]["adapter_format_Packet_object_grant_bytes"],208);
  drop(token);
 }
 }
}

#[cfg(test)]mod format_private_quotes{
 use super::*;
 #[test]fn format_private_whole_quotes_transfer_containing_root_once_with_suffix_and_static_only(){
  for kind in[Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{
   let a=Gate::new();let b=Gate::new();let host=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};
   let _a=a.reserve_using(kind,host,OwnerGeometry::s1_format_packets_r1()).unwrap();
   let _b=b.reserve_using(kind,host,OwnerGeometry::s1_format_private_r1()).unwrap();
   let mut expected=a.snapshot().unwrap().quote;
   expected.adapter_process_static_bytes+=176;
   let (prior,grant)=match kind{Kind::Flac=>(32,Some(80)),Kind::Mp4=>(520,Some(568)),Kind::WavPack=>(112,Some(160)),_=>(0,None)};
   expected.adapter_format_private_grant_bytes_v1=grant;
   expected.native_fixed_control_requested_upper=expected.native_fixed_control_requested_upper.map(|n|n-prior);
   assert_eq!(b.snapshot().unwrap().quote,expected,"{kind:?}");
   assert_eq!(expected.adapter_format_packet_grant_bytes_v1,Some(208));
   assert!(!expected.native_allocation_total_complete);
  }
 }
 application_reservation_tests! {
 #[test]fn format_private_public_accounting_projects_root_request_without_starting_native(){
  let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
  let token=Reservation::reserve(Kind::Flac,HostLayout{callback_box_bytes:123,source_owned_path_bytes:456},OwnerGeometry::s1_format_private_r1()).unwrap();
  let report=super::super::ffmpeg::resource_accounting();
  assert_eq!(report["active"]["adapter_format_private_containing_root_grant_bytes"],80);
  assert_eq!(report["active"]["adapter_process_static_bytes"],107648);
  assert_eq!(report["active"]["adapter_format_Packet_object_grant_bytes"],208);
  drop(token);
 }
 }
}

#[cfg(test)]mod mov_stream_private_quotes{
 use super::*;
 #[test]fn mov_stream_private_whole_quotes_transfer_original52992_once_and_static_only(){
  for kind in[Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{
   let a=Gate::new();let b=Gate::new();let host=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};
   let _a=a.reserve_using(kind,host,OwnerGeometry::s1_format_private_r1()).unwrap();let _b=b.reserve_using(kind,host,OwnerGeometry::s1_mov_stream_private_r1()).unwrap();
   let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes+=2152;
   expected.adapter_mov_stream_private_grant_bytes_v1=if kind==Kind::Mp4{Some(54528)}else{None};
   if kind==Kind::Mp4{expected.native_fixed_control_requested_upper=expected.native_fixed_control_requested_upper.map(|n|n-52992);}
   assert_eq!(b.snapshot().unwrap().quote,expected,"{kind:?}");assert!(!expected.native_allocation_total_complete);
  }
println!("MOV_SC_QUOTES five_alternatives_one_transfer52992_to54528=true static_delta2152=true aggregate_global_incomplete=true");
 }
 application_reservation_tests! {
 #[test]fn mov_stream_private_public_accounting_projects_root_without_native_start(){
  let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
  let token=Reservation::reserve(Kind::Mp4,HostLayout{callback_box_bytes:123,source_owned_path_bytes:456},OwnerGeometry::s1_mov_stream_private_r1()).unwrap();
  let report=super::super::ffmpeg::resource_accounting();assert_eq!(report["active"]["adapter_mov_stream_private_physical_root_grant_bytes"],54528);assert_eq!(report["active"]["adapter_process_static_bytes"],109800);drop(token);
 }
 }
}

#[cfg(test)]
#[path="../../dev/tests/support/ffmpeg_format_default_quotes_20261105.rs"]
mod format_default_quotes;

#[cfg(test)]
#[path="../../dev/tests/support/ffmpeg_format_url_quotes_20261105.rs"]
mod format_url_quotes;

// The actual global host reservation is distinct from adapter/FFmpeg owners.
// This control constructs no native decoder, File source or device.
#[cfg(all(test, windows))]
application_reservation_tests! {
mod setup_host_overlap {
    use super::*;
    #[test]
    fn active_quote_is_contained_in_original_gate_and_charged_once_in_root() {
        let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        assert!(snapshot().is_none());
        let token = Reservation::reserve(Kind::Mp4,
            HostLayout { callback_box_bytes: 123, source_owned_path_bytes: 456 },
            OwnerGeometry::s1_mov_stream_private_r1()).unwrap();
        let (offset, quote_bytes, gate_bytes) = {
            let ledger = GLOBAL.ledger.lock().unwrap();
            let original = &ledger.active.as_ref().unwrap().quote;
            let base = &GLOBAL as *const Gate as usize;
            let address = original as *const Quote as usize;
            let (quote_bytes, gate_bytes) = (size_of::<Quote>(), size_of::<Gate>());
            assert!(address >= base && address + quote_bytes <= base + gate_bytes);
            (address - base, quote_bytes, gate_bytes)
        };
        let report = crate::decoder_provider::optional_native_resource_accounting();
        let root = crate::application::Application::eq_requested_resource_accounting();
        assert_eq!(report["static_ledger_bytes"], gate_bytes);
        assert_eq!(root["native_phase_ledger_root_bytes_once_in_fixed_roots"], gate_bytes);
        assert_eq!(report["active"]["adapter_mov_stream_private_physical_root_grant_bytes"], 54528);
        assert_eq!(report["active"]["native_allocation_total_complete"], false);
        assert!(root["root_used_bytes"].as_u64().unwrap() < root["root_allowance_bytes"].as_u64().unwrap());
        println!("SETUP_HOST {}", serde_json::json!({
            "original_gate_bytes":gate_bytes,"contained_quote_bytes_not_additive":quote_bytes,
            "quote_offset_in_original_gate":offset,"root":root,"native":report,
            "native_job_or_complete_host_bound":false
        }));
        drop(token);
        assert!(snapshot().is_none(), "only original unentered reservation retired");
    }
}
}
