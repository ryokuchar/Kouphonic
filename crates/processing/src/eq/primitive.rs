//! Deterministic single-bank primitives, not a live render controller. Caller
//! supplies typed scratch; a fault zeros the entire unsubmitted output and is
//! sticky. Discard/retire the bank; never retry partially advanced state.
use super::scaling::ScaleSample;
use super::*;
use std::ops::Sub;
#[cfg(test)]
mod improvement_tests;
mod paired;
#[cfg(test)]
mod performance;
pub(super) mod ramps;

#[derive(Clone, Copy, Debug)]
pub struct StateBounds {
    pub first_filter_input: f64,
    pub section_output: [f64; MAX_BANDS],
    pub section_accumulator: [f64; MAX_BANDS],
    pub final_output: f64,
}
impl StateBounds {
    fn zero() -> Self {
        Self {
            first_filter_input: 0.0,
            section_output: [0.0; MAX_BANDS],
            section_accumulator: [0.0; MAX_BANDS],
            final_output: 0.0,
        }
    }
    fn include(&mut self, other: Self) {
        self.first_filter_input = self.first_filter_input.max(other.first_filter_input);
        self.final_output = self.final_output.max(other.final_output);
        for i in 0..MAX_BANDS {
            self.section_output[i] = self.section_output[i].max(other.section_output[i]);
            self.section_accumulator[i] =
                self.section_accumulator[i].max(other.section_accumulator[i]);
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
struct History<T: Sample> {
    x1: T,
    x2: T,
    y1: T,
    y2: T,
}
impl<T: Sample + Sub<Output = T>> History<T> {
    #[inline]
    fn run(&mut self, c: Coefficients, x: T) -> DspResult<T>
    where
        T: ScaleSample,
    {
        self.run_native(c.values().map(T::from_f64), x)
    }
    #[inline(always)]
    fn run_native(&mut self, c: [T; 5], x: T) -> DspResult<T>
    where
        T: ScaleSample,
    {
        let p0 = c[0] * x;
        let p1 = c[1] * self.x1;
        let p2 = c[2] * self.x2;
        let p3 = c[3] * self.y1;
        let p4 = c[4] * self.y2;
        let s0 = p0 + p1;
        let s1 = s0 + p2;
        let s2 = s1 - p3;
        let y = s2 - p4;
        let intermediates = [p0, p1, p2, p3, p4, s0, s1, s2, y];
        // The native encoding test jointly proves finiteness and the same
        // absolute limit for every intermediate, without widening f32 checks.
        // Retain the original ordered path on failure for exact error priority.
        if !intermediates.iter().all(|v| v.within_filter_limit()) {
            for v in intermediates {
                if !v.finite() {
                    return Err(DspError::NonFiniteState);
                }
                if v.to_f64().abs() > FILTER_LIMIT {
                    return Err(DspError::UnsafeFilterEnvelope);
                }
            }
        }
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        Ok(y)
    }
    fn values(self) -> DspResult<[f64; 4]> {
        let s = [
            self.x1.to_f64(),
            self.x2.to_f64(),
            self.y1.to_f64(),
            self.y2.to_f64(),
        ];
        if s.iter().any(|v| !v.is_finite()) {
            Err(DspError::NonFiniteState)
        } else {
            Ok(s)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct StateKey {
    rate: u32,
    precision: Precision,
    active: ChannelMask,
    eq: ChannelMask,
    unity_interiors: bool,
    channels: usize,
    // Exact bits plus one presence bit per section avoid 32 Option tags.
    // Zero-filled absent slots are canonical and introduce no hash collisions.
    coefficients: [[u64; 5]; MAX_BANDS],
    section_mask: u32,
    scales: [PlacedScale; MAX_BANDS],
    layout: kouphonic_pcm_core::Layout,
}
impl StateKey {
    /// Compare borrowed immutable facts without constructing another full key
    /// on the render stack. External gain and source identity stay excluded.
    fn matches(&self, d: &CompiledDsp) -> bool {
        self.rate == d.rate
            && self.precision == d.precision
            && self.active == d.matrix.active
            && self.eq == d.matrix.eq
            && self.unity_interiors == d.unity_interiors
            && self.channels == d.matrix.channels
            && self.layout == d.matrix.layout
            && self.matches_sections(d)
            && self.scales.iter().enumerate().all(|(i, scale)| {
                *scale
                    == if i > 0 && i < d.len {
                        d.scales[i]
                    } else {
                        PlacedScale::UNITY
                    }
            })
    }
    fn matches_sections(&self, d: &CompiledDsp) -> bool {
        let mut present = 0;
        let mut difference = 0;
        for (i, section) in d.sections.iter().enumerate() {
            if let Some(section) = section {
                present |= 1 << i;
                // Accumulate exact native-bit differences without five
                // unpredictable early-exit branches for every section.
                let actual = section.coefficients.bits();
                for (stored, actual) in self.coefficients[i].iter().zip(actual) {
                    difference |= stored ^ actual;
                }
            }
        }
        present == self.section_mask && difference == 0
    }
    fn new(d: &CompiledDsp) -> Self {
        let mut coefficients = [[0; 5]; MAX_BANDS];
        let mut section_mask = 0;
        for (i, section) in d.sections.iter().enumerate() {
            if let Some(section) = section {
                coefficients[i] = section.coefficients.bits();
                section_mask |= 1 << i;
            }
        }
        let mut scales = [PlacedScale::UNITY; MAX_BANDS];
        // Boundary zero is external placed host gain; changing it needs whole-
        // ramp preflight by R, not a filter-history reset. Interior placement is
        // part of state compatibility; the final gain does not feed state.
        if d.len > 1 {
            scales[1..d.len].copy_from_slice(&d.scales[1..d.len]);
        }
        Self {
            rate: d.rate,
            precision: d.precision,
            active: d.matrix.active,
            eq: d.matrix.eq,
            unity_interiors: d.unity_interiors,
            channels: d.matrix.channels,
            coefficients,
            section_mask,
            scales,
            layout: d.matrix.layout,
        }
    }
}
// One inline reservation is charged at STATE_BYTES, including the wider branch.
// Boxing would add a render-lifetime allocation/retirement owner for no benefit.
#[allow(clippy::large_enum_variant)]
enum Histories {
    F32([History<f32>; MAX_BANDS * MAX_CHANNELS]),
    F64([History<f64>; MAX_BANDS * MAX_CHANNELS]),
}
/// Construct/reset/drop off render. All state is inline, with no hidden heap.
/// Natural IEEE gradual underflow is retained; no flush-to-zero or OS FP change.
/// This core deliberately offers no two-bank fade, replay, native ACK or packing.
pub struct DspState {
    key: StateKey,
    histories: Histories,
    fault: Option<DspError>,
}
impl DspState {
    pub const STATE_BYTES: usize = std::mem::size_of::<Self>();
    pub fn new(dsp: &CompiledDsp) -> Self {
        Self {
            key: StateKey::new(dsp),
            histories: match dsp.precision {
                Precision::F32 => Histories::F32([History::default(); MAX_BANDS * MAX_CHANNELS]),
                Precision::F64 => Histories::F64([History::default(); MAX_BANDS * MAX_CHANNELS]),
            },
            fault: None,
        }
    }
    pub fn fault(&self) -> Option<DspError> {
        self.fault
    }
    /// Read-only full-call validation using a fixed copied state and the same
    /// bounded arithmetic quanta. This performs DSP work; R must account the copy/
    /// work and separately admit a changing gain/fade, rather than assuming that
    /// check then process is a free preflight.
    pub fn check_f32(&self, dsp: &CompiledDsp, input: &[f32]) -> DspResult<StateBounds> {
        if let Some(e) = self.fault {
            return Err(e);
        }
        if !self.key.matches(dsp) {
            return Err(DspError::IncompatibleState);
        }
        match &self.histories {
            Histories::F32(s) => {
                let mut copy = *s;
                process_windows(dsp, &mut copy, input, None)
            }
            _ => Err(DspError::Precision),
        }
    }
    pub fn check_f64(&self, dsp: &CompiledDsp, input: &[f64]) -> DspResult<StateBounds> {
        if let Some(e) = self.fault {
            return Err(e);
        }
        if !self.key.matches(dsp) {
            return Err(DspError::IncompatibleState);
        }
        match &self.histories {
            Histories::F64(s) => {
                let mut copy = *s;
                process_windows(dsp, &mut copy, input, None)
            }
            _ => Err(DspError::Precision),
        }
    }
    pub fn process_f32(
        &mut self,
        dsp: &CompiledDsp,
        input: &[f32],
        output: &mut [f32],
    ) -> DspResult<StateBounds> {
        let result = if let Some(e) = self.fault {
            Err(e)
        } else if !self.key.matches(dsp) {
            Err(DspError::IncompatibleState)
        } else {
            match &mut self.histories {
                Histories::F32(s) => process(dsp, s, input, output),
                _ => Err(DspError::Precision),
            }
        };
        if let Err(e) = result {
            output.fill(0.0);
            self.fault = Some(e);
        }
        result
    }
    pub fn process_f64(
        &mut self,
        dsp: &CompiledDsp,
        input: &[f64],
        output: &mut [f64],
    ) -> DspResult<StateBounds> {
        let result = if let Some(e) = self.fault {
            Err(e)
        } else if !self.key.matches(dsp) {
            Err(DspError::IncompatibleState)
        } else {
            match &mut self.histories {
                Histories::F64(s) => process(dsp, s, input, output),
                _ => Err(DspError::Precision),
            }
        };
        if let Err(e) = result {
            output.fill(0.0);
            self.fault = Some(e);
        }
        result
    }
}

fn envelope<T: Sample + Sub<Output = T>>(
    cert: &SectionCertificate,
    input: Bound,
    s: History<T>,
) -> DspResult<(Bound, f64)> {
    let [x1, x2, y1, y2] = s.values()?;
    let c = cert.coefficients;
    let x_state = x1.abs().max(x2.abs());
    let y_state = y1.abs().max(y2.abs());
    Bound::new(x_state)?
        .times(c.numerator_sum())?
        .plus(Bound::new(y_state)?.times(c.denominator_sum())?)?
        .value(FILTER_LIMIT, DspError::UnsafeFilterEnvelope)?;
    let f0 = bounds::Interval::point(x1)
        .times_point(c.b1)
        .plus(bounds::Interval::point(x2).times_point(c.b2))
        .minus(bounds::Interval::point(y1).times_point(c.a1))
        .minus(bounds::Interval::point(y2).times_point(c.a2));
    let f1 = bounds::Interval::point(x1)
        .times_point(c.b2)
        .minus(bounds::Interval::point(y1).times_point(c.a2));
    let homogeneous = Bound::new(cert.homogeneous(f0, f1))?;
    // max(new input,state input) <= sum, similarly for outputs. This keeps the
    // floating feedback small-gain proof conservative without a sample oracle.
    let base_acc = input
        .plus(Bound::new(x_state)?)?
        .times(c.numerator_sum())?
        .plus(Bound::new(y_state)?.times(c.denominator_sum())?)?;
    let output = input
        .times(cert.impulse_l1)?
        .plus(homogeneous)?
        .plus(base_acc.times(mul(cert.recurrence_l1, cert.roundoff))?)?
        .plus(Bound::new(cert.noise)?)?
        .times(div(1.0, cert.denominator))?;
    let value = output.value(FILTER_LIMIT, DspError::UnsafeFilterEnvelope)?;
    let accum = input
        .plus(Bound::new(x_state)?)?
        .times(c.numerator_sum())?
        .plus(
            output
                .plus(Bound::new(y_state)?)?
                .times(c.denominator_sum())?,
        )?
        .times((1.0 + cert.roundoff).next_up())?
        .plus(Bound::new(cert.noise)?)?
        .value(FILTER_LIMIT, DspError::UnsafeFilterEnvelope)?;
    // FILTER_LIMIT is far below either scalar maximum /32. Retain this explicit
    // check so changes to that operating policy cannot remove overflow margin.
    let max = match T::PRECISION {
        Precision::F32 => f32::MAX as f64,
        Precision::F64 => f64::MAX,
    } / 32.0;
    if accum > max || value > max {
        return Err(DspError::ScalarOverflow);
    }
    Ok((output, accum))
}

fn scale<T: ScaleSample>(value: T, scale: PlacedScale) -> DspResult<T> {
    value.scale_exact(scale)
}

fn inspect<T: Sample + Sub<Output = T>>(
    d: &CompiledDsp,
    states: &[History<T>; MAX_BANDS * MAX_CHANNELS],
    input: &[T],
    output_len: usize,
) -> DspResult<StateBounds> {
    if d.precision != T::PRECISION {
        return Err(DspError::Precision);
    }
    let channels = d.matrix.channels;
    if input.len() != output_len
        || !input.len().is_multiple_of(channels)
        || input.len() / channels > d.horizon.min(ARITHMETIC_QUANTUM)
    {
        return Err(DspError::Extent);
    }
    // Inspect the actual finite post-matrix/SRC/header input, before attenuation.
    // There is no normalized-input assumption, metadata peak bound, or raw cap.
    let mut maxima = [0.0_f64; MAX_CHANNELS];
    for row in input.chunks_exact(channels) {
        for (ch, x) in row.iter().enumerate() {
            if !x.finite() {
                return Err(DspError::NonFiniteInput);
            }
            maxima[ch] = maxima[ch].max(x.to_f64().abs());
        }
    }
    if d.exact_flat_unity() {
        return Ok(StateBounds {
            first_filter_input: 0.0,
            section_output: [0.0; MAX_BANDS],
            section_accumulator: [0.0; MAX_BANDS],
            final_output: maxima[..channels].iter().copied().fold(0.0, f64::max),
        });
    }
    let mut bounds = StateBounds {
        first_filter_input: 0.0,
        section_output: [0.0; MAX_BANDS],
        section_accumulator: [0.0; MAX_BANDS],
        final_output: 0.0,
    };
    let max = match T::PRECISION {
        Precision::F32 => f32::MAX as f64,
        Precision::F64 => f64::MAX,
    };
    for (ch, raw_max) in maxima[..channels].iter().enumerate() {
        if d.matrix.active & (1 << ch) == 0 {
            continue;
        }
        let mut bound = Bound::new(*raw_max)?;
        if d.matrix.eq & (1 << ch) != 0 {
            for i in 0..d.len {
                bound = d.scales[i].bound(bound, d.precision)?;
                // Bound each placed gain product before evaluating typed PCM.
                bound.value(max / 32.0, DspError::ScalarOverflow)?;
                if i == 0 {
                    bounds.first_filter_input = bounds
                        .first_filter_input
                        .max(bound.value(max / 32.0, DspError::ScalarOverflow)?);
                }
                let (next, acc) = envelope(
                    d.sections[i].as_ref().unwrap(),
                    bound,
                    states[i * MAX_CHANNELS + ch],
                )?;
                bound = next;
                bounds.section_output[i] = bounds.section_output[i]
                    .max(next.value(FILTER_LIMIT, DspError::UnsafeFilterEnvelope)?);
                bounds.section_accumulator[i] = bounds.section_accumulator[i].max(acc);
            }
            bound = d.scales[d.len].bound(bound, d.precision)?;
        } else {
            // Native LFE receives the same global amplitude, no Peaking/scales.
            let s = PlacedScale {
                mantissa: d.scales[0].mantissa,
                exponent: d.scales[..=d.len].iter().map(|s| s.exponent).sum(),
            };
            bound = s.bound(bound, d.precision)?;
        }
        let final_limit = if d.len > 0 && d.matrix.eq & (1 << ch) != 0 {
            FILTER_LIMIT
        } else {
            max
        };
        let final_error = if final_limit == FILTER_LIMIT {
            DspError::UnsafeFilterEnvelope
        } else {
            DspError::ScalarOverflow
        };
        bounds.final_output = bounds
            .final_output
            .max(bound.value(final_limit, final_error)?);
    }
    Ok(bounds)
}
fn process<T: ScaleSample + Sub<Output = T>>(
    d: &CompiledDsp,
    states: &mut [History<T>; MAX_BANDS * MAX_CHANNELS],
    input: &[T],
    output: &mut [T],
) -> DspResult<StateBounds> {
    process_windows(d, states, input, Some(output))
}

fn process_windows<T: ScaleSample + Sub<Output = T>>(
    d: &CompiledDsp,
    states: &mut [History<T>; MAX_BANDS * MAX_CHANNELS],
    input: &[T],
    mut output: Option<&mut [T]>,
) -> DspResult<StateBounds> {
    if input.len() != output.as_ref().map_or(input.len(), |o| o.len())
        || !input.len().is_multiple_of(d.matrix.channels)
        || input.len() / d.matrix.channels > d.horizon
    {
        return Err(DspError::Extent);
    }
    // Raw finiteness is checked for the complete call before any bank advance.
    if input.iter().any(|x| !x.finite()) {
        return Err(DspError::NonFiniteInput);
    }
    let width = d.horizon.min(ARITHMETIC_QUANTUM) * d.matrix.channels;
    let mut bound = StateBounds::zero();
    for start in (0..input.len()).step_by(width) {
        let end = (start + width).min(input.len());
        let piece = output.as_deref_mut().map(|o| &mut o[start..end]);
        bound.include(process_quantum(d, states, &input[start..end], piece)?);
    }
    Ok(bound)
}

fn process_quantum<T: ScaleSample + Sub<Output = T>>(
    d: &CompiledDsp,
    states: &mut [History<T>; MAX_BANDS * MAX_CHANNELS],
    input: &[T],
    mut output: Option<&mut [T]>,
) -> DspResult<StateBounds> {
    let bounds = inspect(
        d,
        states,
        input,
        output.as_ref().map_or(input.len(), |o| o.len()),
    )?;
    let channels = d.matrix.channels;
    if let Some(out) = output.as_deref_mut() {
        let global = PlacedScale {
            mantissa: d.scales[0].mantissa,
            exponent: d.scales[..=d.len].iter().map(|s| s.exponent).sum(),
        };
        // Caller scratch is unsubmitted; preflight above covers every channel.
        // Reuse that scratch for the inter-section signal, with no extra buffer.
        for (row, destination) in input
            .chunks_exact(channels)
            .zip(out.chunks_exact_mut(channels))
        {
            for (ch, (x, y)) in row.iter().zip(destination).enumerate() {
                *y = if d.matrix.active & (1 << ch) == 0 {
                    T::default()
                } else if d.len > 0 && d.matrix.eq & (1 << ch) != 0 {
                    scale(*x, d.scales[0])?
                } else {
                    scale(*x, global)?
                };
            }
        }
        filter_block(d, states, out)?;
        for row in out.chunks_exact_mut(channels) {
            for (ch, x) in row.iter_mut().enumerate() {
                if d.len > 0 && d.matrix.active & (1 << ch) != 0 && d.matrix.eq & (1 << ch) != 0 {
                    *x = scale(*x, d.scales[d.len])?;
                    if x.to_f64().abs() > FILTER_LIMIT {
                        return Err(DspError::UnsafeFilterEnvelope);
                    }
                }
            }
        }
        return Ok(bounds);
    }
    // No state advances before every channel and section passed preflight.
    for (frame, row) in input.chunks_exact(channels).enumerate() {
        for (ch, sample) in row.iter().enumerate() {
            if d.matrix.active & (1 << ch) == 0 {
                if let Some(out) = output.as_deref_mut() {
                    out[frame * channels + ch] = T::default();
                }
                continue;
            }
            let mut v = *sample;
            if d.matrix.eq & (1 << ch) != 0 {
                for i in 0..d.len {
                    if d.scales[i] != PlacedScale::UNITY {
                        v = scale(v, d.scales[i])?;
                    }
                    v = states[i * MAX_CHANNELS + ch]
                        .run(d.sections[i].as_ref().unwrap().coefficients, v)?;
                }
                v = scale(v, d.scales[d.len])?;
            } else {
                // Collapse distributed scales for bypassed channels to avoid an
                // artificial attenuate/restore underflow on native LFE.
                let s = PlacedScale {
                    mantissa: d.scales[0].mantissa,
                    exponent: d.scales[..=d.len].iter().map(|s| s.exponent).sum(),
                };
                v = scale(v, s)?;
            }
            if d.len > 0 && d.matrix.eq & (1 << ch) != 0 && v.to_f64().abs() > FILTER_LIMIT {
                return Err(DspError::UnsafeFilterEnvelope);
            }
            if let Some(out) = output.as_deref_mut() {
                out[frame * channels + ch] = v;
            }
        }
    }
    Ok(bounds)
}

// In-place section-major evaluation of a fully preflighted arithmetic quantum.
// Each channel's five native products/four sums retain their exact sample order.
// The same typed caller output is the existing inter-section signal scratch.
fn filter_block<T: ScaleSample + Sub<Output = T>>(
    d: &CompiledDsp,
    states: &mut [History<T>; MAX_BANDS * MAX_CHANNELS],
    output: &mut [T],
) -> DspResult<()> {
    for i in 0..d.len {
        let coefficients = d.sections[i]
            .as_ref()
            .unwrap()
            .coefficients
            .values()
            .map(T::from_f64);
        let placed = d.scales[i];
        let mut ch = 0;
        while ch < d.matrix.channels {
            if d.matrix.active & (1 << ch) == 0 || d.matrix.eq & (1 << ch) == 0 {
                ch += 1;
                continue;
            }
            if T::PRECISION == Precision::F64
                && ch + 1 < d.matrix.channels
                && d.matrix.active & (1 << (ch + 1)) != 0
                && d.matrix.eq & (1 << (ch + 1)) != 0
            {
                paired::filter(d, states, output, i, ch, coefficients, placed)?;
                ch += 2;
                continue;
            }
            let mut history = states[i * MAX_CHANNELS + ch];
            for row in output.chunks_exact_mut(d.matrix.channels) {
                let mut x = row[ch];
                if i > 0 && placed != PlacedScale::UNITY {
                    x = scale(x, placed)?;
                }
                row[ch] = history.run_native(coefficients, x)?;
            }
            states[i * MAX_CHANNELS + ch] = history;
            ch += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_nonfinite_is_not_repaired_by_gain() {
        let cert = certificate::build(
            Coefficients {
                b0: 0.5,
                a1: -0.5,
                ..Coefficients::IDENTITY
            },
            Precision::F64,
            64,
            &mut || false,
        )
        .unwrap();
        assert_eq!(
            envelope(
                &cert,
                Bound::new(0.0).unwrap(),
                History {
                    y1: f64::NAN,
                    ..History::default()
                }
            )
            .unwrap_err(),
            DspError::NonFiniteState
        );
        assert_eq!(
            envelope(
                &cert,
                Bound::new(0.0).unwrap(),
                History {
                    y1: 1e20,
                    ..History::default()
                }
            )
            .unwrap_err(),
            DspError::UnsafeFilterEnvelope
        );
    }
    fn ordinary_trace<T: ScaleSample + Sub<Output = T>>(gain: f64) {
        let c = Coefficients::design(
            BandSpec {
                id: 1,
                frequency_hz: 20.0,
                gain_db: gain,
                q: 1.0,
            },
            48000,
            T::PRECISION,
        )
        .unwrap();
        let cert = certificate::build(c, T::PRECISION, ARITHMETIC_QUANTUM, &mut || false).unwrap();
        let mut s = History::<T>::default();
        for quantum in 0..16 {
            let old = s.values().unwrap();
            let (output, acc) = envelope(&cert, Bound::new(0.5).unwrap(), s).unwrap();
            let out = output
                .value(FILTER_LIMIT, DspError::UnsafeFilterEnvelope)
                .unwrap();
            for _ in 0..ARITHMETIC_QUANTUM {
                let input = T::from_f64(0.5);
                let p0 = T::from_f64(c.b0) * input;
                let p1 = T::from_f64(c.b1) * s.x1;
                let p2 = T::from_f64(c.b2) * s.x2;
                let p3 = T::from_f64(c.a1) * s.y1;
                let p4 = T::from_f64(c.a2) * s.y2;
                let a0 = p0 + p1;
                let a1 = a0 + p2;
                let a2 = a1 - p3;
                let y = a2 - p4;
                assert!(
                    [p0, p1, p2, p3, p4, a0, a1, a2, y]
                        .iter()
                        .all(|v| v.to_f64().abs() <= acc)
                );
                assert!(y.to_f64().abs() <= out);
                let actual = s.run(c, input).unwrap();
                assert_eq!(actual.to_f64().to_bits(), y.to_f64().to_bits());
                let values = s.values().unwrap();
                assert!(
                    values[..2]
                        .iter()
                        .all(|v| v.abs() <= old[0].abs().max(old[1].abs()).max(0.5))
                );
                assert!(
                    values[2..]
                        .iter()
                        .all(|v| v.abs() <= old[2].abs().max(old[3].abs()).max(out))
                );
            }
            if quantum == 1 && std::env::var_os("KOUPHONIC_EQ_R2_VECTOR_LOG").is_some() {
                let [x1, x2, y1, y2] = s.values().unwrap();
                let f0 = bounds::Interval::point(x1)
                    .times_point(c.b1)
                    .plus(bounds::Interval::point(x2).times_point(c.b2))
                    .minus(bounds::Interval::point(y1).times_point(c.a1))
                    .minus(bounds::Interval::point(y2).times_point(c.a2));
                let f1 = bounds::Interval::point(x1)
                    .times_point(c.b2)
                    .minus(bounds::Interval::point(y1).times_point(c.a2));
                println!(
                    "STATE|{:?}|{gain}|{}|{}|{}|{:016x}",
                    T::PRECISION,
                    c.values()
                        .map(|v| format!("{:016x}", v.to_bits()))
                        .join(","),
                    [x1, x2, y1, y2]
                        .map(|v| format!("{:016x}", v.to_bits()))
                        .join(","),
                    [f0.lo, f0.hi, f1.lo, f1.hi]
                        .map(|v| format!("{:016x}", v.to_bits()))
                        .join(","),
                    cert.homogeneous(f0, f1).to_bits()
                );
            }
        }
    }
    #[test]
    fn signed_state_certificates_dominate_actual_df1_products_sums_outputs_and_history() {
        for gain in [-6.0, 6.0] {
            ordinary_trace::<f32>(gain);
            ordinary_trace::<f64>(gain);
        }
    }
}
