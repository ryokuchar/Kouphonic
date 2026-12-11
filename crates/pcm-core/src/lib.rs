//! Pure bounded PCM foundations. No decoder, SRC, endpoint, or transport owner.
#![forbid(unsafe_code)]

/// Finite current PCM/conversion envelope, including AAC's 7350Hz rate.
pub const MIN_SAMPLE_RATE: u32 = 7350;
pub const MAX_SAMPLE_RATE: u32 = 384000;
pub fn sample_rate_supported(rate: u32) -> bool {
    (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&rate)
}

mod capacity;
pub use capacity::*;
mod layout;
mod matrix;
mod packing;
mod pool;
mod spec;

pub use layout::*;
pub use matrix::*;
pub use packing::*;
pub use pool::*;
pub use spec::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Layout,
    Format,
    Capacity,
    Overflow,
    NonFinite,
    Precision,
    Identity,
    PoolFull,
    StaleSlot,
    Allocation,
}

pub type Result<T> = core::result::Result<T, Error>;

pub const SCRATCH_BYTES: usize = 8 * 1024 * 1024;

pub(crate) fn scratch_count<T>(frames: usize, channels: usize) -> Result<usize> {
    let count = sample_count(frames, channels)?;
    let width = core::mem::size_of::<T>();
    if width == 0 {
        return Err(Error::Format);
    }
    if count.checked_mul(width).ok_or(Error::Overflow)? > SCRATCH_BYTES {
        return Err(Error::Capacity);
    }
    Ok(count)
}

pub fn sample_count(frames: usize, channels: usize) -> Result<usize> {
    if !(1..=MAX_CHANNELS).contains(&channels) {
        return Err(Error::Layout);
    }
    frames.checked_mul(channels).ok_or(Error::Overflow)
}

pub fn byte_count(frames: usize, channels: usize, width: usize) -> Result<usize> {
    if ![1, 2, 3, 4, 8].contains(&width) {
        return Err(Error::Format);
    }
    sample_count(frames, channels)?
        .checked_mul(width)
        .ok_or(Error::Overflow)
}

pub fn align_up(value: usize, alignment: usize) -> Result<usize> {
    if alignment == 0 || !alignment.is_power_of_two() || alignment > 64 {
        return Err(Error::Capacity);
    }
    value
        .checked_add(alignment - 1)
        .map(|n| n & !(alignment - 1))
        .ok_or(Error::Overflow)
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for f32 {}
    impl Sealed for f64 {}
}

/// Sealed to f32/f64: f64 transforms never route samples or coefficients via f32.
pub trait Sample:
    sealed::Sealed + Copy + Default + core::ops::Add<Output = Self> + core::ops::Mul<Output = Self>
{
    const PRECISION: Precision;
    fn from_f64(value: f64) -> Self;
    fn to_f64(self) -> f64;
    fn finite(self) -> bool;
}

impl Sample for f32 {
    const PRECISION: Precision = Precision::F32;
    fn from_f64(value: f64) -> Self {
        value as f32
    }
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn finite(self) -> bool {
        self.is_finite()
    }
}
impl Sample for f64 {
    const PRECISION: Precision = Precision::F64;
    fn from_f64(value: f64) -> Self {
        value
    }
    fn to_f64(self) -> f64 {
        self
    }
    fn finite(self) -> bool {
        self.is_finite()
    }
}

/// Borrowed only until the caller's next decode/reset. Never stored by this crate.
#[derive(Clone, Copy)]
pub enum Samples<'a, T> {
    Interleaved(&'a [T]),
    Planar(&'a [&'a [T]]),
}

#[derive(Clone, Copy)]
pub struct PcmView<'a, T> {
    samples: Samples<'a, T>,
    frames: usize,
    layout: Layout,
}

impl<'a, T: Copy> PcmView<'a, T> {
    pub fn new(samples: Samples<'a, T>, frames: usize, layout: Layout) -> Result<Self> {
        let count = scratch_count::<T>(frames, layout.channels())?;
        match samples {
            Samples::Interleaved(s) if s.len() == count => {}
            Samples::Planar(p)
                if p.len() == layout.channels() && p.iter().all(|s| s.len() == frames) => {}
            _ => return Err(Error::Capacity),
        }
        Ok(Self {
            samples,
            frames,
            layout,
        })
    }
    pub fn frames(&self) -> usize {
        self.frames
    }
    pub fn layout(&self) -> Layout {
        self.layout
    }
    pub(crate) fn at(&self, frame: usize, channel: usize) -> T {
        match self.samples {
            Samples::Interleaved(s) => s[frame * self.layout.channels() + channel],
            Samples::Planar(p) => p[channel][frame],
        }
    }
    pub fn copy_interleaved(&self, out: &mut [T]) -> Result<()> {
        self.copy_interleaved_range(0, self.frames, out)
    }
    /// Copy only a validated frame subrange into exact-sized caller storage.
    /// Empty ranges at the published end are valid. No borrowed data escapes.
    pub fn copy_interleaved_range(
        &self,
        offset: usize,
        frames: usize,
        out: &mut [T],
    ) -> Result<()> {
        let end = offset.checked_add(frames).ok_or(Error::Overflow)?;
        if end > self.frames || out.len() != sample_count(frames, self.layout.channels())? {
            return Err(Error::Capacity);
        }
        let channels = self.layout.channels();
        match self.samples {
            Samples::Interleaved(s) => {
                out.copy_from_slice(&s[offset * channels..end * channels]);
            }
            Samples::Planar(_) => {
                for (frame, row) in out.chunks_exact_mut(channels).enumerate() {
                    for (channel, sample) in row.iter_mut().enumerate() {
                        *sample = self.at(offset + frame, channel);
                    }
                }
            }
        }
        Ok(())
    }
    pub fn copy_planar(&self, out: &mut [&mut [T]]) -> Result<()> {
        if out.len() != self.layout.channels() || out.iter().any(|p| p.len() != self.frames) {
            return Err(Error::Capacity);
        }
        for (channel, plane) in out.iter_mut().enumerate() {
            for (frame, sample) in plane.iter_mut().enumerate() {
                *sample = self.at(frame, channel);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod generalization_tests;
