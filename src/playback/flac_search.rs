//! Physical FLAC traversal. FFmpeg remains the sole audio decoder.
use super::*;

#[derive(Clone, Copy)]
struct Envelope {
    byte: u64,
    end: u64,
    anchor: flac_anchor::Anchor,
}
impl Envelope {
    fn sample_end(self) -> u64 {
        self.anchor.start + self.anchor.samples as u64
    }
    fn contains(self, sample: u64) -> bool {
        self.anchor.start <= sample && sample < self.sample_end()
    }
}

const CHECKPOINTS: usize = 256;
const PREPARATION_STEP_FRAMES: usize = 256;
const PREPARATION_STEP_BYTES: u64 = 1024 * 1024;

// Counts this window's explicit native resets only, not decoder seek resets.
#[cfg(test)]
thread_local! {
    static VALIDATION_FLUSHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Fixed scalar progress for the owning worker. Byte counts refer to the
/// admitted encoded audio extent, never estimated time or discovered duration.
/// Callers must fence publication with their source/request generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeekPreparation {
    pub target_frame: u64,
    pub scanned_audio_bytes: u64,
    pub verified_prefix_bytes: u64,
    pub newly_verified_bytes: u64,
    pub audio_bytes: u64,
    pub ready: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Preparation {
    target: u64,
    sample: u64,
    byte: u64,
    initial_sample: u64,
    initial_verified: u64,
    previous: Option<Envelope>,
    selected_byte: Option<u64>,
}

/// Physical extents proven by continuous traversal from the admitted origin.
/// Valid only on this decoder's still-owned, write/delete-denying file handle.
/// A fixed array covers byte buckets; very large bucket gaps can still exceed
/// the seek budget. No on-disk seek table or cross-owner identity is trusted.
pub(super) struct Checkpoints {
    entries: [Option<Envelope>; CHECKPOINTS],
    frontier: Option<Envelope>,
    origin: u64,
    stride: u64,
}
impl Checkpoints {
    pub(super) fn new(origin: u64, audio_bytes: u64) -> Self {
        Self {
            entries: [None; CHECKPOINTS],
            frontier: None,
            origin,
            stride: audio_bytes.div_ceil(CHECKPOINTS as u64).max(1),
        }
    }
    fn record(&mut self, frame: Envelope) -> Result<(), DecoderError> {
        if let Some(frontier) = self.frontier {
            if frame.byte < frontier.end {
                // Revisiting an already proven region cannot extend its proof.
                return Ok(());
            }
            adjacent(frontier, frame)?;
        } else if frame.byte != self.origin || frame.anchor.start != 0 {
            return Err(DecoderError::Invalid("FLAC checkpoint origin"));
        }
        let bucket = ((frame.byte - self.origin) / self.stride) as usize;
        let entry = self
            .entries
            .get_mut(bucket)
            .ok_or(DecoderError::Invalid("FLAC checkpoint byte range"))?;
        if entry.is_none() {
            *entry = Some(frame);
        }
        self.frontier = Some(frame);
        Ok(())
    }
    fn before(&self, sample: u64) -> Option<Envelope> {
        self.entries
            .iter()
            .flatten()
            .chain(self.frontier.iter())
            .filter(|frame| frame.anchor.start <= sample)
            .max_by_key(|frame| frame.anchor.start)
            .copied()
    }
    fn verified_end(&self) -> u64 {
        self.frontier.map_or(self.origin, |frame| frame.end)
    }
    #[cfg(test)]
    pub(super) fn retain_origin_and_frontier_for_test(&mut self) {
        for entry in &mut self.entries {
            if entry.is_some_and(|frame| frame.byte != self.origin) {
                *entry = None;
            }
        }
    }
}

// One fixed encoded-byte window survives sequential packets. Seeking invalidates
// it; search windows and native packet/frame ownership remain separate.
pub(super) struct ReadCache {
    bytes: [u8; IO_BYTES],
    base: u64,
    start: usize,
    len: usize,
}
impl ReadCache {
    pub(super) fn new() -> Self {
        Self {
            bytes: [0; IO_BYTES],
            base: 0,
            start: 0,
            len: 0,
        }
    }
    pub(super) fn clear(&mut self) {
        self.start = 0;
        self.len = 0;
    }
}

// Only the shortened trial may reuse the reset performed before packet shrink.
// No codec call may intervene between that reset and its submission.
enum TrialStart {
    Reset,
    AlreadyReset,
}

struct Window<'a> {
    source: &'a mut Source,
    codec: &'a mut ffmpeg::decoder::Audio,
    packet: &'a mut ffmpeg::Packet,
    frame: &'a mut ffmpeg::frame::Audio,
    format: DecoderFormat,
    block: u16,
    end: u64,
    cache: &'a mut ReadCache,
    base: u64,
    cursor: usize,
    len: usize,
    trials: usize,
    keep_packet: bool,
    saved_frame: Option<&'a mut ffmpeg::frame::Audio>,
    physical_crc: Option<u32>,
    crc_cursor: usize,
}
impl<'a> Window<'a> {
    fn new(
        source: &'a mut Source,
        format: DecoderFormat,
        from: u64,
        codec: &'a mut ffmpeg::decoder::Audio,
        packet: &'a mut ffmpeg::Packet,
        frame: &'a mut ffmpeg::frame::Audio,
        cache: &'a mut ReadCache,
    ) -> Self {
        let block = u16::from_be_bytes(source.projection.bytes[10..12].try_into().unwrap());
        let end = source.len();
        // Borrow the existing payload in place. The valid unread interval is
        // separate from consumed bytes still present before the next refill.
        let (base, cursor, len) = if cache.len != 0
            && from >= cache.base + cache.start as u64
            && from <= cache.base + cache.len as u64
        {
            (cache.base, (from - cache.base) as usize, cache.len)
        } else {
            (from, 0, 0)
        };
        Self {
            source,
            codec,
            packet,
            frame,
            format,
            block,
            end,
            cache,
            base,
            cursor,
            len,
            trials: 0,
            keep_packet: false,
            saved_frame: None,
            physical_crc: None,
            crc_cursor: 0,
        }
    }
    fn reset(&mut self, position: u64) {
        if position >= self.base && position < self.base + self.len as u64 {
            self.cursor = (position - self.base) as usize;
        } else {
            self.base = position;
            self.cursor = 0;
            self.len = 0;
        }
    }
    fn fill(&mut self) -> Result<(), DecoderError> {
        let unread = self.len - self.cursor;
        let next = self.base + self.len as u64;
        if unread >= 32 || next == self.end {
            return Ok(());
        }
        check_cancel(&self.source.cancel)?;
        self.checksum_consumed();
        self.cache.bytes.copy_within(self.cursor..self.len, 0);
        self.base += self.cursor as u64;
        self.cursor = 0;
        self.crc_cursor = 0;
        self.len = unread;
        let count = (self.end - next).min((IO_BYTES - unread) as u64) as usize;
        self.source
            .read_physical(next, &mut self.cache.bytes[unread..unread + count])?;
        self.len += count;
        Ok(())
    }
    fn header(&mut self) -> Result<Option<flac_anchor::Anchor>, DecoderError> {
        self.fill()?;
        let bytes = &self.cache.bytes[self.cursor..self.len];
        if bytes.first() != Some(&255) {
            return Ok(None);
        }
        Ok(flac_anchor::header(bytes, self.format, self.block).ok())
    }
    fn trial(
        &mut self,
        anchor: flac_anchor::Anchor,
        start: TrialStart,
    ) -> Result<bool, DecoderError> {
        check_cancel(&self.source.cancel)?;
        if self.trials == MAX_SEEK_PROBES
            || self
                .source
                .seek_trial_limit
                .is_some_and(|limit| self.source.work.validation_attempts >= limit)
        {
            return Err(DecoderError::Limit("FLAC native validation trials"));
        }
        self.trials += 1;
        self.source.work.validation_attempts += 1;
        #[cfg(test)]
        if let Some(gate) = self.source.seek_validation_gate.take() {
            gate.pass();
            check_cancel(&self.source.cancel)?;
        }
        if matches!(start, TrialStart::Reset) {
            self.flush_codec();
            unsafe { sys::av_frame_unref(self.frame.as_mut_ptr()) };
        }
        #[cfg(test)]
        pcm_reuse_tests::sent();
        if let Err(error) = self.codec.send_packet(self.packet) {
            check_cancel(&self.source.cancel)?;
            return if error == ffmpeg::Error::InvalidData || is_again(error) {
                Ok(false)
            } else {
                Err(error.into())
            };
        }
        check_cancel(&self.source.cancel)?;
        let result = match self.codec.receive_frame(self.frame) {
            Ok(()) => {
                #[cfg(test)]
                pcm_reuse_tests::observe(self.frame, self.saved_frame.as_deref());
                self.source.work.validation_frames_decoded += self.frame.samples() as u64;
                Ok(self.frame.samples() == anchor.samples
                    && self.frame.samples() <= MAX_FRAME_FRAMES
                    && self.frame.rate() == self.format.sample_rate
                    && self.frame.channels() == self.format.channels
                    && matches!(
                        self.frame.format(),
                        ffmpeg::format::Sample::I16(_) | ffmpeg::format::Sample::I32(_)
                    ))
            }
            Err(error) if error == ffmpeg::Error::InvalidData || is_again(error) => Ok(false),
            Err(error) => Err(error.into()),
        };
        check_cancel(&self.source.cancel)?;
        result
    }
    #[inline]
    fn flush_codec(&mut self) {
        #[cfg(test)]
        VALIDATION_FLUSHES.with(|count| count.set(count.get() + 1));
        self.codec.flush();
    }
    fn encoded_frame(&mut self, envelope: Envelope) -> Result<bool, DecoderError> {
        check_cancel(&self.source.cancel)?;
        let size = (envelope.end - envelope.byte) as usize;
        if !(2..=MAX_PACKET_BYTES).contains(&size) {
            return Ok(false);
        }
        use ffmpeg::codec::packet::Mut;
        let context = unsafe { self.codec.as_mut_ptr() };
        let offset = unsafe { (*context).log_level_offset };
        // Failed shortened packets are expected search trials. Suppress their
        // codec-context diagnostics without changing the global logging policy.
        unsafe { (*context).log_level_offset = offset.saturating_add(sys::AV_LOG_MAX_OFFSET) };
        let result = (|| {
            unsafe { sys::av_packet_unref(self.packet.as_mut_ptr()) };
            let status = unsafe { sys::av_new_packet(self.packet.as_mut_ptr(), size as i32) };
            if status < 0 {
                return Err(ffmpeg::Error::from(status).into());
            }
            for begin in (0..size).step_by(IO_BYTES) {
                check_cancel(&self.source.cancel)?;
                let count = (size - begin).min(IO_BYTES);
                let position = envelope.byte + begin as u64;
                if position >= self.base && position + count as u64 <= self.base + self.len as u64 {
                    let cached = (position - self.base) as usize;
                    self.packet.data_mut().unwrap()[begin..begin + count]
                        .copy_from_slice(&self.cache.bytes[cached..cached + count]);
                    continue;
                }
                self.source.read_physical(
                    position,
                    &mut self.packet.data_mut().unwrap()[begin..begin + count],
                )?;
            }
            if !self.trial(envelope.anchor, TrialStart::Reset)? {
                return Ok(false);
            }
            if let Some(saved) = self.saved_frame.as_deref_mut() {
                if saved.samples() != 0 {
                    return Err(DecoderError::Invalid("occupied FLAC validation spare"));
                }
                Decoder::check_frame(self.format, self.frame)?;
                std::mem::swap(saved, self.frame);
                #[cfg(test)]
                if let Some(gate) = self.source.saved_frame_gate.take() {
                    gate.pass();
                }
            }
            // Public send/receive hides consumed bytes. If removing one byte
            // still produces the declared frame, the candidate extends past
            // its real encoded end. Shrink also clears the required padding.
            self.flush_codec();
            unsafe { sys::av_frame_unref(self.frame.as_mut_ptr()) };
            let footer = self.packet.data().unwrap()[size - 1];
            self.packet.shrink(size - 1);
            // shrink changes packet size/padding only; the codec and receive
            // frame are still reset by the pre-mutation cleanup above.
            let exact = !self.trial(envelope.anchor, TrialStart::AlreadyReset)?;
            // Flush before restoring the byte/padding that the native packet
            // may reference. Preserve one verified packet only for playback.
            self.flush_codec();
            unsafe { sys::av_frame_unref(self.frame.as_mut_ptr()) };
            if exact && self.keep_packet {
                let status = unsafe { sys::av_grow_packet(self.packet.as_mut_ptr(), 1) };
                if status < 0 {
                    return Err(ffmpeg::Error::from(status).into());
                }
                self.packet.data_mut().unwrap()[size - 1] = footer;
            }
            Ok(exact)
        })();
        // Successful validation already reset the codec before packet growth;
        // growth/footer restoration invokes no codec operation. Failure paths
        // can leave trial state alive and still require their final reset.
        if !matches!(result, Ok(true)) {
            self.flush_codec();
        }
        unsafe {
            sys::av_frame_unref(self.frame.as_mut_ptr());
            if !matches!(result, Ok(true))
                && let Some(saved) = self.saved_frame.as_deref_mut()
            {
                sys::av_frame_unref(saved.as_mut_ptr());
            }
            if !self.keep_packet || !matches!(result, Ok(true)) {
                sys::av_packet_unref(self.packet.as_mut_ptr());
            }
            (*context).log_level_offset = offset;
        }
        result
    }
    fn physical(&mut self, byte: u64) -> Result<Envelope, DecoderError> {
        self.reset(byte);
        let anchor = self
            .header()?
            .ok_or(DecoderError::Invalid("FLAC physical frame header"))?;
        let format = self.format;
        self.physical_crc = Some(0);
        self.crc_cursor = self.cursor;
        let result = flac_extent::length(&mut *self, anchor, format);
        self.checksum_consumed();
        let crc = self.physical_crc.take().unwrap();
        let size = result?;
        if crc != 0 {
            return Err(DecoderError::Invalid("FLAC physical frame CRC16"));
        }
        let frame = Envelope {
            byte,
            end: byte + size as u64,
            anchor,
        };
        if !anchor.variable && anchor.samples != usize::from(self.block) && frame.end != self.end {
            return Err(DecoderError::Invalid("FLAC short nonfinal fixed block"));
        }
        Ok(frame)
    }
    fn checksum_consumed(&mut self) {
        if self.crc_cursor == self.cursor {
            return;
        }
        if let Some(crc) = self.physical_crc.as_mut() {
            // This existing adopted AVUtil API checks all consumed bytes in
            // bounded spans. Read-ahead after the grammar's exact frame end is
            // excluded, and no payload read is omitted from the I/O ledger.
            *crc = unsafe {
                sys::av_crc(
                    sys::av_crc_get_table(sys::AVCRCId::AV_CRC_16_ANSI),
                    *crc,
                    self.cache.bytes[self.crc_cursor..self.cursor].as_ptr(),
                    self.cursor - self.crc_cursor,
                )
            };
            self.crc_cursor = self.cursor;
        }
    }
    fn save_cache(&mut self) {
        // Commit scalar state only. Refill is the sole compaction boundary;
        // saving/yielding a packet or prefix step never copies the byte window.
        self.cache.base = self.base;
        self.cache.start = self.cursor;
        self.cache.len = self.len;
    }
}

