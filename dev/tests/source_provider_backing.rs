//! Original requested allocation/lifetime controls only. No source file, native
//! runtime, decoder/profile, endpoint, source identity or retirement grant.
use super::*;
use crate::performance_support;

#[repr(align(64))]
pub(crate) struct AlignedAuthority {
    drops: Arc<AtomicUsize>,
}
impl provider::Authority for AlignedAuthority {
    fn validate(
        &mut self,
        _: &crate::playback::typed_transport::worker::Segment,
    ) -> provider::Result<()> {
        panic!("resource-layout control must not validate or open a source")
    }
}
impl Drop for AlignedAuthority {
    fn drop(&mut self) {
        self.drops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}
fn owner() -> (Owner<AlignedAuthority>, Arc<AtomicUsize>) {
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = provider::OptionalRuntime::unavailable("resource-only unavailable runtime");
    (
        Owner::new(
            AlignedAuthority {
                drops: drops.clone(),
            },
            runtime,
        ),
        drops,
    )
}
#[test]
fn t_source_provider_backing_quote_matches_five_actual_constructor_requests_with_overaligned_authority()
 {
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = provider::OptionalRuntime::unavailable("resource-only unavailable runtime");
    let authority = AlignedAuthority {
        drops: drops.clone(),
    };
    let quote = persistent_backing_layout::<AlignedAuthority>().unwrap();
    assert_eq!(
        persistent_backing_requested_bytes::<AlignedAuthority>(),
        Some(quote.total_requested_bytes)
    );
    // Independent alignment edge: a 64-aligned, 64-byte A makes RefCell<A>
    // 128 bytes; the two-count header needs 48 bytes padding before that payload.
    assert_eq!(quote.allocations[1].payload_align, 64);
    assert_eq!(quote.allocations[1].payload_bytes, 128);
    assert_eq!(quote.allocations[1].payload_offset, 64);
    assert_eq!(quote.allocations[1].requested_bytes, 192);
    performance_support::begin_interval();
    let original = Owner::new(authority, runtime);
    std::hint::black_box(&original);
    let (calls, bytes) = performance_support::end_interval();
    assert_eq!(
        calls, 5,
        "actual persistent constructor owns exactly five Rc/Arc allocations"
    );
    assert_eq!(
        bytes, quote.total_requested_bytes as u64,
        "actual requested layouts include header/padding, not only handles"
    );
    performance_support::begin_interval();
    let observed = original.requested_persistent_backing().unwrap();
    let alias = original.clone();
    let alias_quote = alias.requested_persistent_backing().unwrap();
    let measured = performance_support::end_interval();
    assert_eq!(measured, (0, 0));
    assert_eq!(observed, quote);
    assert_eq!(alias_quote, quote);
    assert_eq!(Rc::strong_count(&original.shared), 2);
    assert_eq!(quote.registered_capacity, provider::MAX_REGISTERED);
    assert_eq!(quote.capture_capacity, 2);
    assert_eq!(
        quote.contained_provider_inline_bytes,
        std::mem::size_of_val(&*original.shared.provider.borrow())
    );
    assert_eq!(
        quote.contained_inspection_inline_bytes,
        std::mem::size_of::<provider::Inspection>()
    );
    drop(original);
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 0);
    drop(alias);
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
}
#[test]
fn t_source_backing_views_keep_only_original_weak_backing_and_separate_outliving_control_payloads()
{
    let (original, drops) = owner();
    let alias = original.clone();
    performance_support::begin_interval();
    let shared = RcBacking::original(&original.shared).unwrap();
    let same = RcBacking::original(&alias.shared).unwrap();
    let active = RcBacking::original(&original.shared.active).unwrap();
    let captured = ArcBacking::original(&original.shared.capture_live).unwrap();
    let first = shared.state(Role::Shared);
    let second = same.state(Role::Shared);
    let measured = performance_support::end_interval();
    assert_eq!(measured, (0, 0));
    assert_eq!(
        first.identity, second.identity,
        "shared aliases describe one original backing"
    );
    assert_eq!(
        first.strong, 2,
        "views create no strong source/authority alias"
    );
    let held_active = original.shared.active.clone();
    let held_capture = original.shared.capture_live.clone();
    drop(original);
    assert_eq!(shared.state(Role::Shared).strong, 1);
    drop(alias);
    let dead = shared.state(Role::Shared);
    assert!(!dead.payload_alive);
    assert_eq!(dead.weak_if_payload_alive, None);
    assert!(dead.backing_held_by_this_view);
    assert_eq!(
        drops.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "destroyed Shared drops contained provider despite Weak backing retention"
    );
    assert!(active.state(Role::SourceActive).payload_alive);
    assert!(captured.state(Role::CaptureLive).payload_alive);
    drop(held_active);
    assert!(!active.state(Role::SourceActive).payload_alive);
    drop(held_capture);
    assert!(!captured.state(Role::CaptureLive).payload_alive);
    assert!(captured.state(Role::CaptureLive).backing_held_by_this_view);
    // Final backing credit follows actual final Weak release, not this read.
    drop((shared, same, active, captured));
}
#[test]
fn t_source_backing_reentrant_provider_quote_refuses_without_calling_private_accessor_or_advancing_source()
 {
    let (original, _) = owner();
    let borrowed = original.shared.provider.borrow_mut();
    let result = original
        .observe_persistent_backing(|_| panic!("borrowed provider cannot call private accessor"));
    assert!(matches!(result, Err(BackingError::ProviderBorrowed)));
    assert_eq!(original.shared.active.get(), 0);
    assert_eq!(
        original
            .shared
            .capture_live
            .load(std::sync::atomic::Ordering::Acquire),
        0
    );
    drop(borrowed);
}

