//! Independent decode-side foundation. Application integration is a separate gate.
//! No application, device, database, resampler, tag parser, or filesystem opener.
mod admission;
mod bridge;
mod expanded;
pub use bridge::*;
mod capability;
mod contract;
mod mp3_crc;
#[cfg(test)]
#[path = "../../../dev/tests/support/decoder_mp3_crc_known_answers_20261102.rs"]
mod mp3_crc_known_answers;
mod owner;
mod packets;
pub mod resources;
#[cfg(test)]
#[path = "../../../dev/tests/support/decoder_rf64_sizes_20261102.rs"]
mod rf64_size_tests;
mod rf64_sizes;
mod source;
pub mod source_envelope;
#[cfg(test)]
#[path = "../../../dev/tests/decoder_source_envelope_20261102.rs"]
mod source_envelope_tests;
#[cfg(test)]
#[path = "../../../dev/tests/decoder_wave_roles_20261102.rs"]
mod wave_role_tests;
pub use capability::*;
pub use contract::*;

// Shared finite numerical envelope. Codec-specific grammar/rate restrictions
// remain at their original parser/selection boundaries (including MPEG MP3).
const MIN_SOURCE_SAMPLE_RATE: u32 = 7350;
const MAX_SOURCE_SAMPLE_RATE: u32 = 384000;
fn source_rate_supported(rate: u32) -> bool {
    (MIN_SOURCE_SAMPLE_RATE..=MAX_SOURCE_SAMPLE_RATE).contains(&rate)
}

