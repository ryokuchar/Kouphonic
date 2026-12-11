use crate::{
    Error, Matrix, NativeSample, PcmView, Precision, PrecisionPolicy, Result, Sample, byte_count,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Pcm16,
    Pcm24,
    Pcm24In32,
    Pcm32,
    Float32,
    Float64,
}
impl Encoding {
    pub fn bytes(self) -> usize {
        match self {
            Self::Pcm16 => 2,
            Self::Pcm24 => 3,
            Self::Float64 => 8,
            _ => 4,
        }
    }
    pub fn valid_bits(self) -> u8 {
        match self {
            Self::Pcm16 => 16,
            Self::Pcm24 | Self::Pcm24In32 => 24,
            Self::Pcm32 | Self::Float32 => 32,
            Self::Float64 => 64,
        }
    }
    pub fn integer(self) -> bool {
        !matches!(self, Self::Float32 | Self::Float64)
    }
}

/// Finite encoding preference only. Explicit settings are strict; mapping tier
/// and permitted rates must be resolved first by the later output negotiator.
pub fn encoding_order(
    native: NativeSample,
    precision: Precision,
    explicit: Option<Encoding>,
) -> [Option<Encoding>; 6] {
    let mut order = [None; 6];
    let mut len = 0;
    let mut push = |encoding| {
        if !order.contains(&Some(encoding)) {
            order[len] = Some(encoding);
            len += 1;
        }
    };
    if let Some(encoding) = explicit {
        push(encoding);
        return order;
    }
    if let NativeSample::Integer(spec) = native {
        for encoding in [
            Encoding::Pcm16,
            Encoding::Pcm24,
            Encoding::Pcm24In32,
            Encoding::Pcm32,
        ] {
            if encoding.valid_bits() >= spec.valid_bits() {
                push(encoding);
            }
        }
    }
    let (preferred, other) = match precision {
        Precision::F32 => (Encoding::Float32, Encoding::Float64),
        Precision::F64 => (Encoding::Float64, Encoding::Float32),
    };
    push(preferred);
    push(other);
    for encoding in [
        Encoding::Pcm32,
        Encoding::Pcm24,
        Encoding::Pcm24In32,
        Encoding::Pcm16,
    ] {
        push(encoding);
    }
    order
}

