//! Source-derived work/layout observations. No scheduling or device permission.
use super::*;
use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterWork {
    frames: usize,
    section_evaluations: usize,
    ordered_multiplications: usize,
    ordered_additions: usize,
    state_bytes: usize,
    descriptor_bytes: usize,
}
impl FilterWork {
    pub fn frames(self) -> usize {
        self.frames
    }
    pub fn section_evaluations(self) -> usize {
        self.section_evaluations
    }
    pub fn ordered_multiplications(self) -> usize {
        self.ordered_multiplications
    }
    pub fn ordered_additions(self) -> usize {
        self.ordered_additions
    }
    pub fn state_bytes(self) -> usize {
        self.state_bytes
    }
    pub fn descriptor_bytes(self) -> usize {
        self.descriptor_bytes
    }
}
impl CompiledDsp {
    /// Filter arithmetic only: scalar, validation/envelope, priming, packing,
    /// mix/SRC/native work are separate. Includes no fabricated time estimate.
    pub fn filter_work(&self, frames: usize) -> DspResult<FilterWork> {
        if frames > self.horizon.min(ARITHMETIC_QUANTUM) {
            return Err(DspError::Extent);
        }
        let section_evaluations = frames
            .checked_mul(self.matrix.eq.count_ones() as usize)
            .and_then(|n| n.checked_mul(self.len))
            .ok_or(DspError::Extent)?;
        Ok(FilterWork {
            frames,
            section_evaluations,
            ordered_multiplications: section_evaluations.checked_mul(5).ok_or(DspError::Extent)?,
            ordered_additions: section_evaluations.checked_mul(4).ok_or(DspError::Extent)?,
            state_bytes: DspState::STATE_BYTES,
            descriptor_bytes: Self::DESCRIPTOR_BYTES,
        })
    }
}

/// Only these deterministic compiler failures are filter-numerical limitations.
/// Cache occupancy, allocation, actual PCM/state and runtime errors are excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterNumericalLimit {
    Coefficient,
    RoundedPoles,
    Certificate,
}
impl DspError {
    pub fn filter_numerical_limit(self) -> Option<FilterNumericalLimit> {
        match self {
            Self::Coefficient => Some(FilterNumericalLimit::Coefficient),
            Self::UnstableRoundedPoles => Some(FilterNumericalLimit::RoundedPoles),
            Self::RoundoffBoundUnavailable => Some(FilterNumericalLimit::Certificate),
            _ => None,
        }
    }
}

/// Prepared numerical legs for low-overlap fade/swap/fade. Caller supplies two
/// independently sustainable banks, a preconstructed new state and original
/// transaction/return reservations. No bank allocation or ownership is hidden.
#[derive(Clone, Copy, Debug)]
pub struct FadeSwapPlan {
    fade_out: OutputGainRampPlan,
    fade_in: OutputGainRampPlan,
    frames: NonZeroU32,
}
impl FadeSwapPlan {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub fn new(old: &CompiledDsp, new: &CompiledDsp) -> DspResult<Self> {
        if old.rate != new.rate
            || old.matrix.layout != new.matrix.layout
            || !kouphonic_pcm_core::sample_rate_supported(old.rate)
        {
            return Err(DspError::Tuple);
        }
        let frames = NonZeroU32::new(
            old.rate
                .checked_mul(20)
                .ok_or(DspError::Extent)?
                .div_ceil(1000)
                .max(1),
        )
        .ok_or(DspError::Extent)?;
        Ok(Self {
            fade_out: prepare_output_gain_ramp(old.precision, 1.0, 0.0, frames)?,
            fade_in: prepare_output_gain_ramp(new.precision, 0.0, 1.0, frames)?,
            frames,
        })
    }
    pub fn leg_frames(&self) -> NonZeroU32 {
        self.frames
    }
    pub fn fade_out(&self) -> &OutputGainRampPlan {
        &self.fade_out
    }
    pub fn fade_in(&self) -> &OutputGainRampPlan {
        &self.fade_in
    }
}
