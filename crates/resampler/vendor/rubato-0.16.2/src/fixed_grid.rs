//! Kouphonic local patch: bounded exact sample grid for fixed-in cubic SRC.
//! Upstream 0.16.2 MIT notice applies; additions are recorded in PATCH.md.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridError {
    InvalidRate,
    PhaseLimit,
    PositionLimit,
    UnsupportedMode,
}

/// Preflight the exact-grid arithmetic without allocating a resampler.
pub fn validate(
    source: u32,
    output: u32,
    q_num: u128,
    q_den: u128,
    ordinal: u64,
    anchor: u64,
) -> Result<(), GridError> {
    FixedGrid::new(source, output, q_num, q_den, ordinal, anchor, 256).map(|_| ())
}

#[derive(Clone, Debug)]
pub(crate) struct FixedGrid {
    source: u32,
    output: u32,
    q_whole: u128,
    q_scaled_rem: u128,
    output_scale: u128,
    common_den: u128,
    next_ordinal: u64,
    source_anchor: u64,
    consumed: u64,
    factor: usize,
}
fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}
impl FixedGrid {
    pub(crate) fn new(
        source: u32,
        output: u32,
        q_num: u128,
        q_den: u128,
        ordinal: u64,
        anchor: u64,
        factor: usize,
    ) -> Result<Self, GridError> {
        if !(7350..=384000).contains(&source) || !(7350..=384000).contains(&output) || factor != 256
        {
            return Err(GridError::InvalidRate);
        }
        if q_den == 0 || q_num >= q_den {
            return Err(GridError::PhaseLimit);
        }
        // Reduce q*source/output before bounded multiplication.
        let g1 = gcd(q_num, u128::from(output));
        let g2 = gcd(u128::from(source), q_den);
        let num = (q_num / g1)
            .checked_mul(u128::from(source) / g2)
            .ok_or(GridError::PhaseLimit)?;
        let den = (q_den / g2)
            .checked_mul(u128::from(output) / g1)
            .ok_or(GridError::PhaseLimit)?;
        let common_den = den
            .checked_mul(u128::from(output) / gcd(den, u128::from(output)))
            .ok_or(GridError::PhaseLimit)?;
        common_den
            .checked_mul(factor as u128)
            .ok_or(GridError::PhaseLimit)?;
        let expected = u128::from(anchor) * u128::from(output) / u128::from(source);
        if expected != u128::from(ordinal) {
            return Err(GridError::PositionLimit);
        }
        Ok(Self {
            source,
            output,
            q_whole: num / den,
            // Both factors are invariant for this admitted grid. Since den and
            // output divide common_den, these are exact integers; the scaled
            // remainder stays below common_den. Reuse the former two u128
            // fields so no grid/engine storage or resource charge grows.
            q_scaled_rem: (num % den) * (common_den / den),
            output_scale: common_den / u128::from(output),
            common_den,
            next_ordinal: ordinal,
            source_anchor: anchor,
            consumed: 0,
            factor,
        })
    }
    /// Exact floor/phase/cubic fraction for index=t-L/2+1-1/F.
    /// Convert only a bounded rational remainder to f64; no absolute f64 position.
    pub(crate) fn coordinates(&self, taps: usize) -> (i128, [(isize, isize); 4], f64) {
        let product = u128::from(self.next_ordinal) * u128::from(self.source);
        let whole = product / u128::from(self.output);
        let remainder = product % u128::from(self.output);
        let a = remainder * self.output_scale;
        let b = self.q_scaled_rem;
        let mut index = whole as i128
            - self.q_whole as i128
            - i128::from(self.source_anchor)
            - i128::from(self.consumed)
            - (taps / 2) as i128
            + 1;
        let frac = if a >= b {
            a - b
        } else {
            index -= 1;
            self.common_den - (b - a)
        };
        let scaled = frac * self.factor as u128;
        let mut phase = (scaled / self.common_den) as isize - 1;
        if phase < 0 {
            phase += self.factor as isize;
            index -= 1;
        }
        let fraction = (scaled % self.common_den) as f64 / self.common_den as f64;
        let points = std::array::from_fn(|i| {
            let sub = phase + i as isize - 1;
            (
                (index + sub.div_euclid(self.factor as isize) as i128) as isize,
                sub.rem_euclid(self.factor as isize),
            )
        });
        (index, points, fraction)
    }
    pub(crate) fn advance(&mut self) -> Result<(), GridError> {
        self.next_ordinal = self
            .next_ordinal
            .checked_add(1)
            .ok_or(GridError::PositionLimit)?;
        Ok(())
    }
    pub(crate) fn consume(&mut self, n: usize) -> Result<(), GridError> {
        self.consumed = self
            .consumed
            .checked_add(n as u64)
            .ok_or(GridError::PositionLimit)?;
        Ok(())
    }
}