/// I wraps this control once its exact private provider accessor is implemented.
/// The accessor receives the ACTUAL constructed DecoderProvider, not substitute
/// allocations. No Source/Lease open is needed: genuine marker aliases retain
/// its same private allocation payloads without exposing authority operations.
pub(crate) fn control_actual_private_provider_lifetime(
    private: impl FnOnce(&provider::DecoderProvider<AlignedAuthority>) -> Result<ProviderBackingWitness>,
) {
    let (original, drops) = owner();
    performance_support::begin_interval();
    let view = original.observe_persistent_backing(private).unwrap();
    let first = view.snapshot();
    let measured = performance_support::end_interval();
    assert_eq!(measured, (0, 0));
    assert!(first.allocations.iter().all(|row| row.payload_alive));
    assert_eq!(
        first.total_backing_bytes_held_by_view,
        view.layout().total_requested_bytes
    );
    // These are aliases to the genuine private authority/permit supplied by I.
    let held_authority = view.private.authority.weak.upgrade().unwrap();
    let held_permit = view.private.active.weak.upgrade().unwrap();
    let held_active = original.shared.active.clone();
    let held_capture = original.shared.capture_live.clone();
    let alias = original.clone();
    drop(original);
    assert!(view.snapshot().allocations[0].payload_alive);
    drop(alias);
    let partial = view.snapshot();
    assert!(!partial.allocations[0].payload_alive);
    assert!(partial.allocations[1..].iter().all(|row| row.payload_alive));
    assert!(!partial.all_payloads_gone);
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 0);
    drop(held_authority);
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    drop((held_permit, held_active, held_capture));
    let payloads_returned = view.snapshot();
    assert!(payloads_returned.all_payloads_gone);
    assert!(
        payloads_returned
            .allocations
            .iter()
            .all(|row| row.backing_held_by_this_view)
    );
    assert_eq!(
        payloads_returned.total_backing_bytes_held_by_view,
        view.layout().total_requested_bytes
    );
    drop(view); // actual final observer Weak handles, not a fabricated return receipt
}

