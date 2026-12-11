//! Bounded owning-worker sample-rate/channel conversion and application gain.
//!
//! This boundary starts from the decoder's interleaved float32 projection. It
//! cannot preserve every original integer bit and makes no bit-perfect claim.
//! Construct, prepare, convert, drain and drop Converter on one worker. Prepared
//! bytes preserve finite float32 headroom until render_prepared applies current
//! gain before the single final clip/quantization, without native calls.
use ffmpeg_sys_next as sys;
use std::{ffi::CStr, fmt, marker::PhantomData, ptr, rc::Rc};

pub const MAX_CONVERSION_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_CONVERSION_FRAMES: usize = 65_536;
const MAX_DELAY_INPUT_FRAMES: i64 = 4096;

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
            SampleEncoding::Float if self.container_bits == 32 && self.valid_bits == 32 => Ok(()),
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

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ConversionWork {
    delay_calls: u64,
    bound_calls: u64,
    convert_calls: u64,
    copied_input_samples: u64,
    identity_samples: u64,
}

/// The !Send/!Sync marker prevents native ownership moving between threads.
pub struct Converter {
    context: *mut sys::SwrContext,
    input: AudioFormat,
    output: AudioFormat,
    limits: ConversionLimits,
    identity: bool,
    #[cfg(test)]
    work: ConversionWork,
    input_scratch: Box<[f32]>,
    output_scratch: Box<[f32]>,
    draining: bool,
    drained: bool,
    _same_thread: PhantomData<Rc<()>>,
}
impl Drop for Converter {
    fn drop(&mut self) {
        unsafe { sys::swr_free(&mut self.context) };
    }
}

struct Layout(sys::AVChannelLayout);
impl Layout {
    fn new(format: AudioFormat) -> Result<Self, ConversionError> {
        let mut layout = Self(unsafe { std::mem::zeroed() });
        if format.channel_mask == 0 {
            unsafe { sys::av_channel_layout_default(&mut layout.0, i32::from(format.channels)) };
        } else {
            let result =
                unsafe { sys::av_channel_layout_from_mask(&mut layout.0, format.channel_mask) };
            if result < 0 {
                return Err(ConversionError::Native(result));
            }
        }
        if unsafe { sys::av_channel_layout_check(&layout.0) } != 1
            || layout.0.nb_channels != i32::from(format.channels)
        {
            return Err(ConversionError::InvalidFormat);
        }
        Ok(layout)
    }
}
impl Drop for Layout {
    fn drop(&mut self) {
        unsafe { sys::av_channel_layout_uninit(&mut self.0) };
    }
}

