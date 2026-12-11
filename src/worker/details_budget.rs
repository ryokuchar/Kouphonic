//! Coordinated Details payload accounting, not a process-memory estimate.
//! Historical bases can each retain a 64-KiB document. Admission precedes SQL
//! decoding and covers SQL scratch, the reply, two cached UI projections and
//! one projection construction. Existing value continuation remains 32 KiB.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
pub const DETAILS_SLOTS: usize = 2;
pub const DETAILS_REPLY_BYTES: usize =
    2 * crate::library_fields::snapshot::MAX_STORED_BASE_BYTES + 512 * 1024;
pub const DETAILS_TEXT_BYTES: usize =
    crate::library_fields::snapshot::MAX_STORED_BASE_BYTES + 512 * 1024;
pub const DETAILS_SCRATCH_BYTES: usize =
    2 * crate::library_fields::snapshot::MAX_STORED_BASE_BYTES + 512 * 1024;
pub const DETAILS_PAGE_BYTES: usize =
    DETAILS_SCRATCH_BYTES + DETAILS_REPLY_BYTES + 3 * DETAILS_TEXT_BYTES;
#[derive(Clone, Debug, Default)]
pub struct DetailsBudget {
    used: Arc<AtomicUsize>,
}
#[derive(Clone, Debug)]
pub struct DetailsLease {
    charge: Arc<Charge>,
}
#[derive(Debug)]
struct Charge {
    used: Arc<AtomicUsize>,
    projections: AtomicUsize,
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.used.fetch_sub(1, Ordering::AcqRel);
    }
}
pub struct ProjectionLease {
    charge: Arc<Charge>,
}
impl Drop for ProjectionLease {
    fn drop(&mut self) {
        self.charge.projections.fetch_sub(1, Ordering::AcqRel);
    }
}
impl DetailsBudget {
    pub fn reserve(&self) -> Option<DetailsLease> {
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                (used < DETAILS_SLOTS).then_some(used + 1)
            })
            .ok()?;
        Some(DetailsLease {
            charge: Arc::new(Charge {
                used: self.used.clone(),
                projections: AtomicUsize::new(0),
            }),
        })
    }
    pub fn reserved_bytes(&self) -> usize {
        self.used.load(Ordering::Acquire) * DETAILS_PAGE_BYTES
    }
}
impl DetailsLease {
    pub fn projection(&self) -> Option<ProjectionLease> {
        self.charge
            .projections
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                (used < 2).then_some(used + 1)
            })
            .ok()?;
        Some(ProjectionLease {
            charge: self.charge.clone(),
        })
    }
}
