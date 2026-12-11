//! Owning FFmpeg decoder for bounded, admitted local FLAC/PCM WAV sources.
//!
//! Native work and checked overlapped reads belong on one decoder worker. No
//! operation may run concurrently with seek or destruction. Native demux seeks
//! use PCM byte offsets or physical FLAC framing from the admitted origin.
//! Seeking prepares physical prefixes in bounded cancellable steps, then applies
//! the local read/trial/preroll budget, without reconstructing
//! prefix PCM or trusting headers embedded in payload. Fixed sparse checkpoints
//! reuse proven prefixes only for the lifetime of this immutable source owner.
use crate::metadata::{MetadataError, admission::Projection, reader};
use ffmpeg_next as ffmpeg;
use ffmpeg_sys_next as sys;
use std::{
    ffi::{CStr, c_void},
    fmt,
    fs::File,
    io,
    path::Path,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const IO_BYTES: usize = 32 * 1024;
const MAX_PACKET_BYTES: usize = 4 * 1024 * 1024;
const MAX_OPERATION_BYTES: usize = 8 * 1024 * 1024;
const MAX_FRAME_FRAMES: usize = 65_536;
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_SEEK_PREROLL: u64 = 2 * MAX_FRAME_FRAMES as u64;
const MAX_SEEK_SEARCH_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SEEK_PROBES: usize = 64;

#[path = "flac_anchor.rs"]
mod flac_anchor;

#[path = "flac_search.rs"]
mod flac_search;
pub use flac_search::SeekPreparation;

#[path = "flac_extent.rs"]
mod flac_extent;

#[path = "decoder_io.rs"]
mod decoder_io;
use decoder_io::ReadPhase;
pub use decoder_io::{DecoderIo, DecoderReads};

#[cfg(test)]
#[path = "flac_boundary_tests.rs"]
mod flac_boundary_tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecoderFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub total_frames: u64,
}

/// Cumulative owning-worker work, excluding header admission and render work.
/// Playback and candidate-validation receives are separate; both count
/// completed native frames, including frames subsequently rejected.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DecoderWork {
    pub file_bytes_read: u64,
    pub read_calls: u64,
    pub packets_read: u64,
    pub frames_decoded: u64,
    /// PCM frames promoted from a completed full validation receive, not a
    /// second native receive. Already included in validation_frames_decoded.
    pub reused_frames: u64,
    pub validation_frames_decoded: u64,
    pub validation_attempts: u64,
    pub io: DecoderIo,
}

#[derive(Debug)]
pub enum DecoderError {
    Canceled,
    Io(io::Error),
    Invalid(&'static str),
    Unsupported(&'static str),
    Limit(&'static str),
    Native(ffmpeg::Error),
    NativeVersion,
}
impl fmt::Display for DecoderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canceled => f.write_str("Playback decode canceled"),
            Self::Io(e) => write!(f, "Playback file I/O failed: {e}"),
            Self::Invalid(s) => write!(f, "Invalid playback input: {s}"),
            Self::Unsupported(s) => write!(f, "Unsupported playback input: {s}"),
            Self::Limit(s) => write!(f, "Playback input exceeds limit: {s}"),
            Self::Native(e) => write!(f, "Native playback decode failed: {e}"),
            Self::NativeVersion => {
                f.write_str("FFmpeg runtime does not match the adopted 8.0.3 SDK")
            }
        }
    }
}
impl std::error::Error for DecoderError {}
impl From<io::Error> for DecoderError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<ffmpeg::Error> for DecoderError {
    fn from(e: ffmpeg::Error) -> Self {
        Self::Native(e)
    }
}
impl From<MetadataError> for DecoderError {
    fn from(e: MetadataError) -> Self {
        match e {
            MetadataError::Canceled => Self::Canceled,
            MetadataError::Io(e) => Self::Io(e),
            MetadataError::Invalid(s) => Self::Invalid(s),
            MetadataError::Unsupported(s) => Self::Unsupported(s),
            MetadataError::Limit(s) => Self::Limit(s),
            MetadataError::Native(e) => Self::Native(ffmpeg::Error::from(e)),
            MetadataError::NativeVersion => Self::NativeVersion,
        }
    }
}
fn check_cancel(cancel: &AtomicBool) -> Result<(), DecoderError> {
    if cancel.load(Ordering::Acquire) {
        Err(DecoderError::Canceled)
    } else {
        Ok(())
    }
}
fn check_version() -> Result<(), DecoderError> {
    // Version/capability agreement precedes generated-layout dereferencing.
    let configuration = unsafe { CStr::from_ptr(sys::avcodec_configuration()) }.to_bytes();
    if unsafe { sys::avformat_version() } != (62 << 16 | 3 << 8 | 103)
        || unsafe { sys::avcodec_version() } != (62 << 16 | 11 << 8 | 103)
        || unsafe { sys::avutil_version() } != (60 << 16 | 8 << 8 | 103)
        || unsafe { CStr::from_ptr(sys::av_version_info()) }.to_bytes() != b"8.0.3"
        || !crate::native_identity::decoder_configuration(configuration)
    {
        Err(DecoderError::NativeVersion)
    } else {
        Ok(())
    }
}

