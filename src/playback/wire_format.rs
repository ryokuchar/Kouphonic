//! Pure legacy UI wire descriptor; processing lives in the typed processing crate.
use std::fmt;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleEncoding {
    Float,
    SignedInteger,
}

/// A portable PCM descriptor; channel masks use Windows/FFmpeg native order.
/// Zero chooses FFmpeg's standard layout for the supplied channel count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub channel_mask: u64,
    pub encoding: SampleEncoding,
    pub container_bits: u16,
    pub valid_bits: u16,
}
impl AudioFormat {
    pub fn frame_bytes(self) -> Result<usize, ConversionError> {
        self.validate()?;
        Ok(usize::from(self.channels) * usize::from(self.container_bits / 8))
    }
    pub fn float32(sample_rate: u32, channels: u16, channel_mask: u64) -> Self {
        Self {
            sample_rate,
            channels,
            channel_mask,
            encoding: SampleEncoding::Float,
            container_bits: 32,
            valid_bits: 32,
        }
    }
    fn validate(self) -> Result<(), ConversionError> {
        if !(8000..=384_000).contains(&self.sample_rate)
            || !(1..=8).contains(&self.channels)
            || (self.channel_mask != 0
                && self.channel_mask.count_ones() != u32::from(self.channels))
        {
            return Err(ConversionError::InvalidFormat);
        }
        match self.encoding {
            SampleEncoding::Float
                if matches!(self.container_bits, 32 | 64)
                    && self.valid_bits == self.container_bits =>
            {
                Ok(())
            }
            SampleEncoding::SignedInteger
                if matches!(self.container_bits, 16 | 24 | 32)
                    && self.valid_bits > 0
                    && self.valid_bits <= self.container_bits =>
            {
                Ok(())
            }
            _ => Err(ConversionError::InvalidFormat),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConversionLimits {
    pub max_input_frames: usize,
    pub max_output_frames: usize,
    /// All Rust float scratch payloads together. Native filter state is separate.
    pub byte_cap: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversionError {
    InvalidFormat,
    InvalidBounds,
    InvalidInput,
    InvalidGain,
    OutputTooSmall,
    Limit,
    Draining,
    NativeVersion,
    Native(i32),
}
impl fmt::Display for ConversionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Audio conversion failed: {self:?}")
    }
}
impl std::error::Error for ConversionError {}
