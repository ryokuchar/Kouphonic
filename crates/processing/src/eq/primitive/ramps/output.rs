use super::*;
#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, Default)]
pub struct MixBounds {
    pub old_product: f64,
    pub new_product: f64,
    pub sum: f64,
    pub output: f64,
}
impl MixBounds {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    fn include(&mut self, old: f64, new: f64, sum: f64) {
        self.old_product = self.old_product.max(old.abs());
        self.new_product = self.new_product.max(new.abs());
        self.sum = self.sum.max(sum.abs());
        self.output = self.output.max(sum.abs());
    }
}
#[derive(Clone, Copy, Debug)]
pub struct MixPlan {
    precision: Precision,
    total: NonZeroU32,
}
impl MixPlan {
    /// Native weights are zero or normal over every u32-length plan.
    pub fn ordinary_cost_class(&self) -> OrdinaryCostWitness {
        cost::mix_class(self.precision)
    }
    /// Split longer ramps into calls of at most this many whole frames.
    pub const MAX_CALL_FRAMES: usize = MAX_HORIZON;
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub const SCRATCH_BYTES: usize =
        std::mem::size_of::<MixBounds>() + MAX_CHANNELS * std::mem::size_of::<f64>();
    pub fn precision(&self) -> Precision {
        self.precision
    }
    pub fn total_frames(&self) -> NonZeroU32 {
        self.total
    }
}
pub fn prepare_mix(precision: Precision, total_frames: NonZeroU32) -> DspResult<MixPlan> {
    Ok(MixPlan {
        precision,
        total: total_frames,
    })
}

fn scalar_scale<T: Native>(w: T) -> DspResult<Option<PlacedScale>> {
    if w.to_f64() == 0.0 {
        return Ok(None);
    }
    normalized_sum(term(w.to_f64(), 0), Term { n: 0, e: 0 }, T::PRECISION).map(Some)
}
fn scalar<T: Native>(x: T, scale: Option<PlacedScale>) -> DspResult<T> {
    match scale {
        None => Ok(T::default()),
        Some(scale) => x.scale_exact(scale),
    }
}
fn extent<T: Native>(
    precision: Precision,
    offset: u32,
    channels: usize,
    samples: usize,
    total: u32,
) -> DspResult<()> {
    if precision != T::PRECISION {
        return Err(DspError::Precision);
    }
    if !(1..=MAX_CHANNELS).contains(&channels) || !samples.is_multiple_of(channels) {
        return Err(DspError::Extent);
    }
    frame_extent(offset, samples / channels, total)
}
fn mix<T: Native>(
    plan: &MixPlan,
    offset: u32,
    channels: usize,
    old: &[T],
    new: &[T],
    output: &mut [T],
) -> DspResult<MixBounds> {
    let result = (|| {
        extent::<T>(
            plan.precision,
            offset,
            channels,
            old.len(),
            plan.total.get(),
        )?;
        if old.len() != new.len() || old.len() != output.len() {
            return Err(DspError::Extent);
        }
        // Scan both sources even when one weight is zero. No NaN can be hidden.
        if old.iter().chain(new).any(|x| !x.finite()) {
            return Err(DspError::NonFiniteInput);
        }
        let mut bounds = MixBounds::default();
        // Two passes ensure the entire window succeeds before caller mutation.
        for write in [false, true] {
            for (frame, ((old, new), destination)) in old
                .chunks_exact(channels)
                .zip(new.chunks_exact(channels))
                .zip(output.chunks_exact_mut(channels))
                .enumerate()
            {
                let (a, b) = weights::<T>(offset + frame as u32 + 1, plan.total.get());
                let a = scalar_scale(a)?;
                let b = scalar_scale(b)?;
                for ((old, new), destination) in old.iter().zip(new).zip(destination) {
                    let x = scalar(*old, a)?;
                    let y = scalar(*new, b)?;
                    let z = if a.is_none() {
                        y
                    } else if b.is_none() {
                        x
                    } else {
                        x + y
                    };
                    if !z.finite() {
                        return Err(DspError::ScalarOverflow);
                    }
                    if write {
                        *destination = z;
                    } else {
                        bounds.include(x.to_f64(), y.to_f64(), z.to_f64());
                    }
                }
            }
        }
        Ok(bounds)
    })();
    if result.is_err() {
        output.fill(T::default());
    }
    result
}
pub fn mix_f32(
    plan: &MixPlan,
    offset_frames: u32,
    channels: usize,
    old: &[f32],
    new: &[f32],
    output: &mut [f32],
) -> DspResult<MixBounds> {
    mix(plan, offset_frames, channels, old, new, output)
}
pub fn mix_f64(
    plan: &MixPlan,
    offset_frames: u32,
    channels: usize,
    old: &[f64],
    new: &[f64],
    output: &mut [f64],
) -> DspResult<MixBounds> {
    mix(plan, offset_frames, channels, old, new, output)
}