use source::SharedMeter;
use symphonia::core::{
    audio::{Channels, GenericAudioBufferRef},
    codecs::audio::well_known::{
        CODEC_ID_PCM_F32LE, CODEC_ID_PCM_F64LE, CODEC_ID_PCM_S16LE, CODEC_ID_PCM_S24LE,
        CODEC_ID_PCM_S32LE, CODEC_ID_PCM_U8,
    },
    codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions},
    formats::{FormatOptions, probe::Hint},
    io::MediaSourceStream,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Work {
    pub source_view_bytes: u64,
    pub largest_source_read: usize,
    pub packets: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeekReceipt {
    pub requested_frame: u64,
    pub anchor_frame: u64,
    pub discarded_frames: u64,
    pub segment: Segment,
}

/// A single owning worker uses this object serially. Cancellation may be requested
/// elsewhere; destruction must remain on the owner after any read completes.
pub(crate) struct PcmDecoder {
    format: packets::PacketSource,
    decoder: Option<Box<dyn AudioDecoder>>,
    params: AudioCodecParameters,
    spec: StreamSpec,
    identity: SourceIdentity,
    cancel: Cancellation,
    meter: SharedMeter,
    segment: Segment,
    cursor: u64,
    next_packet_frame: u64,
    pending_start: u64,
    pending_offset: usize,
    pending_frames: usize,
    packets: u64,
    failed: bool,
    end: Option<End>,
    whole_stream: bool,
    observed_total: Option<u64>,
}
impl PcmDecoder {
    /// Recognize content, apply the capability fence, then construct the admitted
    /// PCM decoder. No native FLAC decoder or optional FFmpeg loader is invoked.
    pub fn open(
        source: Box<dyn AdmittedSource>,
        cancel: Cancellation,
        segment: Segment,
    ) -> Result<Self> {
        let (view, identity, spec) = admission::admit(source, cancel.clone())?;
        decode_capability(spec.container).require_local_decoder()?;
        let meter = view.meter.clone();
        meter.lock().expect("private meter").remaining = MAX_HEADER_BYTES;
        let (format, params) = if spec.container == Container::Rf64 || spec.channels > 8 {
            let result = packets::pcm(view, &spec);
            source::complete(&meter, &cancel, result)?
        } else {
            let stream = MediaSourceStream::new(Box::new(view), Default::default());
            let probe = symphonia::default::get_probe().probe(
                &Hint::new(),
                stream,
                FormatOptions::default(),
                Default::default(),
            );
            let format = source::complete(&meter, &cancel, probe.map_err(Error::Backend))?;
            if format.tracks().len() != 1 {
                return Err(Error::Unsupported("expected one PCM WAV stream"));
            }
            let track = &format.tracks()[0];
            if track.id != 0
                || track.start_ts.get() != 0
                || track.delay.is_some_and(|n| n != 0)
                || track.padding.is_some_and(|n| n != 0)
            {
                return Err(Error::Unsupported("lossless presentation timeline"));
            }
            let tb = track
                .time_base
                .ok_or(Error::Invalid("missing source timebase"))?;
            if u64::from(tb.numer.get()) * u64::from(spec.sample_rate) != u64::from(tb.denom.get())
            {
                return Err(Error::Unsupported("non-sample FLAC/WAV timebase"));
            }
            let params = track
                .codec_params
                .as_ref()
                .and_then(|p| p.audio())
                .ok_or(Error::Unsupported("audio stream parameters"))?
                .clone();
            if params.sample_rate != Some(spec.sample_rate)
                || channel_mask(params.channels.as_ref()) != Some(spec.channel_mask)
            {
                return Err(Error::ConfigurationChanged);
            }
            (packets::PacketSource::Symphonia(format), params)
        };
        let decoder = make_decoder(&params, true)?;
        Ok(Self {
            format,
            decoder: Some(decoder),
            params,
            spec,
            identity,
            cancel,
            meter,
            segment,
            cursor: 0,
            next_packet_frame: 0,
            pending_start: 0,
            pending_offset: 0,
            pending_frames: 0,
            packets: 0,
            failed: false,
            end: None,
            whole_stream: true,
            observed_total: None,
        })
    }
    pub fn spec(&self) -> &StreamSpec {
        &self.spec
    }
    pub fn identity(&self) -> &SourceIdentity {
        &self.identity
    }
    pub fn segment(&self) -> Segment {
        self.segment
    }
    /// Produced presentation position, never a device-consumed position.
    pub fn position(&self) -> u64 {
        self.cursor
    }
    /// Set only at natural presentation EOF. Declarations remain separate.
    pub fn observed_total(&self) -> Option<u64> {
        self.observed_total
    }
    pub fn work(&self) -> Work {
        let m = self.meter.lock().expect("private meter");
        Work {
            source_view_bytes: m.bytes,
            largest_source_read: m.max_read,
            packets: self.packets,
        }
    }
    fn check(&self, expected: Segment) -> Result<()> {
        if expected != self.segment {
            return Err(Error::StaleGeneration);
        }
        if self.failed {
            return Err(Error::Failed);
        }
        if self.cancel.is_requested() {
            return Err(Error::Canceled);
        }
        Ok(())
    }
    fn budget(&self, bytes: u64) {
        self.meter.lock().expect("private meter").remaining = bytes;
    }
    fn fault(&self) -> Result<()> {
        source::complete(&self.meter, &self.cancel, Ok(()))
    }
    /// Copies only into caller storage. No decoder-owned borrow escapes a call.
    /// Stale generations and bad output shape do not touch the source or cursor.
    pub fn read(&mut self, expected: Segment, output: Output<'_>) -> Result<Read> {
        self.check(expected)?;
        self.read_as(expected, output, self.spec.native.representation())
    }
    pub(crate) fn read_as(
        &mut self,
        expected: Segment,
        mut output: Output<'_>,
        representation: Representation,
    ) -> Result<Read> {
        self.check(expected)?;
        bridge::validate_output(&output, representation, self.spec.channels)?;
        let (_, samples) = output.shape();
        let result = self.read_inner(&mut output, samples / self.spec.channels);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn read_inner(&mut self, output: &mut Output<'_>, capacity: usize) -> Result<Read> {
        if let Some(end) = &self.end {
            return Ok(Read::End(end.clone()));
        }
        if self.pending_offset == self.pending_frames {
            self.budget(MAX_PACKET_BYTES as u64 + 2 * MAX_READ_BYTES as u64);
            if !self.fill()? {
                return Ok(Read::End(self.end.clone().expect("EOF recorded")));
            }
        }
        let count = capacity.min(self.pending_frames - self.pending_offset);
        let start = self.cursor;
        if self.pending_start + self.pending_offset as u64 != start {
            return Err(Error::Invalid("presentation continuity"));
        }
        let buf = self.decoder.as_ref().ok_or(Error::Failed)?.last_decoded();
        let slice = buf.slice(self.pending_offset..self.pending_offset + count);
        let samples = count * self.spec.channels;
        bridge::copy(slice, self.spec.native, output, samples)?;
        self.fault()?;
        self.pending_offset += count;
        self.cursor += count as u64;
        Ok(Read::Chunk(PresentationChunk {
            segment: self.segment,
            stream_id: self.spec.stream_id,
            spec_revision: self.spec.revision,
            start_frame: start,
            frames: count,
        }))
    }
    fn with_native<R>(
        &mut self,
        expected: Segment,
        capacity: usize,
        scratch: &mut Vec<i32>,
        f: impl for<'a> FnOnce(NativeInput<'a>) -> R,
    ) -> Result<NativeRead<R>> {
        self.check(expected)?;
        if capacity == 0 || capacity > MAX_OUTPUT_FRAMES {
            return Err(Error::WrongOutput);
        }
        let capacity = capacity.min(MAX_NATIVE_SAMPLES / self.spec.channels);
        let result = self.native_inner(capacity, scratch, f);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn native_inner<R>(
        &mut self,
        capacity: usize,
        scratch: &mut Vec<i32>,
        f: impl for<'a> FnOnce(NativeInput<'a>) -> R,
    ) -> Result<NativeRead<R>> {
        if let Some(end) = &self.end {
            return Ok(NativeRead::End(end.clone()));
        }
        if self.pending_offset == self.pending_frames {
            self.budget(MAX_PACKET_BYTES as u64 + 2 * MAX_READ_BYTES as u64);
            if !self.fill()? {
                return Ok(NativeRead::End(self.end.clone().expect("EOF")));
            }
        }
        let count = capacity.min(self.pending_frames - self.pending_offset);
        if self.pending_start + self.pending_offset as u64 != self.cursor {
            return Err(Error::Invalid("presentation continuity"));
        }
        let chunk = PresentationChunk {
            segment: self.segment,
            stream_id: self.spec.stream_id,
            spec_revision: self.spec.revision,
            start_frame: self.cursor,
            frames: count,
        };
        self.fault()?;
        let buf = self.decoder.as_ref().ok_or(Error::Failed)?.last_decoded();
        let value = bridge::lend(
            buf.slice(self.pending_offset..self.pending_offset + count),
            self.spec.native,
            scratch,
            &chunk,
            f,
        )?;
        self.fault()?;
        self.pending_offset += count;
        self.cursor += count as u64;
        Ok(NativeRead::Chunk { chunk, value })
    }
    fn fill(&mut self) -> Result<bool> {
        self.fault()?;
        if self.spec.declared_frames == Some(self.next_packet_frame) {
            self.finish()?;
            return Ok(false);
        }
        let result = self.format.next();
        // The original source fault wins over a backend-level read error.
        let Some(packet) = source::complete(&self.meter, &self.cancel, result)? else {
            self.finish()?;
            return Ok(false);
        };
        if packet.track_id != self.spec.stream_id || packet.data.len() > MAX_PACKET_BYTES {
            return Err(Error::Limit("packet identity/bytes"));
        }
        if packet.pts.get() < 0
            || packet.pts.get() as u64 != self.next_packet_frame
            || packet.dur.get() == 0
            || packet.dur.get() > MAX_FRAME_FRAMES as u64
            || packet.trim_start.get() != 0
            || packet.trim_end.get() != 0
        {
            return Err(Error::Invalid("lossless packet timeline/trim"));
        }
        let decoded = self
            .decoder
            .as_mut()
            .ok_or(Error::Failed)?
            .decode(&packet)
            .map_err(Error::Backend)?;
        if decoded.spec().rate() != self.spec.sample_rate
            || channel_mask(Some(decoded.spec().channels())) != Some(self.spec.channel_mask)
        {
            return Err(Error::ConfigurationChanged);
        }
        let correct = matches!(
            (&self.spec.native, &decoded),
            (
                NativeEncoding::Integer { .. },
                GenericAudioBufferRef::U8(_)
                    | GenericAudioBufferRef::S16(_)
                    | GenericAudioBufferRef::S24(_)
                    | GenericAudioBufferRef::S32(_)
            ) | (NativeEncoding::F32, GenericAudioBufferRef::F32(_))
                | (NativeEncoding::F64, GenericAudioBufferRef::F64(_))
        );
        if !correct {
            return Err(Error::ConfigurationChanged);
        }
        let frames = decoded.frames();
        if frames == 0 || frames > MAX_FRAME_FRAMES || frames as u64 != packet.dur.get() {
            return Err(Error::Invalid("decoded lossless frame count"));
        }
        self.pending_start = self.next_packet_frame;
        self.next_packet_frame = self
            .next_packet_frame
            .checked_add(frames as u64)
            .ok_or(Error::Limit("presentation position"))?;
        if self
            .spec
            .declared_frames
            .is_some_and(|n| self.next_packet_frame > n)
        {
            return Err(Error::Invalid("decoded past declared extent"));
        }
        self.pending_frames = frames;
        self.pending_offset = 0;
        self.packets += 1;
        Ok(true)
    }
    fn finish(&mut self) -> Result<()> {
        if self
            .spec
            .declared_frames
            .is_some_and(|n| n != self.next_packet_frame)
        {
            return Err(Error::Invalid("truncated declared presentation extent"));
        }
        let final_result = self.decoder.as_mut().ok_or(Error::Failed)?.finalize();
        if final_result.verify_ok == Some(false) {
            return Err(Error::Invalid("decoder final verification failed"));
        }
        let verification = if !self.whole_stream {
            Verification::NotWholeStreamAfterSeek
        } else if final_result.verify_ok == Some(true) {
            Verification::Verified
        } else {
            Verification::Unavailable
        };
        if self
            .observed_total
            .is_some_and(|n| n != self.next_packet_frame)
        {
            return Err(Error::Invalid("changed EOF extent"));
        }
        self.observed_total = Some(self.next_packet_frame);
        self.end = Some(End {
            segment: self.segment,
            observed_frames: self.next_packet_frame,
            verification,
        });
        Ok(())
    }
    /// Accurate seek is resolved eagerly through codec preroll/discard. Failure
    /// poisons this owner; caller retains its last consumed cursor externally.
    /// A new generation must be strictly newer, preserving the source/segment.
    pub fn seek(
        &mut self,
        expected: Segment,
        target: u64,
        new_generation: u64,
    ) -> Result<SeekReceipt> {
        self.check(expected)?;
        if new_generation <= self.segment.decode_generation {
            return Err(Error::StaleGeneration);
        }
        if target > i64::MAX as u64
            || self
                .spec
                .declared_frames
                .or(self.observed_total)
                .is_some_and(|n| target > n)
        {
            return Err(Error::SeekOutOfRange);
        }
        let result = self.seek_inner(target, new_generation);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn seek_inner(&mut self, target: u64, new_generation: u64) -> Result<SeekReceipt> {
        self.budget(MAX_SEEK_READ_BYTES);
        // Seek one frame before the target, then discard to it. This resolves
        // exact PCM EOF without locating a nonexistent packet or catching errors.
        let lookup = target.saturating_sub(1);
        let anchor = if self.spec.declared_frames.or(self.observed_total) == Some(0) {
            0
        } else {
            let result = self.format.seek(lookup);
            source::complete(&self.meter, &self.cancel, result)?
        };
        // Destruction completes on this worker before successor acquisition.
        owner::retire(&mut self.decoder);
        self.decoder = Some(make_decoder(&self.params, target == 0)?);
        self.whole_stream = target == 0;
        self.pending_frames = 0;
        self.pending_offset = 0;
        self.next_packet_frame = anchor;
        self.end = None;
        let mut discarded = 0u64;
        for _ in 0..8192 {
            if !self.fill()? {
                if self.next_packet_frame != target {
                    return Err(Error::SeekOutOfRange);
                }
                break;
            }
            let end = self.next_packet_frame;
            if end >= target {
                self.pending_offset = (target - self.pending_start) as usize;
                discarded += self.pending_offset as u64;
                break;
            }
            discarded += self.pending_frames as u64;
            self.pending_offset = self.pending_frames;
            if discarded > 8 * 1024 * 1024 {
                return Err(Error::Limit("seek preroll frames"));
            }
        }
        if self.next_packet_frame < target {
            return Err(Error::Limit("seek packet budget"));
        }
        self.cursor = target;
        self.segment.decode_generation = new_generation;
        if let Some(end) = &mut self.end {
            end.segment = self.segment;
        }
        self.fault()?;
        Ok(SeekReceipt {
            requested_frame: target,
            anchor_frame: anchor,
            discarded_frames: discarded,
            segment: self.segment,
        })
    }
}

fn channel_mask(channels: Option<&Channels>) -> Option<u32> {
    match channels {
        Some(Channels::Positioned(p)) => u32::try_from(p.bits()).ok(),
        _ => None,
    }
}
fn make_decoder(params: &AudioCodecParameters, verify: bool) -> Result<Box<dyn AudioDecoder>> {
    // Defense in depth against later Cargo feature unification or registry
    // expansion: this production factory constructs only the admitted PCM set.
    if !matches!(
        params.codec,
        CODEC_ID_PCM_U8
            | CODEC_ID_PCM_S16LE
            | CODEC_ID_PCM_S24LE
            | CODEC_ID_PCM_S32LE
            | CODEC_ID_PCM_F32LE
            | CODEC_ID_PCM_F64LE
    ) {
        return Err(Error::Unsupported(
            "production decoder factory admits only PCM WAV/RF64",
        ));
    }
    owner::acquire(|| {
        symphonia::default::get_codecs()
            .make_audio_decoder(
                params,
                &AudioDecoderOptions::default().gapless(true).verify(verify),
            )
            .map_err(Error::Backend)
    })
}

/// Bounded content recognition and technical facts, including an explicit
/// unavailable capability for native FLAC. Vorbis capability additionally
/// constructs and drops its admitted provisional codec before facts escape.
/// The lease is consumed/retired; later decode must re-admit the source and
/// recompute policy, never trust a caller-supplied or stale probe as authority.
pub fn probe(source: Box<dyn AdmittedSource>, cancel: Cancellation) -> Result<ProbeResult> {
    let (is_expanded, source) = expanded::sniff(source, &cancel)?;
    if is_expanded {
        return expanded::probe(source, cancel);
    }
    let (_view, identity, stream) = admission::admit(source, cancel)?;
    let decode_capability = decode_capability(stream.container);
    Ok(ProbeResult {
        identity,
        stream,
        capability_revision: CAPABILITY_REVISION,
        decode_capability,
        text_metadata: MetadataAvailability::NotProvidedByDecoder,
    })
}
impl DecodeSession for PcmDecoder {
    fn spec(&self) -> &StreamSpec {
        PcmDecoder::spec(self)
    }
    fn identity(&self) -> &SourceIdentity {
        PcmDecoder::identity(self)
    }
    fn segment(&self) -> Segment {
        PcmDecoder::segment(self)
    }
    fn position(&self) -> u64 {
        PcmDecoder::position(self)
    }
    fn read(&mut self, expected: Segment, output: Output<'_>) -> Result<Read> {
        PcmDecoder::read(self, expected, output)
    }
    fn seek(&mut self, expected: Segment, target: u64, new_generation: u64) -> Result<SeekReceipt> {
        PcmDecoder::seek(self, expected, target, new_generation)
    }
}

/// Content-selected decoder owner. No path, extension hint or fallback callback.
pub struct Decoder {
    inner: Inner,
    native_scratch: Vec<i32>,
}
// The original source-bound constructor receipt remains in the real decoder
// owner. Its exact inline layout is exported for admission; adding an implicit
// boxed owner here would require another fallible allocation/lifetime contract.
#[allow(clippy::large_enum_variant)]
enum Inner {
    Pcm(PcmDecoder),
    Expanded(expanded::Expanded),
}
impl Decoder {
    pub fn open(
        source: Box<dyn AdmittedSource>,
        cancel: Cancellation,
        segment: Segment,
    ) -> Result<Self> {
        Self::open_with_vorbis_budget(
            source,
            cancel,
            segment,
            resources::VorbisBudget::DynamicExistingFences,
        )
    }
    /// Same original-source open, with an optional stricter Vorbis requested-
    /// allocator-byte budget. Other selected codec contracts stay independent.
    pub fn open_with_vorbis_budget(
        source: Box<dyn AdmittedSource>,
        cancel: Cancellation,
        segment: Segment,
        budget: resources::VorbisBudget,
    ) -> Result<Self> {
        let (magic, source) = expanded::sniff(source, &cancel)?;
        let inner = if magic {
            Inner::Expanded(expanded::Expanded::open_with_budget(
                source, cancel, segment, budget,
            )?)
        } else {
            Inner::Pcm(PcmDecoder::open(source, cancel, segment)?)
        };
        Ok(Self {
            inner,
            native_scratch: Vec::new(),
        })
    }
    pub fn vorbis_resources(&self) -> Option<resources::VorbisResourceView<'_>> {
        match &self.inner {
            Inner::Expanded(d) => d.vorbis_resources(),
            Inner::Pcm(_) => None,
        }
    }
    pub fn spec(&self) -> &StreamSpec {
        match &self.inner {
            Inner::Pcm(d) => d.spec(),
            Inner::Expanded(d) => &d.spec,
        }
    }
    pub fn identity(&self) -> &SourceIdentity {
        match &self.inner {
            Inner::Pcm(d) => d.identity(),
            Inner::Expanded(d) => &d.identity,
        }
    }
    pub fn segment(&self) -> Segment {
        match &self.inner {
            Inner::Pcm(d) => d.segment(),
            Inner::Expanded(d) => d.segment,
        }
    }
    pub fn position(&self) -> u64 {
        match &self.inner {
            Inner::Pcm(d) => d.position(),
            Inner::Expanded(d) => d.cursor,
        }
    }
    pub fn observed_total(&self) -> Option<u64> {
        match &self.inner {
            Inner::Pcm(d) => d.observed_total(),
            Inner::Expanded(d) => d.observed,
        }
    }
    pub fn work(&self) -> Work {
        match &self.inner {
            Inner::Pcm(d) => d.work(),
            Inner::Expanded(d) => d.work(),
        }
    }
    pub fn read(&mut self, expected: Segment, output: Output<'_>) -> Result<Read> {
        let repr = self.spec().native.representation();
        self.read_as(expected, output, repr)
    }
    /// Validates the policy and destination before I/O. Source/native facts never
    /// change when a caller requests a different normalization destination.
    pub fn read_precision(
        &mut self,
        expected: Segment,
        policy: Precision,
        output: Output<'_>,
    ) -> Result<Read> {
        let repr = policy.select(self.spec().native);
        self.read_as(expected, output, repr)
    }
    fn read_as(
        &mut self,
        expected: Segment,
        output: Output<'_>,
        repr: Representation,
    ) -> Result<Read> {
        match &mut self.inner {
            Inner::Pcm(d) => d.read_as(expected, output, repr),
            Inner::Expanded(d) => d.read(expected, output, repr),
        }
    }
    /// Lends decoder-owned PCM only during the callback. The higher-ranked
    /// lifetime prevents returning/storing a PCM borrow across read/seek/drop.
    /// Callback results (including processing errors) are returned as value;
    /// a consumer error must retire the session, never replay the advanced span.
    ///
    /// PCM cannot escape the callback:
    /// ```compile_fail
    /// use kouphonic_decoder_core::{Decoder, NativePcm};
    /// fn escape(d: &mut Decoder) {
    ///     let _borrow = d.with_native(d.segment(), 1, |input| {
    ///         match input.samples { NativePcm::I32(v) => v, _ => &[] }
    ///     });
    /// }
    /// ```
    /// The owner cannot seek while a native span is borrowed:
    /// ```compile_fail
    /// use kouphonic_decoder_core::Decoder;
    /// fn concurrent_seek(d: &mut Decoder) {
    ///     d.with_native(d.segment(), 1, |_| d.seek(d.segment(), 0, 99));
    /// }
    /// ```
    pub fn with_native<R>(
        &mut self,
        expected: Segment,
        capacity: usize,
        f: impl for<'a> FnOnce(NativeInput<'a>) -> R,
    ) -> Result<NativeRead<R>> {
        match &mut self.inner {
            Inner::Pcm(d) => d.with_native(expected, capacity, &mut self.native_scratch, f),
            Inner::Expanded(d) => d.with_native(expected, capacity, &mut self.native_scratch, f),
        }
    }
    pub fn seek(&mut self, expected: Segment, target: u64, generation: u64) -> Result<SeekReceipt> {
        match &mut self.inner {
            Inner::Pcm(d) => d.seek(expected, target, generation),
            Inner::Expanded(d) => d.seek(expected, target, generation),
        }
    }
}
impl DecodeSession for Decoder {
    fn spec(&self) -> &StreamSpec {
        self.spec()
    }
    fn identity(&self) -> &SourceIdentity {
        self.identity()
    }
    fn segment(&self) -> Segment {
        self.segment()
    }
    fn position(&self) -> u64 {
        self.position()
    }
    fn read(&mut self, expected: Segment, output: Output<'_>) -> Result<Read> {
        self.read(expected, output)
    }
    fn read_precision(
        &mut self,
        expected: Segment,
        policy: Precision,
        output: Output<'_>,
    ) -> Result<Read> {
        Decoder::read_precision(self, expected, policy, output)
    }
    fn seek(&mut self, expected: Segment, target: u64, generation: u64) -> Result<SeekReceipt> {
        self.seek(expected, target, generation)
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/decoder_ogg_continuation_20261102.rs"]
mod ogg_continuation_r40;

#[cfg(test)]
#[path = "../../../dev/tests/support/decoder_core_rate_floor_20261102.rs"]
mod rate_floor_tests;
