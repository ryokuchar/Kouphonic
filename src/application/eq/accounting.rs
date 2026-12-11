//! Conservative requested-size accounting; never a production admission token.
//! Bounds are compile-checked in normal and test graphs. No allocation occurs.
use super::*;
use std::mem::{align_of, size_of};

pub(super) const FIXED_ROOTS: usize = 128 * 1024;
// The full six-bank setup includes INLINE_BYTES. That inline capture is already
// inside FIXED_ROOTS/COMPILER_CAPTURE_ALLOWANCE, so add only its remaining heap.
pub(super) const GENERAL_COMPILER_HEAP_BYTES: usize =
    GENERAL_COMPILER_SETUP_BYTES - p::DspCompiler::INLINE_BYTES;
pub(super) const NODE: usize = 4096;
pub(super) const SETTINGS_SLOTS: usize = 32;
pub(super) const PROFILE_SLOTS: usize = 40;
pub(super) const GEOMETRY_SLOTS: usize = 16;
pub(super) const PAYLOAD_SLOTS: usize = 96;
pub(super) const KEY_SLOTS: usize = 256;
pub(super) const DIAGNOSTIC_SLOTS: usize = 64;
pub(super) const MESSAGE_SLOTS: usize = 32;
// Baseline session owners exist even without an integer bridge. Retained wake
// cells/Arc clones preserve these originals through their final owner return.
pub(super) const SESSION_OWNER_CONTROL_HEAP_BYTES: usize =
    crate::playback::session::CONTROL_HEAP_RESERVATION_BYTES;
pub(super) const SESSION_CONTROL_HEAP_BYTES: usize =
    resource_admission::SESSION_SLOTS * SESSION_OWNER_CONTROL_HEAP_BYTES;
// R charges the current graph. The bounded retiring graph can leave its three
// original progress Arc payloads externally retained after unsubscribe/return.
// Keep that previous set within the existing fixed-root allowance.
pub(super) const RETIRED_PROGRESS_HEAP_BYTES: usize = (resource_admission::SESSION_SLOTS - 1)
    * 3
    * (size_of::<render::RenderProgress>() + 2 * size_of::<usize>());
// One active provider permit serializes the opened decoder and its retirement.
// Indexed MP3 seek drops the previous tail before constructing its replacement.
// Inline control is already inside Decoder; popped payload is one of eight.
pub(super) const DECODER_TAIL_HEAP_BYTES: usize =
    kouphonic_decoder_core::resources::mp3_tail_resource_bound().retained_heap_bytes();
// One original publication-pool brand; a bridge's second original is charged
// separately. Tokens/leases only retain this Arc allocation.
pub(super) const PUBLICATION_CONTROL_HEAP_BYTES: usize = 2 * size_of::<usize>();
// The existing two result/source-packet envelopes also cover the original
// decoder result retained by std's join packet. The R11 guard moves between
// stack/result/finalizer; it is never a second token allocation.
pub(super) const DECODER_RESULT_INLINE_BYTES: usize =
    crate::playback::session::DECODE_EXIT_INLINE_BYTES;
// Twice the logical bound covers Vec growth after cloning a non-power-of-two
// length (e.g.31 ->32 points may retain capacity62). Names are rebuilt/validated.
pub(super) const DOCUMENT_HEAP: usize = 2 * c::MAX_PROFILES * size_of::<c::EqProfile>()
    + c::MAX_PROFILES * (2 * c::MAX_POINTS * size_of::<c::EqPoint>() + c::MAX_PROFILE_NAME_BYTES);
pub(super) const METADATA_HEAP: usize =
    64 * size_of::<settings::metadata::ArtistSelector>() + 32 * (256 + 256);
pub(super) const PROFILE_HEAP: usize =
    NODE + 2 * c::MAX_POINTS * size_of::<c::EqPoint>() + c::MAX_PROFILE_NAME_BYTES;