#[derive(Clone, Copy, Debug)]
pub struct OutputGainRampPlan {
    precision: Precision,
    from: f64,
    to: f64,
    total: NonZeroU32,
}
impl OutputGainRampPlan {
    pub fn ordinary_cost_class(&self) -> Option<OrdinaryCostWitness> {
        cost::output_class(self.precision, self.from, self.to, self.total)
    }
    /// Authenticate the actual native endpoints after existing reanchor rounding.
    pub fn ordinary_reanchor_from(
        &self,
        actual: f64,
    ) -> DspResult<Option<(Self, OrdinaryCostWitness)>> {
        let plan = self.reanchor_from(actual)?;
        Ok(plan.ordinary_cost_class().map(|w| (plan, w)))
    }
    /// Split longer ramps into calls of at most this many whole frames.
    pub const MAX_CALL_FRAMES: usize = MAX_HORIZON;
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub const SCRATCH_BYTES: usize =
        std::mem::size_of::<MixBounds>() + MAX_CHANNELS * std::mem::size_of::<f64>();
    pub fn precision(&self) -> Precision {
        self.precision
    }
    pub fn total_frames(&self) -> NonZeroU32 {
        self.total
    }
    /// Fixed-cost scalar reanchoring, also permitted on render. Uses the same
    /// native endpoint normalization as control preparation; a P target_at value
    /// is already exact at this precision. Target and total remain unchanged.
    pub fn reanchor_from(&self, actual: f64) -> DspResult<Self> {
        Ok(Self {
            from: output_endpoint(self.precision, actual)?,
            ..*self
        })
    }
    pub fn target_at(&self, processed_frames: u32) -> DspResult<f64> {
        if processed_frames > self.total.get() {
            return Err(DspError::Extent);
        }
        if processed_frames == 0 {
            return Ok(self.from);
        }
        if processed_frames == self.total.get() || self.from == self.to {
            return Ok(self.to);
        }
        match self.precision {
            Precision::F32 => Ok(self.at::<f32>(processed_frames)?.to_f64()),
            Precision::F64 => Ok(self.at::<f64>(processed_frames)?.to_f64()),
        }
    }
    fn at<T: Native>(&self, k: u32) -> DspResult<T> {
        if k == self.total.get() || self.from == self.to {
            return Ok(T::from_f64(self.to));
        }
        let (a, b) = weights::<T>(k, self.total.get());
        if self.from == 0.0 && self.to == 0.0 {
            return Ok(T::default());
        }
        if a.to_f64() == 0.0 {
            return Ok(T::from_f64(self.to));
        }
        if b.to_f64() == 0.0 {
            return Ok(T::from_f64(self.from));
        }
        // Direct single rounding onto the native normal/subnormal lattice.
        native_sum::<T>(
            weighted(
                PlacedScale {
                    mantissa: self.from,
                    exponent: 0,
                },
                a.to_f64(),
            ),
            weighted(
                PlacedScale {
                    mantissa: self.to,
                    exponent: 0,
                },
                b.to_f64(),
            ),
        )
    }
}
pub fn prepare_output_gain_ramp(
    precision: Precision,
    from: f64,
    to: f64,
    total_frames: NonZeroU32,
) -> DspResult<OutputGainRampPlan> {
    if !from.is_finite() || !to.is_finite() || from < 0.0 || to < 0.0 {
        return Err(DspError::Parameter);
    }
    Ok(OutputGainRampPlan {
        precision,
        from: output_endpoint(precision, from)?,
        to: output_endpoint(precision, to)?,
        total: total_frames,
    })
}
fn output_endpoint(precision: Precision, value: f64) -> DspResult<f64> {
    if !value.is_finite() || value < 0.0 {
        return Err(DspError::Parameter);
    }
    let rounded = if precision == Precision::F32 {
        (value as f32) as f64
    } else {
        value
    };
    if !rounded.is_finite() {
        return Err(DspError::ScalarOverflow);
    }
    Ok(if rounded == 0.0 { 0.0 } else { rounded })
}
fn apply<T: Native>(
    plan: &OutputGainRampPlan,
    offset: u32,
    channels: usize,
    output: &mut [T],
) -> DspResult<MixBounds> {
    let result = (|| {
        extent::<T>(
            plan.precision,
            offset,
            channels,
            output.len(),
            plan.total.get(),
        )?;
        if output.iter().any(|x| !x.finite()) {
            return Err(DspError::NonFiniteInput);
        }
        let mut bounds = MixBounds::default();
        // A completed/held master command has the same native scale on every
        // frame. Keep the finite-input fence and exact arithmetic preflight,
        // but normalize that scale only once per call.
        if plan.from == plan.to {
            if plan.to == 0.0 {
                output.fill(T::default());
                return Ok(bounds);
            }
            let gain = scalar_scale(T::from_f64(plan.to))?;
            for &x in output.iter() {
                let y = scalar(x, gain)?;
                bounds.include(0.0, y.to_f64(), y.to_f64());
            }
            // Native unity preserves every bit, including signed zero and
            // subnormals; the completed preflight already supplies the bounds.
            if plan.to != 1.0 {
                for x in output.iter_mut() {
                    *x = scalar(*x, gain)?;
                }
            }
            return Ok(bounds);
        }
        // A mutable pass follows a complete read-only arithmetic preflight.
        for write in [false, true] {
            for (frame, row) in output.chunks_exact_mut(channels).enumerate() {
                let gain = plan.at::<T>(offset + frame as u32 + 1)?;
                let gain = scalar_scale(gain)?;
                for x in row {
                    let y = scalar(*x, gain)?;
                    if write {
                        *x = y;
                    } else {
                        bounds.include(0.0, y.to_f64(), y.to_f64());
                    }
                }
            }
        }
        Ok(bounds)
    })();
    if result.is_err() {
        output.fill(T::default());
    }
    result
}
pub fn apply_output_gain_ramp_f32(
    plan: &OutputGainRampPlan,
    offset_frames: u32,
    channels: usize,
    output: &mut [f32],
) -> DspResult<MixBounds> {
    apply(plan, offset_frames, channels, output)
}
pub fn apply_output_gain_ramp_f64(
    plan: &OutputGainRampPlan,
    offset_frames: u32,
    channels: usize,
    output: &mut [f64],
) -> DspResult<MixBounds> {
    apply(plan, offset_frames, channels, output)
}
