//! Immutable cost facts, never a numerical or device-admission permission.
use super::*;

pub const ORDINARY_COST_POLICY: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrdinaryCostKind {
    SingleInputNativeNormalUnityV1,
    NativeOutputNormalOrMuteV1,
    NativeConvexMixV1,
}

/// Authenticated from private P objects. R must bind the exact owner/key/view;
/// I additionally owns tuple, quantum, native/scheduler budget and all-owner gates.
/// No public constructor, serialization, state owner or runtime permit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrdinaryCostWitness {
    kind: OrdinaryCostKind,
    precision: Precision,
}
impl OrdinaryCostWitness {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub fn kind(self) -> OrdinaryCostKind {
        self.kind
    }
    pub fn precision(self) -> Precision {
        self.precision
    }
    pub fn revision(self) -> u32 {
        ORDINARY_COST_POLICY
    }
    pub fn numerical_policy(self) -> u32 {
        NUMERICAL_POLICY
    }
    pub fn ramp_policy(self) -> u32 {
        RAMP_POLICY
    }
}
fn witness(precision: Precision, kind: OrdinaryCostKind) -> OrdinaryCostWitness {
    OrdinaryCostWitness { kind, precision }
}
fn placement(p: Placement, precision: Precision) -> bool {
    p.post == PlacedScale::UNITY
        && p.global == p.input
        && scaling::uses_native_factor(p.input, precision)
}
impl CompiledDsp {
    /// O(1) scalar-cost metadata, excluding geometry and numerical safety checks.
    pub fn ordinary_scalar_cost_class(&self) -> Option<OrdinaryCostWitness> {
        (self.unity_interiors
            && (self.len == 0 || self.scales[self.len] == PlacedScale::UNITY)
            && scaling::uses_native_factor(self.scales[0], self.precision))
        .then(|| {
            witness(
                self.precision,
                OrdinaryCostKind::SingleInputNativeNormalUnityV1,
            )
        })
    }
}
impl GainTarget {
    pub fn ordinary_scalar_cost_class(&self) -> Option<OrdinaryCostWitness> {
        (self.key.unity_interiors
            && self.interior == 0
            && placement(self.placement, self.key.precision))
        .then(|| {
            witness(
                self.key.precision,
                OrdinaryCostKind::SingleInputNativeNormalUnityV1,
            )
        })
    }
}
impl GainRampPlan {
    pub fn state_compatible(&self, bank: &CompiledDsp) -> bool {
        self.key.matches(bank)
    }
    /// Whole private plan, not an endpoint selected by a caller. Equal native
    /// input/global endpoints interpolate identically, giving exact unity post.
    /// Positive normalized interpolation rounds within its native endpoint hull;
    /// consequently every complete input factor remains normal (proof in handoff).
    pub fn ordinary_scalar_cost_class(&self) -> Option<OrdinaryCostWitness> {
        (self.key.unity_interiors
            && self.interior == 0
            && placement(self.from, self.key.precision)
            && placement(self.to, self.key.precision))
        .then(|| {
            witness(
                self.key.precision,
                OrdinaryCostKind::SingleInputNativeNormalUnityV1,
            )
        })
    }
    /// Check the actual reanchored whole plan before adopting it. None is a cost
    /// refusal, not a numerical failure. Existing reanchor arithmetic is unchanged.
    pub fn ordinary_reanchor_from(
        &self,
        actual: &GainTarget,
    ) -> DspResult<Option<(Self, OrdinaryCostWitness)>> {
        let plan = self.reanchor_from(actual)?;
        Ok(plan.ordinary_scalar_cost_class().map(|w| (plan, w)))
    }
}

fn endpoint_field(x: f64, precision: Precision) -> Option<u32> {
    if !x.is_finite() || !(0.0..=1.0).contains(&x) {
        return None;
    }
    if x == 0.0 {
        return Some(0);
    }
    let field = match precision {
        Precision::F32 => {
            let native = x as f32;
            if native as f64 != x {
                return None;
            }
            (native.to_bits() >> 23) & 255
        }
        Precision::F64 => ((x.to_bits() >> 52) & 2047) as u32,
    };
    (field != 0).then_some(field)
}
pub(super) fn output_class(
    precision: Precision,
    from: f64,
    to: f64,
    total: NonZeroU32,
) -> Option<OrdinaryCostWitness> {
    let a = endpoint_field(from, precision)?;
    let b = endpoint_field(to, precision)?;
    // Both-positive native interpolation stays in the normal endpoint hull.
    // For one zero endpoint, positive weights >= 1/(2*N). This conservative
    // exponent test prevents even a single positive subnormal gain/fallback.
    if total.get() > 1 && (a == 0) != (b == 0) {
        let ceil_log2 = u32::BITS - (total.get() - 1).leading_zeros();
        if a.max(b) < ceil_log2 + 2 {
            return None;
        }
    }
    Some(witness(
        precision,
        OrdinaryCostKind::NativeOutputNormalOrMuteV1,
    ))
}
pub(super) fn mix_class(precision: Precision) -> OrdinaryCostWitness {
    witness(precision, OrdinaryCostKind::NativeConvexMixV1)
}

#[cfg(test)]
mod tests;
