//! The first application-owned floating buffer is selected before copying PCM.
use crate::*;
use symphonia::core::audio::{Audio, GenericAudioSlice};

#[cfg(test)]
#[path = "../../../dev/tests/decoder_native_scratch.rs"]
mod orchestration_controls;

/// Callback-scoped native PCM accepted by the current processing contract.
/// Integer storage is canonical signed left-aligned I32, with original native
/// container/valid bits retained separately. Floating planes borrow the decoder.
pub enum NativePcm<'a> {
    I32(&'a [i32]),
    F32(&'a [&'a [f32]]),
    F64(&'a [&'a [f64]]),
}
pub struct NativeInput<'a> {
    pub samples: NativePcm<'a>,
    pub native: NativeEncoding,
    pub chunk: &'a PresentationChunk,
}
pub enum NativeRead<T> {
    Chunk { chunk: PresentationChunk, value: T },
    End(End),
}

pub(crate) fn lend<R>(
    slice: GenericAudioSlice<'_>,
    native: NativeEncoding,
    scratch: &mut Vec<i32>,
    chunk: &PresentationChunk,
    f: impl for<'a> FnOnce(NativeInput<'a>) -> R,
) -> Result<R> {
    let channels = slice.num_planes();
    let count = chunk
        .frames
        .checked_mul(channels)
        .filter(|&n| n <= MAX_NATIVE_SAMPLES)
        .ok_or(Error::WrongOutput)?;
    if !(1..=MAX_POSITIONED_CHANNELS).contains(&channels) {
        return Err(Error::ConfigurationChanged);
    }
    if matches!(native, NativeEncoding::Integer { .. }) {
        // This optional backend-owned buffer exists only for the native borrow
        // interface to processing's canonical integer contract. Direct precision
        // copies never allocate/use it. Grow only for the actual borrowed span,
        // retaining the high-water backing through later reads and seeks. The
        // unchanged cap is 131072 bytes; wider layouts receive fewer frames.
        if scratch.len() < count {
            scratch
                .try_reserve_exact(count - scratch.len())
                .map_err(|_| Error::Limit("native integer scratch allocation"))?;
            scratch.resize(count, 0);
        }
        copy(
            slice,
            native,
            &mut Output::I32(&mut scratch[..count]),
            count,
        )?;
        Ok(f(NativeInput {
            samples: NativePcm::I32(&scratch[..count]),
            native,
            chunk,
        }))
    } else {
        macro_rules! planes {
            ($s:expr, $variant:ident) => {{
                let mut planes = [&[][..]; MAX_POSITIONED_CHANNELS];
                let channels = $s.num_planes();
                for (ch, dst) in planes[..channels].iter_mut().enumerate() {
                    *dst = $s.plane(ch).ok_or(Error::ConfigurationChanged)?;
                    if dst.iter().any(|v| !v.is_finite()) {
                        return Err(Error::Invalid("nonfinite source PCM"));
                    }
                }
                Ok(f(NativeInput {
                    samples: NativePcm::$variant(&planes[..channels]),
                    native,
                    chunk,
                }))
            }};
        }
        match (native, slice) {
            (NativeEncoding::F32, GenericAudioSlice::F32(s)) => planes!(s, F32),
            (NativeEncoding::F64, GenericAudioSlice::F64(s)) => planes!(s, F64),
            _ => Err(Error::ConfigurationChanged),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    Adaptive,
    ForceF64,
}
impl Precision {
    pub fn select(self, native: NativeEncoding) -> Representation {
        if self == Self::ForceF64
            || native == NativeEncoding::F64
            || matches!(native, NativeEncoding::Integer { valid_bits, .. } if valid_bits > 24)
        {
            Representation::F64
        } else {
            Representation::F32
        }
    }
}
pub(crate) fn validate_output(
    output: &Output<'_>,
    repr: Representation,
    channels: usize,
) -> Result<()> {
    let (actual, samples) = output.shape();
    if actual != repr
        || channels == 0
        || samples == 0
        || samples % channels != 0
        || samples / channels > MAX_OUTPUT_FRAMES
    {
        return Err(Error::WrongOutput);
    }
    Ok(())
}

pub(crate) fn copy(
    slice: GenericAudioSlice<'_>,
    native: NativeEncoding,
    output: &mut Output<'_>,
    samples: usize,
) -> Result<()> {
    if let NativeEncoding::Integer { valid_bits, .. } = native {
        if !(1..=32).contains(&valid_bits) {
            return Err(Error::Invalid("native valid bits"));
        }
        let mask = (u32::MAX << (32 - valid_bits)) as i32;
        // Normalize each native scalar in a register. There is no intermediate
        // app-owned I32/F32 array on either floating destination path.
        macro_rules! integers {
            ($s:expr, $convert:expr) => {{
                let iter = $s.iter_interleaved().map(|v| ($convert)(v) & mask);
                match output {
                    Output::I32(dst) => {
                        for (d, v) in dst[..samples].iter_mut().zip(iter) {
                            *d = v;
                        }
                    }
                    Output::F32(dst) => {
                        for (d, v) in dst[..samples].iter_mut().zip(iter) {
                            *d = (f64::from(v) / 2147483648.0) as f32;
                        }
                    }
                    Output::F64(dst) => {
                        for (d, v) in dst[..samples].iter_mut().zip(iter) {
                            *d = f64::from(v) / 2147483648.0;
                        }
                    }
                }
            }};
        }
        match slice {
            GenericAudioSlice::U8(s) => integers!(s, |v: u8| (i32::from(v) - 128) << 24),
            GenericAudioSlice::S8(s) => integers!(s, |v: i8| i32::from(v) << 24),
            GenericAudioSlice::S16(s) => integers!(s, |v: i16| i32::from(v) << 16),
            GenericAudioSlice::S24(s) => {
                integers!(s, |v: symphonia::core::audio::sample::i24| v.0 << 8)
            }
            GenericAudioSlice::S32(s) => integers!(s, |v: i32| v),
            _ => return Err(Error::ConfigurationChanged),
        }
    } else {
        // Widening decoder-native f32 discloses f32 source precision; it cannot
        // recover encoder information. Native f64 is never narrowed by policy.
        // Validate the selected actual source span before modifying caller
        // storage. A nonfinite late in the span must leave the whole destination
        // untouched, without allocating an intermediate floating PCM buffer.
        match &slice {
            GenericAudioSlice::F32(s) if native == NativeEncoding::F32 => {
                if s.iter_interleaved().any(|v| !v.is_finite()) {
                    return Err(Error::Invalid("nonfinite source PCM"));
                }
            }
            GenericAudioSlice::F64(s) if native == NativeEncoding::F64 => {
                if s.iter_interleaved().any(|v| !v.is_finite()) {
                    return Err(Error::Invalid("nonfinite source PCM"));
                }
            }
            _ => return Err(Error::ConfigurationChanged),
        }
        match (native, slice, output) {
            (NativeEncoding::F32, GenericAudioSlice::F32(s), Output::F32(dst)) => {
                s.copy_to_slice_interleaved(&mut dst[..samples]);
            }
            (NativeEncoding::F32, GenericAudioSlice::F32(s), Output::F64(dst)) => {
                for (d, v) in dst[..samples].iter_mut().zip(s.iter_interleaved()) {
                    *d = f64::from(v);
                }
            }
            (NativeEncoding::F64, GenericAudioSlice::F64(s), Output::F64(dst)) => {
                s.copy_to_slice_interleaved(&mut dst[..samples]);
            }
            _ => return Err(Error::WrongOutput),
        }
    }
    Ok(())
}
