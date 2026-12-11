//! Bounded display-only copies. No certificate/state/raw-tag ownership or sampling.
use super::*;
use crate::processing::eq as p;
use std::sync::Weak;

/// Trusted geometry copied only from P's actual immutable compiled descriptor.
/// Its identity excludes scalar gain and all operation/source/receipt revisions.
#[derive(Debug)]
pub struct EqCoefficientGeometry {
    views: c::BoundedVec<p::CoefficientView, { c::MAX_POINTS }>,
    response: p::ResponseIdentity,
}
impl EqCoefficientGeometry {
    #[cfg(test)]
    pub(crate) fn retained_capacity(&self) -> usize {
        self.views.retained_capacity()
    }
    pub fn views(&self) -> &[p::CoefficientView] {
        self.views.as_slice()
    }
    pub fn response_identity(&self) -> &p::ResponseIdentity {
        &self.response
    }
    pub(super) fn from_compiled(
        compiled: &p::CompiledDsp,
        previous: Option<&Arc<Self>>,
    ) -> Arc<Self> {
        let response = compiled.response_identity();
        if let Some(previous) = previous
            && previous.response == response
            && previous.views.as_slice().len() == compiled.coefficient_view().len()
            && previous
                .views
                .as_slice()
                .iter()
                .zip(compiled.coefficient_view())
                .all(|(a, b)| {
                    a.band.id == b.band.id
                        && a.band.frequency_hz.to_bits() == b.band.frequency_hz.to_bits()
                        && a.band.gain_db.to_bits() == b.band.gain_db.to_bits()
                        && a.band.q.to_bits() == b.band.q.to_bits()
                        && a.activity == b.activity
                        && a.coefficients.values().map(f64::to_bits)
                            == b.coefficients.values().map(f64::to_bits)
                })
        {
            return previous.clone();
        }
        Arc::new(Self {
            views: c::BoundedVec::new(compiled.coefficient_view().copied().collect())
                .expect("P descriptor is bounded to32 bands"),
            response,
        })
    }
}

/// Geometry and receipt identity are deliberately separate. Only an explicit
/// matching native-write receipt can create the applied variant of this payload.
#[derive(Debug)]
pub struct EqCoefficientSnapshot {
    key: c::DspKey,
    profile: Arc<c::EqProfile>,
    geometry: Arc<EqCoefficientGeometry>,
    accepted_span: Option<c::AcceptedOutputSpan>,
    numerical_policy: u32,
}
impl EqCoefficientSnapshot {
    pub fn key(&self) -> &c::DspKey {
        &self.key
    }
    pub fn profile(&self) -> &c::EqProfile {
        &self.profile
    }
    pub fn geometry(&self) -> &Arc<EqCoefficientGeometry> {
        &self.geometry
    }
    pub fn accepted_span(&self) -> Option<c::AcceptedOutputSpan> {
        self.accepted_span
    }
    pub fn numerical_policy(&self) -> u32 {
        self.numerical_policy
    }
    pub(super) fn candidate(
        key: c::DspKey,
        profile: Arc<c::EqProfile>,
        geometry: Arc<EqCoefficientGeometry>,
    ) -> Arc<Self> {
        Arc::new(Self {
            key,
            profile,
            geometry,
            accepted_span: None,
            numerical_policy: p::NUMERICAL_POLICY,
        })
    }
    pub(super) fn accepted(&self, span: c::AcceptedOutputSpan) -> Arc<Self> {
        debug_assert!(span.matches(&self.key));
        Arc::new(Self {
            key: self.key.clone(),
            profile: self.profile.clone(),
            geometry: self.geometry.clone(),
            accepted_span: Some(span),
            numerical_policy: self.numerical_policy,
        })
    }
    /// A source-bound accepted view may share identical rounded coefficients,
    /// but it must carry the effective B key rather than its allocation anchor A.
    /// A changed rate/precision requires a fresh actual numerical geometry.
    pub(super) fn accepted_for(
        &self,
        key: &c::DspKey,
        span: c::AcceptedOutputSpan,
    ) -> Result<Arc<Self>, c::ContractError> {
        let response = self.geometry.response_identity();
        if !span.matches(key)
            || key.profile_id != self.key.profile_id
            || key.profile_revision != self.key.profile_revision
            || key.document_revision != self.key.document_revision
            || key.dsp_revision != self.key.dsp_revision
            || key.rate != response.rate
            || key.precision != response.precision
            || key.profile_id != self.profile.id
            || key.profile_revision != self.profile.revision
        {
            return Err(c::ContractError::Identity);
        }
        Ok(Arc::new(Self {
            key: key.clone(),
            profile: self.profile.clone(),
            geometry: self.geometry.clone(),
            accepted_span: Some(span),
            numerical_policy: self.numerical_policy,
        }))
    }
    /// Cross-check against the independent immutable last-applied profile record.
    pub fn matches_applied(&self, applied: &c::AppliedProfileSnapshot) -> bool {
        self.key == applied.key
            && *self.profile == applied.profile
            && self.accepted_span == Some(applied.accepted_span)
    }
}

