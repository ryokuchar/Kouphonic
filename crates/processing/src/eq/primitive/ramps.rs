//! Fixed, owner-free scalar plans. No lane, clock, transport state or native ACK.
//! Coefficient/guard preparation is control-only. Scalar reanchoring and
//! execution use fixed work/state and held banks, without design or allocation.
use super::*;
use std::{num::NonZeroU32, ops::Div};
mod cost;
mod gain;
mod output;
pub use cost::{ORDINARY_COST_POLICY, OrdinaryCostKind, OrdinaryCostWitness};
pub use output::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod verification;

pub const RAMP_POLICY: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    input: PlacedScale,
    post: PlacedScale,
    global: PlacedScale,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GainTarget {
    key: StateKey,
    placement: Placement,
    interior: i32,
}
impl GainTarget {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub fn precision(&self) -> Precision {
        self.key.precision
    }
    pub fn input_scale(&self) -> PlacedScale {
        self.placement.input
    }
    pub fn post_scale(&self) -> PlacedScale {
        self.placement.post
    }
    pub fn global_scale(&self) -> PlacedScale {
        self.placement.global
    }
    pub fn state_compatible(&self, bank: &CompiledDsp) -> bool {
        self.key.matches(bank)
    }
    /// Internal checked actual scale; does not authenticate source ownership.
    pub(in crate::eq) fn checked_global_scale(&self) -> DspResult<PlacedScale> {
        validate_placement(self.placement)?;
        if !(-32768..=32768).contains(&self.placement.global.exponent) {
            return Err(DspError::ScalarOverflow);
        }
        for scale in [
            self.placement.input,
            self.placement.post,
            self.placement.global,
        ] {
            if self.key.precision == Precision::F32
                && (scale.mantissa as f32) as f64 != scale.mantissa
            {
                return Err(DspError::Precision);
            }
        }
        let old_interior = self.key.scales[1..]
            .iter()
            .try_fold(0i32, |sum, scale| sum.checked_add(scale.exponent))
            .ok_or(DspError::ScalarOverflow)?;
        if old_interior != self.interior {
            return Err(DspError::IncompatibleState);
        }
        Ok(self.placement.global)
    }
    /// Control/UI only: logarithmic reporting is never required during execution.
    pub fn amplitude_db(&self) -> f64 {
        20.0 * self.placement.global.mantissa.log10()
            + 20.0 * std::f64::consts::LOG10_2 * self.placement.global.exponent as f64
    }
}