struct Source {
    file: File,
    read_operation: reader::ReadOperation,
    projection: Projection,
    position: u64,
    cancel: Arc<AtomicBool>,
    operation_bytes: usize,
    first_error: Option<DecoderError>,
    work: DecoderWork,
    seek_read_limit: Option<u64>,
    seek_trial_limit: Option<u64>,
    prefix_read_limit: Option<u64>,
    read_phase: ReadPhase,
    verified_end: u64,
    #[cfg(test)]
    fault: i32,
    #[cfg(test)]
    seek_read_gate: Option<Arc<crate::playback::test_hooks::Gate>>,
    #[cfg(test)]
    seek_validation_gate: Option<Arc<crate::playback::test_hooks::Gate>>,
    #[cfg(test)]
    saved_frame_gate: Option<Arc<crate::playback::test_hooks::Gate>>,
    #[cfg(test)]
    preparation_read_gate: Option<(u64, Arc<crate::playback::test_hooks::Gate>)>,
    #[cfg(test)]
    preparation_result_gate: Option<Arc<crate::playback::test_hooks::Gate>>,
    #[cfg(test)]
    seek_result_gate: Option<Arc<crate::playback::test_hooks::Gate>>,
    #[cfg(test)]
    local_seek_limit_override: Option<u64>,
}
impl Source {
    fn len(&self) -> u64 {
        self.projection.bytes.len() as u64 + self.projection.audio_len
    }
}
unsafe extern "C" fn read_bytes(opaque: *mut c_void, buffer: *mut u8, size: i32) -> i32 {
    let source = unsafe { &mut *opaque.cast::<Source>() };
    if check_cancel(&source.cancel).is_err() {
        return sys::AVERROR_EXIT;
    }
    if source.first_error.is_some() {
        return -5;
    }
    #[cfg(test)]
    if source.fault != 0 {
        return source.fault;
    }
    if size <= 0 {
        source.first_error = Some(DecoderError::Invalid("native AVIO read size"));
        return sys::AVERROR_INVALIDDATA;
    }
    let header_len = source.projection.bytes.len() as u64;
    let mut count = (source.len().saturating_sub(source.position))
        .min(size as u64)
        .min(IO_BYTES as u64) as usize;
    if source.projection.format == c"flac" && source.position < header_len {
        // A positive short refill lets read_header finish without prefetching
        // audio that the independent checked FLAC window must read again.
        // Payload requests at/after the boundary retain ordinary EOF semantics.
        count = count.min((header_len - source.position) as usize);
    }
    if count == 0 {
        return sys::AVERROR_EOF;
    }
    source.operation_bytes += count;
    if source.operation_bytes > MAX_OPERATION_BYTES {
        source.first_error = Some(DecoderError::Limit("native packet scan bytes"));
        return sys::AVERROR_INVALIDDATA;
    }
    let output = unsafe { std::slice::from_raw_parts_mut(buffer, count) };
    let header_count = if source.position < header_len {
        count.min((header_len - source.position) as usize)
    } else {
        0
    };
    if header_count != 0 {
        let start = source.position as usize;
        output[..header_count]
            .copy_from_slice(&source.projection.bytes[start..start + header_count]);
    }
    if count > header_count
        && let Err(error) = source.read_physical(
            source.position + header_count as u64,
            &mut output[header_count..],
        )
    {
        let code = if matches!(error, DecoderError::Canceled) {
            sys::AVERROR_EXIT
        } else {
            -5
        };
        source.first_error = Some(error);
        return code;
    }
    source.position += count as u64;
    count as i32
}
unsafe extern "C" fn seek_bytes(opaque: *mut c_void, offset: i64, whence: i32) -> i64 {
    let source = unsafe { &mut *opaque.cast::<Source>() };
    if check_cancel(&source.cancel).is_err() {
        return i64::from(sys::AVERROR_EXIT);
    }
    let whence = whence & !sys::AVSEEK_FORCE;
    if whence == sys::AVSEEK_SIZE {
        return source.len() as i64;
    }
    let base = match whence {
        0 => 0,
        1 => source.position as i64,
        2 => source.len() as i64,
        _ => return -22,
    };
    let Some(position) = base
        .checked_add(offset)
        .filter(|p| *p >= 0 && *p as u64 <= source.len())
    else {
        return -22;
    };
    source.position = position as u64;
    position
}
unsafe extern "C" fn interrupt(opaque: *mut c_void) -> i32 {
    let source = unsafe { &*opaque.cast::<Source>() };
    i32::from(source.cancel.load(Ordering::Acquire))
}
struct NativeInput {
    input: Option<ffmpeg::format::context::Input>,
    io: *mut sys::AVIOContext,
    source: Box<Source>,
}
// Every pointer refers to state owned exclusively by this value. Moving the
// owning worker does not move the boxed callback state or allow shared access.
unsafe impl Send for NativeInput {}
impl NativeInput {
    fn close(&mut self) {
        drop(self.input.take());
        if !self.io.is_null() {
            unsafe {
                sys::av_free((*self.io).buffer.cast());
                (*self.io).buffer = ptr::null_mut();
                sys::avio_context_free(&mut self.io);
            }
        }
    }
    fn reopen(&mut self) -> Result<ffmpeg::decoder::Audio, DecoderError> {
        check_cancel(&self.source.cancel)?;
        self.close();
        self.source.position = 0;
        self.source.operation_bytes = 0;
        self.source.first_error = None;
        unsafe {
            let buffer = sys::av_malloc(IO_BYTES).cast::<u8>();
            if buffer.is_null() {
                return Err(ffmpeg::Error::from(-12).into());
            }
            let opaque = (&mut *self.source as *mut Source).cast();
            self.io = sys::avio_alloc_context(
                buffer,
                IO_BYTES as i32,
                0,
                opaque,
                Some(read_bytes),
                None,
                Some(seek_bytes),
            );
            if self.io.is_null() {
                sys::av_free(buffer.cast());
                return Err(ffmpeg::Error::from(-12).into());
            }
            let mut context = sys::avformat_alloc_context();
            if context.is_null() {
                return Err(ffmpeg::Error::from(-12).into());
            }
            (*context).pb = self.io;
            (*context).flags |= sys::AVFMT_FLAG_CUSTOM_IO;
            (*context).max_streams = 1;
            (*context).probesize = IO_BYTES as i64;
            (*context).max_analyze_duration = 0;
            (*context).max_probe_packets = 1;
            (*context).max_index_size = 64 * 1024;
            (*context).interrupt_callback = sys::AVIOInterruptCB {
                callback: Some(interrupt),
                opaque,
            };
            let demuxer = sys::av_find_input_format(self.source.projection.format.as_ptr());
            if demuxer.is_null() {
                sys::avformat_free_context(context);
                return Err(DecoderError::Unsupported("demuxer unavailable"));
            }
            // Explicit demuxer + no URL + mapped custom IO opens no protocols,
            // sidecar paths, artwork, or unrelated original chunks.
            let status =
                sys::avformat_open_input(&mut context, ptr::null(), demuxer, ptr::null_mut());
            if status < 0 {
                if !context.is_null() {
                    sys::avformat_close_input(&mut context);
                }
                self.check_source()?;
                return Err(ffmpeg::Error::from(status).into());
            }
            self.input = Some(ffmpeg::format::context::Input::wrap(context));
            self.check_source()?;
            if (*context).nb_streams != 1 {
                return Err(DecoderError::Unsupported("one audio stream required"));
            }
            let parameters = (**(*context).streams).codecpar;
            let expected = &self.source.projection;
            // The FLAC demuxer's read_header intentionally leaves rate and
            // layout unknown until parsing/codec open. STREAMINFO was admitted
            // independently; every actual decoded frame is checked below.
            let is_flac = expected.format == c"flac";
            if (*parameters).codec_type != sys::AVMediaType::AVMEDIA_TYPE_AUDIO
                || ((*parameters).sample_rate != expected.rate as i32
                    && !(is_flac && (*parameters).sample_rate == 0))
                || ((*parameters).ch_layout.nb_channels != i32::from(expected.channels)
                    && !(is_flac && (*parameters).ch_layout.nb_channels == 0))
            {
                return Err(DecoderError::Invalid(
                    "native/header source format disagreement",
                ));
            }
            use sys::AVCodecID::*;
            if !matches!(
                (*parameters).codec_id,
                AV_CODEC_ID_FLAC
                    | AV_CODEC_ID_PCM_U8
                    | AV_CODEC_ID_PCM_S16LE
                    | AV_CODEC_ID_PCM_S24LE
                    | AV_CODEC_ID_PCM_S32LE
                    | AV_CODEC_ID_PCM_F32LE
            ) {
                return Err(DecoderError::Unsupported(
                    "FLAC or admitted WAV codec required",
                ));
            }
            let native = sys::avcodec_find_decoder((*parameters).codec_id);
            if native.is_null() {
                return Err(DecoderError::Unsupported(
                    "decoder unavailable in adopted SDK",
                ));
            }
            let codec = sys::avcodec_alloc_context3(native);
            if codec.is_null() {
                return Err(ffmpeg::Error::from(-12).into());
            }
            let mut codec = ffmpeg::codec::context::Context::wrap(codec, None);
            let status = sys::avcodec_parameters_to_context(codec.as_mut_ptr(), parameters);
            if status < 0 {
                return Err(ffmpeg::Error::from(status).into());
            }
            (*codec.as_mut_ptr()).max_samples =
                (MAX_FRAME_FRAMES * usize::from(expected.channels)) as i64;
            (*codec.as_mut_ptr()).thread_count = 1;
            // CRC/bitstream errors fail visibly instead of concealing/skipping
            // damaged samples and returning a falsely complete ordered stream.
            (*codec.as_mut_ptr()).err_recognition =
                sys::AV_EF_CRCCHECK | sys::AV_EF_BITSTREAM | sys::AV_EF_BUFFER | sys::AV_EF_EXPLODE;
            Ok(codec.decoder().audio()?)
        }
    }
    fn check_source(&mut self) -> Result<(), DecoderError> {
        check_cancel(&self.source.cancel)?;
        if let Some(e) = self.source.first_error.take() {
            return Err(e);
        }
        Ok(())
    }
}
impl Drop for NativeInput {
    fn drop(&mut self) {
        self.close();
    }
}

