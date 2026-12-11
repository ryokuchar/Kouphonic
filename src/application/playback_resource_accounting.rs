//! Composition of constructor screens, with original shared owners credited.
//! This does not grant a source/device permit or bound native/OS/process memory.
use crate::{playback, processing};
use playback::{output_policy::Tuple, typed_transport::worker::PreparedBridge};
use std::sync::Arc;

const fn arc_backing_bytes<T>() -> usize {
    let header = 2 * size_of::<usize>();
    let align = std::mem::align_of::<T>();
    let payload = header.div_ceil(align) * align;
    let all_align = if align > std::mem::align_of::<usize>() {
        align
    } else {
        std::mem::align_of::<usize>()
    };
    (payload + size_of::<T>()).div_ceil(all_align) * all_align
}

// Root has current/retiring facades (2), pending-or-activation capture (1),
// registered capture (1), choice capture (1), continuation capture (1), and
// one serial construction/registration temporary (1). These are fixed fields,
// not a growing registry. Shared/SQL registrations retain Weak references.
// Count a possible distinct original per field as an upper envelope; aliases
// do not create another actual allocation. No caller outside this application
// root is included. The native Signal wrapper may outlive its strong payload
// through Session's Weak, so its same backing stays charged in this envelope.
pub(super) const BOUNDARY_ORIGINAL_OWNER_SLOTS: usize = 7;
pub(super) const BOUNDARY_SESSION_ARC_BYTES: usize =
    arc_backing_bytes::<playback::typed_transport::boundary::Session>();
pub(super) const BOUNDARY_SIGNAL_ARC_BYTES: usize =
    arc_backing_bytes::<crate::platform::typed_audio::ControlEvent>();
// ControlEvent contains Arc<Event>; Event is the original one-HANDLE wrapper.
// This is its Rust allocation, not the unnamed kernel event's internal memory.
pub(super) const BOUNDARY_SIGNAL_INNER_ARC_BYTES: usize =
    arc_backing_bytes::<windows::Win32::Foundation::HANDLE>();
// Two current/retiring graph rows can retain their original output Signal via
// progress callbacks after Session drop. Both callbacks share that same Signal.
// Reserve at most two further distinct originals; aliases remain inside this
// conservative full envelope rather than creating another real allocation.
const RETAINED_GRAPH_SESSION_SLOTS: usize = 2;
const CALLBACK_ONLY_SIGNAL_BYTES: usize =
    RETAINED_GRAPH_SESSION_SLOTS * (BOUNDARY_SIGNAL_ARC_BYTES + BOUNDARY_SIGNAL_INNER_ARC_BYTES);
pub(super) const BOUNDARY_CONTROL_ROOT_BYTES: usize = BOUNDARY_ORIGINAL_OWNER_SLOTS
    * (BOUNDARY_SESSION_ARC_BYTES
        + arc_backing_bytes::<playback::typed_transport::boundary::Gate>()
        + arc_backing_bytes::<playback::typed_transport::boundary::Policy>()
        + BOUNDARY_SIGNAL_ARC_BYTES
        + BOUNDARY_SIGNAL_INNER_ARC_BYTES)
    + CALLBACK_ONLY_SIGNAL_BYTES;

/// Original opaque admission owners, retained by the enclosing Application.
/// These are handles to A's same allocations, not second pipeline charges.
#[derive(Default)]
pub(super) struct RetainedOwners {
    bridges: [Option<Arc<super::eq::EqBridgeResourceAdmission>>; 6],
    sessions: [Option<Arc<super::eq::EqSessionResourceAdmission>>; RETAINED_GRAPH_SESSION_SLOTS],
    inconsistent: bool,
}
impl RetainedOwners {
    fn synchronize(
        &mut self,
        bridges: [Option<Arc<super::eq::EqBridgeResourceAdmission>>; 6],
        sessions: [Option<Arc<super::eq::EqSessionResourceAdmission>>; 2],
    ) -> bool {
        let mut released = false;
        macro_rules! original_slots {
            ($stored:expr, $incoming:expr) => {
                for (slot, incoming) in $stored.iter_mut().zip($incoming) {
                    if slot.as_ref().is_some_and(|token| token.releasable()) {
                        *slot = None;
                        released = true;
                    }
                    let incoming = incoming.filter(|token| !token.releasable());
                    match (slot.as_ref(), incoming) {
                        (Some(old), Some(new)) if !Arc::ptr_eq(old, &new) => {
                            // Never replace an original retained token with a
                            // new allocation in the same slot on an inconsistency.
                            self.inconsistent = true;
                        }
                        (None, Some(new)) => *slot = Some(new),
                        _ => {}
                    }
                }
            };
        }
        original_slots!(self.bridges, bridges);
        original_slots!(self.sessions, sessions);
        released
    }
}
impl super::Owner {
    pub(super) fn synchronize_playback_resource_owners(&mut self) {
        let bridges = self.eq_bridge_resource_retention_tokens();
        let sessions = self.eq_session_resource_retention_tokens();
        if self
            .processing_resource_owners
            .synchronize(bridges, sessions)
        {
            // A may already have observed our original token clone this turn.
            // Recheck its pending capacity after this actual release; never
            // leave it asleep waiting for a callback that already completed.
            self.shared.wake.notify_owner();
        }
    }
}