impl CompiledDsp {
    /// Project an actual P-produced effective global host scale to this bank's
    /// native mantissa and fixed certified interior/post placement. Does not
    /// transfer IIR history, re-resolve requested gain/suppression, apply PCM or
    /// grant source/output/current-state admission. Runtime bounds still apply.
    pub fn project_source_gain(&self, actual: &GainTarget) -> DspResult<GainTarget> {
        self.project_global_scale(actual.checked_global_scale()?, actual.precision())
    }
    /// Transfer an actual scalar-only predecessor without re-resolving B's gain.
    pub fn project_scalar_gain(
        &self,
        actual: &super::super::scalar::ScalarTarget,
    ) -> DspResult<GainTarget> {
        self.project_global_scale(actual.checked_scale()?, actual.precision())
    }
    /// Unity host-scale anchor for a genuinely dry predecessor. B's configured
    /// endpoint and certified placement remain unchanged; this is no bypass permit.
    pub fn unity_gain_target(&self) -> DspResult<GainTarget> {
        self.project_global_scale(PlacedScale::UNITY, self.precision)
    }
    fn project_global_scale(
        &self,
        actual: PlacedScale,
        source_precision: Precision,
    ) -> DspResult<GainTarget> {
        let global = project_native_scale(actual, source_precision, self.precision)?;
        if self.len > MAX_BANDS
            || self.bands > MAX_BANDS
            || self.len > self.bands
            || !kouphonic_pcm_core::sample_rate_supported(self.rate)
            || self.horizon == 0
            || self.horizon > MAX_HORIZON
            || self.matrix.precision != self.precision
            || self.matrix.output_rate != self.rate
            || !(1..=MAX_CHANNELS).contains(&self.matrix.channels)
        {
            return Err(DspError::IncompatibleState);
        }
        for section in &self.sections[..self.len] {
            let cert = section.as_ref().ok_or(DspError::IncompatibleState)?;
            if cert.key().precision != self.precision
                || cert.horizon() != self.horizon.min(ARITHMETIC_QUANTUM)
                || !cert.pole_radius_upper().is_finite()
                || !(0.0..1.0).contains(&cert.pole_radius_upper())
                || !cert.impulse_l1().is_finite()
                || cert.impulse_l1() < 0.0
            {
                return Err(DspError::IncompatibleState);
            }
        }
        let mut interior = 0i32;
        for scale in &self.scales[1..self.len.max(1)] {
            if scale.mantissa != 1.0 {
                return Err(DspError::IncompatibleState);
            }
            interior = interior
                .checked_add(scale.exponent)
                .ok_or(DspError::ScalarOverflow)?;
        }
        let post = if self.len == 0 {
            PlacedScale::UNITY
        } else {
            self.scales[self.len]
        };
        if post.mantissa != 1.0 {
            return Err(DspError::IncompatibleState);
        }
        let input = PlacedScale {
            mantissa: global.mantissa,
            exponent: global
                .exponent
                .checked_sub(interior)
                .and_then(|e| e.checked_sub(post.exponent))
                .ok_or(DspError::ScalarOverflow)?,
        };
        let placement = Placement {
            input,
            post,
            global,
        };
        validate_placement(placement)?;
        Ok(GainTarget {
            key: StateKey::new(self),
            placement,
            interior,
        })
    }
    pub fn suppression_enabled(&self) -> bool {
        self.suppression
    }
    pub fn gain_target(&self) -> GainTarget {
        let input = self.scales[0];
        let post = if self.len == 0 {
            PlacedScale::UNITY
        } else {
            self.scales[self.len]
        };
        let interior = self.scales[1..self.len.max(1)]
            .iter()
            .map(|s| s.exponent)
            .sum::<i32>();
        debug_assert!(
            self.scales[1..self.len.max(1)]
                .iter()
                .all(|s| s.mantissa == 1.0)
        );
        debug_assert!(post.mantissa == 1.0);
        GainTarget {
            key: StateKey::new(self),
            placement: Placement {
                input,
                post,
                global: PlacedScale {
                    mantissa: input.mantissa,
                    exponent: input.exponent + post.exponent + interior,
                },
            },
            interior,
        }
    }
}

#[derive(Clone, Debug)]
pub struct GuardTargets {
    pub old: GainTarget,
    pub new: GainTarget,
    headroom: f64,
    peak: f64,
}
impl GuardTargets {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub fn headroom_db(&self) -> f64 {
        self.headroom
    }
    pub fn peak_db(&self) -> f64 {
        self.peak
    }
}

pub(in crate::eq) fn db_scale(db: f64, precision: Precision) -> DspResult<PlacedScale> {
    let binary = db / (20.0 * std::f64::consts::LOG10_2);
    if !binary.is_finite() || binary.abs() > 32768.0 {
        return Err(DspError::ScalarOverflow);
    }
    let exponent = binary.floor() as i32;
    let m = 2.0_f64.powf(binary - exponent as f64);
    Ok(PlacedScale {
        mantissa: if precision == Precision::F32 {
            (m as f32) as f64
        } else {
            m
        },
        exponent,
    })
}

pub fn transition_guard_targets(old: &CompiledDsp, new: &CompiledDsp) -> DspResult<GuardTargets> {
    if old.rate != new.rate
        || old.precision != new.precision
        || old.matrix.layout != new.matrix.layout
        || old.matrix.active != new.matrix.active
        || old.matrix.eq != new.matrix.eq
    {
        return Err(DspError::IncompatibleState);
    }
    let headroom = old.gain.headroom_db.max(new.gain.headroom_db);
    let peak = old.gain.peak_db.max(new.gain.peak_db);
    let branch = |bank: &CompiledDsp| -> DspResult<GainTarget> {
        let mut target = bank.gain_target();
        if bank.suppression {
            let reduced =
                bank.gain.requested_db - (bank.gain.requested_db + headroom + peak).max(0.0);
            let global = db_scale(reduced, bank.precision)?;
            target.placement.global = global;
            target.placement.input = PlacedScale {
                mantissa: global.mantissa,
                exponent: global.exponent - target.interior - target.placement.post.exponent,
            };
        }
        Ok(target)
    };
    Ok(GuardTargets {
        old: branch(old)?,
        new: branch(new)?,
        headroom,
        peak,
    })
}