#[derive(Clone, Copy, Debug)]
pub struct Gain<T: Sample> {
    scalar: T,
    mute: bool,
}
impl<T: Sample> Gain<T> {
    pub fn new(scalar: T, mute: bool) -> Result<Self> {
        if !scalar.finite() {
            return Err(Error::NonFinite);
        }
        if scalar.to_f64() < 0.0 {
            return Err(Error::Format);
        }
        Ok(Self { scalar, mute })
    }
    pub fn unity(self) -> bool {
        !self.mute && self.scalar.to_f64() == 1.0
    }
    pub fn muted(self) -> bool {
        self.mute
    }
    pub fn scalar(self) -> T {
        self.scalar
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PackStats {
    pub samples: u64,
    pub clipped: u64,
}

/// Recompute for the current submission/generation, including live gain/mute.
#[derive(Clone, Copy, Debug)]
pub struct BypassConditions {
    pub lossless_integer_decoder: bool,
    pub policy: PrecisionPolicy,
    pub source_rate: u32,
    pub output_rate: u32,
    pub mutating_dsp: bool,
    pub ramp_active: bool,
}

pub fn integer_bypass<T: Sample>(
    native: NativeSample,
    mapping: &Matrix<T>,
    output: Encoding,
    gain: Gain<T>,
    conditions: BypassConditions,
) -> bool {
    matches!(native, NativeSample::Integer(s) if conditions.lossless_integer_decoder
        && conditions.policy != PrecisionPolicy::ForceF64 && conditions.source_rate == conditions.output_rate
        && crate::sample_rate_supported(conditions.source_rate) && mapping.integer_exact()
        && !conditions.mutating_dsp && !conditions.ramp_active && gain.unity()
        && output.integer() && output.valid_bits() >= s.valid_bits())
}

/// Final pack only. f32 arithmetic remains f32 through gain; f64 gain never
/// narrows until this boundary. Preflight rejects errors before any byte writes.
/// The activity mask is mandatory: inserted channels remain byte-zero even after
/// a future EQ leaves state in their scratch storage. Nonfinite data still fails.
pub fn pack_float<T: Sample>(
    input: PcmView<'_, T>,
    encoding: Encoding,
    gain: Gain<T>,
    active: crate::ChannelMask,
    out: &mut [u8],
) -> Result<PackStats> {
    if input
        .frames()
        .checked_mul(input.layout().channels())
        .and_then(|n| n.checked_mul(core::mem::size_of::<T>()))
        .ok_or(Error::Overflow)?
        > 1024 * 1024
    {
        return Err(Error::Capacity);
    }
    validate_pack(
        input.frames(),
        input.layout().channels(),
        encoding,
        active,
        out.len(),
    )?;
    // Silence still validates every source sample, including inactive planes.
    // Only the encoding work is omitted; every supported encoding uses byte-zero
    // silence and reports the same complete sample count with no clipping.
    if gain.mute || active == 0 || gain.scalar.to_f64() == 0.0 {
        for f in 0..input.frames() {
            for c in 0..input.layout().channels() {
                if !input.at(f, c).finite() {
                    return Err(Error::NonFinite);
                }
            }
        }
        out.fill(0);
        return Ok(PackStats {
            samples: (input.frames() * input.layout().channels()) as u64,
            clipped: 0,
        });
    }
    // The common render tuple is contiguous floating PCM with every channel
    // active. Select its storage/encoding once, keeping the same typed gain and
    // complete preflight before writes. Planar, inserted/muted channels and
    // integer quantization retain the general path below.
    if !gain.mute
        && active == (1 << input.layout().channels()) - 1
        && let crate::Samples::Interleaved(samples) = input.samples
    {
        match encoding {
            Encoding::Float32 => {
                return pack_interleaved_float(samples, gain.scalar, out, |value| {
                    (value as f32).to_le_bytes()
                });
            }
            Encoding::Float64 => {
                return pack_interleaved_float(samples, gain.scalar, out, f64::to_le_bytes);
            }
            _ => {}
        }
    }
    for f in 0..input.frames() {
        for c in 0..input.layout().channels() {
            let x = input.at(f, c);
            if !x.finite() {
                return Err(Error::NonFinite);
            }
            if !gain.mute && active & (1 << c) != 0 && !(x * gain.scalar).finite() {
                return Err(Error::NonFinite);
            }
        }
    }
    let mut stats = PackStats::default();
    let mut offset = 0;
    for f in 0..input.frames() {
        for c in 0..input.layout().channels() {
            let value = if gain.mute || active & (1 << c) == 0 {
                0.0
            } else {
                (input.at(f, c) * gain.scalar).to_f64()
            };
            write_float(
                value,
                encoding,
                &mut out[offset..offset + encoding.bytes()],
                &mut stats,
            );
            offset += encoding.bytes();
        }
    }
    Ok(stats)
}

fn pack_interleaved_float<T: Sample, const WIDTH: usize>(
    samples: &[T],
    gain: T,
    out: &mut [u8],
    encode: impl Fn(f64) -> [u8; WIDTH],
) -> Result<PackStats> {
    for &sample in samples {
        if !sample.finite() || !(sample * gain).finite() {
            return Err(Error::NonFinite);
        }
    }
    let mut stats = PackStats {
        samples: samples.len() as u64,
        clipped: 0,
    };
    for (&sample, dest) in samples.iter().zip(out.chunks_exact_mut(WIDTH)) {
        let value = (sample * gain).to_f64();
        if !(-1.0..=1.0).contains(&value) {
            stats.clipped += 1;
        }
        let value = if value == 0.0 {
            0.0
        } else {
            value.clamp(-1.0, 1.0)
        };
        dest.copy_from_slice(&encode(value));
    }
    Ok(stats)
}

fn validate_pack(
    frames: usize,
    channels: usize,
    encoding: Encoding,
    active: crate::ChannelMask,
    len: usize,
) -> Result<()> {
    let bytes = byte_count(frames, channels, encoding.bytes())?;
    // One native submission is bounded independently of software pool slots.
    if bytes > 512 * 1024 || len != bytes {
        return Err(Error::Capacity);
    }
    if active >= (1_u32 << channels) {
        return Err(Error::Layout);
    }
    Ok(())
}

fn write_integer(value: i64, encoding: Encoding, out: &mut [u8]) {
    let shifted = if encoding == Encoding::Pcm24In32 {
        value << 8
    } else {
        value
    };
    let bytes = shifted.to_le_bytes();
    out.copy_from_slice(&bytes[..encoding.bytes()]);
}

fn write_float(value: f64, encoding: Encoding, out: &mut [u8], stats: &mut PackStats) {
    stats.samples += 1;
    if encoding.integer() {
        let scale = (1_u64 << (encoding.valid_bits() - 1)) as f64;
        let quantized = (value.clamp(-1.0, 1.0) * scale).round();
        if !(-1.0..=1.0).contains(&value) || quantized < -scale || quantized > scale - 1.0 {
            stats.clipped += 1;
        }
        // Clamp before the float->int cast; ties round away from zero once.
        let value = quantized.clamp(-scale, scale - 1.0) as i64;
        write_integer(value, encoding, out);
    } else {
        if !(-1.0..=1.0).contains(&value) {
            stats.clipped += 1;
        }
        let value = if value == 0.0 {
            0.0
        } else {
            value.clamp(-1.0, 1.0)
        };
        match encoding {
            Encoding::Float32 => out.copy_from_slice(&(value as f32).to_le_bytes()),
            Encoding::Float64 => out.copy_from_slice(&value.to_le_bytes()),
            _ => unreachable!(),
        }
    }
}

/// Render normalized I32 prepared storage. Live gain/mute is checked on every
/// call; losing bypass immediately uses native-valid-bit adaptive scalar math.
/// `allow_bypass` is a fresh policy decision, not a queue-time promise.
#[derive(Clone, Copy, Debug)]
pub struct IntegerPack {
    pub valid_bits: u8,
    pub policy: PrecisionPolicy,
    pub encoding: Encoding,
    pub active_channels: crate::ChannelMask,
    pub allow_bypass: bool,
}

pub fn pack_integer(
    input: PcmView<'_, i32>,
    plan: IntegerPack,
    gain: Gain<f64>,
    out: &mut [u8],
) -> Result<PackStats> {
    let IntegerPack {
        valid_bits,
        policy,
        encoding,
        active_channels: active,
        allow_bypass,
    } = plan;
    if byte_count(input.frames(), input.layout().channels(), 4)? > 1024 * 1024 {
        return Err(Error::Capacity);
    }
    if !(1..=32).contains(&valid_bits) {
        return Err(Error::Format);
    }
    if policy == PrecisionPolicy::ForceF64 {
        return Err(Error::Precision);
    }
    validate_pack(
        input.frames(),
        input.layout().channels(),
        encoding,
        active,
        out.len(),
    )?;
    let padding = if valid_bits == 32 {
        0
    } else {
        u32::MAX >> valid_bits
    };
    let scalar_f32 = gain.scalar as f32;
    if valid_bits <= 24 && !scalar_f32.is_finite() {
        return Err(Error::NonFinite);
    }
    let exact =
        allow_bypass && gain.unity() && encoding.integer() && encoding.valid_bits() >= valid_bits;
    // Common lossless output: canonical signed-left samples already contain the
    // exact output bits. Unity products are finite in both adaptive precisions.
    // Validate the entire input before writing, then select width/shift once.
    if exact
        && active == (1 << input.layout().channels()) - 1
        && let crate::Samples::Interleaved(samples) = input.samples
    {
        if padding != 0 && samples.iter().any(|&sample| sample as u32 & padding != 0) {
            return Err(Error::Format);
        }
        match encoding {
            Encoding::Pcm16 => pack_exact_interleaved::<2, 16>(samples, out),
            Encoding::Pcm24 => pack_exact_interleaved::<3, 8>(samples, out),
            Encoding::Pcm24In32 | Encoding::Pcm32 => pack_exact_interleaved::<4, 0>(samples, out),
            _ => unreachable!(),
        }
        return Ok(PackStats {
            samples: samples.len() as u64,
            clipped: 0,
        });
    }
    for f in 0..input.frames() {
        for c in 0..input.layout().channels() {
            let sample = input.at(f, c);
            if sample as u32 & padding != 0 {
                return Err(Error::Format);
            }
            if !gain.mute
                && active & (1 << c) != 0
                && valid_bits <= 24
                && !((sample as f32 / 2147483648.0) * scalar_f32).is_finite()
            {
                return Err(Error::NonFinite);
            }
            if !gain.mute
                && active & (1 << c) != 0
                && valid_bits > 24
                && !(f64::from(sample) / 2147483648.0 * gain.scalar).is_finite()
            {
                return Err(Error::NonFinite);
            }
        }
    }
    // Keep scalar precision and canonical padding validation above even when
    // muted. The final silent bytes need no per-sample quantization/encoding.
    if gain.mute || active == 0 || gain.scalar == 0.0 {
        out.fill(0);
        return Ok(PackStats {
            samples: (input.frames() * input.layout().channels()) as u64,
            clipped: 0,
        });
    }
    let mut stats = PackStats::default();
    let mut offset = 0;
    for f in 0..input.frames() {
        for c in 0..input.layout().channels() {
            let sample = if gain.mute || active & (1 << c) == 0 {
                0
            } else {
                input.at(f, c)
            };
            let dest = &mut out[offset..offset + encoding.bytes()];
            if exact {
                write_integer(
                    i64::from(sample) >> (32 - encoding.valid_bits()),
                    encoding,
                    dest,
                );
                stats.samples += 1;
            } else {
                let value = if gain.mute || active & (1 << c) == 0 {
                    0.0
                } else if valid_bits <= 24 {
                    f64::from((sample as f32 / 2147483648.0) * scalar_f32)
                } else {
                    f64::from(sample) / 2147483648.0 * gain.scalar
                };
                write_float(value, encoding, dest, &mut stats);
            }
            offset += encoding.bytes();
        }
    }
    Ok(stats)
}

fn pack_exact_interleaved<const WIDTH: usize, const SHIFT: u32>(samples: &[i32], out: &mut [u8]) {
    for (&sample, dest) in samples.iter().zip(out.chunks_exact_mut(WIDTH)) {
        dest.copy_from_slice(&(sample >> SHIFT).to_le_bytes()[..WIDTH]);
    }
}

/// Explicit final packing compatibility; setup must reserve this specialization.
pub fn required_gain_precision(valid_bits: u8) -> Result<Precision> {
    if !(1..=32).contains(&valid_bits) {
        return Err(Error::Format);
    }
    Ok(if valid_bits <= 24 {
        Precision::F32
    } else {
        Precision::F64
    })
}