pub struct Decoder {
    codec: Option<ffmpeg::decoder::Audio>,
    packet: ffmpeg::Packet,
    frame: ffmpeg::frame::Audio,
    // FLAC-only empty spare header. Ownership swap retains at most one full
    // trial's PCM while the current frame receives the shortened trial.
    flac_saved: Option<ffmpeg::frame::Audio>,
    native: NativeInput,
    format: DecoderFormat,
    packet_pending: bool,
    input_eof: bool,
    drain_sent: bool,
    decoder_eof: bool,
    failed: bool,
    frame_offset: usize,
    decoded_frames: u64,
    position: u64,
    seek_pending: Option<u64>,
    flac_pending: Option<flac_anchor::Anchor>,
    // Checked for this exact pending packet before send. Payload remains
    // unchanged through acceptance; unref/seek clears the cached anchor.
    flac_packet_checked: Option<flac_anchor::Anchor>,
    #[cfg(test)]
    flac_packet_checks: std::cell::Cell<u64>,
    flac_queued: Option<ffmpeg::Packet>,
    flac_seek_guard: bool,
    flac_strategy: Option<bool>,
    flac_byte: u64,
    flac_read_cache: Option<Box<flac_search::ReadCache>>,
    flac_checkpoints: Option<Box<flac_search::Checkpoints>>,
    flac_preparation: Option<flac_search::Preparation>,
    total_known: bool,
    from_origin: bool,
}
impl Decoder {
    pub fn open(path: &Path, cancel: Arc<AtomicBool>) -> Result<Self, DecoderError> {
        check_cancel(&cancel)?;
        check_version()?;
        let selected = crate::import_source::identify(path)?;
        Self::open_source_inner(&selected, cancel)
    }
    /// Recheck a retained selection through a fresh verified overlapped handle.
    /// This does not reuse decoder state, checkpoints, or a caller's file handle.
    pub(crate) fn open_source(
        selected: &crate::import_source::IdentifiedSource,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, DecoderError> {
        check_cancel(&cancel)?;
        check_version()?;
        Self::open_source_inner(selected, cancel)
    }
    // Both entry points admit cancellation/runtime before reaching this body.
    fn open_source_inner(
        selected: &crate::import_source::IdentifiedSource,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, DecoderError> {
        let mut reader = reader::Reader::open_source(selected, &cancel)?;
        let projection = crate::metadata::admission::admit_playback(&mut reader, &cancel)?;
        if (projection.bytes.len() as u64)
            .checked_add(projection.audio_len)
            .is_none_or(|len| len > i64::MAX as u64)
        {
            return Err(DecoderError::Limit("projected audio size"));
        }
        // Transfer the admitted file and its serial event owner together.
        let (file, read_operation) = reader.into_parts();
        let format = DecoderFormat {
            sample_rate: projection.rate,
            channels: projection.channels,
            bits_per_sample: projection.bits,
            total_frames: projection.duration_frames,
        };
        let verified_end = projection.bytes.len() as u64;
        let mut native = NativeInput {
            input: None,
            io: ptr::null_mut(),
            source: Box::new(Source {
                file,
                read_operation,
                projection,
                position: 0,
                cancel,
                operation_bytes: 0,
                first_error: None,
                work: DecoderWork::default(),
                seek_read_limit: None,
                seek_trial_limit: None,
                prefix_read_limit: None,
                read_phase: ReadPhase::Playback,
                verified_end,
                #[cfg(test)]
                fault: 0,
                #[cfg(test)]
                seek_read_gate: None,
                #[cfg(test)]
                seek_validation_gate: None,
                #[cfg(test)]
                saved_frame_gate: None,
                #[cfg(test)]
                preparation_read_gate: None,
                #[cfg(test)]
                preparation_result_gate: None,
                #[cfg(test)]
                seek_result_gate: None,
                #[cfg(test)]
                local_seek_limit_override: None,
            }),
        };
        let codec = native.reopen()?;
        let flac_byte = native.source.projection.bytes.len() as u64;
        let total_known = native.source.projection.format != c"flac" || format.total_frames != 0;
        let flac_read_cache = (native.source.projection.format == c"flac")
            .then(|| Box::new(flac_search::ReadCache::new()));
        let flac_checkpoints = (native.source.projection.format == c"flac").then(|| {
            Box::new(flac_search::Checkpoints::new(
                flac_byte,
                native.source.projection.audio_len,
            ))
        });
        let mut result = Self {
            codec: Some(codec),
            packet: ffmpeg::Packet::empty(),
            frame: ffmpeg::frame::Audio::empty(),
            flac_saved: (native.source.projection.format == c"flac")
                .then(ffmpeg::frame::Audio::empty),
            native,
            format,
            packet_pending: false,
            input_eof: false,
            drain_sent: false,
            decoder_eof: false,
            failed: false,
            frame_offset: 0,
            decoded_frames: 0,
            position: 0,
            seek_pending: None,
            flac_pending: None,
            flac_packet_checked: None,
            #[cfg(test)]
            flac_packet_checks: std::cell::Cell::new(0),
            flac_queued: None,
            flac_seek_guard: false,
            flac_strategy: None,
            flac_byte,
            flac_read_cache,
            flac_checkpoints,
            flac_preparation: None,
            total_known,
            from_origin: true,
        };
        // Preflight the actual output sample format before accepting Play.
        // This retains at most the first bounded native frame, not full PCM.
        result.next_frame()?;
        Ok(result)
    }
    pub fn format(&self) -> DecoderFormat {
        self.format
    }
    /// Unknown STREAMINFO totals are never inferred from arbitrary tail headers.
    /// Continuous decoding from the origin establishes a total only at actual EOF.
    pub fn total_frames_known(&self) -> bool {
        self.total_known
    }
    pub fn position(&self) -> u64 {
        self.position
    }
    pub fn work(&self) -> DecoderWork {
        self.native.source.work
    }
    /// Fills complete interleaved source frames. Zero means actual codec EOF;
    /// failures/cancellation are distinct. On Err, discard the whole output.
    pub fn read(&mut self, out: &mut [f32]) -> Result<usize, DecoderError> {
        let result = self.read_inner(out);
        if result.is_err() {
            self.clear_saved();
            if self.flac_saved.is_some() {
                self.unref_frame();
            }
            self.failed = true;
        }
        result
    }
    fn read_inner(&mut self, out: &mut [f32]) -> Result<usize, DecoderError> {
        check_cancel(&self.native.source.cancel)?;
        if self.failed {
            return Err(DecoderError::Invalid("decoder failed; reopen required"));
        }
        if self.flac_preparation.is_some() {
            return Err(DecoderError::Invalid("seek preparation in progress"));
        }
        let channels = usize::from(self.format.channels);
        if out.is_empty() || !out.len().is_multiple_of(channels) {
            return Err(DecoderError::Invalid("output must hold complete frames"));
        }
        let wanted = out.len() / channels;
        let mut filled = 0;
        while filled < wanted {
            check_cancel(&self.native.source.cancel)?;
            if self.frame_offset == self.frame.samples() && !self.next_frame()? {
                break;
            }
            let count = (wanted - filled).min(self.frame.samples() - self.frame_offset);
            self.convert(
                self.frame_offset,
                count,
                &mut out[filled * channels..(filled + count) * channels],
            )?;
            self.frame_offset += count;
            self.position += count as u64;
            filled += count;
        }
        check_cancel(&self.native.source.cancel)?;
        Ok(filled)
    }
    /// One cooperative prefix step: at most 256 physical frames and less than
    /// 1 MiB plus one 4 MiB frame of syntax traversal, with 32 KiB reads. Does
    /// not seek PCM, change played position or discover duration. While a FLAC
    /// preparation is retained, finish it with seek_frame; read is unavailable.
    /// Progress publication belongs to the caller's source/request fence.
    pub fn prepare_seek_step(&mut self, target: u64) -> Result<SeekPreparation, DecoderError> {
        self.clear_saved();
        let result = (|| {
            check_cancel(&self.native.source.cancel)?;
            if self.failed {
                return Err(DecoderError::Invalid("decoder failed; reopen required"));
            }
            if self.total_known && target > self.format.total_frames {
                return Err(DecoderError::Invalid("seek outside source duration"));
            }
            let progress = if self.native.source.projection.format == c"flac" {
                self.checked_flac_prepare_step(target)?
            } else {
                SeekPreparation {
                    target_frame: target,
                    scanned_audio_bytes: 0,
                    verified_prefix_bytes: 0,
                    newly_verified_bytes: 0,
                    audio_bytes: self.native.source.projection.audio_len,
                    ready: true,
                }
            };
            #[cfg(test)]
            if let Some(gate) = self.native.source.preparation_result_gate.take() {
                gate.pass();
            }
            check_cancel(&self.native.source.cancel)?;
            Ok(progress)
        })();
        self.native.source.read_phase = ReadPhase::Playback;
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    /// Runs preparation on this existing owning worker, then capped local
    /// positioning/native validation. Callers must not invoke this on UI/render
    /// or block their control owner behind it; the shared cancel flag remains
    /// observable between prefix chunks and around native work.
    pub fn seek_frame(&mut self, target: u64) -> Result<(), DecoderError> {
        let result = (|| {
            if self.native.source.projection.format == c"flac" {
                while !self.prepare_seek_step(target)?.ready {}
                #[cfg(test)]
                let limit = self
                    .native
                    .source
                    .local_seek_limit_override
                    .unwrap_or(MAX_SEEK_SEARCH_BYTES);
                #[cfg(not(test))]
                let limit = MAX_SEEK_SEARCH_BYTES;
                self.native.source.seek_read_limit = Some(
                    self.native
                        .source
                        .work
                        .io
                        .total()
                        .issued_bytes
                        .checked_add(limit)
                        .ok_or(DecoderError::Limit("FLAC seek accounting"))?,
                );
                self.native.source.seek_trial_limit = Some(
                    self.native
                        .source
                        .work
                        .validation_attempts
                        .checked_add(MAX_SEEK_PROBES as u64)
                        .ok_or(DecoderError::Limit("FLAC seek trial accounting"))?,
                );
            }
            self.native.source.read_phase = ReadPhase::LocalSeek;
            self.seek_inner(target)?;
            #[cfg(test)]
            if let Some(gate) = self.native.source.seek_result_gate.take() {
                gate.pass();
            }
            check_cancel(&self.native.source.cancel)
        })();
        self.native.source.seek_read_limit = None;
        self.native.source.seek_trial_limit = None;
        self.native.source.prefix_read_limit = None;
        self.native.source.read_phase = ReadPhase::Playback;
        self.flac_preparation = None;
        self.flac_seek_guard = false;
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn seek_inner(&mut self, target: u64) -> Result<(), DecoderError> {
        check_cancel(&self.native.source.cancel)?;
        // A failed FLAC operation may have extended only part of the physical
        // proof. Never recover that owner through a seek using its checkpoints.
        // Preserve the existing WAV caller-error recovery behavior.
        if self.failed && self.native.source.projection.format == c"flac" {
            return Err(DecoderError::Invalid("decoder failed; reopen required"));
        }
        if self.total_known && target > self.format.total_frames {
            return Err(DecoderError::Invalid("seek outside source duration"));
        }
        // Unreference caller-held data before native demux/parser flush. All
        // operations remain on this owner; no old packet/frame can survive.
        self.unref_frame();
        self.unref_packet();
        self.packet_pending = false;
        self.input_eof = false;
        self.drain_sent = false;
        self.decoder_eof = false;
        self.failed = false;
        self.flac_pending = None;
        self.flac_queued = None;
        self.flac_seek_guard = false;
        self.flac_strategy = None;
        self.frame_offset = 0;
        self.native.source.operation_bytes = 0;
        self.native.source.first_error = None;
        // Seeking to EOF still decodes its final containing frame and drains
        // through actual codec EOF on the next read, preserving count checks.
        let anchor = if self.total_known {
            target.min(self.format.total_frames.saturating_sub(1))
        } else {
            target.saturating_sub(1)
        };
        self.from_origin = target == 0;
        let flac = self.native.source.projection.format == c"flac";
        let status = if flac {
            let position = self.flac_seek_position(anchor)?;
            self.byte_seek(position)?;
            0
        } else {
            unsafe {
                let input = self.native.input.as_mut().unwrap().as_mut_ptr();
                let stream = *(*input).streams;
                let base = (*stream).time_base;
                if base.num != 1 || base.den != self.format.sample_rate as i32 {
                    return Err(DecoderError::Invalid("source sample timestamp base"));
                }
                // PCM WAV has constant-byte-position seeking on this same owner.
                let status = sys::av_seek_frame(input, 0, anchor as i64, sys::AVSEEK_FLAG_BACKWARD);
                sys::avcodec_flush_buffers(self.codec.as_mut().unwrap().as_mut_ptr());
                status
            }
        };
        self.native.check_source()?;
        if status < 0 {
            return Err(ffmpeg::Error::from(status).into());
        }
        self.seek_pending = Some(target);
        self.flac_seek_guard = flac;
        self.decoded_frames = 0;
        self.position = target;
        if !self.next_frame()? {
            if target == 0 && self.format.total_frames == 0 {
                self.seek_pending = None;
                return Ok(());
            }
            return Err(DecoderError::Invalid("source ended before seek target"));
        }
        while self.position < target {
            check_cancel(&self.native.source.cancel)?;
            if self.frame_offset == self.frame.samples() && !self.next_frame()? {
                return Err(DecoderError::Invalid("source ended before seek target"));
            }
            let count =
                (target - self.position).min((self.frame.samples() - self.frame_offset) as u64);
            self.frame_offset += count as usize;
            self.position += count;
        }
        Ok(())
    }
    fn flac_packet_anchor(&self) -> Result<flac_anchor::Anchor, DecoderError> {
        #[cfg(test)]
        self.flac_packet_checks
            .set(self.flac_packet_checks.get() + 1);
        let info = &self.native.source.projection.bytes;
        let block = u16::from_be_bytes(info[10..12].try_into().unwrap());
        flac_anchor::packet(self.packet.data().unwrap_or(&[]), self.format, block)
    }
    fn byte_seek(&mut self, position: u64) -> Result<(), DecoderError> {
        self.unref_packet();
        self.native.source.operation_bytes = 0;
        if self.native.source.projection.format == c"flac" {
            self.flac_byte = position;
            self.flac_read_cache.as_mut().unwrap().clear();
            self.codec.as_mut().unwrap().flush();
            return self.native.check_source();
        }
        let status = unsafe {
            let input = self.native.input.as_mut().unwrap().as_mut_ptr();
            let status = sys::av_seek_frame(input, 0, position as i64, sys::AVSEEK_FLAG_BYTE);
            sys::avcodec_flush_buffers(self.codec.as_mut().unwrap().as_mut_ptr());
            status
        };
        self.native.check_source()?;
        if status < 0 {
            return Err(ffmpeg::Error::from(status).into());
        }
        Ok(())
    }
    fn read_packet(&mut self) -> Result<PacketOutcome, DecoderError> {
        self.unref_packet();
        if let Some(packet) = self.flac_queued.take() {
            self.packet = packet;
            return Ok(PacketOutcome::Packet);
        }
        if self.native.source.projection.format == c"flac" {
            return self
                .checked_flac_read_packet(!self.flac_seek_guard && self.seek_pending.is_none());
        }
        self.native.source.operation_bytes = 0;
        let status = packet_read(&self.native.source.cancel, || {
            self.packet.read(self.native.input.as_mut().unwrap())
        });
        self.native.check_source()?;
        let outcome = status?;
        if outcome == PacketOutcome::Packet {
            self.native.source.work.packets_read += 1;
            if self.packet.stream() != 0
                || self.packet.size() > MAX_PACKET_BYTES
                || self.packet.is_corrupt()
            {
                return Err(DecoderError::Invalid("invalid or oversized audio packet"));
            }
        }
        Ok(outcome)
    }
    fn guard_flac_successor(&mut self, anchor: flac_anchor::Anchor) -> Result<(), DecoderError> {
        // One reference-counted native packet of lookahead on this owner. No
        // PCM is published until the local CRC-protected adjacency is checked.
        // This establishes local consistency, not whole-file authenticity.
        let current = std::mem::replace(&mut self.packet, ffmpeg::Packet::empty());
        let outcome = self.read_packet();
        let has_next = matches!(outcome.as_ref(), Ok(PacketOutcome::Packet));
        let result = match outcome {
            Ok(PacketOutcome::Packet) => self.flac_packet_anchor().and_then(|next| {
                if next.start != anchor.start + anchor.samples as u64
                    || next.variable != anchor.variable
                {
                    Err(DecoderError::Invalid(
                        "FLAC seek adjacent anchor discontinuity",
                    ))
                } else {
                    Ok(())
                }
            }),
            Ok(PacketOutcome::Eof)
                if !self.total_known
                    || anchor.start + anchor.samples as u64 == self.format.total_frames =>
            {
                Ok(())
            }
            Ok(PacketOutcome::Eof) => {
                Err(DecoderError::Invalid("FLAC seek incomplete adjacent frame"))
            }
            Err(error) => Err(error),
        };
        let next = std::mem::replace(&mut self.packet, current);
        if result.is_ok() {
            if has_next {
                self.flac_queued = Some(next);
            } else {
                self.input_eof = true;
            }
        }
        result
    }
    fn flac_seek_position(&mut self, target: u64) -> Result<u64, DecoderError> {
        self.checked_flac_seek_position(target)
    }
    fn unref_packet(&mut self) {
        self.clear_saved();
        self.flac_packet_checked = None;
        use ffmpeg::codec::packet::Mut;
        unsafe {
            sys::av_packet_unref(self.packet.as_mut_ptr());
        }
    }
    fn unref_frame(&mut self) {
        unsafe {
            sys::av_frame_unref(self.frame.as_mut_ptr());
        }
    }
    fn clear_saved(&mut self) {
        if let Some(saved) = self.flac_saved.as_mut() {
            unsafe { sys::av_frame_unref(saved.as_mut_ptr()) };
        }
    }
    fn next_frame(&mut self) -> Result<bool, DecoderError> {
        if self.decoder_eof {
            return Ok(false);
        }
        self.unref_frame();
        self.frame_offset = 0;
        loop {
            check_cancel(&self.native.source.cancel)?;
            match self.codec.as_mut().unwrap().receive_frame(&mut self.frame) {
                Ok(()) => {
                    self.native.source.work.frames_decoded += self.frame.samples() as u64;
                    let anchor = self.flac_pending.take();
                    return self.accept_frame(anchor);
                }
                Err(ffmpeg::Error::Eof) => {
                    if !self.drain_sent
                        || (self.total_known && self.decoded_frames != self.format.total_frames)
                    {
                        return Err(DecoderError::Invalid("incomplete codec EOF"));
                    }
                    if !self.total_known && self.from_origin {
                        self.format.total_frames = self.decoded_frames;
                        self.total_known = true;
                    }
                    self.decoder_eof = true;
                    return Ok(false);
                }
                Err(e) if is_again(e) => {}
                Err(e) => return Err(e.into()),
            }
            if self.packet_pending {
                #[cfg(test)]
                pcm_reuse_tests::sent();
                match self.codec.as_mut().unwrap().send_packet(&self.packet) {
                    Ok(()) => {
                        if self.native.source.projection.format == c"flac" {
                            if self.flac_pending.is_some() {
                                return Err(DecoderError::Invalid("FLAC packet produced no frame"));
                            }
                            self.flac_pending = Some(self.flac_packet_checked.take().ok_or(
                                DecoderError::Invalid("FLAC send without checked packet anchor"),
                            )?);
                        }
                        self.packet_pending = false;
                        self.unref_packet();
                    }
                    // receive-EAGAIN followed by send-EAGAIN is forbidden by
                    // the codec API; fail instead of busy-looping forever.
                    Err(e) if is_again(e) => {
                        return Err(DecoderError::Invalid("codec send/receive made no progress"));
                    }
                    Err(e) => return Err(e.into()),
                }
            } else if self.input_eof {
                if self.drain_sent {
                    return Err(DecoderError::Invalid("codec did not finish drain"));
                }
                self.codec.as_mut().unwrap().send_eof()?;
                self.drain_sent = true;
            } else {
                match self.read_packet()? {
                    PacketOutcome::Eof => {
                        self.input_eof = true;
                    }
                    PacketOutcome::Packet => {
                        if self.native.source.projection.format == c"flac" {
                            let anchor = self.flac_packet_anchor()?;
                            if self
                                .flac_strategy
                                .is_some_and(|value| value != anchor.variable)
                            {
                                return Err(DecoderError::Invalid("FLAC blocking strategy change"));
                            }
                            self.flac_strategy = Some(anchor.variable);
                            if self.flac_seek_guard {
                                self.guard_flac_successor(anchor)?;
                            }
                            self.packet.set_pts(Some(anchor.start as i64));
                            self.packet.set_dts(Some(anchor.start as i64));
                            // Only timestamps change after the payload CRC/anchor
                            // check. Keep lookahead validation unchanged and bind
                            // this anchor after it restores the current packet.
                            self.flac_packet_checked = Some(anchor);
                            if self
                                .flac_saved
                                .as_ref()
                                .is_some_and(|saved| saved.samples() != 0)
                            {
                                // Only a fresh sequential packet can carry saved
                                // PCM. Packet CRC/strategy checks above precede
                                // the common plane/continuity admission below.
                                std::mem::swap(&mut self.frame, self.flac_saved.as_mut().unwrap());
                                self.unref_packet();
                                let samples = self.frame.samples() as u64;
                                let accepted = self.accept_frame(Some(anchor))?;
                                self.native.source.work.reused_frames += samples;
                                return Ok(accepted);
                            }
                        }
                        self.packet_pending = true;
                    }
                }
            }
        }
    }
    fn validate_frame(&self) -> Result<(), DecoderError> {
        Self::check_frame(self.format, &self.frame)
    }
    fn accept_frame(&mut self, anchor: Option<flac_anchor::Anchor>) -> Result<bool, DecoderError> {
        self.validate_frame()?;
        #[cfg(test)]
        pcm_reuse_tests::observe(&self.frame, self.flac_saved.as_ref());
        let start = if self.native.source.projection.format == c"flac" {
            let expected =
                anchor.ok_or(DecoderError::Invalid("FLAC output without packet anchor"))?;
            if expected.samples != self.frame.samples()
                || self
                    .frame
                    .pts()
                    .is_some_and(|pts| u64::try_from(pts).ok() != Some(expected.start))
            {
                return Err(DecoderError::Invalid("FLAC packet/frame disagreement"));
            }
            expected.start
        } else {
            let timestamp = self.frame.pts().ok_or(DecoderError::Invalid(
                "decoded frame has no source sample timestamp",
            ))?;
            u64::try_from(timestamp)
                .map_err(|_| DecoderError::Invalid("negative source sample timestamp"))?
        };
        if let Some(target) = self.seek_pending.take() {
            if start > target {
                return Err(DecoderError::Invalid(
                    "native seek landed after source target",
                ));
            }
            if target - start > MAX_SEEK_PREROLL {
                return Err(DecoderError::Limit("native seek preroll frames"));
            }
            self.decoded_frames = start;
            self.position = start;
        } else if start != self.decoded_frames {
            return Err(DecoderError::Invalid(
                "discontinuous source sample timestamp",
            ));
        }
        self.decoded_frames += self.frame.samples() as u64;
        if self.total_known && self.decoded_frames > self.format.total_frames {
            return Err(DecoderError::Invalid(
                "decoded samples exceed admitted duration",
            ));
        }
        Ok(true)
    }
    fn check_frame(
        expected: DecoderFormat,
        audio: &ffmpeg::frame::Audio,
    ) -> Result<(), DecoderError> {
        if audio.rate() != expected.sample_rate || audio.channels() != expected.channels {
            return Err(DecoderError::Invalid("midstream source format change"));
        }
        if audio.samples() == 0 || audio.samples() > MAX_FRAME_FRAMES {
            return Err(DecoderError::Limit("decoded frame count"));
        }
        let format = audio.format();
        let bytes = match format {
            ffmpeg::format::Sample::U8(_) => 1,
            ffmpeg::format::Sample::I16(_) => 2,
            ffmpeg::format::Sample::I32(_) | ffmpeg::format::Sample::F32(_) => 4,
            ffmpeg::format::Sample::F64(_) => 8,
            _ => return Err(DecoderError::Unsupported("native PCM format")),
        };
        let channels = usize::from(expected.channels);
        let total = audio.samples() * channels * bytes;
        if total > MAX_FRAME_BYTES {
            return Err(DecoderError::Limit("decoded frame bytes"));
        }
        let planes = if format.is_planar() { channels } else { 1 };
        // Use extended_data with exact logical lengths. ffmpeg-next's data()
        // assumes all planar linesize[] entries exist, unsafe above 8 channels.
        unsafe {
            let frame = audio.as_ptr();
            if (*frame).extended_data.is_null() || (*frame).linesize[0] < (total / planes) as i32 {
                return Err(DecoderError::Invalid("native PCM plane extent"));
            }
            for plane in 0..planes {
                if (*(*frame).extended_data.add(plane)).is_null() {
                    return Err(DecoderError::Invalid("native PCM plane"));
                }
            }
        }
        Ok(())
    }
    fn convert(&self, start: usize, count: usize, out: &mut [f32]) -> Result<(), DecoderError> {
        let channels = usize::from(self.format.channels);
        let format = self.frame.format();
        for frame in 0..count {
            for channel in 0..channels {
                let (plane, index) = if format.is_planar() {
                    (channel, start + frame)
                } else {
                    (0, (start + frame) * channels + channel)
                };
                let value = unsafe {
                    let data = *(*self.frame.as_ptr()).extended_data.add(plane);
                    match format {
                        ffmpeg::format::Sample::U8(_) => {
                            (f32::from(*data.add(index)) - 128.0) / 128.0
                        }
                        ffmpeg::format::Sample::I16(_) => {
                            f32::from(ptr::read_unaligned(data.cast::<i16>().add(index))) / 32768.0
                        }
                        ffmpeg::format::Sample::I32(_) => {
                            let mut sample = ptr::read_unaligned(data.cast::<i32>().add(index));
                            if self.format.bits_per_sample == 24 {
                                // Extensible valid24-in32 stores the valid
                                // integer left aligned; unused low bits do not
                                // become an extra precision or gain component.
                                sample &= !255;
                            }
                            (f64::from(sample) / 2_147_483_648.0) as f32
                        }
                        ffmpeg::format::Sample::F32(_) => {
                            ptr::read_unaligned(data.cast::<f32>().add(index))
                        }
                        ffmpeg::format::Sample::F64(_) => {
                            ptr::read_unaligned(data.cast::<f64>().add(index)) as f32
                        }
                        _ => return Err(DecoderError::Unsupported("native PCM conversion")),
                    }
                };
                if !value.is_finite() {
                    return Err(DecoderError::Invalid("nonfinite PCM sample"));
                }
                out[frame * channels + channel] = value;
            }
        }
        Ok(())
    }
}
fn is_again(error: ffmpeg::Error) -> bool {
    matches!(error, ffmpeg::Error::Other { errno: 11 })
}
#[derive(Debug, PartialEq, Eq)]
enum PacketOutcome {
    Packet,
    Eof,
}
fn packet_read(
    cancel: &AtomicBool,
    mut read: impl FnMut() -> Result<(), ffmpeg::Error>,
) -> Result<PacketOutcome, DecoderError> {
    let deadline = Instant::now() + Duration::from_millis(100);
    loop {
        check_cancel(cancel)?;
        match read() {
            Ok(()) => return Ok(PacketOutcome::Packet),
            Err(ffmpeg::Error::Eof) => return Ok(PacketOutcome::Eof),
            Err(ffmpeg::Error::Exit) if cancel.load(Ordering::Acquire) => {
                return Err(DecoderError::Canceled);
            }
            Err(e) if is_again(e) => {
                if Instant::now() >= deadline {
                    return Err(DecoderError::Limit("packet retry deadline"));
                }
                // A bounded 2ms retry wait rechecks the shared cancel flag. It
                // creates no detached timer/thread and has no unbounded sleep.
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

#[cfg(test)]
#[path = "decoder_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "seek_tests.rs"]
mod seek_tests;

#[cfg(test)]
#[path = "flac_seek_tests.rs"]
mod flac_seek_tests;

#[cfg(test)]
#[path = "flac_varied_tests.rs"]
mod flac_varied_tests;

#[cfg(test)]
#[path = "decoder_correctness_tests.rs"]
mod correctness_tests;

#[cfg(test)]
#[path = "flac_prepare_tests.rs"]
mod preparation_tests;

#[cfg(test)]
#[path = "../../dev/tests/flac_pcm_reuse.rs"]
mod pcm_reuse_tests;

#[cfg(test)]
#[path = "../../dev/tests/flac_avio_reads.rs"]
mod flac_read_reduction_tests;
