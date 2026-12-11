use super::*;
#[cfg(test)]
mod equivalence;

#[derive(Clone, Copy)]
enum Curve<'a> {
    Ramp(&'a GainRampPlan, u32),
    Hold(&'a GainTarget),
}
impl Curve<'_> {
    fn key(&self) -> &StateKey {
        match self {
            Self::Ramp(p, _) => &p.key,
            Self::Hold(t) => &t.key,
        }
    }
    fn extent(&self, frames: usize) -> DspResult<()> {
        match self {
            Self::Ramp(p, offset) => frame_extent(*offset, frames, p.total.get()),
            Self::Hold(_) => Ok(()),
        }
    }
    fn at(&self, frame: usize) -> DspResult<Placement> {
        match self {
            Self::Ramp(p, offset) => p.at(*offset + frame as u32 + 1),
            Self::Hold(t) => Ok(t.placement),
        }
    }
    fn shifted(self, frames: usize) -> Self {
        match self {
            Self::Ramp(p, offset) => Self::Ramp(p, offset + frames as u32),
            x => x,
        }
    }
}

macro_rules! typed_methods {
    ($check:ident, $process:ident, $hold_check:ident, $hold_process:ident, $t:ty, $variant:ident) => {
        impl DspState {
            pub fn $check(
                &self,
                bank: &CompiledDsp,
                ramp: &GainRampPlan,
                offset_frames: u32,
                input: &[$t],
            ) -> DspResult<StateBounds> {
                self.check_curve(bank, Curve::Ramp(ramp, offset_frames))?;
                match &self.histories {
                    Histories::$variant(s) => {
                        let mut work = *s;
                        run(
                            bank,
                            &mut work,
                            Curve::Ramp(ramp, offset_frames),
                            input,
                            None,
                        )
                    }
                    _ => Err(DspError::Precision),
                }
            }
            pub fn $hold_check(
                &self,
                bank: &CompiledDsp,
                target: &GainTarget,
                input: &[$t],
            ) -> DspResult<StateBounds> {
                self.check_curve(bank, Curve::Hold(target))?;
                match &self.histories {
                    Histories::$variant(s) => {
                        let mut work = *s;
                        run(bank, &mut work, Curve::Hold(target), input, None)
                    }
                    _ => Err(DspError::Precision),
                }
            }
            /// Uses one fixed working history and commits it only after the whole
            /// window succeeds. Caller scratch is unsubmitted until success.
            /// This is not a native-ACK rollback or replay checkpoint.
            pub fn $process(
                &mut self,
                bank: &CompiledDsp,
                ramp: &GainRampPlan,
                offset_frames: u32,
                input: &[$t],
                output: &mut [$t],
            ) -> DspResult<StateBounds> {
                let result = self
                    .check_curve(bank, Curve::Ramp(ramp, offset_frames))
                    .and_then(|()| match &mut self.histories {
                        Histories::$variant(s) => {
                            let mut work = *s;
                            let result = run(
                                bank,
                                &mut work,
                                Curve::Ramp(ramp, offset_frames),
                                input,
                                Some(output),
                            );
                            if result.is_ok() {
                                *s = work;
                            }
                            result
                        }
                        _ => Err(DspError::Precision),
                    });
                if let Err(e) = result {
                    output.fill(0.0);
                    self.fault = Some(e);
                }
                result
            }
            pub fn $hold_process(
                &mut self,
                bank: &CompiledDsp,
                target: &GainTarget,
                input: &[$t],
                output: &mut [$t],
            ) -> DspResult<StateBounds> {
                let result = self.check_curve(bank, Curve::Hold(target)).and_then(|()| {
                    match &mut self.histories {
                        Histories::$variant(s) => {
                            let mut work = *s;
                            let result =
                                run(bank, &mut work, Curve::Hold(target), input, Some(output));
                            if result.is_ok() {
                                *s = work;
                            }
                            result
                        }
                        _ => Err(DspError::Precision),
                    }
                });
                if let Err(e) = result {
                    output.fill(0.0);
                    self.fault = Some(e);
                }
                result
            }
        }
    };
}
impl DspState {
    fn check_curve(&self, bank: &CompiledDsp, curve: Curve<'_>) -> DspResult<()> {
        if let Some(e) = self.fault {
            return Err(e);
        }
        if !self.key.matches(bank) || self.key != *curve.key() {
            return Err(DspError::IncompatibleState);
        }
        Ok(())
    }
}
typed_methods!(
    check_gain_ramp_f32,
    process_gain_ramp_f32,
    check_gain_target_f32,
    process_gain_target_f32,
    f32,
    F32
);
typed_methods!(
    check_gain_ramp_f64,
    process_gain_ramp_f64,
    check_gain_target_f64,
    process_gain_target_f64,
    f64,
    F64
);