impl flac_extent::EncodedRead for &mut Window<'_> {
    #[inline(always)]
    fn peek_word(&mut self) -> Result<(u64, u32), DecoderError> {
        if self.len - self.cursor < 8 {
            self.fill()?;
        }
        let count = (self.len - self.cursor).min(8);
        let mut bytes = [0; 8];
        bytes[..count].copy_from_slice(&self.cache.bytes[self.cursor..self.cursor + count]);
        Ok((u64::from_be_bytes(bytes), (count * 8) as u32))
    }
    #[inline(always)]
    fn byte(&mut self) -> Result<u8, DecoderError> {
        if self.cursor == self.len {
            self.fill()?;
        }
        if self.cursor == self.len {
            return Err(DecoderError::Invalid("FLAC truncated physical frame"));
        }
        let value = self.cache.bytes[self.cursor];
        self.cursor += 1;
        Ok(value)
    }
    #[inline(always)]
    fn skip_bytes(&mut self, mut count: usize) -> Result<(), DecoderError> {
        if count <= self.len - self.cursor {
            // At most one 32 KiB cached span between the existing cancellation
            // checks. Its raw bytes are hashed at refill or exact frame end.
            self.cursor += count;
            return Ok(());
        }
        while count != 0 {
            check_cancel(&self.source.cancel)?;
            if self.cursor == self.len {
                self.fill()?;
            }
            let amount = count.min(self.len - self.cursor);
            if amount == 0 {
                return Err(DecoderError::Invalid("FLAC truncated physical frame"));
            }
            self.cursor += amount;
            count -= amount;
        }
        Ok(())
    }
}

