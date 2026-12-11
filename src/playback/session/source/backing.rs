//! Requested-layout facts for one original persistent source-provider family.
//! No file/decoder/device operation, authority validation or admission occurs.
//! Rc observations stay on the original serial owner; only Copy reports may
//! cross threads. Every witness borrows the original allocation via Weak.
use super::{Owner, Shared, provider};
use std::{alloc::Layout, cell::{Cell, RefCell}, sync::atomic::{AtomicBool, AtomicUsize}};
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
use std::{any::TypeId, rc::{Rc, Weak as RcWeak}, sync::{Arc, Weak as ArcWeak}};

// Shared::diagnostic stores one last probe failure independently of the three
// registered entries. Owner::probe moves a bounded provider error into this slot;
// it survives probe return and all facade clones share the same original String.
// Precharge it for the persistent family lifetime. A replacement's incoming
// error and diagnostic()'s copied String retain their separate caller/work
// allowances. Shared's inline Option/Diagnostic is already in its Rc request.
pub(crate) const PERSISTENT_PROBE_DIAGNOSTIC_BYTES: usize =
    provider::DIAGNOSTIC_DETAIL_REQUESTED_MAX_BYTES;

// One synchronous serial probe returns one final Error before map_err replaces
// Shared's old diagnostic. Reserve that incoming String while the old payload
// still lives under PERSISTENT_PROBE_DIAGNOSTIC_BYTES. Probe results return a
// scalar ProbeError rather than another retained Diagnostic. This conservative
// cross-backend boundary envelope preserves separate internal native error/work
// allowances and excludes caller-retained diagnostic() clones.
pub(crate) const PROBE_REPLACEMENT_ERROR_WORK_BYTES: usize =
    provider::DIAGNOSTIC_DETAIL_REQUESTED_MAX_BYTES;

pub(crate) type Result<T> = std::result::Result<T, BackingError>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackingError {
    LayoutOverflow,
    #[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
    ProviderBorrowed,
    #[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
    PrivateLayoutMismatch,
    #[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
    DuplicateAllocation,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RefCountKind {
    Rc,
    Arc,
}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Shared,
    Authority,
    SourceActive,
    ProviderActive,
    CaptureLive,
}

/// Requested Rust allocation bytes, including two original reference counts,
/// padding before the actual payload and tail alignment. Not allocator/OS/RSS
/// overhead. This RcInner/ArcInner header convention is tied to the held Rust
/// toolchain; focused allocation controls independently check actual requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestedAllocation {
    pub kind: RefCountKind,
    pub header_bytes: usize,
    pub payload_offset: usize,
    pub payload_bytes: usize,
    pub payload_align: usize,
    pub requested_bytes: usize,
    pub allocation_align: usize,
}
impl RequestedAllocation {
    fn new(kind: RefCountKind, payload: Layout) -> Result<Self> {
        let header = match kind {
            RefCountKind::Rc => Layout::new::<[Cell<usize>; 2]>(),
            RefCountKind::Arc => Layout::new::<[AtomicUsize; 2]>(),
        };
        let (full, payload_offset) = header
            .extend(payload)
            .map_err(|_| BackingError::LayoutOverflow)?;
        let full = full.pad_to_align();
        Ok(Self {
            kind,
            header_bytes: header.size(),
            payload_offset,
            payload_bytes: payload.size(),
            payload_align: payload.align(),
            requested_bytes: full.size(),
            allocation_align: full.align(),
        })
    }
    fn rc<T>() -> Result<Self> {
        Self::new(RefCountKind::Rc, Layout::new::<T>())
    }
    fn arc<T>() -> Result<Self> {
        Self::new(RefCountKind::Arc, Layout::new::<T>())
    }
}

/// One allocation per row, not per Rc/Arc handle or source/facade alias.
/// Contained layouts below are explanatory SUBSETS, never additional summands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PersistentBackingLayout {
    /// Shared Rc, authority Rc, source-active Rc, provider-active Arc, capture-live Arc.
    pub allocations: [RequestedAllocation; 5],
    pub total_requested_bytes: usize,
    pub contained_provider_inline_bytes: usize,
    pub contained_inspection_inline_bytes: usize,
    pub owner_handle_inline_bytes: usize,
    pub registered_capacity: usize,
    pub capture_capacity: usize,
}
/// Setup-only preconstruction quote for the actual constructor's A. The method
/// on a constructed Owner below returns the same type/layout facts. Nested A
/// allocations, runtime payloads, registered-entry heaps and per-source/capture
/// heaps retain their separate original owners; none is inferred free here.
pub(crate) fn persistent_backing_layout<A: provider::Authority + 'static>()
-> Result<PersistentBackingLayout> {
    let allocations = [
        RequestedAllocation::rc::<Shared<A>>()?,
        RequestedAllocation::rc::<RefCell<A>>()?,
        RequestedAllocation::rc::<Cell<usize>>()?,
        RequestedAllocation::arc::<AtomicBool>()?,
        RequestedAllocation::arc::<AtomicUsize>()?,
    ];
    let total_requested_bytes = allocations.iter().try_fold(0usize, |sum, row| {
        sum.checked_add(row.requested_bytes)
            .ok_or(BackingError::LayoutOverflow)
    })?;
    Ok(PersistentBackingLayout {
        allocations,
        total_requested_bytes,
        contained_provider_inline_bytes: std::mem::size_of::<provider::DecoderProvider<A>>(),
        contained_inspection_inline_bytes: std::mem::size_of::<provider::Inspection>(),
        owner_handle_inline_bytes: std::mem::size_of::<Owner<A>>(),
        registered_capacity: provider::MAX_REGISTERED,
        capture_capacity: 2,
    })
}