fn run<T: Native>(
    d: &CompiledDsp,
    states: &mut [History<T>; MAX_BANDS * MAX_CHANNELS],
    curve: Curve<'_>,
    input: &[T],
    mut output: Option<&mut [T]>,
) -> DspResult<StateBounds> {
    let channels = d.matrix.channels;
    if d.precision != T::PRECISION {
        return Err(DspError::Precision);
    }
    if output.as_ref().is_some_and(|o| o.len() != input.len())
        || !input.len().is_multiple_of(channels)
        || input.len() / channels > d.horizon
    {
        return Err(DspError::Extent);
    }
    curve.extent(input.len() / channels)?;
    if input.iter().any(|x| !x.finite()) {
        return Err(DspError::NonFiniteInput);
    }
    let mut all = StateBounds::zero();
    let width = d.horizon.min(ARITHMETIC_QUANTUM) * channels;
    for start in (0..input.len()).step_by(width) {
        let end = (start + width).min(input.len());
        let input = &input[start..end];
        let curve = curve.shifted(start / channels);
        let mut bounds = StateBounds::zero();
        let mut first = [0.0_f64; MAX_CHANNELS];
        let mut post = curve.at(0)?.post;
        // Actual changing input products, not max(raw)*an endpoint gain. This
        // covers compensation, native subnormals and changing post placement.
        for (frame, row) in input.chunks_exact(channels).enumerate() {
            let p = curve.at(frame)?;
            post = maximum_scale(post, p.post);
            for (ch, x) in row.iter().enumerate() {
                if d.matrix.active & (1 << ch) == 0 {
                    if let Some(out) = output.as_deref_mut() {
                        out[start + frame * channels + ch] = T::default();
                    }
                    continue;
                }
                if d.len > 0 && d.matrix.eq & (1 << ch) != 0 {
                    let scaled = x.scale_exact(p.input)?;
                    first[ch] = first[ch].max(scaled.to_f64().abs());
                    if let Some(out) = output.as_deref_mut() {
                        out[start + frame * channels + ch] = scaled;
                    }
                } else {
                    let scaled = x.scale_exact(p.global)?;
                    bounds.final_output = bounds.final_output.max(scaled.to_f64().abs());
                    if let Some(out) = output.as_deref_mut() {
                        out[start + frame * channels + ch] = scaled;
                    }
                }
            }
        }
        for (ch, u) in first.iter().copied().enumerate().take(channels) {
            if d.len == 0 || d.matrix.active & (1 << ch) == 0 || d.matrix.eq & (1 << ch) == 0 {
                continue;
            }
            let scalar_limit = if T::PRECISION == Precision::F32 {
                f32::MAX as f64
            } else {
                f64::MAX
            } / 32.0;
            let mut b = Bound::new(u)?;
            bounds.first_filter_input = bounds
                .first_filter_input
                .max(b.value(scalar_limit, DspError::ScalarOverflow)?);
            for i in 0..d.len {
                if i > 0 {
                    b = d.scales[i].bound(b, d.precision)?;
                    b.value(scalar_limit, DspError::ScalarOverflow)?;
                }
                let (next, acc) = envelope(
                    d.sections[i].as_ref().unwrap(),
                    b,
                    states[i * MAX_CHANNELS + ch],
                )?;
                b = next;
                bounds.section_output[i] = bounds.section_output[i]
                    .max(b.value(FILTER_LIMIT, DspError::UnsafeFilterEnvelope)?);
                bounds.section_accumulator[i] = bounds.section_accumulator[i].max(acc);
            }
            bounds.final_output = bounds.final_output.max(
                post.bound(b, d.precision)?
                    .value(FILTER_LIMIT, DspError::UnsafeFilterEnvelope)?,
            );
        }
        if let Some(out) = output.as_deref_mut() {
            let out = &mut out[start..end];
            filter_block(d, states, out)?;
            for (frame, row) in out.chunks_exact_mut(channels).enumerate() {
                let post = curve.at(frame)?.post;
                for (ch, x) in row.iter_mut().enumerate() {
                    if d.len > 0 && d.matrix.active & (1 << ch) != 0 && d.matrix.eq & (1 << ch) != 0
                    {
                        *x = x.scale_exact(post)?;
                        if x.to_f64().abs() > FILTER_LIMIT {
                            return Err(DspError::UnsafeFilterEnvelope);
                        }
                    }
                }
            }
            all.include(bounds);
            continue;
        }
        // Bound formulas above cover the complete quantum with retained native
        // history. Every actual product/sum is checked by the static primitive.
        for (frame, row) in input.chunks_exact(channels).enumerate() {
            let p = curve.at(frame)?;
            for (ch, x) in row.iter().enumerate() {
                let mut value = T::default();
                if d.matrix.active & (1 << ch) != 0 {
                    value = *x;
                    if d.len > 0 && d.matrix.eq & (1 << ch) != 0 {
                        value = value.scale_exact(p.input)?;
                        for i in 0..d.len {
                            if i > 0 && d.scales[i] != PlacedScale::UNITY {
                                value = value.scale_exact(d.scales[i])?;
                            }
                            value = states[i * MAX_CHANNELS + ch]
                                .run(d.sections[i].as_ref().unwrap().coefficients, value)?;
                        }
                        value = value.scale_exact(p.post)?;
                        if value.to_f64().abs() > FILTER_LIMIT {
                            return Err(DspError::UnsafeFilterEnvelope);
                        }
                    } else {
                        value = value.scale_exact(p.global)?;
                    }
                }
                if let Some(out) = output.as_deref_mut() {
                    out[start + frame * channels + ch] = value;
                }
            }
        }
        all.include(bounds);
    }
    Ok(all)
}