#[derive(Clone, Debug)]
pub struct GainRampPlan {
    key: StateKey,
    from: Placement,
    to: Placement,
    interior: i32,
    total: NonZeroU32,
}
impl GainRampPlan {
    /// Per-call budget; total ramp length may be larger. Bank horizon may be smaller.
    pub const MAX_CALL_FRAMES: usize = MAX_HORIZON;
    pub const BYTES: usize = std::mem::size_of::<Self>();
    /// Conservative fixed logical objects, excluding compiler-specific stack frames.
    pub const SCRATCH_BYTES: usize =
        std::mem::size_of::<[History<f64>; MAX_BANDS * MAX_CHANNELS]>()
            + 3 * std::mem::size_of::<StateBounds>()
            + MAX_CHANNELS * std::mem::size_of::<f64>()
            + 4 * std::mem::size_of::<Placement>();
    pub fn total_frames(&self) -> NonZeroU32 {
        self.total
    }
    /// Fixed-cost scalar reanchoring, also permitted on render. Preserves this
    /// template's target, precision, physical key and nonzero total. R supplies
    /// an actual P-produced placement, resets its own local progress to zero,
    /// and still admits the whole next window against current bank histories.
    pub fn reanchor_from(&self, actual: &GainTarget) -> DspResult<Self> {
        if self.key != actual.key || self.interior != actual.interior {
            return Err(DspError::IncompatibleState);
        }
        validate_placement(actual.placement)?;
        Ok(Self {
            from: actual.placement,
            ..self.clone()
        })
    }
    /// Bounded native reanchor with a caller-reserved remaining physical frame
    /// duration. Changes no endpoint/key/placement and allocates no owner.
    pub fn reanchor_from_with_frames(
        &self,
        actual: &GainTarget,
        total_frames: NonZeroU32,
    ) -> DspResult<Self> {
        let mut plan = self.reanchor_from(actual)?;
        plan.total = total_frames;
        Ok(plan)
    }
    pub fn target_at(&self, processed_frames: u32) -> DspResult<GainTarget> {
        if processed_frames > self.total.get() {
            return Err(DspError::Extent);
        }
        let placement = self.at(processed_frames)?;
        Ok(GainTarget {
            key: self.key.clone(),
            placement,
            interior: self.interior,
        })
    }
    fn at(&self, k: u32) -> DspResult<Placement> {
        if k == 0 {
            return Ok(self.from);
        }
        if k == self.total.get() {
            return Ok(self.to);
        }
        if self.from == self.to {
            return Ok(self.from);
        }
        match self.key.precision {
            Precision::F32 => self.at_typed::<f32>(k),
            Precision::F64 => self.at_typed::<f64>(k),
        }
    }
    fn at_typed<T: Native>(&self, k: u32) -> DspResult<Placement> {
        let (a, b) = weights::<T>(k, self.total.get());
        let input = interpolate(self.from.input, self.to.input, a, b, T::PRECISION)?;
        let global = interpolate(self.from.global, self.to.global, a, b, T::PRECISION)?;
        let post = divide_scale::<T>(global, input, self.interior)?;
        Ok(Placement {
            input,
            post,
            global,
        })
    }
}

pub fn prepare_gain_ramp(
    bank: &CompiledDsp,
    from: &GainTarget,
    to: &GainTarget,
    total_frames: NonZeroU32,
) -> DspResult<GainRampPlan> {
    prepare_gain_ramp_cancellable(bank, from, to, total_frames, || false)
}
pub fn prepare_gain_ramp_cancellable(
    bank: &CompiledDsp,
    from: &GainTarget,
    to: &GainTarget,
    total_frames: NonZeroU32,
    mut canceled: impl FnMut() -> bool,
) -> DspResult<GainRampPlan> {
    if canceled() {
        return Err(DspError::Canceled);
    }
    let key = StateKey::new(bank);
    if key != from.key || key != to.key || from.interior != to.interior {
        return Err(DspError::IncompatibleState);
    }
    if canceled() {
        return Err(DspError::Canceled);
    }
    let plan = GainRampPlan {
        key,
        from: from.placement,
        to: to.placement,
        interior: from.interior,
        total: total_frames,
    };
    validate_placement(plan.from)?;
    validate_placement(plan.to)?;
    if canceled() {
        return Err(DspError::Canceled);
    }
    Ok(plan)
}
// Shared fixed endpoint validation; no scale arithmetic or coefficient work.
/// Checked native host-scale transfer shared by all mode crossings. Keep the
/// exponent separate; only one mantissa rounding occurs, without a dB round trip.
pub(in crate::eq) fn project_native_scale(
    scale: PlacedScale,
    source: Precision,
    target: Precision,
) -> DspResult<PlacedScale> {
    if !scale.mantissa.is_finite() || !(1.0..=2.0).contains(&scale.mantissa) {
        return Err(DspError::Parameter);
    }
    if !(-32768..=32768).contains(&scale.exponent) {
        return Err(DspError::ScalarOverflow);
    }
    if source == Precision::F32 && (scale.mantissa as f32) as f64 != scale.mantissa {
        return Err(DspError::Precision);
    }
    Ok(PlacedScale {
        mantissa: if target == Precision::F32 {
            (scale.mantissa as f32) as f64
        } else {
            scale.mantissa
        },
        exponent: scale.exponent,
    })
}