#[derive(Debug)]
pub struct EqCoefficientFailure {
    pub key: c::DspKey,
    pub error: p::DspError,
}
/// Only the latest candidate/failure and one independent last-applied payload.
/// Cloning a normal Application snapshot shares these copies; it never samples.
#[derive(Clone, Debug, Default)]
pub struct EqCoefficientProjection {
    pub(super) candidate: Option<Arc<EqCoefficientSnapshot>>,
    pub(super) applied: Option<Arc<EqCoefficientSnapshot>>,
    pub(super) unavailable: Option<Arc<EqCoefficientFailure>>,
}
impl EqCoefficientProjection {
    #[cfg(test)]
    pub(crate) fn test_applied(
        applied: &c::AppliedProfileSnapshot,
        compiled: &p::CompiledDsp,
    ) -> Self {
        let candidate = EqCoefficientSnapshot::candidate(
            applied.key.clone(),
            Arc::new(applied.profile.clone()),
            EqCoefficientGeometry::from_compiled(compiled, None),
        );
        Self {
            applied: Some(candidate.accepted(applied.accepted_span)),
            ..Self::default()
        }
    }

    pub fn candidate(&self) -> Option<&Arc<EqCoefficientSnapshot>> {
        self.candidate.as_ref()
    }
    pub fn applied(&self) -> Option<&Arc<EqCoefficientSnapshot>> {
        self.applied.as_ref()
    }
    pub fn unavailable(&self) -> Option<&Arc<EqCoefficientFailure>> {
        self.unavailable.as_ref()
    }
    pub(super) fn clear_candidate(&mut self, key: &c::DspKey) {
        if self.candidate.as_ref().is_some_and(|v| v.key() == key) {
            self.candidate = None;
        }
    }
}

/// Optional UI-thread cursor. Hidden calls do no projection/cloning and do not
/// advance identity. Weak observations retain no historical payload/certificate.
#[derive(Default)]
pub struct EqCoefficientCursor {
    candidate: Option<Weak<EqCoefficientSnapshot>>,
    applied: Option<Weak<EqCoefficientSnapshot>>,
    unavailable: Option<Weak<EqCoefficientFailure>>,
    candidate_geometry: Option<Weak<EqCoefficientGeometry>>,
    applied_geometry: Option<Weak<EqCoefficientGeometry>>,
}
#[derive(Clone, Debug)]
pub struct EqCoefficientUpdate {
    pub projection: EqCoefficientProjection,
    pub candidate_geometry_changed: bool,
    pub applied_geometry_changed: bool,
}
fn same_owner<T>(previous: &Option<Weak<T>>, current: Option<&Arc<T>>) -> bool {
    match (previous, current) {
        (None, None) => true,
        (Some(previous), Some(current)) => std::ptr::eq(previous.as_ptr(), Arc::as_ptr(current)),
        _ => false,
    }
}
impl EqCoefficientCursor {
    pub fn take_changed(
        &mut self,
        projection: &EqCoefficientProjection,
        visible: bool,
    ) -> Option<EqCoefficientUpdate> {
        if !visible {
            return None;
        }
        if same_owner(&self.candidate, projection.candidate())
            && same_owner(&self.applied, projection.applied())
            && same_owner(&self.unavailable, projection.unavailable())
        {
            return None;
        }
        let candidate_geometry = projection.candidate().map(|v| v.geometry());
        let applied_geometry = projection.applied().map(|v| v.geometry());
        let update = EqCoefficientUpdate {
            projection: projection.clone(),
            candidate_geometry_changed: candidate_geometry
                .is_some_and(|v| !same_owner(&self.candidate_geometry, Some(v))),
            applied_geometry_changed: applied_geometry
                .is_some_and(|v| !same_owner(&self.applied_geometry, Some(v))),
        };
        self.candidate = projection.candidate().map(Arc::downgrade);
        self.applied = projection.applied().map(Arc::downgrade);
        self.unavailable = projection.unavailable().map(Arc::downgrade);
        // Temporary unavailability changes receipts/legends, not cached geometry.
        if let Some(geometry) = candidate_geometry {
            self.candidate_geometry = Some(Arc::downgrade(geometry));
        }
        if let Some(geometry) = applied_geometry {
            self.applied_geometry = Some(Arc::downgrade(geometry));
        }
        Some(update)
    }
}
