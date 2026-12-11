//! Peaking-only numerical core. Compilation/cache retirement are control-worker
//! operations. This module owns no settings, device, queued PCM, or live ACK lane.
mod preparation;
pub mod scalar;
pub use preparation::*;
mod work;
pub use work::*;
mod bounds;
mod certificate;
#[cfg(test)]
mod improvement_tests;
mod primitive;
mod response;
mod scaling;
#[cfg(test)]
mod tests;
use bounds::{Bound, add, div, mul};
pub use certificate::SectionCertificate;
pub use kouphonic_pcm_core::Precision;
pub use kouphonic_pcm_core::{ChannelMask, MAX_CHANNELS};
use kouphonic_pcm_core::{Matrix, Sample};
pub use primitive::ramps::*;
pub use primitive::{DspState, StateBounds};
pub use response::{CompiledResponse, compile_response};
use std::sync::Arc;

pub const MAX_BANDS: usize = 32;
pub const MAX_CERTIFICATES: usize = 96;
/// Explicit general-owner schedule ceiling; legacy/default cache stays96.
pub const MAX_RETAINED_FILTER_BANKS: usize = 6;
pub const MAX_PREFIX: usize = 65536;
pub const MAX_HORIZON: usize = 4096;
/// Internal error-certificate quantum, independent of the physical submission.
pub const ARITHMETIC_QUANTUM: usize = 256;
pub const COEFFICIENT_POLICY: u32 = 1;
pub const NUMERICAL_POLICY: u32 = 3;
pub const FILTER_LIMIT: f64 = 1.0e6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CertificateKey {
    pub rounded_bits: [u64; 5],
    pub precision: Precision,
    pub coefficient_policy: u32,
    pub numerical_policy: u32,
    pub horizon: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseIdentity {
    pub rounded_sections: [Option<[u64; 5]>; MAX_BANDS],
    pub rate: u32,
    pub precision: Precision,
    pub coefficient_policy: u32,
}

pub type DspResult<T> = Result<T, DspError>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DspError {
    BandCount,
    BandId,
    Parameter,
    Tuple,
    Basis,
    Coefficient,
    UnstableRoundedPoles,
    RoundoffBoundUnavailable,
    CacheBudget,
    Allocation,
    Canceled,
    NonFiniteInput,
    NonFiniteState,
    BoundOverflow,
    UnsafeFilterEnvelope,
    ScalarOverflow,
    Underflow,
    Precision,
    Extent,
    IncompatibleState,
    GraphFrequency,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandSpec {
    pub id: u64,
    pub frequency_hz: f64,
    pub gain_db: f64,
    pub q: f64,
}
impl BandSpec {
    fn validate(self) -> DspResult<()> {
        if self.id == 0 {
            return Err(DspError::BandId);
        }
        if !(20.0..=20000.0).contains(&self.frequency_hz)
            || !(-24.0..=24.0).contains(&self.gain_db)
            || !(0.1..=20.0).contains(&self.q)
        {
            return Err(DspError::Parameter);
        }
        Ok(())
    }
    fn activity(self, enabled: bool, rate: u32) -> BandActivity {
        if !enabled {
            BandActivity::Disabled
        } else if self.frequency_hz >= rate as f64 * 0.5 {
            BandActivity::AtOrAboveNyquist
        } else if self.gain_db == 0.0 {
            BandActivity::Identity
        } else {
            BandActivity::Active
        }
    }
}
// Shared fixed stable ordering/validation, independent of graph/audio ownership.
fn ordered_bands(bands: &[BandSpec]) -> DspResult<[Option<BandSpec>; MAX_BANDS]> {
    if bands.len() > MAX_BANDS {
        return Err(DspError::BandCount);
    }
    for (i, band) in bands.iter().enumerate() {
        band.validate()?;
        if bands[..i].iter().any(|v| v.id == band.id) {
            return Err(DspError::BandId);
        }
    }
    let mut ordered = [None; MAX_BANDS];
    for (i, band) in bands.iter().enumerate() {
        ordered[i] = Some(*band);
    }
    // Fixed, stable insertion sort: no allocator-dependent sorting scratch.
    for i in 1..bands.len() {
        let mut j = i;
        while j > 0 && ordered[j - 1].unwrap().frequency_hz > ordered[j].unwrap().frequency_hz {
            ordered.swap(j - 1, j);
            j -= 1;
        }
    }
    Ok(ordered)
}
#[derive(Clone, Copy, Debug)]
pub struct ProfileDspSpec<'a> {
    pub enabled: bool,
    pub bands: &'a [BandSpec],
    pub suppress_boosts: bool,
}

/// A qualified metadata resolver may construct Matching. This type does not
/// certify tag provenance; R/U must pass Unknown unless the plan's pairing holds.
#[derive(Clone, Copy, Debug)]
pub enum PeakInput {
    Unknown,
    Matching(f64),
}
#[derive(Clone, Copy, Debug)]
pub struct GainInput {
    pub requested_db: f64,
    pub peak: PeakInput,
}

/// Opaque equality fences owned by the caller, naming actual post-worker PCM.
/// Header gain is already in that PCM, never another scalar in this compiler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputBasis {
    pub source: u64,
    pub header_policy: u64,
    pub matrix: u64,
    pub src: u64,
}