// Const scalar companion for an enclosing unchanged fixed-root assertion. Its
// checked result is cross-checked against std::alloc::Layout and actual requests.
const fn requested_bytes_const<T>(kind: RefCountKind) -> Option<usize> {
    let (header_size, header_align) = match kind {
        RefCountKind::Rc => (
            std::mem::size_of::<[Cell<usize>; 2]>(),
            std::mem::align_of::<[Cell<usize>; 2]>(),
        ),
        RefCountKind::Arc => (
            std::mem::size_of::<[AtomicUsize; 2]>(),
            std::mem::align_of::<[AtomicUsize; 2]>(),
        ),
    };
    let value_align = std::mem::align_of::<T>();
    let allocation_align = if value_align > header_align {
        value_align
    } else {
        header_align
    };
    let padded_header = match header_size.checked_add(value_align - 1) {
        Some(n) => n & !(value_align - 1),
        None => return None,
    };
    let full = match padded_header.checked_add(std::mem::size_of::<T>()) {
        Some(n) => n,
        None => return None,
    };
    let full = match full.checked_add(allocation_align - 1) {
        Some(n) => n & !(allocation_align - 1),
        None => return None,
    };
    if full > isize::MAX as usize {
        None
    } else {
        Some(full)
    }
}
pub(crate) const fn persistent_backing_requested_bytes<A: provider::Authority>() -> Option<usize> {
    let values = [
        requested_bytes_const::<Shared<A>>(RefCountKind::Rc),
        requested_bytes_const::<RefCell<A>>(RefCountKind::Rc),
        requested_bytes_const::<Cell<usize>>(RefCountKind::Rc),
        requested_bytes_const::<AtomicBool>(RefCountKind::Arc),
        requested_bytes_const::<AtomicUsize>(RefCountKind::Arc),
    ];
    let mut total = 0usize;
    let mut index = 0;
    while index < values.len() {
        let value = match values[index] {
            Some(n) => n,
            None => return None,
        };
        total = match total.checked_add(value) {
            Some(n) => n,
            None => return None,
        };
        index += 1;
    }
    Some(total)
}

// Unsizing temporary original Rc/Arc clones creates no extra payload/control
// allocation. Marker vtables have no authority/state accessor or destructor hook.
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
trait RcPayload: 'static {}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
impl<T: 'static> RcPayload for T {}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
trait ArcPayload: Send + Sync + 'static {}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
impl<T: Send + Sync + 'static> ArcPayload for T {}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AllocationIdentity {
    kind: RefCountKind,
    payload_address: usize,
}
/// Identity is valid only while a witness retains that original allocation.
/// Do not retain/replay numeric addresses after its final backing release.
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AllocationState {
    pub role: Role,
    pub identity: AllocationIdentity,
    pub layout: RequestedAllocation,
    pub strong: usize,
    /// Standard Weak counts are not observable after last strong disappearance.
    pub weak_if_payload_alive: Option<usize>,
    pub payload_alive: bool,
    /// This view itself retains Weak backing even after payload destruction.
    pub backing_held_by_this_view: bool,
}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
struct RcBacking {
    weak: RcWeak<dyn RcPayload>,
    identity: AllocationIdentity,
    layout: RequestedAllocation,
    payload_type: TypeId,
}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
impl RcBacking {
    fn original<T: 'static>(owner: &Rc<T>) -> Result<Self> {
        let layout = RequestedAllocation::new(RefCountKind::Rc, Layout::for_value(owner.as_ref()))?;
        let erased: Rc<dyn RcPayload> = owner.clone();
        let identity = AllocationIdentity {
            kind: RefCountKind::Rc,
            payload_address: Rc::as_ptr(&erased) as *const () as usize,
        };
        Ok(Self {
            weak: Rc::downgrade(&erased),
            identity,
            layout,
            payload_type: TypeId::of::<T>(),
        })
    }
    fn state(&self, role: Role) -> AllocationState {
        let strong = self.weak.strong_count();
        AllocationState {
            role,
            identity: self.identity,
            layout: self.layout,
            strong,
            weak_if_payload_alive: (strong != 0).then(|| self.weak.weak_count()),
            payload_alive: strong != 0,
            backing_held_by_this_view: true,
        }
    }
}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
struct ArcBacking {
    weak: ArcWeak<dyn ArcPayload>,
    identity: AllocationIdentity,
    layout: RequestedAllocation,
}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
impl ArcBacking {
    fn original<T: Send + Sync + 'static>(owner: &Arc<T>) -> Result<Self> {
        let layout =
            RequestedAllocation::new(RefCountKind::Arc, Layout::for_value(owner.as_ref()))?;
        let erased: Arc<dyn ArcPayload> = owner.clone();
        let identity = AllocationIdentity {
            kind: RefCountKind::Arc,
            payload_address: Arc::as_ptr(&erased) as *const () as usize,
        };
        Ok(Self {
            weak: Arc::downgrade(&erased),
            identity,
            layout,
        })
    }
    fn state(&self, role: Role) -> AllocationState {
        let strong = self.weak.strong_count();
        AllocationState {
            role,
            identity: self.identity,
            layout: self.layout,
            strong,
            weak_if_payload_alive: (strong != 0).then(|| self.weak.weak_count()),
            payload_alive: strong != 0,
            backing_held_by_this_view: true,
        }
    }
}