fn validate_placement(placement: Placement) -> DspResult<()> {
    for scale in [placement.input, placement.post, placement.global] {
        if !scale.mantissa.is_finite() || !(1.0..=2.0).contains(&scale.mantissa) {
            return Err(DspError::Parameter);
        }
    }
    Ok(())
}

trait Native: ScaleSample + Sub<Output = Self> + Div<Output = Self> {}
impl Native for f32 {}
impl Native for f64 {}

fn weights<T: Native>(k: u32, total: u32) -> (T, T) {
    if k == total {
        return (T::default(), T::from_f64(1.0));
    }
    let t = T::from_f64(k as f64) / T::from_f64(total as f64);
    (T::from_f64(1.0) - t, t)
}

#[derive(Clone, Copy)]
struct Term {
    n: u128,
    e: i32,
}
fn term(value: f64, exponent: i32) -> Term {
    let bits = value.to_bits();
    let field = ((bits >> 52) & 2047) as i32;
    if field == 0 {
        Term {
            n: u128::from(bits & ((1_u64 << 52) - 1)),
            e: -1074 + exponent,
        }
    } else {
        Term {
            n: u128::from((bits & ((1_u64 << 52) - 1)) | (1_u64 << 52)),
            e: field - 1023 - 52 + exponent,
        }
    }
}
fn weighted(scale: PlacedScale, weight: f64) -> Term {
    if weight == 0.0 {
        return Term { n: 0, e: 0 };
    }
    let x = term(scale.mantissa, scale.exponent);
    let y = term(weight, 0);
    Term {
        n: x.n * y.n,
        e: x.e + y.e,
    }
}
fn aligned_sum(a: Term, b: Term) -> (u128, i32, bool) {
    let top = |t: Term| t.e + 127 - t.n.leading_zeros() as i32;
    let highest = if a.n == 0 {
        top(b)
    } else if b.n == 0 {
        top(a)
    } else {
        top(a).max(top(b))
    };
    let cutoff = highest - 119;
    let mut sticky = false;
    let mut truncated = 0;
    let mut align = |t: Term| -> u128 {
        if t.n == 0 {
            return 0;
        }
        if t.e >= cutoff {
            t.n << (t.e - cutoff)
        } else {
            let shift = cutoff - t.e;
            truncated += 1;
            if shift >= 128 {
                sticky = true;
                0
            } else {
                sticky |= t.n & ((1_u128 << shift) - 1) != 0;
                t.n >> shift
            }
        }
    };
    let sum = align(a) + align(b);
    // A dominant term has <=106 bits and is wholly inside the 120-bit window.
    // Therefore only the smaller term can have a fractional discarded suffix.
    debug_assert!(truncated <= 1);
    (sum, cutoff, sticky)
}
fn normalized_sum(a: Term, b: Term, precision: Precision) -> DspResult<PlacedScale> {
    let (sum, cutoff, sticky) = aligned_sum(a, b);
    let p = if precision == Precision::F32 { 24 } else { 53 };
    let length = 128 - sum.leading_zeros();
    let shift = length - p;
    let q = sum >> shift;
    let rem = sum & ((1_u128 << shift) - 1);
    let half = 1_u128 << (shift - 1);
    let mut rounded = q + u128::from(rem > half || (rem == half && (sticky || q & 1 != 0)));
    let mut exponent = cutoff + shift as i32 + p as i32 - 1;
    if rounded >= 1_u128 << p {
        rounded >>= 1;
        exponent += 1;
    }
    let mantissa = if precision == Precision::F32 {
        f32::from_bits((127_u32 << 23) | (rounded as u32 - (1 << 23))) as f64
    } else {
        f64::from_bits((1023_u64 << 52) | (rounded as u64 - (1 << 52)))
    };
    Ok(PlacedScale { mantissa, exponent })
}
// Output gain is an actual native scalar, including its subnormal lattice.
// Round the aligned exact positive sum directly there, without first rounding
// an unbounded-exponent mantissa (which could double-round at a subnormal tie).
fn native_sum<T: Native>(a: Term, b: Term) -> DspResult<T> {
    let (sum, cutoff, sticky) = aligned_sum(a, b);
    let (fraction, bias, mask) = if T::PRECISION == Precision::F32 {
        (23, 127, 255)
    } else {
        (52, 1023, 2047)
    };
    let top = cutoff + 127 - sum.leading_zeros() as i32;
    let mut quantum = (top - fraction).max(1 - bias - fraction);
    let shift = quantum - cutoff;
    // The dominant term retains 120 bits, so this shift is strictly positive.
    if shift >= 128 {
        return Ok(T::default());
    }
    let q = sum >> shift;
    let rem = sum & ((1_u128 << shift) - 1);
    let half = 1_u128 << (shift - 1);
    let mut units = q + u128::from(rem > half || (rem == half && (sticky || q & 1 != 0)));
    if units == 0 {
        return Ok(T::default());
    }
    if units >= 1_u128 << (fraction + 1) {
        units >>= 1;
        quantum += 1;
    }
    let bits = if units < 1_u128 << fraction {
        units as u64
    } else {
        let field = quantum + fraction + bias;
        if field >= mask {
            return Err(DspError::ScalarOverflow);
        }
        ((field as u64) << fraction) | (units as u64 - (1_u64 << fraction))
    };
    Ok(T::from_f64(if T::PRECISION == Precision::F32 {
        f32::from_bits(bits as u32) as f64
    } else {
        f64::from_bits(bits)
    }))
}
fn interpolate<T: Native>(
    from: PlacedScale,
    to: PlacedScale,
    a: T,
    b: T,
    precision: Precision,
) -> DspResult<PlacedScale> {
    if from == to {
        return Ok(from);
    }
    if a.to_f64() == 0.0 {
        return Ok(to);
    }
    if b.to_f64() == 0.0 {
        return Ok(from);
    }
    normalized_sum(
        weighted(from, a.to_f64()),
        weighted(to, b.to_f64()),
        precision,
    )
}
fn divide_scale<T: Native>(
    a: PlacedScale,
    b: PlacedScale,
    interior: i32,
) -> DspResult<PlacedScale> {
    let mut mantle = (T::from_f64(a.mantissa) / T::from_f64(b.mantissa)).to_f64();
    let mut exponent = a.exponent - b.exponent - interior;
    if mantle < 1.0 {
        mantle *= 2.0;
        exponent -= 1;
    }
    if mantle >= 2.0 {
        mantle *= 0.5;
        exponent += 1;
    }
    if !(1.0..2.0).contains(&mantle) {
        return Err(DspError::ScalarOverflow);
    }
    Ok(PlacedScale {
        mantissa: mantle,
        exponent,
    })
}

