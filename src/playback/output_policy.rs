//! Independently usable output negotiation. No live transport calls this module.
//!
//! All sample transformations and packing belong to the accepted PCM/processing
//! crates. A support decision is provisional, never evidence of an initialized
//! stream. Search is setup/worker work, not render-thread work.
use kouphonic_pcm_core as pcm;
use pcm::{
    Conventional, Encoding, IncludeLfe, Layout, MappingTier, Matrix, NativeSample, Precision,
};
use std::time::{Duration, Instant};

#[cfg(windows)]
pub use crate::platform::output_query::{
    QueryEndpoint, QueryError, interpret_exclusive_support, interpret_initialization_hresult,
};

pub const MAX_PROBES: usize = 4096;
pub const MAX_CANDIDATE_HINTS: usize = 16;
pub const MAX_ELAPSED: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointKey {
    pub id: String,
    /// Assigned by the eventual output owner. Never reuse across invalidation.
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Shared,
    Exclusive,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatePolicy {
    SourceFollow,
    Fixed(u32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub rate: u32,
    pub layout: Layout,
    pub native: NativeSample,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub rate: RatePolicy,
    pub encoding: Option<Encoding>,
    pub precision: pcm::PrecisionPolicy,
    pub explicit_f64_stage: bool,
    pub include_lfe: IncludeLfe,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            rate: RatePolicy::SourceFollow,
            encoding: None,
            precision: pcm::PrecisionPolicy::Adaptive,
            explicit_f64_stage: false,
            include_lfe: IncludeLfe::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderForm {
    Extensible,
    Basic,
}

/// Canonical Windows mask-bit interleave order; source order remains separate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tuple {
    rate: u32,
    layout: Layout,
    encoding: Encoding,
    form: HeaderForm,
}
impl Tuple {
    pub fn new(rate: u32, mask: u32, encoding: Encoding, form: HeaderForm) -> Result<Self, Error> {
        if !pcm::sample_rate_supported(rate) {
            return Err(Error::InvalidFormat);
        }
        let layout = Layout::from_mask(mask).map_err(|_| Error::UnknownLayout)?;
        if form == HeaderForm::Basic && (!matches!(mask, 3 | 4) || encoding == Encoding::Pcm24In32)
        {
            return Err(Error::InvalidFormat);
        }
        Ok(Self {
            rate,
            layout,
            encoding,
            form,
        })
    }
    pub fn rate(self) -> u32 {
        self.rate
    }
    pub fn layout(self) -> Layout {
        self.layout
    }
    pub fn encoding(self) -> Encoding {
        self.encoding
    }
    pub fn form(self) -> HeaderForm {
        self.form
    }
    pub fn container_bits(self) -> u16 {
        (self.encoding.bytes() * 8) as u16
    }
    pub fn valid_bits(self) -> u16 {
        u16::from(self.encoding.valid_bits())
    }
    pub fn block_align(self) -> u16 {
        (self.layout.channels() * self.encoding.bytes()) as u16
    }
    pub fn average_bytes(self) -> u32 {
        self.rate * u32::from(self.block_align())
    }

    /// Independently serialize basic packed24 as well as padded EXTENSIBLE PCM.
    /// Exact bytes are retained for the eventual fresh-client Initialize call.
    pub fn wire(self) -> WireFormat {
        let mut bytes = [0; 40];
        let subtype = if self.encoding.integer() { 1_u16 } else { 3 };
        let tag = if self.form == HeaderForm::Extensible {
            0xfffe
        } else {
            subtype
        };
        bytes[0..2].copy_from_slice(&tag.to_le_bytes());
        bytes[2..4].copy_from_slice(&(self.layout.channels() as u16).to_le_bytes());
        bytes[4..8].copy_from_slice(&self.rate.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.average_bytes().to_le_bytes());
        bytes[12..14].copy_from_slice(&self.block_align().to_le_bytes());
        bytes[14..16].copy_from_slice(&self.container_bits().to_le_bytes());
        let len = if self.form == HeaderForm::Extensible {
            bytes[16..18].copy_from_slice(&22_u16.to_le_bytes());
            bytes[18..20].copy_from_slice(&self.valid_bits().to_le_bytes());
            bytes[20..24].copy_from_slice(&self.layout.mask().to_le_bytes());
            // KSDATAFORMAT_SUBTYPE_PCM / IEEE_FLOAT, GUID in Windows wire order.
            bytes[24..40].copy_from_slice(&[
                subtype as u8,
                0,
                0,
                0,
                0,
                0,
                16,
                0,
                128,
                0,
                0,
                170,
                0,
                56,
                155,
                113,
            ]);
            40
        } else {
            18
        };
        WireFormat {
            tuple: self,
            bytes,
            len,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireFormat {
    tuple: Tuple,
    bytes: [u8; 40],
    len: usize,
}
impl WireFormat {
    pub fn tuple(self) -> Tuple {
        self.tuple
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
    /// Validate every serialized field; never infer a multichannel mask by count.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < 18 {
            return Err(Error::InvalidFormat);
        }
        let word = |i| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        let dword = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().expect("checked header"));
        let (form, mask, valid, integer) = match word(0) {
            1 | 3 if word(16) == 0 && bytes.len() == 18 => (
                HeaderForm::Basic,
                match word(2) {
                    1 => 4,
                    2 => 3,
                    _ => return Err(Error::UnknownLayout),
                },
                word(14),
                word(0) == 1,
            ),
            0xfffe if word(16) == 22 && bytes.len() == 40 => {
                let pcm_guid = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
                let float_guid = [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
                let integer = if bytes[24..40] == pcm_guid {
                    true
                } else if bytes[24..40] == float_guid {
                    false
                } else {
                    return Err(Error::InvalidFormat);
                };
                (HeaderForm::Extensible, dword(20), word(18), integer)
            }
            _ => return Err(Error::InvalidFormat),
        };
        let encoding = match (integer, word(14), valid) {
            (true, 16, 16) => Encoding::Pcm16,
            (true, 24, 24) => Encoding::Pcm24,
            (true, 32, 24) => Encoding::Pcm24In32,
            (true, 32, 32) => Encoding::Pcm32,
            (false, 32, 32) => Encoding::Float32,
            (false, 64, 64) => Encoding::Float64,
            _ => return Err(Error::InvalidFormat),
        };
        let wire = Tuple::new(dword(4), mask, encoding, form)?.wire();
        if wire.as_bytes() != bytes {
            return Err(Error::InvalidFormat);
        }
        Ok(wire)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub endpoint: EndpointKey,
    pub mode: Mode,
    pub source: Source,
    pub requested: Preferences,
    pub processing_precision: Precision,
    pub wire: WireFormat,
    pub mapping: MappingTier,
    pub active_channels: pcm::ChannelMask,
    pub resample: bool,
}
impl Decision {
    /// Shared keeps its observed mix. Exclusive reuse is immediately provable
    /// for the same source preference ordering; changed order needs owner query.
    pub fn successor(&self, source: Source) -> Result<Self, Error> {
        if self.mode == Mode::Exclusive && source != self.source {
            return Err(Error::RetainedQueryRequired);
        }
        Self::new(
            self.endpoint.clone(),
            self.mode,
            source,
            self.requested,
            self.wire,
        )
    }
    fn new(
        endpoint: EndpointKey,
        mode: Mode,
        source: Source,
        requested: Preferences,
        wire: WireFormat,
    ) -> Result<Self, Error> {
        if !pcm::sample_rate_supported(source.rate) {
            return Err(Error::InvalidFormat);
        }
        let matrix = Matrix::<f64>::new(source.layout, wire.tuple.layout, requested.include_lfe)
            .map_err(|_| Error::UnknownLayout)?;
        Ok(Self {
            endpoint,
            mode,
            source,
            requested,
            processing_precision: requested
                .precision
                .select(source.native, requested.explicit_f64_stage),
            mapping: matrix.tier(),
            active_channels: matrix.active_channels(),
            resample: source.rate != wire.tuple.rate,
            wire,
        })
    }
    /// Constructs the accepted typed matrix; no second transformation engine.
    pub fn matrix<T: pcm::Sample>(&self) -> pcm::Result<Matrix<T>> {
        Matrix::new(
            self.source.layout,
            self.wire.tuple.layout,
            self.requested.include_lfe,
        )
    }
}

/// Shared follows the actual mix bytes, including its rate/representation. The
/// exclusive rate/encoding preferences are retained for reporting, not applied.
pub fn shared_decision(
    endpoint: EndpointKey,
    source: Source,
    preferences: Preferences,
    mix: WireFormat,
) -> Result<Decision, Error> {
    Decision::new(endpoint, Mode::Shared, source, preferences, mix)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    DeviceInvalidated(i32),
    AccessDenied(i32),
    CompetingSession(i32),
    Resource(i32),
    Com(i32),
    UnexpectedSuccess(i32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Supported,
    Unsupported,
}
pub trait FormatQuery {
    fn endpoint(&self) -> &EndpointKey;
    fn exclusive_support(&mut self, wire: &WireFormat) -> Result<Support, Fault>;
}

pub trait MixQuery: FormatQuery {
    /// Return the exact GetMixFormat bytes or a native/admission error.
    fn shared_mix(&mut self) -> Result<WireFormat, Error>;
}

/// One actual mix query, fenced before and after the potentially blocked COM
/// call. Cancellation/elapsed do not prove the endpoint format unsupported.
pub fn query_shared(
    query: &mut impl MixQuery,
    source: Source,
    preferences: Preferences,
    budget: Budget,
    control: &impl SearchControl,
) -> Result<Decision, Error> {
    let check = |probes| {
        if control.canceled() {
            Err(Error::Canceled {
                cursor: None,
                probes,
            })
        } else if control.elapsed() >= budget.elapsed {
            Err(Error::SearchIncomplete {
                cause: LimitCause::Elapsed,
                cursor: None,
                probes,
            })
        } else {
            Ok(())
        }
    };
    check(0)?;
    let endpoint = query.endpoint().clone();
    let mix = query.shared_mix()?;
    if query.endpoint() != &endpoint {
        return Err(Error::EndpointChanged);
    }
    check(1)?;
    shared_decision(endpoint, source, preferences, mix)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitCause {
    ProbeCount,
    Elapsed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub candidate: usize,
    pub tier: MappingTier,
    pub rate: u32,
    pub mask: u32,
    pub encoding: Encoding,
    pub header: HeaderForm,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A retained Exclusive tuple cannot be preferred without a new query.
    RetainedQueryRequired,
    InvalidFormat,
    UnknownLayout,
    EndpointChanged,
    Canceled {
        cursor: Option<Cursor>,
        probes: usize,
    },
    /// Cannot promote a lower tier or claim unsupported when this is returned.
    SearchIncomplete {
        cause: LimitCause,
        cursor: Option<Cursor>,
        probes: usize,
    },
    /// Exhausted only the finite permitted set, not every arbitrary driver rate.
    NoSupportedCandidate {
        probes: usize,
    },
    Native(Fault),
    AwaitingInitialization,
    InvalidTransition,
    Terminal,
    Initialization {
        primary: InitFailure,
        cleanup: Option<Fault>,
    },
}

/// A monotonic setup clock plus cooperative cancellation. Native calls cannot be
/// preempted. Tests inject a clock to verify boundaries without sleeping.
pub trait SearchControl {
    fn elapsed(&self) -> Duration;
    fn canceled(&self) -> bool;
}
pub struct Control<'a> {
    start: Instant,
    cancel: &'a std::sync::atomic::AtomicBool,
}
impl<'a> Control<'a> {
    pub fn new(cancel: &'a std::sync::atomic::AtomicBool) -> Self {
        Self {
            start: Instant::now(),
            cancel,
        }
    }
}
impl SearchControl for Control<'_> {
    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }
    fn canceled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::Acquire)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    probes: usize,
    elapsed: Duration,
}
impl Budget {
    pub fn new(probes: usize, elapsed: Duration) -> Result<Self, Error> {
        if probes == 0 || probes > MAX_PROBES || elapsed.is_zero() || elapsed > MAX_ELAPSED {
            return Err(Error::InvalidFormat);
        }
        Ok(Self { probes, elapsed })
    }
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            probes: MAX_PROBES,
            elapsed: MAX_ELAPSED,
        }
    }
}

/// Exactly ordered finite rate set from plan section 7. Distance comparisons use
/// rational ratios, avoiding floating-point ambiguity at geometric-mean ties.
pub fn permitted_rates(source: u32, policy: RatePolicy) -> Result<Vec<u32>, Error> {
    if !pcm::sample_rate_supported(source) {
        return Err(Error::InvalidFormat);
    }
    if let RatePolicy::Fixed(rate) = policy {
        if !pcm::sample_rate_supported(rate) {
            return Err(Error::InvalidFormat);
        }
        return Ok(vec![rate]);
    }
    let mut rates = vec![
        pcm::MIN_SAMPLE_RATE,
        8000,
        11025,
        12000,
        16000,
        22050,
        24000,
        32000,
        44100,
        48000,
        64000,
        88200,
        96000,
        128000,
        176400,
        192000,
        256000,
        352800,
        384000,
    ];
    rates.retain(|&r| r != source);
    rates.sort_by(|&a, &b| {
        let (an, ad) = (a.max(source) as u64, a.min(source) as u64);
        let (bn, bd) = (b.max(source) as u64, b.min(source) as u64);
        (an * bd)
            .cmp(&(bn * ad))
            .then_with(|| (b >= source).cmp(&(a >= source)))
            .then_with(|| a.cmp(&b))
    });
    rates.insert(0, source);
    Ok(rates)
}

/// A bounded lazy iterator: at most 15 layouts, 20 rates, 6 encodings and 2
/// headers, without materializing a catalog of every possible complete tuple.
pub struct Candidates {
    layouts: Vec<(MappingTier, Layout)>,
    rates: Vec<u32>,
    encodings: Vec<Encoding>,
    tier: usize,
    rate: usize,
    layout: usize,
    encoding: usize,
    header: usize,
    index: usize,
}
const TIERS: [MappingTier; 5] = [
    MappingTier::Exact,
    MappingTier::ZeroInsertion,
    MappingTier::StereoFold,
    MappingTier::StereoFoldInserted,
    MappingTier::MonoFold,
];
impl Candidates {
    pub fn new(source: Source, preferences: Preferences) -> Result<Self, Error> {
        Self::with_hints(source, preferences, &[])
    }
    /// Bounded observed wire tuples seed discovery; they are not support or
    /// initialization permits. Strict Fixed rate/encoding remain authoritative.
    pub fn with_hints(
        source: Source,
        preferences: Preferences,
        hints: &[WireFormat],
    ) -> Result<Self, Error> {
        if hints.len() > MAX_CANDIDATE_HINTS {
            return Err(Error::InvalidFormat);
        }
        let mut rates = permitted_rates(source.rate, preferences.rate)?;
        if preferences.rate == RatePolicy::SourceFollow {
            for hint in hints {
                let rate = hint.tuple().rate();
                if !rates.contains(&rate) {
                    rates.push(rate);
                }
            }
            rates.sort_by(|&a, &b| {
                let (an, ad) = (a.max(source.rate) as u64, a.min(source.rate) as u64);
                let (bn, bd) = (b.max(source.rate) as u64, b.min(source.rate) as u64);
                (an * bd)
                    .cmp(&(bn * ad))
                    .then_with(|| (b >= source.rate).cmp(&(a >= source.rate)))
                    .then_with(|| a.cmp(&b))
            });
        }
        let precision = preferences
            .precision
            .select(source.native, preferences.explicit_f64_stage);
        let encodings = pcm::encoding_order(source.native, precision, preferences.encoding)
            .into_iter()
            .flatten()
            .collect();
        let mut layouts = Vec::new();
        for layout in Conventional::ALL
            .into_iter()
            .map(|c| c.layout())
            .chain(std::iter::once(source.layout))
            .chain(hints.iter().map(|h| h.tuple().layout()))
        {
            if layouts.iter().any(|(_, known)| *known == layout) {
                continue;
            }
            // A known positioned set need not have an adopted fold policy.
            // Keep exact placement/zero insertion, skip undefined conversions;
            // never panic or invent coefficients for a new speaker role.
            if let Ok(matrix) = Matrix::<f64>::new(source.layout, layout, preferences.include_lfe) {
                layouts.push((matrix.tier(), layout));
            }
        }
        layouts.sort_by_key(|(tier, l)| {
            (
                *tier,
                l.channels().saturating_sub(source.layout.channels()),
                l.mask(),
            )
        });
        Ok(Self {
            layouts,
            rates,
            encodings,
            tier: 0,
            rate: 0,
            layout: 0,
            encoding: 0,
            header: 0,
            index: 0,
        })
    }
}
impl Iterator for Candidates {
    type Item = (Cursor, WireFormat);
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let tier = *TIERS.get(self.tier)?;
            if self.rate == self.rates.len() {
                self.tier += 1;
                self.rate = 0;
                self.layout = 0;
                continue;
            }
            if self.layout == self.layouts.len() {
                self.rate += 1;
                self.layout = 0;
                continue;
            }
            let (layout_tier, layout) = self.layouts[self.layout];
            if layout_tier != tier {
                self.layout += 1;
                continue;
            }
            if self.encoding == self.encodings.len() {
                self.layout += 1;
                self.encoding = 0;
                continue;
            }
            if self.header == 2 {
                self.encoding += 1;
                self.header = 0;
                continue;
            }
            let form = if self.header == 0 {
                HeaderForm::Extensible
            } else {
                HeaderForm::Basic
            };
            self.header += 1;
            let Ok(tuple) = Tuple::new(
                self.rates[self.rate],
                layout.mask(),
                self.encodings[self.encoding],
                form,
            ) else {
                continue;
            };
            let cursor = Cursor {
                candidate: self.index,
                tier,
                rate: tuple.rate,
                mask: layout.mask(),
                encoding: tuple.encoding,
                header: form,
            };
            self.index += 1;
            return Some((cursor, tuple.wire()));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitFailure {
    UnsupportedFormat,
    BufferNotAligned,
    Native(Fault),
    InvalidPeriod,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitResult {
    Initialized {
        period_hns: i64,
    },
    /// Caller has halted/reset/released the rejected owner before reporting.
    Rejected {
        primary: InitFailure,
        cleanup: Result<(), Fault>,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    NextCandidate,
    FreshClientSameTuple,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitializedDecision {
    pub decision: Decision,
    pub period_hns: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitDisposition {
    Ready(Box<InitializedDecision>),
    Retry(Retry),
}

/// Retain this exact session across support and real-init rejections: budget and
/// ordering never reset automatically. A later explicit user retry constructs a
/// new session from the original preferences and endpoint generation.
pub struct Search {
    endpoint: EndpointKey,
    source: Source,
    preferences: Preferences,
    candidates: Candidates,
    next: Option<(Cursor, WireFormat)>,
    pending: Option<Decision>,
    alignment_retried: bool,
    probes: usize,
    budget: Budget,
    terminal: bool,
}
impl Search {
    pub fn new(
        endpoint: EndpointKey,
        source: Source,
        preferences: Preferences,
        budget: Budget,
    ) -> Result<Self, Error> {
        Self::with_hints(endpoint, source, preferences, budget, &[])
    }
    pub fn with_hints(
        endpoint: EndpointKey,
        source: Source,
        preferences: Preferences,
        budget: Budget,
        hints: &[WireFormat],
    ) -> Result<Self, Error> {
        let mut candidates = Candidates::with_hints(source, preferences, hints)?;
        let next = candidates.next();
        Ok(Self {
            endpoint,
            source,
            preferences,
            candidates,
            next,
            pending: None,
            alignment_retried: false,
            probes: 0,
            budget,
            terminal: false,
        })
    }
    pub fn probes(&self) -> usize {
        self.probes
    }
    fn check(&mut self, control: &impl SearchControl, probe: bool) -> Result<(), Error> {
        let cursor = self.next.map(|v| v.0);
        let error = if control.canceled() {
            Some(Error::Canceled {
                cursor,
                probes: self.probes,
            })
        } else if let Some(cursor) = cursor {
            if control.elapsed() >= self.budget.elapsed {
                Some(Error::SearchIncomplete {
                    cause: LimitCause::Elapsed,
                    cursor: Some(cursor),
                    probes: self.probes,
                })
            } else if probe && self.probes >= self.budget.probes {
                Some(Error::SearchIncomplete {
                    cause: LimitCause::ProbeCount,
                    cursor: Some(cursor),
                    probes: self.probes,
                })
            } else {
                None
            }
        } else {
            None
        };
        if let Some(error) = error {
            self.terminal = true;
            Err(error)
        } else {
            Ok(())
        }
    }
    pub fn next_supported(
        &mut self,
        query: &mut impl FormatQuery,
        control: &impl SearchControl,
    ) -> Result<Decision, Error> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        if self.pending.is_some() {
            return Err(Error::AwaitingInitialization);
        }
        if query.endpoint() != &self.endpoint {
            self.terminal = true;
            return Err(Error::EndpointChanged);
        }
        loop {
            self.check(control, true)?;
            let Some((_, wire)) = self.next else {
                self.terminal = true;
                return Err(Error::NoSupportedCandidate {
                    probes: self.probes,
                });
            };
            self.probes += 1;
            let support = query.exclusive_support(&wire);
            // Native error identity outranks a simultaneous clock/cancel change.
            let support = match support {
                Ok(v) => v,
                Err(fault) => {
                    self.terminal = true;
                    return Err(Error::Native(fault));
                }
            };
            self.check(control, false)?;
            if support == Support::Supported {
                let decision = Decision::new(
                    self.endpoint.clone(),
                    Mode::Exclusive,
                    self.source,
                    self.preferences,
                    wire,
                )?;
                self.pending = Some(decision.clone());
                self.alignment_retried = false;
                return Ok(decision);
            }
            self.next = self.candidates.next();
        }
    }
    /// Call immediately before each new-client Initialize, including alignment
    /// retry. Other source/settings/command fences still belong to the owner.
    pub fn initialization_candidate(
        &mut self,
        endpoint: &EndpointKey,
        control: &impl SearchControl,
    ) -> Result<Decision, Error> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        if self.pending.is_none() {
            return Err(Error::InvalidTransition);
        }
        if endpoint != &self.endpoint {
            self.terminal = true;
            return Err(Error::EndpointChanged);
        }
        self.check(control, false)?;
        Ok(self
            .pending
            .as_ref()
            .expect("pending initialization")
            .clone())
    }
    /// The future output owner must use the exact pending bytes on a NEW client.
    /// This method performs no native initialization, cleanup or rendering.
    pub fn initialization_result(
        &mut self,
        result: InitResult,
        control: &impl SearchControl,
    ) -> Result<InitDisposition, Error> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        if self.pending.is_none() {
            return Err(Error::InvalidTransition);
        }
        if let InitResult::Rejected { primary, cleanup } = result {
            if let Err(cleanup) = cleanup {
                self.terminal = true;
                return Err(Error::Initialization {
                    primary,
                    cleanup: Some(cleanup),
                });
            }
            match primary {
                InitFailure::UnsupportedFormat => {
                    self.check(control, false)?;
                    self.pending = None;
                    self.next = self.candidates.next();
                    return Ok(InitDisposition::Retry(Retry::NextCandidate));
                }
                InitFailure::BufferNotAligned if !self.alignment_retried => {
                    self.check(control, false)?;
                    self.alignment_retried = true;
                    return Ok(InitDisposition::Retry(Retry::FreshClientSameTuple));
                }
                _ => {
                    self.terminal = true;
                    return Err(Error::Initialization {
                        primary,
                        cleanup: None,
                    });
                }
            }
        }
        let InitResult::Initialized { period_hns } = result else {
            unreachable!()
        };
        if period_hns <= 0 {
            self.terminal = true;
            return Err(Error::Initialization {
                primary: InitFailure::InvalidPeriod,
                cleanup: None,
            });
        }
        // Cancellation/time after Initialize also requires real owner cleanup;
        // caller retains acquired ownership even when this returns an error.
        self.check(control, false)?;
        self.terminal = true;
        Ok(InitDisposition::Ready(Box::new(InitializedDecision {
            decision: self.pending.take().expect("pending initialization"),
            period_hns,
        })))
    }
}