fn adjacent(previous: Envelope, next: Envelope) -> Result<(), DecoderError> {
    if previous.end != next.byte
        || previous.sample_end() != next.anchor.start
        || previous.anchor.variable != next.anchor.variable
    {
        return Err(DecoderError::Invalid("FLAC seek envelope discontinuity"));
    }
    Ok(())
}

impl Decoder {
    /// Frame from a proven physical boundary, never a heuristic header chain.
    /// Subframe reconstruction remains entirely in the one owning FFmpeg codec.
    pub(super) fn checked_flac_read_packet(
        &mut self,
        retain_pcm: bool,
    ) -> Result<PacketOutcome, DecoderError> {
        self.native.check_source()?;
        if self.flac_byte == self.native.source.len() {
            return Ok(PacketOutcome::Eof);
        }
        let mut window = Window::new(
            &mut self.native.source,
            self.format,
            self.flac_byte,
            self.codec.as_mut().unwrap(),
            &mut self.packet,
            &mut self.frame,
            self.flac_read_cache.as_mut().unwrap(),
        );
        window.keep_packet = true;
        if retain_pcm {
            window.saved_frame = self.flac_saved.as_mut();
        }
        let envelope = window.physical(self.flac_byte)?;
        if !window.encoded_frame(envelope)? {
            return Err(DecoderError::Invalid(
                "FLAC physical frame native validation",
            ));
        }
        self.flac_checkpoints.as_mut().unwrap().record(envelope)?;
        window.source.verified_end = self.flac_checkpoints.as_ref().unwrap().verified_end();
        // Complete validation retained this exact packet; no second payload
        // read/materialization is needed after the shortened trial.
        window.save_cache();
        self.flac_byte = envelope.end;
        self.native.source.work.packets_read += 1;
        self.native.check_source()?;
        Ok(PacketOutcome::Packet)
    }
    #[cfg(test)]
    pub(super) fn validate_flac_candidate_for_test(
        &mut self,
        physical_begin: u64,
        physical_end: u64,
    ) -> Result<bool, DecoderError> {
        self.validate_flac_trial_for_test(physical_begin, physical_end, false)
    }
    #[cfg(test)]
    pub(super) fn validate_flac_reuse_candidate_for_test(
        &mut self,
        physical_begin: u64,
        physical_end: u64,
    ) -> Result<bool, DecoderError> {
        let result = self.validate_flac_trial_for_test(physical_begin, physical_end, true);
        self.clear_saved();
        result
    }
    #[cfg(test)]
    fn validate_flac_trial_for_test(
        &mut self,
        physical_begin: u64,
        physical_end: u64,
        retain_pcm: bool,
    ) -> Result<bool, DecoderError> {
        let begin = self.native.source.projection.bytes.len() as u64;
        let byte = begin + physical_begin - self.native.source.projection.audio_offset;
        let end = begin + physical_end - self.native.source.projection.audio_offset;
        // Deliberate false-boundary trials must not disturb playback's cache.
        let mut cache = ReadCache::new();
        let mut window = Window::new(
            &mut self.native.source,
            self.format,
            byte,
            self.codec.as_mut().unwrap(),
            &mut self.packet,
            &mut self.frame,
            &mut cache,
        );
        if retain_pcm {
            window.saved_frame = self.flac_saved.as_mut();
        }
        let anchor = window
            .header()?
            .ok_or(DecoderError::Invalid("test candidate header"))?;
        window.encoded_frame(Envelope { byte, end, anchor })
    }