impl Converter {
    /// Rate conversion is a mechanism only. Exclusive policy must authorize a
    /// rate difference before construction; Shared uses the negotiated mix rate.
    pub fn new(
        input: AudioFormat,
        output: AudioFormat,
        limits: ConversionLimits,
    ) -> Result<Self, ConversionError> {
        input.validate()?;
        output.validate()?;
        if input.encoding != SampleEncoding::Float || input.container_bits != 32 {
            return Err(ConversionError::InvalidFormat);
        }
        if limits.max_input_frames == 0
            || limits.max_output_frames == 0
            || limits.max_input_frames > MAX_CONVERSION_FRAMES
            || limits.max_output_frames > MAX_CONVERSION_FRAMES
            || limits.byte_cap == 0
            || limits.byte_cap > MAX_CONVERSION_BYTES
        {
            return Err(ConversionError::InvalidBounds);
        }
        let input_samples = limits.max_input_frames * usize::from(input.channels);
        let output_samples = limits.max_output_frames * usize::from(output.channels);
        if (input_samples + output_samples) * size_of::<f32>() > limits.byte_cap {
            return Err(ConversionError::Limit);
        }
        // Generated ABI layouts are used only after the exact adopted runtime
        // release/version and bounded build marker agree.
        let configuration = unsafe { CStr::from_ptr(sys::swresample_configuration()) }.to_bytes();
        if unsafe { sys::swresample_version() } != (6 << 16 | 1 << 8 | 103)
            || unsafe { sys::avutil_version() } != (60 << 16 | 8 << 8 | 103)
            || unsafe { CStr::from_ptr(sys::av_version_info()) }.to_bytes() != b"8.0.3"
            || !crate::native_identity::conversion_configuration(configuration)
        {
            return Err(ConversionError::NativeVersion);
        }
        let input_layout = Layout::new(input)?;
        let output_layout = Layout::new(output)?;
        // Both native intermediates are packed float32. These fixed options
        // request no forced resampling, matrix, dither or async compensation.
        // Adding any such option requires disqualifying this identity policy.
        let identity = input.sample_rate == output.sample_rate
            && unsafe { sys::av_channel_layout_compare(&input_layout.0, &output_layout.0) } == 0;
        let mut context = ptr::null_mut();
        let result = unsafe {
            sys::swr_alloc_set_opts2(
                &mut context,
                &output_layout.0,
                sys::AVSampleFormat::AV_SAMPLE_FMT_FLT,
                output.sample_rate as i32,
                &input_layout.0,
                sys::AVSampleFormat::AV_SAMPLE_FMT_FLT,
                input.sample_rate as i32,
                0,
                ptr::null_mut(),
            )
        };
        if result < 0 {
            return Err(ConversionError::Native(result));
        }
        let mut owner = Self {
            context,
            input,
            output,
            limits,
            identity,
            #[cfg(test)]
            work: ConversionWork::default(),
            input_scratch: vec![0.0; input_samples].into_boxed_slice(),
            output_scratch: vec![0.0; output_samples].into_boxed_slice(),
            draining: false,
            drained: false,
            _same_thread: PhantomData,
        };
        let result = unsafe { sys::swr_init(owner.context) };
        if result < 0 {
            return Err(ConversionError::Native(result));
        }
        // Reserve enough output for the first maximum-sized input before use.
        owner.check_bound(limits.max_input_frames)?;
        Ok(owner)
    }

    pub fn scratch_bytes(&self) -> usize {
        (self.input_scratch.len() + self.output_scratch.len()) * size_of::<f32>()
    }
    pub fn output_format(&self) -> AudioFormat {
        self.output
    }
    pub fn max_output_bytes(&self) -> usize {
        self.limits.max_output_frames
            * usize::from(self.output.channels)
            * usize::from(self.output.container_bits / 8)
    }
    pub fn max_prepared_bytes(&self) -> usize {
        self.limits.max_output_frames * usize::from(self.output.channels) * size_of::<f32>()
    }
    pub fn is_drained(&self) -> bool {
        self.drained
    }

