use crate::{
    ChannelMask, Conventional, Error, Layout, MAX_CHANNELS, PcmView, Result, Sample, Speaker,
};

/// Numeric values match the accepted layout-first selection tiers. A rate/format
/// enumerator must exhaust each better tier across permitted rates before moving
/// to the next; this type does not probe or initialize an output endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MappingTier {
    Exact,
    ZeroInsertion,
    StereoFold,
    StereoFoldInserted,
    MonoFold,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IncludeLfe {
    #[default]
    Off,
    On,
}

#[derive(Clone, Debug)]
pub struct Matrix<T: Sample> {
    source: Layout,
    target: Layout,
    coefficients: [[T; MAX_CHANNELS]; MAX_CHANNELS],
    active: ChannelMask,
    tier: MappingTier,
    integer_exact: bool,
}

impl<T: Sample> Matrix<T> {
    pub const VERSION: u32 = 1;
    pub fn new(source: Layout, target: Layout, lfe: IncludeLfe) -> Result<Self> {
        let mut raw = [[0.0_f64; MAX_CHANNELS]; MAX_CHANNELS];
        let mono = Conventional::Mono.layout();
        let stereo = Conventional::Stereo.layout();
        let (tier, integer_exact);
        if target.contains(source) {
            for (s, &speaker) in source.speakers().iter().enumerate() {
                raw[target.index(speaker).ok_or(Error::Layout)?][s] = 1.0;
            }
            tier = if target.same_set(source) {
                MappingTier::Exact
            } else {
                MappingTier::ZeroInsertion
            };
            integer_exact = source.same_set(target) || source.same_set(stereo);
        } else if source == mono {
            if let Some(fc) = target.index(Speaker::Fc) {
                raw[fc][0] = 1.0;
            } else {
                raw[target.index(Speaker::Fl).ok_or(Error::Layout)?][0] = 1.0;
                raw[target.index(Speaker::Fr).ok_or(Error::Layout)?][0] = 1.0;
            }
            tier = MappingTier::ZeroInsertion;
            // Unity FC image duplication is deliberately excluded from strict
            // integer bypass, whose accepted placement exception is FL/FR only.
            integer_exact = false;
        } else {
            let mut left = [0.0; MAX_CHANNELS];
            let mut right = [0.0; MAX_CHANNELS];
            for (s, &speaker) in source.speakers().iter().enumerate() {
                let (l, r) = match speaker {
                    Speaker::Fl => (1.0, 0.0),
                    Speaker::Fr => (0.0, 1.0),
                    Speaker::Fc => (
                        core::f64::consts::FRAC_1_SQRT_2,
                        core::f64::consts::FRAC_1_SQRT_2,
                    ),
                    Speaker::Sl | Speaker::Bl => (core::f64::consts::FRAC_1_SQRT_2, 0.0),
                    Speaker::Sr | Speaker::Br => (0.0, core::f64::consts::FRAC_1_SQRT_2),
                    Speaker::Bc => (0.5, 0.5),
                    Speaker::Lfe if lfe == IncludeLfe::On => (0.5, 0.5),
                    Speaker::Lfe => (0.0, 0.0),
                    // No adopted fold weights for height/front-of-center roles.
                    // Exact permutation/zero insertion above remains available.
                    _ => return Err(Error::Layout),
                };
                left[s] = l;
                right[s] = r;
            }
            if target == mono {
                for s in 0..source.channels() {
                    raw[0][s] = (left[s] + right[s]) * 0.5;
                }
                let g = 1.0 / raw[0].iter().map(|v| v.abs()).sum::<f64>().max(1.0);
                for v in &mut raw[0] {
                    *v *= g;
                }
                tier = MappingTier::MonoFold;
            } else {
                let l = target.index(Speaker::Fl).ok_or(Error::Layout)?;
                let r = target.index(Speaker::Fr).ok_or(Error::Layout)?;
                let g = 1.0
                    / left
                        .iter()
                        .sum::<f64>()
                        .max(right.iter().sum::<f64>())
                        .max(1.0);
                for s in 0..source.channels() {
                    raw[l][s] = left[s] * g;
                    raw[r][s] = right[s] * g;
                }
                tier = if target.same_set(stereo) {
                    MappingTier::StereoFold
                } else {
                    MappingTier::StereoFoldInserted
                };
            }
            integer_exact = false;
        }
        let mut active = 0;
        let coefficients = core::array::from_fn(|r| {
            if raw[r].iter().any(|v| *v != 0.0) {
                active |= 1 << r;
            }
            raw[r].map(T::from_f64)
        });
        Ok(Self {
            source,
            target,
            coefficients,
            active,
            tier,
            integer_exact,
        })
    }
    pub fn source(&self) -> Layout {
        self.source
    }
    pub fn target(&self) -> Layout {
        self.target
    }
    pub fn tier(&self) -> MappingTier {
        self.tier
    }
    pub fn integer_exact(&self) -> bool {
        self.integer_exact
    }
    pub fn active_channels(&self) -> ChannelMask {
        self.active
    }
    pub fn coefficient(&self, output: usize, input: usize) -> Option<T> {
        if output < self.target.channels() && input < self.source.channels() {
            Some(self.coefficients[output][input])
        } else {
            None
        }
    }
    /// No clipping: finite headroom survives for later attenuation. On arithmetic
    /// error the caller must discard the destination, never publish a partial block.
    pub fn apply(&self, input: PcmView<'_, T>, out: &mut [T]) -> Result<()> {
        if input.layout() != self.source {
            return Err(Error::Layout);
        }
        if out.len() != crate::scratch_count::<T>(input.frames(), self.target.channels())? {
            return Err(Error::Capacity);
        }
        for f in 0..input.frames() {
            for c in 0..self.source.channels() {
                if !input.at(f, c).finite() {
                    return Err(Error::NonFinite);
                }
            }
        }
        for (f, row) in out.chunks_exact_mut(self.target.channels()).enumerate() {
            for (r, dest) in row.iter_mut().enumerate() {
                let mut value = T::default();
                for s in 0..self.source.channels() {
                    let coefficient = self.coefficients[r][s];
                    // Zero rows are defined as positive zero, independent of
                    // input sign and downstream channel-local state.
                    if coefficient.to_f64() != 0.0 {
                        value = value + input.at(f, s) * coefficient;
                    }
                }
                if !value.finite() {
                    return Err(Error::NonFinite);
                }
                *dest = value;
            }
        }
        Ok(())
    }
    pub fn apply_integer(&self, input: PcmView<'_, i32>, out: &mut [i32]) -> Result<()> {
        if !self.integer_exact {
            return Err(Error::Precision);
        }
        if input.layout() != self.source {
            return Err(Error::Layout);
        }
        if out.len() != crate::scratch_count::<i32>(input.frames(), self.target.channels())? {
            return Err(Error::Capacity);
        }
        for (f, row) in out.chunks_exact_mut(self.target.channels()).enumerate() {
            for (r, dest) in row.iter_mut().enumerate() {
                *dest = self
                    .target
                    .speakers()
                    .get(r)
                    .and_then(|s| self.source.index(*s))
                    .map(|s| input.at(f, s))
                    .unwrap_or(0);
            }
        }
        Ok(())
    }
    /// Ordinary EQ is channel-local, skips native LFE and all inserted channels.
    pub fn eq_channels(&self) -> ChannelMask {
        self.target
            .index(Speaker::Lfe)
            .map_or(self.active, |c| self.active & !(1 << c))
    }
}