pub(super) const GEOMETRY_HEAP: usize = NODE + 2 * c::MAX_POINTS * size_of::<p::CoefficientView>();
pub(super) const REQUESTED_BASE: usize = std::mem::size_of::<render::LiveFence>() + 64
    + std::mem::size_of::<live_reservation::Pending>() + c::MAX_OBJECT_KEY_BYTES
    + FIXED_ROOTS
    + CONVERSION_FACT_BYTES
    + resource_admission::WEAK_BACKING_OVERLAP_BYTES
    + SETTINGS_SLOTS * (NODE + DOCUMENT_HEAP + METADATA_HEAP)
    + PROFILE_SLOTS * PROFILE_HEAP + GEOMETRY_SLOTS * GEOMETRY_HEAP
    + PAYLOAD_SLOTS * NODE + KEY_SLOTS * c::MAX_OBJECT_KEY_BYTES
    + 8 * 4 * size_of::<c::DspKey>()
    + DIAGNOSTIC_SLOTS * 8 * size_of::<c::LoudnessReason>()
    + MESSAGE_SLOTS * (2048 + 64)
    // Existing result/source envelope now includes the original Renderer heap
    // owner for both bounded session rows, small transfer/join packets and the
    // decoder result. It is not an additional fixed-root or graph allowance.
    + 2 * 128 * 1024
    + general::SOURCE_WORK_BYTES // Actual two-bank B preparation/state and original packet/control overlap.
    + bridge::CONTROL_BYTES // One original bridge plus one latest unsent job; source/PCM pools stay T-owned.
    + GENERAL_COMPILER_HEAP_BYTES
    + 4 * (size_of::<p::CompiledDsp>() + size_of::<c::GainSelection>() + 64)
    + settings::SETTINGS_RAW_CAPACITY_RESERVATION // One original previous/candidate/scratch basis.
    + SETTINGS_RAW_LAYOUT_ALLOWANCE
    + SESSION_CONTROL_HEAP_BYTES
    + DECODER_TAIL_HEAP_BYTES
    + PUBLICATION_CONTROL_HEAP_BYTES
    + 128 * 1024; // Rust channel/thread substrate, separately audited source.
// Per additional externally retained EQ presentation. Native UI/graph/font data
// is a separate owner charge; unlimited external API clones cannot be bounded.
pub(super) const PER_PRESENTATION: usize = 256 * 1024;
pub(super) const PER_CURSOR: usize = 8 * 1024;
// At most two serial settings readers. Each successful ArtistSelector needs
// at least24 JSON bytes; charge geometric Vec growth, escaped error/scratch
// buffers and a failed row separately. This is a rejected-input transient bound.
pub(super) const REJECTED_INPUT_SCRATCH: usize = 2
    * (12 * (settings::MAX_SETTINGS_BYTES + 1)
        + 2 * (settings::MAX_SETTINGS_BYTES / 24 + 1)
            * size_of::<settings::metadata::ArtistSelector>()
        + 2 * DOCUMENT_HEAP);

// Shared includes its inline wake latch and LiveFence Arc handle. The shared
// fence payload is separately allowed above; its Arc clones are not new payloads.
// The boundary envelope adds original Arc backings inside this same allowance;
// Session's contained activation cells and copied Arc handles are not added again.
// The serial provider's source Box envelope includes its Decoder/guard once;
// shared FFT tables are one process owner, independent of source retirement.
// The native phase ledger is one process static, with its maximum Quote inline;
// copied snapshots and per-source tokens do not add a second static backing.
// One Queue lineage retains the original terminal event/diagnostic Arc, plus
// its error-projection identity and prior Weak-held text backing. These roots
// are disjoint from Eq Runtime and current snapshot/message owners.
// One persistent Engine/provider family and its separate binding Rc retain
// original backing through aliases; contained Entry values/Arc handles are not
// additional rows. The four separate Arc backings per registered entry are
// precharged for all three slots for this persistent family's entire lifetime.
// Source-held clones add no backing. Retained first-error String payloads have
// their own full-slot envelope. Shared's last-probe-error String has one
// separate original slot; other nested payloads remain separate.
pub(super) const ROOTS_USED: usize = 8192
    + FRESH_SEEK_QUALIFICATION_BYTES
    + admission::REGISTRY_ROOT_BYTES
    + crate::application::owner_wake::HEAP_RESERVATION
    + size_of::<crate::application::Shared>()
    + 64
    + super::COMPILER_CAPTURE_ALLOWANCE
    + crate::application::settings_writer::EQ_WRITER_CAPTURE_ALLOWANCE
    + size_of::<super::super::Runtime>()
    + 3 * size_of::<EqPresentation>()
    + size_of::<super::super::Mailbox>()
    + 3 * size_of::<Job>()
    + 2 * size_of::<Completion>()
    + size_of::<SharedCompiler>()
    + 6 * size_of::<EqCompileContext>()
    + resource_admission::TOKEN_HEAP_BYTES
    + size_of::<crate::application::playback_resource_accounting::RetainedOwners>()
    + crate::application::playback_resource_accounting::BOUNDARY_CONTROL_ROOT_BYTES
    + crate::application::TUPLE_RESTART_ROOT_BYTES
    + crate::decoder_provider::SOURCE_WRAPPER_ROOT_BYTES
    + crate::decoder_provider::CORE_FFT_PROCESS_HEAP_ROOT_BYTES
    + crate::decoder_provider::NATIVE_PHASE_LEDGER_ROOT_BYTES
    + crate::playback::app_engine::SOURCE_PROVIDER_BACKING_BYTES
    + crate::playback::app_engine::SOURCE_PROVIDER_PROBE_DIAGNOSTIC_BYTES
    + crate::playback::app_engine::SOURCE_PROVIDER_PROBE_REPLACEMENT_WORK_BYTES
    + crate::decoder_provider::REGISTERED_SOURCE_ENTRY_BACKING_ROOT_BYTES
    + crate::decoder_provider::REGISTERED_SOURCE_DIAGNOSTIC_ROOT_BYTES
    + crate::playback::app_engine::SOURCE_AUTHORITY_BINDING_BYTES
    + RETIRED_PROGRESS_HEAP_BYTES;