    fn check_bound(&mut self, input_frames: usize) -> Result<(), ConversionError> {
        #[cfg(test)]
        {
            self.work.delay_calls += 1;
        }
        let delay = unsafe { sys::swr_get_delay(self.context, i64::from(self.input.sample_rate)) };
        if !(0..=MAX_DELAY_INPUT_FRAMES).contains(&delay) {
            return Err(ConversionError::Limit);
        }
        #[cfg(test)]
        {
            self.work.bound_calls += 1;
        }
        let bound = unsafe { sys::swr_get_out_samples(self.context, input_frames as i32) };
        if bound < 0 {
            return Err(ConversionError::Native(bound));
        }
        if bound as usize > self.limits.max_output_frames {
            return Err(ConversionError::Limit);
        }
        Ok(())
    }
    /// Consumes all input on success. Output must hold the full configured frame
    /// ceiling so short caller buffers cannot make native buffering grow.
    pub fn convert(
        &mut self,
        input: &[f32],
        gain: f32,
        output: &mut [u8],
    ) -> Result<usize, ConversionError> {
        if self.draining {
            return Err(ConversionError::Draining);
        }
        check_gain(gain)?;
        self.check_input(input)?;
        if output.len() < self.max_output_bytes() {
            return Err(ConversionError::OutputTooSmall);
        }
        let result = self.feed(input)?;
        self.pack(result, gain, output)?;
        Ok(result)
    }
    /// Preserve finite float32 headroom after rate/channel conversion. No gain,
    /// clipping or integer quantization occurs until final native submission.
    pub fn prepare(&mut self, input: &[f32], output: &mut [u8]) -> Result<usize, ConversionError> {
        if output.len() < self.max_prepared_bytes() {
            return Err(ConversionError::OutputTooSmall);
        }
        let result = self.feed(input)?;
        self.serialize_prepared(result, output);
        Ok(result)
    }
    fn feed(&mut self, input: &[f32]) -> Result<usize, ConversionError> {
        if self.draining {
            return Err(ConversionError::Draining);
        }
        self.check_input(input)?;
        let channels = usize::from(self.input.channels);
        if self.identity {
            let frames = input.len() / channels;
            if frames > self.limits.max_output_frames {
                return Err(ConversionError::Limit);
            }
            // Semantic layout equality preserves sample order and channel count.
            // Keep finite headroom/signed zero; normalize nonfinite values once.
            for (target, source) in self.output_scratch.iter_mut().zip(input) {
                *target = if source.is_finite() { *source } else { 0.0 };
            }
            #[cfg(test)]
            {
                self.work.identity_samples += input.len() as u64;
            }
            return Ok(frames);
        }
        self.check_bound(input.len() / channels)?;
        #[cfg(test)]
        {
            self.work.copied_input_samples += input.len() as u64;
        }
        for (target, source) in self.input_scratch.iter_mut().zip(input) {
            *target = if source.is_finite() { *source } else { 0.0 };
        }
        let input_pointer = self.input_scratch.as_ptr().cast::<u8>();
        self.run_native(&input_pointer, input.len() / channels)
    }
    fn check_input(&self, input: &[f32]) -> Result<(), ConversionError> {
        let channels = usize::from(self.input.channels);
        if input.is_empty()
            || !input.len().is_multiple_of(channels)
            || input.len() / channels > self.limits.max_input_frames
        {
            return Err(ConversionError::InvalidInput);
        }
        Ok(())
    }
    /// Begin EOF flushing, then repeat until zero/is_drained. Once draining,
    /// input is rejected; seek/track/device generations construct a fresh owner.
    pub fn drain(&mut self, gain: f32, output: &mut [u8]) -> Result<usize, ConversionError> {
        check_gain(gain)?;
        if output.len() < self.max_output_bytes() {
            return Err(ConversionError::OutputTooSmall);
        }
        let result = self.flush()?;
        self.pack(result, gain, output)?;
        Ok(result)
    }
    /// EOF flushing with the same unclipped float32 preparation representation.
    pub fn drain_prepared(&mut self, output: &mut [u8]) -> Result<usize, ConversionError> {
        if output.len() < self.max_prepared_bytes() {
            return Err(ConversionError::OutputTooSmall);
        }
        let result = self.flush()?;
        self.serialize_prepared(result, output);
        Ok(result)
    }
    fn flush(&mut self) -> Result<usize, ConversionError> {
        if self.drained {
            return Ok(0);
        }
        if self.identity {
            // Identity feeds consume the whole input without native buffering.
            // No native feed/option mutation is exposed during this lifetime.
            self.draining = true;
            self.drained = true;
            return Ok(0);
        }
        self.check_bound(0)?;
        self.draining = true;
        let result = self.run_native(ptr::null(), 0)?;
        self.drained = result == 0;
        Ok(result)
    }
    fn serialize_prepared(&self, frames: usize, output: &mut [u8]) {
        let samples = frames * usize::from(self.output.channels);
        for (sample, target) in self.output_scratch[..samples]
            .iter()
            .zip(output.as_chunks_mut::<4>().0.iter_mut())
        {
            let finite = if sample.is_finite() { *sample } else { 0.0 };
            target.copy_from_slice(&finite.to_le_bytes());
        }
    }
    fn run_native(
        &mut self,
        input: *const *const u8,
        frames: usize,
    ) -> Result<usize, ConversionError> {
        let output_pointer = self.output_scratch.as_mut_ptr().cast::<u8>();
        #[cfg(test)]
        {
            self.work.convert_calls += 1;
        }
        let result = unsafe {
            sys::swr_convert(
                self.context,
                &output_pointer,
                self.limits.max_output_frames as i32,
                input,
                frames as i32,
            )
        };
        if result < 0 {
            return Err(ConversionError::Native(result));
        }
        if result as usize > self.limits.max_output_frames {
            return Err(ConversionError::Limit);
        }
        Ok(result as usize)
    }
    fn pack(&self, frames: usize, gain: f32, output: &mut [u8]) -> Result<(), ConversionError> {
        let samples = frames * usize::from(self.output.channels);
        pack_samples(&self.output_scratch[..samples], self.output, gain, output).map(|_| ())
    }
}
fn check_gain(gain: f32) -> Result<(), ConversionError> {
    if gain.is_finite() && (0.0..=1.0).contains(&gain) {
        Ok(())
    } else {
        Err(ConversionError::InvalidGain)
    }
}