fn number(value: &serde_json::Value, key: &str) -> Result<usize, String> {
    usize::try_from(
        value[key]
            .as_u64()
            .ok_or_else(|| format!("Missing {key}"))?,
    )
    .map_err(|_| format!("Overflow {key}"))
}

#[cfg(test)]
pub(super) fn observe_bridge(
    tuple: Tuple,
    buffer: usize,
    period: usize,
    facts: &processing::ConversionFacts,
    bridge: &PreparedBridge,
) {
    let Some(root) = std::env::var_os("KOUPHONIC_RESOURCE_JOIN_EVIDENCE") else {
        return;
    };
    let root = std::path::PathBuf::from(root).canonicalize().unwrap();
    let artifacts = std::env::current_dir()
        .unwrap()
        .join("dev/artifacts")
        .canonicalize()
        .unwrap();
    assert!(
        root.starts_with(artifacts),
        "Explicit project artifact root required"
    );
    let report = super::Application::playback_requested_resource_accounting(
        tuple,
        buffer,
        period,
        facts,
        Some(bridge),
    )
    .expect("Actual prepared bridge must join enclosing resource categories");
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    assert!(sequence < 1024, "Bound diagnostic evidence count");
    let path = root.join(format!("bridge-{sequence:04}.json"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap();
    use std::io::Write;
    file.write_all(&serde_json::to_vec_pretty(&report).unwrap())
        .unwrap();
    file.sync_all().unwrap();
}
fn sum(values: &[usize]) -> Result<usize, String> {
    values.iter().try_fold(0usize, |n, v| {
        n.checked_add(*v).ok_or("Resource sum overflow".into())
    })
}
fn subtract(n: usize, credit: usize) -> Result<usize, String> {
    n.checked_sub(credit)
        .ok_or("Resource credit exceeds original category".into())
}
impl super::Application {
    /// Original boundary/control substrate only. Fields inside Session are
    /// included in its Arc request, including the new notification/Weak cells.
    /// This is a full phase envelope; never add those inline cells again.
    pub fn playback_boundary_requested_resource_accounting() -> serde_json::Value {
        serde_json::json!({
            "layout_graph":if cfg!(test){"test"}else{"normal"},
            "original_owner_slots_upper":BOUNDARY_ORIGINAL_OWNER_SLOTS,
            "boundary_session_inline_bytes":size_of::<playback::typed_transport::boundary::Session>(),
            "boundary_session_arc_request_bytes":BOUNDARY_SESSION_ARC_BYTES,
            "activation_cells_contained_in_session_bytes":playback::typed_transport::boundary::Session::ACTIVATION_WAKE_INLINE_BYTES,
            "gate_arc_request_bytes_each":arc_backing_bytes::<playback::typed_transport::boundary::Gate>(),
            "policy_arc_request_bytes_each_upper":arc_backing_bytes::<playback::typed_transport::boundary::Policy>(),
            "native_signal_outer_arc_request_bytes_each":BOUNDARY_SIGNAL_ARC_BYTES,
            "native_signal_inner_event_arc_request_bytes_each":BOUNDARY_SIGNAL_INNER_ARC_BYTES,
            "retained_callback_only_signal_originals_upper":RETAINED_GRAPH_SESSION_SLOTS,
            "retained_callback_only_signal_envelope_bytes":CALLBACK_ONLY_SIGNAL_BYTES,
            "root_full_boundary_control_envelope_bytes":BOUNDARY_CONTROL_ROOT_BYTES,
            "weak_backing_schedule":"Same original Signal outer Arc request is reserved through the final boundary Session owner, plus two bounded callback-only original Signal envelopes after Session drop. Last Signal strong drop destroys its ControlEvent payload and releases its nested Event Arc; the kernel handle remains with the final actual Event owner. Weak retains only the already charged outer backing. Never add another Signal/event or the contained activation cells.",
            "scope":"Bounded original application root fields and production native Signal layout. Shared policy/Signal aliases fit the upper original-owner envelope. Excludes kernel internals, arbitrary external embedding roots, generic test factory Signal payloads and cfg(test) nested hook allocations; not process RAM."
        })
    }
    /// Setup-only report from actual constructed conversion facts. Constructor
    /// screens remain their owners' gates; this is not a positive native token.
    pub fn playback_requested_resource_accounting(
        tuple: Tuple,
        buffer_frames: usize,
        period_frames: usize,
        facts: &processing::ConversionFacts,
        bridge: Option<&PreparedBridge>,
    ) -> Result<serde_json::Value, String> {
        let config = facts.config();
        if config.output_rate != tuple.rate() || config.output_layout != tuple.layout() {
            return Err("Conversion and output geometry differ".into());
        }
        let geometry = playback::session::transport_plan::Geometry::new(
            tuple.rate(),
            tuple.layout().channels(),
            tuple.encoding().bytes(),
            buffer_frames,
            period_frames,
        )
        .map_err(|e| format!("Transport geometry: {e:?}"))?;
        // A supported alternative quantum can be reserved by a real owner. Use
        // its constructed config instead of renegotiating the default quantum.
        let plan = playback::session::transport_plan::TransportPlan::for_slot_frames(
            geometry,
            config.slot_frames,
        )
        .map_err(|e| format!("Transport reservation: {e:?}"))?;
        plan.validate_pcm_layout(tuple.layout(), tuple.encoding())
            .map_err(|e| format!("Transport layout: {e:?}"))?;
        let charges = plan.charges();
        let root = Self::eq_requested_resource_accounting();
        let render = playback::typed_transport::dsp::Facade::requested_general_resource_accounting(
            tuple,
            buffer_frames,
            facts.selected_precision(),
            charges.native_staging_bytes,
        )
        .map_err(|e| format!("Render reservation: {e:?}"))?;
        let compiler = number(&render, "compiler_setup_bytes")?;
        if compiler != number(&root, "general_compiler_full_setup_bytes")? {
            return Err("Compiler reservation identity differs".into());
        }
        let root_credit = number(&root, "source_work_shared_render_owner_credit_bytes")?;
        // Two future/source conversion Arc owners fit the existing six original
        // context slots. Render's local screen conservatively repeats them.
        let facts_credit = 2 * (processing::ConversionFacts::BYTES + 2 * size_of::<usize>());
        let render_credit = sum(&[
            compiler,
            number(&root, "live_fence_allowance_bytes")?,
            charges.native_staging_bytes,
            facts_credit,
        ])?;
        let root_only = subtract(number(&root, "requested_base_bytes")?, root_credit)?;
        let render_only = subtract(number(&render, "charged_bytes")?, render_credit)?;
        let transport = sum(&[
            charges.software_pcm_bytes,
            charges.native_staging_bytes,
            charges.prepared_staging_bytes,
        ])?;
        let old = facts.resources();
        let mut conversion = sum(&[old.processing_scratch_bytes, old.filter_state_bytes])?;
        let mut extra_publication = 0;
        let mut extra_brand = 0;
        if let Some(bridge) = bridge {
            if bridge.previous.identity() != config.identity
                || !bridge.previous.matches(*facts)
                || !bridge.replacement.matches(*bridge.conversion)
            {
                return Err("Prepared bridge does not retain this original conversion".into());
            }
            let future = bridge.conversion.resources();
            conversion = sum(&[
                conversion,
                future.processing_scratch_bytes,
                future.filter_state_bytes,
            ])?;
            let inline = size_of::<processing::Pipeline>() + processing::FloatBridge::INLINE_BYTES;
            let complete = sum(&[
                conversion,
                inline,
                bridge.resources.facts_owner_bytes,
                bridge.resources.cutover_owner_bytes,
                playback::session::CONTROL_HEAP_RESERVATION_BYTES,
                4 * size_of::<usize>(),
            ])?;
            if bridge.resources.processing_overlap_bytes != sum(&[conversion, inline])?
                || bridge.resources.conversion_owner_peak_bytes != complete
                || complete > playback::typed_transport::worker::BridgeResources::CONSTRUCTOR_ALLOWANCE_BYTES
            {
                return Err("Prepared bridge reservation differs from actual owners".into());
            }
            extra_publication = subtract(
                bridge.resources.software_peak_bytes,
                charges.software_pcm_bytes,
            )?;
            extra_brand = 2 * size_of::<usize>();
        }
        let joined = sum(&[
            root_only,
            render_only,
            transport,
            conversion,
            extra_publication,
            extra_brand,
        ])?;
        Ok(serde_json::json!({
            "layout_graph":if cfg!(test){"test"}else{"normal"},
            "scope":"Requested category envelopes for one application playback owner; actual constructed conversion facts. Excludes native codec/demux/capture/CNG/kernel/allocator internals and thread stacks. Not whole-process or native admission.",
            "root_envelope":root,"render_constructor_screen":render,
            "original_boundary_control_envelope":Self::playback_boundary_requested_resource_accounting(),
            "separate_original_native_phase_reservation":crate::decoder_provider::optional_native_resource_accounting(),
            "disjoint_requested_envelope_bytes":joined,
            "known_application_render_plus_native_requested_ceiling_bytes":joined.checked_add(kouphonic_ffmpeg_host::storage_policy::REQUESTED_LIMIT).and_then(|n|n.checked_add(kouphonic_ffmpeg_host::storage_policy::KNOWN_STATIC)).ok_or("Known application/native storage sum overflow")?,
            "shared_native_storage_policy":kouphonic_ffmpeg_host::storage_policy::accounting(),
            "known_native_join_meaning":"One known application/render/transport envelope plus shared native requested-allocation ceiling once plus disjoint native statics once. Source-specific File/callback/path/registration/runtime and other host/CRT/OS storage remain outside this view. Component grants and source-specific containing reports are alternatives, not extra sums; no process RAM admission",

            "categories":{"application_only":root_only,"render_only":render_only,"transport_software_native_prepared":transport,"conversion_scratch_filter_heap":conversion,"bridge_additional_old_pool_payload":extra_publication,"bridge_additional_pool_brand":extra_brand},
            "credits":{"application_source_bank_packet_originals_owned_by_render":root_credit,"render_shared_compiler":compiler,"render_shared_live_fence":number(&Self::eq_requested_resource_accounting(),"live_fence_allowance_bytes")?,"render_native_staging_owned_by_transport":charges.native_staging_bytes,"render_future_source_facts_owned_by_six_context_slots":facts_credit},
            "bridge_prepared":bridge.is_some(),
            "facts_and_watermark_lifetime":"Originals retained through final context/view/Box/worker return. Cloned handles do not create another payload or release it early.",
            "tail_owner_schedule":"One active source in this application provider; indexed MP3 seek drops old tail first. External independently constructed providers are separate roots.",
            "whole_graph_native_admission":false
        }))
    }
}

#[cfg(test)]
mod boundary_layout_controls {
    use super::*;

    #[test]
    fn original_boundary_arc_and_native_signal_weak_backing_match_actual_allocation_layouts() {
        // Session's child owners are built before observing its one Arc request.
        let value = playback::typed_transport::boundary::Session::new().unwrap();
        let (owner, calls, bytes) = crate::performance_support::allocations(|| Arc::new(value));
        assert_eq!(calls, 1);
        assert_eq!(bytes, BOUNDARY_SESSION_ARC_BYTES as u64);
        let weak = Arc::downgrade(&owner);
        drop(owner);
        assert!(weak.upgrade().is_none());
        drop(weak);

        // One original unnamed control Event, with no audio endpoint. Measure
        // the actual private Event allocation rather than a stand-in layout.
        let (event, calls, bytes) = crate::performance_support::allocations(|| {
            crate::platform::typed_audio::ControlEvent::new().unwrap()
        });
        assert_eq!(calls, 1);
        assert_eq!(bytes, BOUNDARY_SIGNAL_INNER_ARC_BYTES as u64);
        let (signal, calls, bytes) = crate::performance_support::allocations(|| Arc::new(event));
        assert_eq!(calls, 1);
        assert_eq!(bytes, BOUNDARY_SIGNAL_ARC_BYTES as u64);
        let signal_weak = Arc::downgrade(&signal);
        drop(signal);
        assert!(signal_weak.upgrade().is_none());
        drop(signal_weak);

        eprintln!(
            "BOUNDARY_REQUESTED_LAYOUT {}",
            super::super::Application::playback_boundary_requested_resource_accounting()
        );
    }
}