#[test]
fn t_source_probe_diagnostic_keeps_original_payload_and_separates_projection_allocations() {
    let (original, drops) = owner();
    let alias = original.clone();
    let weak = RcBacking::original(&original.shared).unwrap();
    // A real content-rejected probe of this project's manifest: read-only,
    // no generated fixture, music, native decoder or endpoint acquisition.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let observation = crate::import_source::identify(&path).unwrap();
    assert!(matches!(
        original.probe(&observation, crate::decoder_core::Cancellation::default()),
        Err(crate::metadata::technical::ProbeError::Unsupported)
    ));
    let failed_probe_pointer = {
        let slot = original.shared.diagnostic.borrow();
        let error = slot.as_ref().expect("Original rejected probe stores its error");
        assert_eq!(error.cause, provider::Cause::Unsupported);
        assert!(!error.detail.is_empty());
        assert!(error.detail.capacity() <= PERSISTENT_PROBE_DIAGNOSTIC_BYTES);
        error.detail.as_ptr()
    };
    original.shared.active.set(1);
    assert!(matches!(
        alias.probe(&observation, crate::decoder_core::Cancellation::default()),
        Err(crate::metadata::technical::ProbeError::Busy)
    ));
    original.shared.active.set(0);
    assert_eq!(
        alias.shared.diagnostic.borrow().as_ref().unwrap().detail.as_ptr(),
        failed_probe_pointer,
        "Busy does not clear the earlier persistent error"
    );

    // Calibrate the maximum payload against this SAME Shared slot. This
    // synthetic maximum is not a claim of a naturally occurring 512-scalar
    // probe error; the production bounded formatter was verified separately.
    let (maximum, calls, bytes) = performance_support::allocations(|| provider::Diagnostic {
        cause: provider::Cause::Io,
        os_code: Some(1117),
        detail: "🙂".repeat(512),
    });
    assert_eq!((calls, bytes), (1, PERSISTENT_PROBE_DIAGNOSTIC_BYTES as u64));
    let original_pointer = maximum.detail.as_ptr();
    let (_, calls, bytes) = performance_support::allocations(|| {
        *alias.shared.diagnostic.borrow_mut() = Some(maximum);
    });
    assert_eq!((calls, bytes), (0, 0), "Move does not clone the String");
    let (projection, calls, bytes) = performance_support::allocations(|| {
        original.diagnostic().unwrap()
    });
    assert_eq!((calls, bytes), (1, PERSISTENT_PROBE_DIAGNOSTIC_BYTES as u64));
    assert_ne!(projection.detail.as_ptr(), original_pointer);
    assert_eq!(projection.detail.capacity(), PERSISTENT_PROBE_DIAGNOSTIC_BYTES);
    drop(projection);
    drop(original);
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 0);
    {
        let slot = alias.shared.diagnostic.borrow();
        let error = slot.as_ref().unwrap();
        assert_eq!(error.detail.as_ptr(), original_pointer);
        assert_eq!(error.detail.capacity(), PERSISTENT_PROBE_DIAGNOSTIC_BYTES);
    }
    drop(alias);
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!weak.state(Role::Shared).payload_alive);
    assert!(weak.state(Role::Shared).backing_held_by_this_view);
    // Final Weak retention holds the containing Rc allocation, not its already
    // destroyed Diagnostic/String payload; no deallocation receipt is inferred.
}

#[derive(Clone, Copy)]
struct ProbeErrorOverlap {
    stored: Option<(usize, usize)>,
    incoming: (usize, usize),
}
thread_local! {
    static OBSERVE_PROBE_OVERLAP: Cell<bool> = const { Cell::new(false) };
    static PROBE_OVERLAP: Cell<Option<ProbeErrorOverlap>> = const { Cell::new(None) };
}
// This observer is called only in cfg(test,windows), before the real error is
// moved and before the old String is retired. It stores fixed scalars only.
pub(in crate::playback::session::source) fn observe_probe_error_replacement<A: provider::Authority>(
    shared: &Shared<A>,
    incoming: &provider::Error,
) {
    if !OBSERVE_PROBE_OVERLAP.with(Cell::get) {
        return;
    }
    let stored = shared.diagnostic.borrow();
    PROBE_OVERLAP.with(|slot| slot.set(Some(ProbeErrorOverlap {
        stored: stored.as_ref().map(|error| (
            error.detail.as_ptr() as usize,
            error.detail.capacity(),
        )),
        incoming: (
            incoming.diagnostic.detail.as_ptr() as usize,
            incoming.diagnostic.detail.capacity(),
        ),
    })));
}
fn maximum_probe_error() -> provider::Error {
    provider::Error {
        fault: crate::playback::typed_transport::SourceFault::ReadIo(1117),
        diagnostic: provider::Diagnostic {
            cause: provider::Cause::Io,
            os_code: Some(1117),
            detail: "🙂".repeat(512),
        },
    }
}