/// Render-side final gain/clip/quantization from immutable prepared float32.
/// Validates complete frames and bounded used payloads before writing. It uses
/// no allocations, native calls or waits. A queued sample retains headroom and
/// can be rendered repeatedly at a new gain without compounding attenuation.
pub fn render_prepared(
    prepared: &[u8],
    format: AudioFormat,
    gain: f32,
    output: &mut [u8],
) -> Result<(), ConversionError> {
    let frame_bytes = format.frame_bytes()?;
    check_gain(gain)?;
    let prepared_frame_bytes = usize::from(format.channels) * size_of::<f32>();
    if !prepared.len().is_multiple_of(prepared_frame_bytes) {
        return Err(ConversionError::InvalidInput);
    }
    let bytes = (prepared.len() / prepared_frame_bytes)
        .checked_mul(frame_bytes)
        .ok_or(ConversionError::Limit)?;
    if prepared.len() > MAX_CONVERSION_BYTES || bytes > MAX_CONVERSION_BYTES {
        return Err(ConversionError::Limit);
    }
    if output.len() < bytes {
        return Err(ConversionError::OutputTooSmall);
    }
    if gain == 0.0 {
        output[..bytes].fill(0);
        return Ok(());
    }
    let width = usize::from(format.container_bits / 8);
    for (sample, target) in prepared
        .as_chunks::<4>()
        .0
        .iter()
        .zip(output[..bytes].chunks_exact_mut(width))
    {
        pack_sample(f32::from_le_bytes(*sample), format, gain, target);
    }
    Ok(())
}

