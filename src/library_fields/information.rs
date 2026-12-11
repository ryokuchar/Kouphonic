//! Bounded committed-target summary. Original SQL admission follows every clone.
use super::{FieldId, InformationRoles};
use crate::query::TrackId;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
#[derive(Clone, Debug, Default)]
pub struct Budget(Arc<AtomicUsize>);
#[derive(Clone, Debug)]
pub struct Lease {
    _charge: Arc<Charge>,
}
#[derive(Debug)]
struct Charge(Arc<AtomicUsize>, AtomicUsize);
pub struct ProjectionLease(Arc<Charge>);
impl Drop for ProjectionLease {
    fn drop(&mut self) {self.0.1.fetch_sub(1,Ordering::AcqRel);}
}
impl Lease {
    /// Two original UI projections, including retained accessibility clones.
    /// Repainting/navigation cannot allocate an uncharged third projection.
    pub fn projection(&self)->Option<Arc<ProjectionLease>> {
        self._charge.1.try_update(Ordering::AcqRel,Ordering::Acquire,|n|(n<2).then_some(n+1)).ok()?;
        Some(Arc::new(ProjectionLease(self._charge.clone())))
    }
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
impl Budget {
    pub fn reserve(&self) -> Option<Lease> {
        self.0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 3).then_some(n + 1)
            })
            .ok()?;
        Some(Lease {
            _charge: Arc::new(Charge(self.0.clone(), AtomicUsize::new(0))),
        })
    }
    pub fn reserved_bytes(&self) -> usize {
        self.0.load(Ordering::Acquire) * 512 * 1024
    }
}
#[derive(Debug)]
pub struct Value {
    pub field: FieldId,
    pub ordinal: u32,
    pub text: String,
}
impl Value {
    pub fn project(field: FieldId, ordinal: u32, raw: &str) -> Self {
        Self {
            field,
            ordinal,
            text: super::projection::cell_text(raw, VALUE_PREFIX),
        }
    }
}
#[derive(Debug)]
pub struct Information {
    pub admission: Lease,
    pub track: TrackId,
    pub revision: u64,
    pub database: u64,
    pub source: crate::metadata::artwork::SourceObservation,
    pub roles: InformationRoles,
    pub values: Vec<Value>,
}
pub const VALUE_PREFIX: usize = 192;
pub const MAX_INFORMATION_BYTES: usize = 64 * 1024;