#[test]
fn t_source_probe_overlap_actual_replacement_observes_old_and_incoming_originals() {
    let (original, _) = owner();
    let old = maximum_probe_error().diagnostic;
    let old_pointer = old.detail.as_ptr() as usize;
    *original.shared.diagnostic.borrow_mut() = Some(old);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let observation = crate::import_source::identify(&path).unwrap();
    PROBE_OVERLAP.with(|slot| slot.set(None));
    OBSERVE_PROBE_OVERLAP.with(|enabled| enabled.set(true));
    let result = original.probe(&observation, crate::decoder_core::Cancellation::default());
    OBSERVE_PROBE_OVERLAP.with(|enabled| enabled.set(false));
    assert!(matches!(result, Err(crate::metadata::technical::ProbeError::Unsupported)));
    let actual = PROBE_OVERLAP.with(Cell::get).expect("Real map_err boundary observed");
    assert_eq!(actual.stored, Some((old_pointer, PERSISTENT_PROBE_DIAGNOSTIC_BYTES)));
    assert_ne!(actual.incoming.0, old_pointer);
    assert!(actual.incoming.1 > 0);
    assert!(actual.incoming.1 <= PROBE_REPLACEMENT_ERROR_WORK_BYTES);
    assert_eq!(
        original.shared.diagnostic.borrow().as_ref().unwrap().detail.as_ptr() as usize,
        actual.incoming.0,
        "The observed incoming original moves into the retained slot"
    );

    // Both maximum payloads are synthetic; the observation above exercises a
    // natural short incoming error with a synthetic maximum old retained error.
    *original.shared.diagnostic.borrow_mut() = Some(maximum_probe_error().diagnostic);
    let (incoming, calls, bytes) = performance_support::allocations(maximum_probe_error);
    assert_eq!((calls, bytes), (1, PROBE_REPLACEMENT_ERROR_WORK_BYTES as u64));
    OBSERVE_PROBE_OVERLAP.with(|enabled| enabled.set(true));
    observe_probe_error_replacement(&original.shared, &incoming);
    OBSERVE_PROBE_OVERLAP.with(|enabled| enabled.set(false));
    let peak = PROBE_OVERLAP.with(Cell::get).unwrap();
    let stored = peak.stored.unwrap();
    assert_ne!(stored.0, peak.incoming.0);
    assert_eq!(stored.1, PERSISTENT_PROBE_DIAGNOSTIC_BYTES);
    assert_eq!(peak.incoming.1, PROBE_REPLACEMENT_ERROR_WORK_BYTES);
    assert_eq!(stored.1 + peak.incoming.1, 4096);
    let (_, calls, bytes) = performance_support::allocations(|| {
        *original.shared.diagnostic.borrow_mut() = Some(incoming.diagnostic);
    });
    assert_eq!((calls, bytes), (0, 0), "Replacement moves rather than clones");
    assert_eq!(
        original.shared.diagnostic.borrow().as_ref().unwrap().detail.as_ptr() as usize,
        peak.incoming.0
    );
}

#[test]
fn t_source_probe_overlap_returned_clones_survive_replacement_and_provider_destruction() {
    let (original, drops) = owner();
    *original.shared.diagnostic.borrow_mut() = Some(maximum_probe_error().diagnostic);
    let stored_pointer = original.shared.diagnostic.borrow().as_ref().unwrap().detail.as_ptr();
    let (projections, calls, bytes) = performance_support::allocations(|| {
        [original.diagnostic().unwrap(), original.diagnostic().unwrap()]
    });
    assert_eq!((calls, bytes), (2, 2 * PERSISTENT_PROBE_DIAGNOSTIC_BYTES as u64));
    assert_ne!(projections[0].detail.as_ptr(), stored_pointer);
    assert_ne!(projections[1].detail.as_ptr(), stored_pointer);
    assert_ne!(projections[0].detail.as_ptr(), projections[1].detail.as_ptr());
    *original.shared.diagnostic.borrow_mut() = Some(provider::Diagnostic {
        cause: provider::Cause::Canceled,
        os_code: None,
        detail: "replacement".into(),
    });
    drop(original);
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    for projection in projections {
        assert_eq!(projection.cause, provider::Cause::Io);
        assert_eq!(projection.os_code, Some(1117));
        assert_eq!(projection.detail.chars().count(), 512);
        assert_eq!(projection.detail.capacity(), PERSISTENT_PROBE_DIAGNOSTIC_BYTES);
    }
    // Two is this finite control's sample, not a public API limit. A caller can
    // repeat the getter and retain more independent Strings outside this root.
}
