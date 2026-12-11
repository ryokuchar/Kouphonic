use crate::{Error, Layout, PcmView, Result, Sample};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntegerSpec {
    container: u8,
    valid: u8,
    signed: bool,
    alignment: Alignment,
}
impl IntegerSpec {
    pub fn new(container: u8, valid: u8, signed: bool, alignment: Alignment) -> Result<Self> {
        if ![8, 16, 24, 32].contains(&container)
            || valid == 0
            || valid > container
            || (!signed && container != 8)
        {
            return Err(Error::Format);
        }
        Ok(Self {
            container,
            valid,
            signed,
            alignment,
        })
    }
    pub fn valid_bits(self) -> u8 {
        self.valid
    }
    pub fn container_bits(self) -> u8 {
        self.container
    }
    pub fn signed(self) -> bool {
        self.signed
    }
    pub fn alignment(self) -> Alignment {
        self.alignment
    }
    /// Raw container word, after endian decoding. Padding is discarded explicitly.
    /// Result is signed, normalized left-aligned I32; no floating round trip.
    pub fn normalize(self, raw: u32) -> i32 {
        if !self.signed {
            let offset = match self.alignment {
                Alignment::Left => 8 - self.valid,
                Alignment::Right => 0,
            };
            let code = (raw >> offset) & ((1u32 << self.valid) - 1);
            let centered = code as i32 - (1i32 << (self.valid - 1));
            return centered << (32 - self.valid);
        }
        let raw = match self.alignment {
            Alignment::Left => raw >> (self.container - self.valid),
            Alignment::Right => raw,
        };
        (raw << (32 - self.valid)) as i32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeSample {
    Integer(IntegerSpec),
    F32,
    F64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Organization {
    Planar,
    Interleaved,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    F32,
    F64,
}
impl Precision {
    pub fn bytes(self) -> usize {
        match self {
            Self::F32 => 4,
            Self::F64 => 8,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrecisionPolicy {
    Adaptive,
    ForceF64,
}
impl PrecisionPolicy {
    pub fn select(self, native: NativeSample, explicit_f64_stage: bool) -> Precision {
        if self == Self::ForceF64
            || explicit_f64_stage
            || matches!(native, NativeSample::F64)
            || matches!(native, NativeSample::Integer(s) if s.valid_bits() > 24)
        {
            Precision::F64
        } else {
            Precision::F32
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrimOwner {
    Symphonia,
    Ffmpeg,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrimStatus {
    Unavailable,
    Verified { leading: u64, trailing: u64 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    numerator: u64,
    denominator: u64,
}
impl Rational {
    pub fn new(numerator: u64, denominator: u64) -> Result<Self> {
        if denominator == 0 {
            return Err(Error::Format);
        }
        Ok(Self {
            numerator,
            denominator,
        })
    }
    pub fn numerator(self) -> u64 {
        self.numerator
    }
    pub fn denominator(self) -> u64 {
        self.denominator
    }
}

/// Bounded proper fraction for later qualified SRC/segment phase accounting.
/// This is metadata only; no phase/count algorithm is adopted from the R spike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fraction {
    numerator: u128,
    denominator: u128,
}
impl Fraction {
    pub const ZERO: Self = Self {
        numerator: 0,
        denominator: 1,
    };
    pub fn new(numerator: u128, denominator: u128) -> Result<Self> {
        if denominator == 0 || numerator >= denominator {
            return Err(Error::Format);
        }
        Ok(Self {
            numerator,
            denominator,
        })
    }
    pub fn numerator(self) -> u128 {
        self.numerator
    }
    pub fn denominator(self) -> u128 {
        self.denominator
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamSpec {
    pub rate: u32,
    pub layout: Layout,
    pub native: NativeSample,
    pub organization: Organization,
    pub exact_presentation_total: Option<u64>,
    pub trim_owner: TrimOwner,
    pub trim: TrimStatus,
    pub timebase: Rational,
    pub revision: u64,
}
impl StreamSpec {
    pub fn validate(&self) -> Result<()> {
        if !crate::sample_rate_supported(self.rate) || self.timebase.numerator == 0 {
            return Err(Error::Format);
        }
        if let TrimStatus::Verified { leading, trailing } = self.trim {
            leading.checked_add(trailing).ok_or(Error::Overflow)?;
        }
        Ok(())
    }
}

/// The output epoch is distinct from adjacent segment identity. Ticket 0 denotes
/// no pending continuous handoff; ticket generation/authorization belongs to P5h.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Identity {
    pub source: u128,
    pub stream: u32,
    pub source_generation: u64,
    pub session: u64,
    pub spec_revision: u64,
    pub output_epoch: u64,
    pub device_generation: u64,
    pub settings_revision: u64,
    pub segment: u64,
    pub handoff_ticket: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameSpan {
    pub start: u64,
    pub frames: u64,
}
impl FrameSpan {
    pub fn end(self) -> Result<u64> {
        self.start.checked_add(self.frames).ok_or(Error::Overflow)
    }
}

pub struct PresentationChunk<'a, T> {
    pub pcm: PcmView<'a, T>,
    pub spec: StreamSpec,
    pub identity: Identity,
    pub presentation: FrameSpan,
}
impl<T: Copy> PresentationChunk<'_, T> {
    pub fn validate(&self) -> Result<()> {
        self.spec.validate()?;
        if self.pcm.frames() > 65_536 {
            return Err(Error::Capacity);
        }
        if self.pcm.layout() != self.spec.layout
            || self.presentation.frames != self.pcm.frames() as u64
            || self.identity.spec_revision != self.spec.revision
        {
            return Err(Error::Identity);
        }
        if let Some(total) = self.spec.exact_presentation_total
            && self.presentation.end()? > total
        {
            return Err(Error::Capacity);
        }
        self.presentation.end()?;
        Ok(())
    }
}

/// Copy normalized I32 to the selected first app-owned precision destination.
pub fn integer_to_float<T: Sample>(
    input: PcmView<'_, i32>,
    valid_bits: u8,
    policy: PrecisionPolicy,
    out: &mut [T],
) -> Result<()> {
    if !(1..=32).contains(&valid_bits) {
        return Err(Error::Format);
    }
    let native = NativeSample::Integer(IntegerSpec::new(32, valid_bits, true, Alignment::Left)?);
    if T::PRECISION != policy.select(native, false) {
        return Err(Error::Precision);
    }
    if out.len() != crate::scratch_count::<T>(input.frames(), input.layout().channels())? {
        return Err(Error::Capacity);
    }
    let padding = if valid_bits == 32 {
        0
    } else {
        u32::MAX >> valid_bits
    };
    copy_converted(
        input,
        out,
        |value| value as u32 & padding == 0,
        Error::Format,
        |value| T::from_f64(f64::from(value) / 2147483648.0),
    )
}

// Callers admit precision and exact destination length first. Validate the
// complete source before any write, selecting storage once per pass. Conversion
// uses the same native arithmetic for both organizations and no owned scratch.
fn copy_converted<S: Copy, T: Sample>(
    input: PcmView<'_, S>,
    out: &mut [T],
    valid: impl Fn(S) -> bool,
    error: Error,
    convert: impl Fn(S) -> T,
) -> Result<()> {
    match input.samples {
        crate::Samples::Interleaved(samples) => {
            if samples.iter().any(|&value| !valid(value)) {
                return Err(error);
            }
            for (dest, &value) in out.iter_mut().zip(samples) {
                *dest = convert(value);
            }
        }
        crate::Samples::Planar(planes) => {
            if planes
                .iter()
                .any(|plane| plane.iter().any(|&value| !valid(value)))
            {
                return Err(error);
            }
            for (frame, row) in out.chunks_exact_mut(input.layout().channels()).enumerate() {
                for (dest, plane) in row.iter_mut().zip(planes) {
                    *dest = convert(plane[frame]);
                }
            }
        }
    }
    Ok(())
}

pub enum NativeFloatView<'a> {
    F32(PcmView<'a, f32>),
    F64(PcmView<'a, f64>),
}

/// Preserve the native label in StreamSpec. Widening f32 is explicit and exact;
/// adaptive f64 and force-f64 cannot select an app-owned f32 destination.
pub fn copy_float<T: Sample>(
    input: NativeFloatView<'_>,
    policy: PrecisionPolicy,
    explicit_f64_stage: bool,
    out: &mut [T],
) -> Result<()> {
    let (native, frames, layout) = match &input {
        NativeFloatView::F32(p) => (NativeSample::F32, p.frames(), p.layout()),
        NativeFloatView::F64(p) => (NativeSample::F64, p.frames(), p.layout()),
    };
    if T::PRECISION != policy.select(native, explicit_f64_stage) {
        return Err(Error::Precision);
    }
    if out.len() != crate::scratch_count::<T>(frames, layout.channels())? {
        return Err(Error::Capacity);
    }
    match input {
        NativeFloatView::F32(p) => {
            copy_converted(p, out, f32::is_finite, Error::NonFinite, |value| {
                T::from_f64(f64::from(value))
            })
        }
        NativeFloatView::F64(p) => {
            copy_converted(p, out, f64::is_finite, Error::NonFinite, T::from_f64)
        }
    }
}

/// Future channel-local EQ must use the matching precision specialization,
/// skip native LFE and inserted channels, and discard residual tails on reset.
/// No EQ implementation or UI is introduced here.
pub trait EqStage<T: Sample> {
    fn process(
        &mut self,
        interleaved: &mut [T],
        frames: usize,
        layout: Layout,
        active_channels: crate::ChannelMask,
    ) -> Result<()>;
    fn reset(&mut self, reason: EqReset);
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EqReset {
    Seek,
    Stop,
    Replacement,
    Reopen,
    TrackBoundary,
    Pause,
}

#[cfg(test)]
#[path = "unsigned_subbyte_tests.rs"]
mod unsigned_subbyte_tests;