    pub(super) fn checked_flac_seek_position(&mut self, target: u64) -> Result<u64, DecoderError> {
        let prepared = self
            .flac_preparation
            .take()
            .ok_or(DecoderError::Invalid("FLAC seek without preparation"))?;
        if prepared.sample != target {
            return Err(DecoderError::Invalid("FLAC stale preparation target"));
        }
        prepared
            .selected_byte
            .ok_or(DecoderError::Invalid("FLAC incomplete preparation"))
    }

    pub(super) fn checked_flac_prepare_step(
        &mut self,
        target: u64,
    ) -> Result<SeekPreparation, DecoderError> {
        let begin = self.native.source.projection.bytes.len() as u64;
        let sample = if self.total_known {
            target.min(self.format.total_frames.saturating_sub(1))
        } else {
            target.saturating_sub(1)
        };
        let checkpoints = self.flac_checkpoints.as_mut().unwrap();
        if self
            .flac_preparation
            .is_none_or(|state| state.target != target)
        {
            let checkpoint = checkpoints.before(sample);
            let start = checkpoint.map_or(begin, |frame| frame.byte);
            // A monotonic physical walk issues each remaining byte at most
            // once, including final read-ahead. The persistent window survives
            // step yields. This bound scales with the admitted encoded extent;
            // it is not a raised arbitrary local-seek cap.
            self.native.source.prefix_read_limit = Some(
                self.native
                    .source
                    .work
                    .io
                    .total()
                    .issued_bytes
                    .checked_add(self.native.source.len() - start)
                    .ok_or(DecoderError::Limit("FLAC prefix traversal accounting"))?,
            );
            self.flac_preparation = Some(Preparation {
                target,
                sample,
                byte: checkpoint
                    .filter(|frame| frame.contains(sample))
                    .map_or(start, |frame| frame.end),
                initial_sample: checkpoint.map_or(0, |frame| frame.anchor.start),
                initial_verified: checkpoints.verified_end(),
                previous: None,
                selected_byte: checkpoint
                    .filter(|frame| frame.contains(sample))
                    .map(|frame| frame.byte),
            });
        }
        let mut state = self.flac_preparation.unwrap();
        if state.selected_byte.is_some() {
            return Ok(state.progress(checkpoints, self.native.source.projection.audio_len));
        }
        self.native.source.read_phase = ReadPhase::Prefix;
        self.native.source.verified_end = checkpoints.verified_end();
        let mut window = Window::new(
            &mut self.native.source,
            self.format,
            state.byte,
            self.codec.as_mut().unwrap(),
            &mut self.packet,
            &mut self.frame,
            self.flac_read_cache.as_mut().unwrap(),
        );
        let step_start = state.byte;
        for _ in 0..PREPARATION_STEP_FRAMES {
            check_cancel(&window.source.cancel)?;
            if state.byte == window.end {
                if sample == 0 && state.byte == begin {
                    state.selected_byte = Some(begin);
                    break;
                }
                return Err(DecoderError::Invalid("FLAC physical seek beyond EOF"));
            }
            let frame = window.physical(state.byte)?;
            if let Some(prior) = state.previous {
                adjacent(prior, frame)?;
            } else if frame.anchor.start != state.initial_sample {
                return Err(DecoderError::Invalid("FLAC physical initial anchor"));
            }
            if frame.end == window.end
                && self.total_known
                && frame.sample_end() != self.format.total_frames
            {
                return Err(DecoderError::Invalid("FLAC physical incomplete EOF"));
            }
            checkpoints.record(frame)?;
            window.source.verified_end = checkpoints.verified_end();
            state.byte = frame.end;
            state.previous = Some(frame);
            if frame.contains(sample) {
                state.selected_byte = Some(frame.byte);
                break;
            }
            if frame.anchor.start > sample {
                return Err(DecoderError::Invalid("FLAC physical missing seek target"));
            }
            if state.byte - step_start >= PREPARATION_STEP_BYTES {
                break;
            }
        }
        window.save_cache();
        check_cancel(&window.source.cancel)?;
        let progress = state.progress(checkpoints, window.source.projection.audio_len);
        self.flac_preparation = Some(state);
        Ok(progress)
    }
}

impl Preparation {
    fn progress(self, checkpoints: &Checkpoints, audio_bytes: u64) -> SeekPreparation {
        SeekPreparation {
            target_frame: self.target,
            scanned_audio_bytes: self.byte - checkpoints.origin,
            verified_prefix_bytes: checkpoints.verified_end() - checkpoints.origin,
            newly_verified_bytes: checkpoints.verified_end() - self.initial_verified,
            audio_bytes,
            ready: self.selected_byte.is_some(),
        }
    }
}

#[cfg(test)]
#[path = "../../dev/tests/flac_window_batch1.rs"]
mod batch1_tests;
