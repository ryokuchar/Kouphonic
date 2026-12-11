//! Source-specific host scalar without an EQ bank/cache/filter-state owner.
//! Metadata/header qualification and native-write acceptance belong to callers.
use super::scaling::ScaleSample;
use super::*;
use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug)]
pub struct ScalarRequest {
    pub gain: GainInput,
    pub suppress_boosts: bool,
    pub rate: u32,
    pub precision: Precision,
    pub matrix: MatrixBasis,
    pub basis: InputBasis,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScalarTarget {
    precision: Precision,
    scale: PlacedScale,
}
impl ScalarTarget {
    pub fn precision(self) -> Precision {
        self.precision
    }
    /// Project the actual held amplitude to the next native mantissa lattice.
    /// Exponent-separated scale is retained; no PCM buffer is converted here.
    pub fn project_precision(self, precision: Precision) -> Self {
        let mantissa = if precision == Precision::F32 {
            (self.scale.mantissa as f32) as f64
        } else {
            self.scale.mantissa
        };
        Self {
            precision,
            scale: PlacedScale {
                mantissa,
                exponent: self.scale.exponent,
            },
        }
    }
    pub(in crate::eq) fn checked_scale(self) -> DspResult<PlacedScale> {
        super::primitive::ramps::project_native_scale(self.scale, self.precision, self.precision)
    }
    pub fn amplitude_db(self) -> f64 {
        20.0 * self.scale.mantissa.log10()
            + 20.0 * std::f64::consts::LOG10_2 * f64::from(self.scale.exponent)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct ScalarPlan {
    rate: u32,
    precision: Precision,
    layout: kouphonic_pcm_core::Layout,
    active: ChannelMask,
    basis: InputBasis,
    gain: GainResolution,
    target: ScalarTarget,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScalarWork {
    pub frames: usize,
    pub active_samples: usize,
    pub native_or_exact_products: usize,
    pub validation_passes: usize,
    pub retained_bytes: usize,
}
impl ScalarPlan {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub const MAX_CALL_FRAMES: usize = ARITHMETIC_QUANTUM;
    pub fn new(request: ScalarRequest) -> DspResult<Self> {
        let r = request;
        if !kouphonic_pcm_core::sample_rate_supported(r.rate)
            || r.rate != r.matrix.output_rate
            || r.precision != r.matrix.precision
        {
            return Err(DspError::Tuple);
        }
        if !r.gain.requested_db.is_finite() {
            return Err(DspError::Parameter);
        }
        let mut gain = GainResolution {
            requested_db: r.gain.requested_db,
            peak_db: 0.0,
            eq_db: 0.0,
            matrix_db: 20.0 * r.matrix.row_sum.log10(),
            src_db: if r.matrix.rate_changes { 6.0 } else { 0.0 },
            headroom_db: 0.0,
            reduction_db: 0.0,
            effective_db: r.gain.requested_db,
            peak_known: false,
        };
        if let PeakInput::Matching(peak) = r.gain.peak {
            if !peak.is_finite() || !(peak > 0.0 && peak <= 100.0) {
                return Err(DspError::Parameter);
            }
            gain.peak_db = 20.0 * peak.log10();
            gain.peak_known = true;
        }
        gain.headroom_db = gain.matrix_db + gain.src_db;
        if r.suppress_boosts {
            gain.reduction_db = (gain.requested_db + gain.peak_db + gain.headroom_db).max(0.0);
        }
        gain.effective_db = gain.requested_db - gain.reduction_db;
        let scale = super::primitive::ramps::db_scale(gain.effective_db, r.precision)?;
        Ok(Self {
            rate: r.rate,
            precision: r.precision,
            layout: r.matrix.layout,
            active: r.matrix.active,
            basis: r.basis,
            gain,
            target: ScalarTarget {
                precision: r.precision,
                scale,
            },
        })
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn precision(&self) -> Precision {
        self.precision
    }
    pub fn layout(&self) -> kouphonic_pcm_core::Layout {
        self.layout
    }
    pub fn active_channels(&self) -> ChannelMask {
        self.active
    }
    pub fn input_basis(&self) -> InputBasis {
        self.basis
    }
    pub fn gain(&self) -> GainResolution {
        self.gain
    }
    pub fn target(&self) -> ScalarTarget {
        self.target
    }
    /// Checked actual scalar predecessor transfer onto this plan's native lattice.
    /// Does not alter the source-resolved endpoint or grant current-source authority.
    pub fn project_source_gain(&self, actual: &ScalarTarget) -> DspResult<ScalarTarget> {
        self.project_global_scale(actual.checked_scale()?, actual.precision())
    }
    /// Transfer only the actual held/ramping filtered global host scale, never
    /// the filtered input/post placement or its IIR history/suppression policy.
    pub fn project_filter_gain(&self, actual: &GainTarget) -> DspResult<ScalarTarget> {
        self.project_global_scale(actual.checked_global_scale()?, actual.precision())
    }
    /// Unity host-scale anchor for a genuinely dry predecessor. The configured
    /// endpoint remains the source-resolved target and no PCM is processed here.
    pub fn unity_target(&self) -> DspResult<ScalarTarget> {
        self.project_global_scale(PlacedScale::UNITY, self.precision)
    }
    fn project_global_scale(
        &self,
        actual: PlacedScale,
        source_precision: Precision,
    ) -> DspResult<ScalarTarget> {
        Ok(ScalarTarget {
            precision: self.precision,
            scale: super::primitive::ramps::project_native_scale(
                actual,
                source_precision,
                self.precision,
            )?,
        })
    }
    pub fn work(&self, frames: usize) -> DspResult<ScalarWork> {
        if frames > Self::MAX_CALL_FRAMES {
            return Err(DspError::Extent);
        }
        let active_samples = frames
            .checked_mul(self.active.count_ones() as usize)
            .ok_or(DspError::Extent)?;
        Ok(ScalarWork {
            frames,
            active_samples,
            native_or_exact_products: active_samples * 2,
            validation_passes: 1,
            retained_bytes: Self::BYTES,
        })
    }
    pub fn process_f32(&self, input: &[f32], output: &mut [f32]) -> DspResult<f64> {
        self.process(input, output, |_| Ok(self.target.scale))
    }
    pub fn process_f64(&self, input: &[f64], output: &mut [f64]) -> DspResult<f64> {
        self.process(input, output, |_| Ok(self.target.scale))
    }
    fn process<T: ScaleSample>(
        &self,
        input: &[T],
        output: &mut [T],
        at: impl Fn(usize) -> DspResult<PlacedScale>,
    ) -> DspResult<f64> {
        let result = (|| {
            let channels = self.layout.channels();
            if T::PRECISION != self.precision {
                return Err(DspError::Precision);
            }
            if input.len() != output.len()
                || !input.len().is_multiple_of(channels)
                || input.len() / channels > Self::MAX_CALL_FRAMES
            {
                return Err(DspError::Extent);
            }
            if input.iter().any(|v| !v.finite()) {
                return Err(DspError::NonFiniteInput);
            }
            let mut max = 0.0_f64;
            for write in [false, true] {
                for (frame, (row, dest)) in input
                    .chunks_exact(channels)
                    .zip(output.chunks_exact_mut(channels))
                    .enumerate()
                {
                    let scale = at(frame)?;
                    for (ch, (&x, y)) in row.iter().zip(dest).enumerate() {
                        let value = if self.active & (1 << ch) == 0 {
                            T::default()
                        } else {
                            x.scale_exact(scale)?
                        };
                        if write {
                            *y = value;
                        } else {
                            max = max.max(value.to_f64().abs());
                        }
                    }
                }
            }
            Ok(max)
        })();
        if result.is_err() {
            output.fill(T::default());
        }
        result
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ScalarRampPlan {
    plan: ScalarPlan,
    from: ScalarTarget,
    total: NonZeroU32,
}
impl ScalarRampPlan {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub fn new(plan: ScalarPlan, from: ScalarTarget, total: NonZeroU32) -> DspResult<Self> {
        if from.precision != plan.precision {
            return Err(DspError::Precision);
        }
        Ok(Self { plan, from, total })
    }
    pub fn total_frames(&self) -> NonZeroU32 {
        self.total
    }
    pub fn target_at(&self, offset: u32) -> DspResult<ScalarTarget> {
        let scale = super::primitive::ramps::interpolate_scalar_scale(
            self.plan.precision,
            self.from.scale,
            self.plan.target.scale,
            offset,
            self.total,
        )?;
        Ok(ScalarTarget {
            precision: self.plan.precision,
            scale,
        })
    }
    pub fn reanchor(&self, actual: ScalarTarget, remaining: NonZeroU32) -> DspResult<Self> {
        Self::new(self.plan, actual, remaining)
    }
    fn process<T: ScaleSample>(
        &self,
        offset: u32,
        input: &[T],
        output: &mut [T],
    ) -> DspResult<f64> {
        let frames = input.len() / self.plan.layout.channels();
        if offset
            .checked_add(u32::try_from(frames).map_err(|_| DspError::Extent)?)
            .is_none_or(|end| end > self.total.get())
        {
            output.fill(T::default());
            return Err(DspError::Extent);
        }
        self.plan.process(input, output, |frame| {
            Ok(self.target_at(offset + frame as u32 + 1)?.scale)
        })
    }
    pub fn process_f32(&self, offset: u32, input: &[f32], output: &mut [f32]) -> DspResult<f64> {
        self.process(offset, input, output)
    }
    pub fn process_f64(&self, offset: u32, input: &[f64], output: &mut [f64]) -> DspResult<f64> {
        self.process(offset, input, output)
    }
}

#[cfg(test)]
#[path = "scalar_review_tests.rs"]
mod review_tests;

#[cfg(test)]
#[path = "scalar_cross_mode_tests.rs"]
mod cross_mode_tests;