// Four conservative moved-capsule positions: original serial probe/preparation,
// the source-result mailbox, the owner completion and pending_start. No capsule
// is Clone, and the one preparation worker/one-slot mailbox bound concurrency.
// Weak engine/runtime handles add no backing to their already charged originals.
// Charge the complete inline capsule and its independently retained object key;
// expected LibrarySource facts and source-pin owners keep their prior charges.
pub(super) const FRESH_SEEK_QUALIFICATION_BYTES: usize = 4
    * (crate::playback::session::probe::SEEK_QUALIFICATION_INLINE_BYTES
        + crate::playback::session::probe::SEEK_QUALIFICATION_KEY_BYTES)
    + size_of::<Option<Arc<crate::playback::session::probe::Client>>>();
// Each context retains one Arc-held constructed conversion. Its widened matrix
// is heap-indirect rather than duplicated inline in every context node. Six
// conservatively cover current/successor/paused, original/future bridge context
// and one serial construction temporary. Shared source/header captures are not
// duplicated when bridge contexts share their immutable original Arc.
// One sole writer basis. Parsed Settings/document heaps retain their existing
// slot charges. This adds raw wrapper/Arc/Box/previous-lock layout allowances,
// not another copy of the 196610 raw payload bytes.
pub(super) const SETTINGS_RAW_LAYOUT_ALLOWANCE: usize =
    size_of::<settings::SettingsDocumentBasis>() + 3 * (size_of::<settings::RawBytes>() + 64) + 64;
pub(super) const CONVERSION_FACT_BYTES: usize =
    6 * (size_of::<crate::processing::ConversionFacts>() + 64);