// Every currently adopted map has at most18 nonzero terms: exact placement
// has one per source role; legacy stereo fold has at most2*9 and mono at most9.
// Undefined additional-role folds are rejected by Matrix::new. Keep exact
// row/column/native coefficient bits rather than a lossy hash or dense zeros.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MatrixTerm {
    position: u16,
    bits: u64,
}
impl MatrixTerm {
    const ZERO: Self = Self {
        position: 0,
        bits: 0,
    };
}
/// Actual typed matrix terms, sampled once off render. No caller-supplied M or
/// second normalization. Precision and masks must match the compiled tuple.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MatrixBasis {
    precision: Precision,
    rate_changes: bool,
    row_sum: f64,
    active: ChannelMask,
    eq: ChannelMask,
    channels: usize,
    source_rate: u32,
    output_rate: u32,
    coefficients: [MatrixTerm; MAX_CHANNELS],
    terms: usize,
    layout: kouphonic_pcm_core::Layout,
}
impl MatrixBasis {
    pub fn nonzero_terms(&self) -> usize {
        self.terms
    }
    pub fn precision(&self) -> Precision {
        self.precision
    }
    pub fn active_channels(&self) -> ChannelMask {
        self.active
    }
    pub fn eq_channels(&self) -> ChannelMask {
        self.eq
    }
    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn layout(&self) -> kouphonic_pcm_core::Layout {
        self.layout
    }
    pub fn source_rate(&self) -> u32 {
        self.source_rate
    }
    pub fn output_rate(&self) -> u32 {
        self.output_rate
    }
    pub fn row_sum_bound(&self) -> f64 {
        self.row_sum
    }
    pub fn from_matrix<T: Sample>(
        matrix: &Matrix<T>,
        source_rate: u32,
        output_rate: u32,
    ) -> DspResult<Self> {
        if source_rate == 0 || output_rate == 0 {
            return Err(DspError::Tuple);
        }
        let mut row_sum = 1.0_f64;
        let mut coefficients = [MatrixTerm::ZERO; MAX_CHANNELS];
        let mut terms = 0;
        for r in 0..matrix.target().channels() {
            let mut sum = 0.0;
            for s in 0..matrix.source().channels() {
                let v = matrix.coefficient(r, s).ok_or(DspError::Basis)?.to_f64();
                if v != 0.0 {
                    let slot = coefficients.get_mut(terms).ok_or(DspError::Basis)?;
                    *slot = MatrixTerm {
                        position: (r * MAX_CHANNELS + s) as u16,
                        bits: v.to_bits(),
                    };
                    terms += 1;
                }
                sum += v.abs();
            }
            if !sum.is_finite() {
                return Err(DspError::Basis);
            }
            row_sum = row_sum.max(sum);
        }
        Ok(Self {
            precision: T::PRECISION,
            rate_changes: source_rate != output_rate,
            row_sum,
            active: matrix.active_channels(),
            eq: matrix.eq_channels(),
            channels: matrix.target().channels(),
            source_rate,
            output_rate,
            coefficients,
            terms,
            layout: matrix.target(),
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CompileRequest<'a> {
    pub profile: ProfileDspSpec<'a>,
    pub gain: GainInput,
    pub rate: u32,
    pub precision: Precision,
    pub matrix: MatrixBasis,
    pub basis: InputBasis,
    /// Largest block/window covered by runtime preflight, not a timing promise.
    pub horizon: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coefficients {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}
impl Coefficients {
    pub const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };
    pub fn values(self) -> [f64; 5] {
        [self.b0, self.b1, self.b2, self.a1, self.a2]
    }
    fn numerator_sum(self) -> f64 {
        add(add(self.b0.abs(), self.b1.abs()), self.b2.abs())
    }
    fn denominator_sum(self) -> f64 {
        add(self.a1.abs(), self.a2.abs())
    }
    fn bits(self) -> [u64; 5] {
        self.values().map(f64::to_bits)
    }
    fn design(band: BandSpec, rate: u32, precision: Precision) -> DspResult<Self> {
        let c = biquad::Coefficients::<f64>::from_params(
            biquad::Type::PeakingEQ(band.gain_db),
            biquad::Hertz::from_hz(rate as f64).map_err(|_| DspError::Coefficient)?,
            biquad::Hertz::from_hz(band.frequency_hz).map_err(|_| DspError::Coefficient)?,
            band.q,
        )
        .map_err(|_| DspError::Coefficient)?;
        let round = |v: f64| {
            if precision == Precision::F32 {
                (v as f32) as f64
            } else {
                v
            }
        };
        Ok(Self {
            b0: round(c.b0),
            b1: round(c.b1),
            b2: round(c.b2),
            a1: round(c.a1),
            a2: round(c.a2),
        })
    }
    /// Graph evaluation consumes exactly the admitted rounded coefficients.
    pub fn magnitude_db(self, frequency_hz: f64, rate: u32) -> DspResult<f64> {
        if !frequency_hz.is_finite() || frequency_hz < 0.0 || frequency_hz >= rate as f64 * 0.5 {
            return Err(DspError::GraphFrequency);
        }
        let w = std::f64::consts::TAU * frequency_hz / rate as f64;
        let (s, c) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let nr = self.b0 + self.b1 * c + self.b2 * c2;
        let ni = -self.b1 * s - self.b2 * s2;
        let dr = 1.0 + self.a1 * c + self.a2 * c2;
        let di = -self.a1 * s - self.a2 * s2;
        let value = 20.0 * (nr.hypot(ni) / dr.hypot(di)).log10();
        if value.is_finite() {
            Ok(value)
        } else {
            Err(DspError::Coefficient)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandActivity {
    Active,
    Disabled,
    AtOrAboveNyquist,
    Identity,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoefficientView {
    pub band: BandSpec,
    pub activity: BandActivity,
    pub coefficients: Coefficients,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GainResolution {
    pub requested_db: f64,
    pub peak_db: f64,
    pub eq_db: f64,
    pub matrix_db: f64,
    pub src_db: f64,
    pub headroom_db: f64,
    pub reduction_db: f64,
    pub effective_db: f64,
    pub peak_known: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedScale {
    pub mantissa: f64,
    pub exponent: i32,
}
impl PlacedScale {
    const UNITY: Self = Self {
        mantissa: 1.0,
        exponent: 0,
    };
    fn bound(self, b: Bound, precision: Precision) -> DspResult<Bound> {
        if self == Self::UNITY || b.is_zero() {
            return Ok(b);
        }
        let (eps, tiny) = match precision {
            Precision::F32 => (f32::EPSILON as f64, f32::from_bits(1) as f64),
            Precision::F64 => (f64::EPSILON, f64::from_bits(1)),
        };
        // The primitive rounds the exact integer-significand product once at
        // native width, after applying the combined exponent. No intermediate
        // subnormal rounding can be amplified by a later power of two.
        b.times(self.mantissa)?
            .shift(self.exponent)?
            .times((1.0 + eps).next_up())?
            .plus(Bound::new(tiny)?)
    }
}

/// Coefficient-certified descriptor, with immutable shared certificates. Actual
/// input/state admission still requires DspState::check_* / process_* for every
/// window. This is not a Prepared/Applied playback receipt. Clone/drop OFF render.
#[derive(Clone, Debug)]
pub struct CompiledDsp {
    views: [Option<CoefficientView>; MAX_BANDS],
    sections: [Option<Arc<SectionCertificate>>; MAX_BANDS],
    scales: [PlacedScale; MAX_BANDS + 1],
    len: usize,
    bands: usize,
    rate: u32,
    precision: Precision,
    matrix: MatrixBasis,
    basis: InputBasis,
    horizon: usize,
    gain: GainResolution,
    suppression: bool,
    // Sealed after scale placement; carried into private keys without render scans.
    unity_interiors: bool,
}
impl CompiledDsp {
    fn seal_scalar_cost_metadata(&mut self) {
        self.unity_interiors = self.scales[1..self.len.max(1)]
            .iter()
            .all(|s| *s == PlacedScale::UNITY);
    }
    /// Exact, inspectable EQ-only graph identity; scalar/metadata/selection changes
    /// do not invalidate it. Internal numerical scales are compensated/excluded.
    pub fn response_identity(&self) -> ResponseIdentity {
        ResponseIdentity {
            rounded_sections: std::array::from_fn(|i| {
                self.sections[i].as_ref().map(|v| v.coefficients.bits())
            }),
            rate: self.rate,
            precision: self.precision,
            coefficient_policy: COEFFICIENT_POLICY,
        }
    }
    pub fn coefficient_view(&self) -> impl ExactSizeIterator<Item = &CoefficientView> {
        self.views[..self.bands].iter().map(|v| v.as_ref().unwrap())
    }
    pub fn section_count(&self) -> usize {
        self.len
    }
    pub fn section_certificate(&self, index: usize) -> Option<&Arc<SectionCertificate>> {
        self.sections.get(index)?.as_ref()
    }
    pub fn scales(&self) -> &[PlacedScale] {
        &self.scales[..=self.len]
    }
    pub fn gain(&self) -> GainResolution {
        self.gain
    }
    pub fn precision(&self) -> Precision {
        self.precision
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn horizon(&self) -> usize {
        self.horizon
    }
    pub fn input_basis(&self) -> InputBasis {
        self.basis
    }
    pub fn active_channels(&self) -> ChannelMask {
        self.matrix.active
    }
    pub fn eq_channels(&self) -> ChannelMask {
        self.matrix.eq
    }
    pub fn channels(&self) -> usize {
        self.matrix.channels
    }
    pub const DESCRIPTOR_BYTES: usize = std::mem::size_of::<Self>();
    /// Does not grant strict integer bypass: caller must additionally prove all
    /// existing tuple/matrix/encoding/gain/ramp/tail eligibility conditions.
    pub fn exact_flat_unity(&self) -> bool {
        self.len == 0 && self.gain.effective_db == 0.0
    }
    pub fn response_db(&self, hz: f64) -> DspResult<f64> {
        if !hz.is_finite() || hz < 0.0 || hz >= self.rate as f64 * 0.5 {
            return Err(DspError::GraphFrequency);
        }
        self.sections[..self.len].iter().try_fold(0.0, |sum, c| {
            Ok(sum
                + c.as_ref()
                    .unwrap()
                    .coefficients
                    .magnitude_db(hz, self.rate)?)
        })
    }
    /// Exact compatibility of the state representation and its upstream internal
    /// interior scale placement. Boundary zero is external placed host gain;
    /// gain/ramp envelopes must be rechecked even when compatibility is true.
    /// Source/track IDs and external revision names are excluded.
    pub fn state_compatible(&self, other: &Self) -> bool {
        self.rate == other.rate
            && self.precision == other.precision
            && self.matrix.layout == other.matrix.layout
            && self.matrix.active == other.matrix.active
            && self.matrix.eq == other.matrix.eq
            && self.len == other.len
            && self.scales[1..self.len.max(1)] == other.scales[1..other.len.max(1)]
            && (0..self.len).all(|i| {
                self.sections[i].as_ref().unwrap().coefficients.bits()
                    == other.sections[i].as_ref().unwrap().coefficients.bits()
            })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CacheStats {
    pub entries: usize,
    pub bytes: usize,
    pub builds: u64,
    pub hits: u64,
    pub coefficient_designs: u64,
    pub coefficient_hits: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DesignKey {
    parameters: [u64; 3],
    rate: u32,
    precision: Precision,
    policy: u32,
}
impl DesignKey {
    fn new(b: BandSpec, rate: u32, precision: Precision) -> Self {
        Self {
            parameters: [b.frequency_hz.to_bits(), b.gain_db.to_bits(), b.q.to_bits()],
            rate,
            precision,
            policy: COEFFICIENT_POLICY,
        }
    }
}
#[derive(Clone, Copy)]
struct DesignEntry {
    key: DesignKey,
    coefficients: Coefficients,
}
/// All live descriptors count: an entry with external Arc owners cannot be evicted.
/// No all-profile cache; at most 96 unique retained certificates including pins.
pub struct DspCompiler {
    cache: Vec<Arc<SectionCertificate>>,
    stats: CacheStats,
    designs: [Option<DesignEntry>; MAX_CERTIFICATES],
    next_design: usize,
    certificate_limit: usize,
}
impl DspCompiler {
    /// Includes conservative Arc header and Vec storage charges, before allocation.
    pub const CACHE_BYTES: usize = MAX_CERTIFICATES
        * (std::mem::size_of::<SectionCertificate>() + 4 * std::mem::size_of::<usize>())
        + std::mem::size_of::<[Option<DesignEntry>; MAX_CERTIFICATES]>()
        // Added configured-limit field; default capacity itself remains96.
        + std::mem::size_of::<usize>();
    pub fn new(budget: usize) -> DspResult<Self> {
        if budget < Self::CACHE_BYTES {
            return Err(DspError::CacheBudget);
        }
        let mut cache = Vec::new();
        cache
            .try_reserve_exact(MAX_CERTIFICATES)
            .map_err(|_| DspError::Allocation)?;
        Ok(Self {
            cache,
            stats: CacheStats::default(),
            designs: [None; MAX_CERTIFICATES],
            next_design: 0,
            certificate_limit: MAX_CERTIFICATES,
        })
    }
    /// Full compiler-inline plus bounded certificate/Arc/Vec charge for an
    /// explicit retained-bank schedule. No numerical/source/native permission.
    pub fn cache_bytes_for_retained_banks(banks: usize) -> DspResult<usize> {
        if !(1..=MAX_RETAINED_FILTER_BANKS).contains(&banks) {
            return Err(DspError::CacheBudget);
        }
        let entries = banks.checked_mul(MAX_BANDS).ok_or(DspError::CacheBudget)?;
        entries
            .checked_mul(
                std::mem::size_of::<SectionCertificate>() + 4 * std::mem::size_of::<usize>(),
            )
            .and_then(|n| n.checked_add(std::mem::size_of::<Self>()))
            .ok_or(DspError::CacheBudget)
    }
    /// Setup-only opt-in; caller must replace its actual owner charge with this
    /// capacity's full byte requirement. Does not raise the default96 policy.
    pub fn with_retained_banks(budget: usize, banks: usize) -> DspResult<Self> {
        let required = Self::cache_bytes_for_retained_banks(banks)?;
        if budget < required {
            return Err(DspError::CacheBudget);
        }
        let certificate_limit = banks * MAX_BANDS;
        let mut cache = Vec::new();
        cache
            .try_reserve_exact(certificate_limit)
            .map_err(|_| DspError::Allocation)?;
        let compiler = Self {
            cache,
            stats: CacheStats::default(),
            designs: [None; MAX_CERTIFICATES],
            next_design: 0,
            certificate_limit,
        };
        if compiler.configured_cache_bytes() > budget {
            return Err(DspError::CacheBudget);
        }
        Ok(compiler)
    }
    pub const INLINE_BYTES: usize = std::mem::size_of::<Self>();
    pub fn certificate_capacity(&self) -> usize {
        self.certificate_limit
    }
    /// Current maximum owner charge, including observed Vec capacity and inline
    /// state. Published descriptors/views remain charged until actual release.
    pub fn configured_cache_bytes(&self) -> usize {
        self.certificate_limit
            * (std::mem::size_of::<SectionCertificate>() + 3 * std::mem::size_of::<usize>())
            + self.cache.capacity() * std::mem::size_of::<usize>()
            + std::mem::size_of::<Self>()
    }
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            entries: self.cache.len(),
            bytes: self.cache.len()
                * (std::mem::size_of::<SectionCertificate>() + 3 * std::mem::size_of::<usize>())
                + self.cache.capacity() * std::mem::size_of::<usize>()
                + std::mem::size_of_val(&self.designs),
            ..self.stats
        }
    }
    /// Canceled compilation may leave a reusable, bounded certificate. It never
    /// returns a partial descriptor. Poll at section and <=256 prefix boundaries.
    pub fn compile(
        &mut self,
        r: CompileRequest<'_>,
        mut canceled: impl FnMut() -> bool,
    ) -> DspResult<CompiledDsp> {
        if r.profile.bands.len() > MAX_BANDS {
            return Err(DspError::BandCount);
        }
        if !kouphonic_pcm_core::sample_rate_supported(r.rate)
            || r.rate != r.matrix.output_rate
            || r.horizon == 0
            || r.horizon > MAX_HORIZON
            || r.precision != r.matrix.precision
        {
            return Err(DspError::Tuple);
        }
        if !r.gain.requested_db.is_finite()
            || matches!(r.gain.peak, PeakInput::Matching(p) if !p.is_finite() || p <= 0.0 || p > 100.0)
        {
            return Err(DspError::Parameter);
        }
        let ordered = ordered_bands(r.profile.bands)?;
        // Reject parameters before designing filters or changing cache occupancy.
        // Empty/flat profiles must observe cancellation too.
        if canceled() {
            return Err(DspError::Canceled);
        }
        let mut out = CompiledDsp {
            suppression: r.profile.suppress_boosts,
            unity_interiors: false,
            views: [None; MAX_BANDS],
            sections: std::array::from_fn(|_| None),
            scales: [PlacedScale::UNITY; MAX_BANDS + 1],
            len: 0,
            bands: r.profile.bands.len(),
            rate: r.rate,
            precision: r.precision,
            matrix: r.matrix,
            basis: r.basis,
            horizon: r.horizon,
            gain: GainResolution {
                requested_db: r.gain.requested_db,
                peak_db: 0.0,
                eq_db: 0.0,
                matrix_db: 20.0 * r.matrix.row_sum.log10(),
                src_db: if r.matrix.rate_changes { 6.0 } else { 0.0 },
                headroom_db: 0.0,
                reduction_db: 0.0,
                effective_db: r.gain.requested_db,
                peak_known: false,
            },
        };
        for b in ordered[..out.bands].iter().flatten() {
            if canceled() {
                return Err(DspError::Canceled);
            }
            let activity = b.activity(r.profile.enabled, r.rate);
            if matches!(activity, BandActivity::Active | BandActivity::Identity) {
                out.gain.eq_db += b.gain_db.max(0.0);
            }
            let design_key = DesignKey::new(*b, r.rate, r.precision);
            let c = if activity == BandActivity::Active {
                if let Some(entry) = self.designs.iter().flatten().find(|v| v.key == design_key) {
                    self.stats.coefficient_hits += 1;
                    entry.coefficients
                } else {
                    let c = Coefficients::design(*b, r.rate, r.precision)?;
                    self.stats.coefficient_designs += 1;
                    c
                }
            } else {
                Coefficients::IDENTITY
            };
            let idx = out.views.iter().position(Option::is_none).unwrap();
            out.views[idx] = Some(CoefficientView {
                band: *b,
                activity,
                coefficients: c,
            });
            if activity != BandActivity::Active {
                continue;
            }
            let quantum = r.horizon.min(ARITHMETIC_QUANTUM);
            let cert = if let Some(cached) = self.cache.iter().find(|v| {
                v.coefficients.bits() == c.bits()
                    && v.precision == r.precision
                    && v.horizon == quantum
            }) {
                self.stats.hits += 1;
                Arc::clone(cached)
            } else {
                if self.cache.len() == self.certificate_limit {
                    let i = self
                        .cache
                        .iter()
                        .position(|v| Arc::strong_count(v) == 1)
                        .ok_or(DspError::CacheBudget)?;
                    self.cache.swap_remove(i);
                }
                let cert = Arc::new(certificate::build(c, r.precision, quantum, &mut canceled)?);
                self.stats.builds += 1;
                self.cache.push(Arc::clone(&cert));
                cert
            };
            if !self.designs.iter().flatten().any(|v| v.key == design_key) {
                self.designs[self.next_design] = Some(DesignEntry {
                    key: design_key,
                    coefficients: cert.coefficients,
                });
                self.next_design = (self.next_design + 1) % MAX_CERTIFICATES;
            }
            out.sections[out.len] = Some(cert);
            out.len += 1;
        }
        out.gain.headroom_db = out.gain.eq_db + out.gain.matrix_db + out.gain.src_db;
        if let PeakInput::Matching(p) = r.gain.peak {
            out.gain.peak_db = 20.0 * p.log10();
            out.gain.peak_known = true;
        }
        if r.profile.suppress_boosts {
            out.gain.reduction_db =
                (out.gain.requested_db + out.gain.peak_db + out.gain.headroom_db).max(0.0);
        }
        out.gain.effective_db = out.gain.requested_db - out.gain.reduction_db;
        if !out.gain.effective_db.is_finite() {
            return Err(DspError::ScalarOverflow);
        }
        place_scales(&mut out)?;
        if canceled() {
            return Err(DspError::Canceled);
        }
        Ok(out)
    }
}

fn place_scales(out: &mut CompiledDsp) -> DspResult<()> {
    let binary = out.gain.effective_db / (20.0 * std::f64::consts::LOG10_2);
    if !binary.is_finite() || binary.abs() > 32768.0 {
        return Err(DspError::ScalarOverflow);
    }
    let whole = binary.floor() as i32;
    let residual = 2.0_f64.powf(binary - whole as f64);
    // Attenuation is distributed across section boundaries, independent of the
    // Peaking coefficients. Positive gain precedes the cascade as specified.
    let mut remaining = whole;
    out.scales[0].mantissa = if out.precision == Precision::F32 {
        (residual as f32) as f64
    } else {
        residual
    };
    if remaining >= 0 {
        out.scales[0].exponent = remaining;
        remaining = 0;
    } else {
        let normal_exponent = match out.precision {
            Precision::F32 => -126,
            Precision::F64 => -1022,
        };
        let later_boost = out.views[..out.bands]
            .iter()
            .flatten()
            .any(|v| v.activity == BandActivity::Active && v.band.gain_db > 0.0);
        // Ordinary compensation is fully before the first filter. Distribute
        // only extreme attenuation followed by boosts, where a tiny pre-gain
        // could destroy signal that a later section would otherwise recover.
        if remaining >= normal_exponent || !later_boost {
            out.scales[0].exponent = remaining;
            remaining = 0;
        }
    }
    for i in 0..out.len {
        if remaining < 0 {
            let need = out.sections[i]
                .as_ref()
                .unwrap()
                .forced_gain()
                .max(1.0)
                .log2()
                .ceil()
                .max(0.0) as i32;
            let take = need.min(-remaining);
            out.scales[i].exponent -= take;
            remaining += take;
        }
    }
    out.scales[out.len].exponent += remaining;
    out.seal_scalar_cost_metadata();
    Ok(())
}