/// I's private DecoderProvider helper returns this by borrowing its SAME
/// authority Rc and active Arc. No contained Provider/Inspection is copied.
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
pub(crate) struct ProviderBackingWitness {
    authority: RcBacking,
    active: ArcBacking,
}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
impl ProviderBackingWitness {
    pub(crate) fn from_original<A: provider::Authority + 'static>(
        authority: &Rc<RefCell<A>>,
        active: &Arc<AtomicBool>,
    ) -> Result<Self> {
        Ok(Self {
            authority: RcBacking::original(authority)?,
            active: ArcBacking::original(active)?,
        })
    }
}
/// Non-Send original-owner view: keep on the serial worker. It creates no
/// bookkeeping allocation or strong source/authority/permit/runtime alias.
/// Holding this view intentionally retains the five original Weak backings.
/// No admission, source/runtime permission or retirement credit is supplied.
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
pub(crate) struct PersistentBacking {
    shared: RcBacking,
    private: ProviderBackingWitness,
    source_active: RcBacking,
    capture_live: ArcBacking,
    layout: PersistentBackingLayout,
}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PersistentBackingState {
    pub allocations: [AllocationState; 5],
    pub total_backing_bytes_held_by_view: usize,
    /// Not a backing-deallocation receipt: drop all final Weak owners too.
    pub all_payloads_gone: bool,
}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
impl PersistentBacking {
    pub(crate) const INLINE_BYTES: usize = std::mem::size_of::<Self>();
    pub(crate) fn layout(&self) -> PersistentBackingLayout {
        self.layout
    }
    pub(crate) fn snapshot(&self) -> PersistentBackingState {
        let allocations = [
            self.shared.state(Role::Shared),
            self.private.authority.state(Role::Authority),
            self.source_active.state(Role::SourceActive),
            self.private.active.state(Role::ProviderActive),
            self.capture_live.state(Role::CaptureLive),
        ];
        PersistentBackingState {
            all_payloads_gone: allocations.iter().all(|row| !row.payload_alive),
            allocations,
            total_backing_bytes_held_by_view: self.layout.total_requested_bytes,
        }
    }
}
#[cfg(any(test, feature = "ordinary-owner-verification", feature = "native-owner-hooks"))]
impl<A: provider::Authority + 'static> Owner<A> {
    pub(crate) fn requested_persistent_backing(&self) -> Result<PersistentBackingLayout> {
        persistent_backing_layout::<A>()
    }
    /// The actual DecoderProvider is immutably borrowed only for I's private
    /// accessor. A reentrant borrow refuses reporting without panicking or
    /// advancing any provider/source state. The accessor must allocate nothing.
    pub(crate) fn observe_persistent_backing(
        &self,
        private: impl FnOnce(&provider::DecoderProvider<A>) -> Result<ProviderBackingWitness>,
    ) -> Result<PersistentBacking> {
        let layout = self.requested_persistent_backing()?;
        let private = {
            let provider = self
                .shared
                .provider
                .try_borrow()
                .map_err(|_| BackingError::ProviderBorrowed)?;
            private(&provider)?
        };
        if private.authority.layout != layout.allocations[1]
            || private.authority.payload_type != TypeId::of::<RefCell<A>>()
            || private.active.layout != layout.allocations[3]
        {
            return Err(BackingError::PrivateLayoutMismatch);
        }
        let view = PersistentBacking {
            shared: RcBacking::original(&self.shared)?,
            private,
            source_active: RcBacking::original(&self.shared.active)?,
            capture_live: ArcBacking::original(&self.shared.capture_live)?,
            layout,
        };
        let rows = view.snapshot().allocations;
        for index in 0..rows.len() {
            if rows[..index]
                .iter()
                .any(|row| row.identity == rows[index].identity)
            {
                return Err(BackingError::DuplicateAllocation);
            }
        }
        Ok(view)
    }
}

#[cfg(all(test, windows))]
#[path = "../../../../dev/tests/source_provider_backing.rs"]
pub(crate) mod controls;

#[cfg(feature="ordinary-owner-verification")]
impl PersistentBackingState {
    pub(crate) fn diagnostic_original_ranges(self)->[(usize,usize,usize);5]{
        self.allocations.map(|r|(r.identity.payload_address-r.layout.payload_offset,
            r.layout.requested_bytes,r.layout.allocation_align))
    }
}