pub(super) fn report() -> serde_json::Value {
    serde_json::json!({
        "layout_graph":if cfg!(test) {"test"} else {"normal"},
        "decoder_exit_inline_bytes_in_existing_result_envelope":DECODER_RESULT_INLINE_BYTES,
        "decoder_construction_owner_inline_bytes_moved_not_duplicated":crate::playback::session::construction::CONSTRUCTION_OWNER_INLINE_BYTES,
        "decoder_result_envelope_bytes_each":128 * 1024,
        "renderer_payload_requested_bytes_per_original_row":crate::playback::session::RENDERER_PAYLOAD_BYTES,
        "renderer_setup_return_inline_bytes_not_additive":crate::playback::session::SETUP_TRANSPORT_INLINE_BYTES,
        "renderer_packet_inline_bytes_not_additive":crate::playback::session::RENDER_PACKET_INLINE_BYTES,
        "renderer_join_return_inline_bytes_not_additive":crate::playback::session::OUTPUT_EXIT_INLINE_BYTES,
        "renderer_two_row_transfer_and_decoder_envelope_used_bytes":resource_admission::SESSION_SLOTS
            * (crate::playback::session::RENDERER_TRANSFER_ENVELOPE_BYTES + NODE)
            + DECODER_RESULT_INLINE_BYTES + NODE,
        "renderer_envelope_meaning":"One unique Renderer payload per original row, inside the unchanged two result/source envelopes. Setup/packet/join values contain the same moved Box handle, not extra payload requests. Small transfer controls retain existing NODE allowance. Referenced PCM/ring/DSP/channel/thread/source/native/allocator owners require separate accounting; not RSS or final-release proof",
        "decoder_result_control_reservation_bytes_each":NODE,
        "decoder_result_meaning":"Original result inline plus existing control node fits the unchanged result/source-packet category; moved guard is not duplicate heap or stack payload",
        "requested_base_bytes":REQUESTED_BASE,
        "optional_native_storage_policy_separate":kouphonic_ffmpeg_host::storage_policy::accounting(),
        "rejected_input_scratch_bytes":REJECTED_INPUT_SCRATCH,
        "root_allowance_bytes":FIXED_ROOTS,"root_used_bytes":ROOTS_USED,
        "fresh_seek_qualification_root_bytes_in_fixed_roots":FRESH_SEEK_QUALIFICATION_BYTES,
        "fresh_seek_qualification_slots":4,
        "fresh_seek_qualification_meaning":"Moved original inspection capsule, capped key backing, Weak original engine/runtime; no source/native/task lease or additional worker. Logical requested-size charge, not process memory evidence",
        "boundary_control_root_bytes_in_fixed_roots":crate::application::playback_resource_accounting::BOUNDARY_CONTROL_ROOT_BYTES,
        "boundary_control_root_meaning":"Original Session/Gate/Policy/Signal Arc backing envelope; Session cells are included in Session, and this term is included once inside the existing fixed-root allowance",
        "tuple_restart_root_bytes_once_in_fixed_roots":crate::application::TUPLE_RESTART_ROOT_BYTES,
        "tuple_restart_inline_bytes_inside_root":crate::application::TUPLE_RESTART_INLINE_BYTES,
        "tuple_restart_original_diagnostic_backing_bytes_inside_root":crate::application::TUPLE_RAW_DIAGNOSTIC_BACKING_BYTES,
        "tuple_restart_original_diagnostic_payload_cap_bytes_inside_backing":crate::application::TUPLE_RAW_DIAGNOSTIC_BYTES,
        "tuple_restart_error_projection_inline_bytes_inside_root":size_of::<Option<(u64, std::sync::Weak<str>)>>(),
        "tuple_restart_prior_error_backing_overlap_bytes_inside_root":crate::application::DISPLAY_ERROR_BYTES + 2 * size_of::<usize>(),
        "tuple_restart_root_meaning":"One original Queue lineage Option contains TerminalFailure, its once-contained completion proof and original diagnostic Arc handle. The same original diagnostic backing survives facade replacement without a text copy and is included in this root. A separate generation/Weak projection identity and at most one prior bounded error backing cover display replacement. Reported backing/inline subterms compose this root once; no duplicate proof, Arc handle/body, snapshot notice or current message allocation is added",
        "tuple_restart_original_diagnostic_meaning":"Retain the same authenticated healthy original report Arc: payload ceiling plus two usize refcounts, with its handle already inside the lineage Option. Exceeding this presentation-only ceiling follows ordinary error presentation; it does not refuse decode/output or rewrite the original report. The 2048-byte bounded error/Weak backing is a separate contained component",
        "source_wrapper_root_bytes_in_fixed_roots":crate::decoder_provider::SOURCE_WRAPPER_ROOT_BYTES,
        "source_wrapper_root_meaning":"One original application-provider source: max(Core SourceBox with contained Decoder/guard plus separate FileSourceBox, optional native SourceBox with contained FileSource). Source/result packet envelopes are distinct owners",
        "core_fft_process_heap_root_bytes_once_in_fixed_roots":crate::decoder_provider::CORE_FFT_PROCESS_HEAP_ROOT_BYTES,
        "core_fft_root_meaning":"Full selected shared process backing once; survives source retirement. Combine with codec owner_peak_bytes, not requested_budget_bytes including newly cold tables. Static controls and inline TLS/fault are separate",
        "native_phase_ledger_root_bytes_once_in_fixed_roots":crate::decoder_provider::NATIVE_PHASE_LEDGER_ROOT_BYTES,
        "native_phase_ledger_root_meaning":"One process-wide original static native-reservation Gate including mutex, Ledger and maximum inline active Quote. Snapshots copy this owner; per-source tokens/callbacks and session rows do not add this root again",
        "source_provider_backing_bytes_in_fixed_roots":crate::playback::app_engine::SOURCE_PROVIDER_BACKING_BYTES,
        "registered_source_entry_backing_root_bytes_once_in_fixed_roots":crate::decoder_provider::REGISTERED_SOURCE_ENTRY_BACKING_ROOT_BYTES,
        "registered_source_entry_backing_root_meaning":"Full three-slot envelope of four separate original Arc backing allocations per registered Entry, precharged once for the persistent provider family lifetime. Entry values/Arc handles are already inside the provider backing; refcount headers are included in this producer. Source-held clones add no backing or early reuse credit. Diagnostic String payloads have a separate fixed-root envelope; source keys, File/cancel, runtime, capture and PCM heaps remain separate",
        "source_authority_binding_bytes_in_fixed_roots":crate::playback::app_engine::SOURCE_AUTHORITY_BINDING_BYTES,
        "source_provider_backing_meaning":"Five original requested Rc/Arc backings once per Engine; contained provider/Inspection/entry array included. Source/probe/output aliases do not add families. EOF/output acknowledgement is not backing retirement",
        "source_authority_binding_meaning":"Separate original binding Rc with refcount/alignment, RefCell and two-entry array included once. Referenced request/profile/capture/library/runtime payloads stay separate. No production Weak observer or reusable session credit",
        "registered_source_diagnostic_root_bytes_once_in_fixed_roots":crate::decoder_provider::REGISTERED_SOURCE_DIAGNOSTIC_ROOT_BYTES,
        "registered_source_diagnostic_root_meaning":"Three original retained first-error String payloads, each at most 512 Unicode scalars / 2048 requested bytes, precharged for the persistent application provider family lifetime. SourceGuard moves the first String into its original entry Arc; Arc aliases do not duplicate it. Strings may survive decoder/native reservation retirement. Separate from entry Arc backing and native phase-local errors/formatting; returned diagnostic clones retain caller transient/message charges. No early slot/native-close reuse credit; arbitrary external Authority implementations remain outside this envelope",
        "source_provider_probe_diagnostic_root_bytes_once_in_fixed_roots":crate::playback::app_engine::SOURCE_PROVIDER_PROBE_DIAGNOSTIC_BYTES,
        "source_provider_probe_diagnostic_root_meaning":"One original last-probe-error String in the persistent Shared provider, at most 512 Unicode scalars / 2048 requested bytes. Independent of the three registered-entry first errors and five containing Rc/Arc requests. Precharged for the family lifetime, including after failed inspection returns; aliases do not add Strings. Incoming replacement errors and returned diagnostic clones remain caller/work-owned. Shared inline Diagnostic/String handles are already contained; no early source/native-close credit",
        "source_provider_probe_replacement_error_work_bytes_once_in_fixed_roots":crate::playback::app_engine::SOURCE_PROVIDER_PROBE_REPLACEMENT_WORK_BYTES,
        "source_provider_probe_replacement_error_work_meaning":"One serial incoming final Error String, at most 2048 requested bytes, may coexist with the separately charged old Shared probe diagnostic before map_err moves the new String into its slot. Precharged work envelope for the persistent application family, not another retained slot. Preserves native internal diagnostic/work allowances conservatively; excludes external caller-retained getter clones. No new quota, backing alias count or early retirement credit",
        "production_registry_root_bytes":admission::REGISTRY_ROOT_BYTES,
        "constructed_conversion_allowance_bytes":CONVERSION_FACT_BYTES,
        "general_source_work_allowance_bytes":general::SOURCE_WORK_BYTES,
        "bridge_control_overlap_bytes":bridge::CONTROL_BYTES,
        "bridge_original_reply_channels_peak":3,
        "bridge_original_and_latest_job_slots":2,
        "bridge_pcm_pipeline_overlap_owner":"T actual PreparedBridge.resources; validated by A without duplicating shared pools",
        "compile_context_allowance_count":6,
        "settings_raw_capacity_reservation_bytes":settings::SETTINGS_RAW_CAPACITY_RESERVATION,
        "settings_raw_layout_allowance_bytes":SETTINGS_RAW_LAYOUT_ALLOWANCE,
        "baseline_session_control_heap_bytes":SESSION_CONTROL_HEAP_BYTES,
        "per_original_session_control_heap_bytes":SESSION_OWNER_CONTROL_HEAP_BYTES,
        "weak_retained_arc_backing_overlap_reservation_bytes":resource_admission::WEAK_BACKING_OVERLAP_BYTES,
        "weak_backing_overlap_meaning":"Bounded Arc inline backing after last strong owner; excludes destroyed nested payloads and callback/filter heaps",
        "baseline_session_control_heap_bytes_each":crate::playback::session::CONTROL_HEAP_RESERVATION_BYTES,
        "retired_progress_heap_bytes_in_fixed_roots":RETIRED_PROGRESS_HEAP_BYTES,
        "enclosing_original_resource_token_handle_bytes_in_fixed_roots":size_of::<crate::application::playback_resource_accounting::RetainedOwners>(),
        "resource_admission_bridge_slots":resource_admission::FACT_SLOTS,
        "resource_admission_session_slots":resource_admission::SESSION_SLOTS,
        "resource_admission_token_heap_bytes_in_fixed_roots":resource_admission::TOKEN_HEAP_BYTES,
        "session_construction_gate_heap_bytes_in_fixed_roots":resource_admission::SESSION_GATE_HEAP_BYTES,
        "session_construction_gate_meaning":"One shared original two-row ledger; included in token heap charge, not an extra graph allowance",
        "resource_admission_view_weak_slots_per_bridge":resource_admission::VIEW_SLOTS,
        "render_shared_compiler_credit_bytes":GENERAL_COMPILER_SETUP_BYTES,
        "future_bridge_facts_owner_mapping":"One of the same six conversion-context payload slots; Arc and Weak clones do not add payloads",
        "baseline_publication_pool_control_heap_bytes":PUBLICATION_CONTROL_HEAP_BYTES,
        "independent_decoder_tail_heap_bytes":DECODER_TAIL_HEAP_BYTES,
        "independent_decoder_simultaneous_tail_owners":1,
        "decoder_tail_inline_already_in_decoder_bytes":kouphonic_decoder_core::resources::mp3_tail_resource_bound().inline_control_bytes,
        "decoder_tail_popped_descriptor_stack_bytes":kouphonic_decoder_core::resources::mp3_tail_resource_bound().in_flight_descriptor_bytes,
        "source_work_shared_render_owner_credit_bytes":2 * (size_of::<p::CompiledDsp>() + size_of::<render::ProcessingPrepared>() + size_of::<p::DspState>()) + render::ProcessingSourceReplacement::INLINE_BYTES,
        "owner_wake_heap_reservation_bytes":crate::application::owner_wake::HEAP_RESERVATION,
        "constructed_conversion_payload_bytes":size_of::<crate::processing::ConversionFacts>(),
        "compile_context_layout_bytes":size_of::<EqCompileContext>(),
        "shared_layout_bytes":size_of::<crate::application::Shared>(),
        "shared_allocation_allowance_bytes":size_of::<crate::application::Shared>()+64,
        "compiler_capture_allowance_bytes":super::COMPILER_CAPTURE_ALLOWANCE,
        "compiler_inline_layout_bytes":size_of::<p::DspCompiler>(),
        "general_compiler_retained_banks":GENERAL_COMPILER_RETAINED_BANKS,
        "general_compiler_full_setup_bytes":GENERAL_COMPILER_SETUP_BYTES,
        "general_compiler_heap_charge_bytes":GENERAL_COMPILER_HEAP_BYTES,
        "general_compiler_helper_bytes":p::DspCompiler::cache_bytes_for_retained_banks(GENERAL_COMPILER_RETAINED_BANKS).ok(),
        "compiler_capture_overhead_allowance_bytes":super::COMPILER_CAPTURE_OVERHEAD_ALLOWANCE,
        "writer_capture_allowance_bytes":crate::application::settings_writer::EQ_WRITER_CAPTURE_ALLOWANCE,
        "completion_weak_handles":2,"weak_handle_layout_bytes":size_of::<std::sync::Weak<crate::application::Shared>>(),
        "shared_live_fence_allocations":1,"live_fence_payload_bytes":size_of::<render::LiveFence>(),
        "live_fence_allowance_bytes":size_of::<render::LiveFence>()+64,
        "pending_layout_bytes":size_of::<live_reservation::Pending>(),
        "pending_key_capacity_bytes":c::MAX_OBJECT_KEY_BYTES,
        "per_external_presentation_bytes":PER_PRESENTATION,"per_coefficient_cursor_bytes":PER_CURSOR,
        "path_multiplier":256,"path_fixed_bytes":512,
        "worker_stack_reservations":2,"worker_stack_reservation_each_bytes":I_THREAD_STACK_RESERVATION,
        "meaning":"Conservative requested allocation allowances; capture allowances are compile-checked on the actual spawn closures, not measured closure sizes. Stack reservations are separate. Not residency or admission."
    })
}