/// Legacy helper for gain on already packed native PCM. It cannot restore
/// headroom lost during packing. Production submission uses render_prepared.
/// Work is bounded by MAX_CONVERSION_BYTES, uses no allocation or native calls,
/// and accepts complete interleaved frames only. Already submitted device PCM is
/// outside this slice; this does not establish a wall-clock mute deadline.
/// Integer samples retain their valid-bit alignment. Rounding is nearest with
/// ties away from zero; integer unity bypass preserves prepared bytes exactly.
pub fn apply_gain(
    output: &mut [u8],
    format: AudioFormat,
    gain: f32,
) -> Result<(), ConversionError> {
    let frame_bytes = format.frame_bytes()?;
    check_gain(gain)?;
    if !output.len().is_multiple_of(frame_bytes) {
        return Err(ConversionError::InvalidInput);
    }
    if output.len() > MAX_CONVERSION_BYTES {
        return Err(ConversionError::Limit);
    }
    if gain == 0.0 {
        output.fill(0);
        return Ok(());
    }
    if gain == 1.0 && format.encoding == SampleEncoding::SignedInteger {
        return Ok(());
    }
    let width = usize::from(format.container_bits / 8);
    let shift = format.container_bits - format.valid_bits;
    for sample in output.chunks_exact_mut(width) {
        match format.encoding {
            SampleEncoding::Float => {
                let value = f32::from_le_bytes(sample.try_into().unwrap());
                let scaled = if value.is_finite() {
                    (f64::from(value) * f64::from(gain)).clamp(-1.0, 1.0) as f32
                } else {
                    0.0
                };
                sample.copy_from_slice(&scaled.to_le_bytes());
            }
            SampleEncoding::SignedInteger => {
                let container = match width {
                    2 => i32::from(i16::from_le_bytes(sample.try_into().unwrap())),
                    3 => i32::from_le_bytes([
                        sample[0],
                        sample[1],
                        sample[2],
                        if sample[2] & 0x80 == 0 { 0 } else { 255 },
                    ]),
                    4 => i32::from_le_bytes(sample.try_into().unwrap()),
                    _ => unreachable!(), // Validated container width.
                };
                let scale = (1_u64 << (format.valid_bits - 1)) as f64;
                let integer = (f64::from(container >> shift) * f64::from(gain))
                    .round()
                    .clamp(-scale, scale - 1.0) as i64;
                let aligned = (integer << shift) as i32;
                sample.copy_from_slice(&aligned.to_le_bytes()[..width]);
            }
        }
    }
    Ok(())
}

/// Worker-side final software gain/clipping/packing. Integer valid bits are
/// left-aligned in their container, including 24 valid bits in a 32-bit sample.
/// NaN/infinity input becomes silence. Rounding uses nearest, ties away from zero.
/// The packed payload is capped at MAX_CONVERSION_BYTES before any output write.
/// This byte contract allows more frames than a Converter's per-call frame bound.
pub fn pack_samples(
    input: &[f32],
    format: AudioFormat,
    gain: f32,
    output: &mut [u8],
) -> Result<usize, ConversionError> {
    format.validate()?;
    check_gain(gain)?;
    if !input.len().is_multiple_of(usize::from(format.channels)) {
        return Err(ConversionError::InvalidInput);
    }
    let bytes = input
        .len()
        .checked_mul(usize::from(format.container_bits / 8))
        .ok_or(ConversionError::Limit)?;
    if bytes > MAX_CONVERSION_BYTES {
        return Err(ConversionError::Limit);
    }
    if output.len() < bytes {
        return Err(ConversionError::OutputTooSmall);
    }
    let width = usize::from(format.container_bits / 8);
    for (sample, target) in input.iter().zip(output[..bytes].chunks_exact_mut(width)) {
        pack_sample(*sample, format, gain, target);
    }
    Ok(bytes)
}

fn pack_sample(sample: f32, format: AudioFormat, gain: f32, target: &mut [u8]) {
    let scaled = if sample.is_finite() {
        f64::from(sample) * f64::from(gain)
    } else {
        0.0
    };
    let clipped = scaled.clamp(-1.0, 1.0);
    match format.encoding {
        SampleEncoding::Float => target.copy_from_slice(&(clipped as f32).to_le_bytes()),
        SampleEncoding::SignedInteger => {
            let scale = (1_u64 << (format.valid_bits - 1)) as f64;
            let integer = (clipped * scale).round().clamp(-scale, scale - 1.0) as i64;
            let aligned = (integer << (format.container_bits - format.valid_bits)) as i32;
            let width = target.len();
            target.copy_from_slice(&aligned.to_le_bytes()[..width]);
        }
    }
}

#[cfg(test)]
#[path = "conversion_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/conversion_identity.rs"]
mod identity_tests;