fn frame_extent(offset: u32, frames: usize, total: u32) -> DspResult<()> {
    if frames > MAX_HORIZON {
        return Err(DspError::Extent);
    }
    let frames = u32::try_from(frames).map_err(|_| DspError::Extent)?;
    if offset.checked_add(frames).is_none_or(|n| n > total) {
        Err(DspError::Extent)
    } else {
        Ok(())
    }
}
fn maximum_scale(a: PlacedScale, b: PlacedScale) -> PlacedScale {
    let normalize = |s: PlacedScale| {
        if s.mantissa == 2.0 {
            (1.0, s.exponent + 1)
        } else {
            (s.mantissa, s.exponent)
        }
    };
    let (am, ae) = normalize(a);
    let (bm, be) = normalize(b);
    if ae > be || (ae == be && am >= bm) {
        a
    } else {
        b
    }
}

/// Same native interpolation and exponent-separated rounding as filter gains.
pub(in crate::eq) fn interpolate_scalar_scale(
    precision: Precision,
    from: PlacedScale,
    to: PlacedScale,
    offset: u32,
    total: NonZeroU32,
) -> DspResult<PlacedScale> {
    if offset > total.get() {
        return Err(DspError::Extent);
    }
    if offset == 0 {
        return Ok(from);
    }
    if offset == total.get() {
        return Ok(to);
    }
    match precision {
        Precision::F32 => {
            let (a, b) = weights::<f32>(offset, total.get());
            interpolate(from, to, a, b, precision)
        }
        Precision::F64 => {
            let (a, b) = weights::<f64>(offset, total.get());
            interpolate(from, to, a, b, precision)
        }
    }
}

#[cfg(test)]
#[path = "source_projection_tests.rs"]
mod source_projection_tests;