const _: () = {
    assert!(crate::playback::session::SETUP_TRANSPORT_INLINE_BYTES <= NODE);
    assert!(DECODER_RESULT_INLINE_BYTES + NODE <= 128 * 1024);
    assert!(resource_admission::SESSION_SLOTS
        * (crate::playback::session::RENDERER_TRANSFER_ENVELOPE_BYTES + NODE)
        + DECODER_RESULT_INLINE_BYTES + NODE <= 2 * 128 * 1024);
    assert!(GENERAL_COMPILER_SETUP_BYTES >= p::DspCompiler::INLINE_BYTES);
    assert!(p::DspCompiler::INLINE_BYTES == size_of::<p::DspCompiler>());
    assert!(
        ROOTS_USED < FIXED_ROOTS,
        "Full roots, including boundary/control, Queue lineage/error overlap, source, FFT, native static ledger, persistent provider/binding and registered-entry backing, exceed the unchanged allowance"
    );
    assert!(size_of::<SharedCompiler>() + 64 <= NODE);
    assert!(size_of::<EqCompileContext>() + 64 <= NODE);
    assert!(size_of::<EqCoefficientSnapshot>() + 64 <= NODE);
    assert!(size_of::<EqCoefficientGeometry>() + 64 <= NODE);
    assert!(size_of::<EqGainSnapshot>() + 64 <= NODE);
    assert!(size_of::<c::AppliedProfileSnapshot>() + 64 <= NODE);
    assert!(size_of::<c::DspReply>() + 64 <= NODE);
    assert!(size_of::<EqCoefficientFailure>() + 64 <= NODE);
    assert!(size_of::<c::HeaderGainFacts>() + 64 <= NODE);
    assert!(size_of::<crate::playback::session::source::DspFacts>() + 64 <= NODE);
    assert!(size_of::<crate::playback::session::source::SegmentLoudness>() + 64 <= NODE);
    assert!(size_of::<render::SourceExchangePacket>() <= 128 * 1024);
    assert!(align_of::<SharedCompiler>() <= 16 && align_of::<EqCompileContext>() <= 16);
    assert!(align_of::<EqCoefficientSnapshot>() <= 16 && align_of::<EqGainSnapshot>() <= 16);
    assert!(c::MAX_PROFILES == 8 && c::MAX_POINTS == 32 && c::MAX_OBJECT_KEY_BYTES == 128);
    assert!(
        2 * DOCUMENT_HEAP
            + 3 * PROFILE_HEAP
            + 2 * GEOMETRY_HEAP
            + 7 * NODE
            + 9 * (2048 + 64)
            + 16 * c::MAX_OBJECT_KEY_BYTES
            + 64 * size_of::<c::LoudnessReason>()
            + size_of::<EqPresentation>()
            <= PER_PRESENTATION
    );
    assert!(
        2 * size_of::<EqCoefficientSnapshot>()
            + size_of::<EqCoefficientFailure>()
            + 2 * size_of::<EqCoefficientGeometry>()
            + 5 * 64
            <= PER_CURSOR
    );
};
