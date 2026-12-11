//! Owning-worker logical I/O accounting. Header admission remains excluded.
use super::*;

/// Requests issued to the existing reader, not physical-device transfer counts.
/// A failed/canceled read can transfer an unknown partial amount. Completed
/// bytes count only successful complete reads; unsuccessful requests stay in
/// issued bytes and their explicit outcome counts.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DecoderReads {
    pub issued_bytes: u64,
    pub issued_calls: u64,
    pub completed_bytes: u64,
    pub completed_calls: u64,
    pub failed_calls: u64,
    pub canceled_calls: u64,
}
impl DecoderReads {
    fn issue(&mut self, bytes: u64) {
        self.issued_bytes += bytes;
        self.issued_calls += 1;
    }
    fn finish(&mut self, bytes: u64, result: &Result<(), MetadataError>) {
        match result {
            Ok(()) => {
                self.completed_bytes += bytes;
                self.completed_calls += 1;
            }
            Err(MetadataError::Canceled) => self.canceled_calls += 1,
            Err(_) => self.failed_calls += 1,
        }
    }
    fn since(self, before: Self) -> Self {
        Self {
            issued_bytes: self.issued_bytes - before.issued_bytes,
            issued_calls: self.issued_calls - before.issued_calls,
            completed_bytes: self.completed_bytes - before.completed_bytes,
            completed_calls: self.completed_calls - before.completed_calls,
            failed_calls: self.failed_calls - before.failed_calls,
            canceled_calls: self.canceled_calls - before.canceled_calls,
        }
    }
}

/// Disjoint categories. Preparation reads bytes outside the CRC-verified
/// frontier at issuance; they do not themselves certify new proof. Retraversal
/// reads already-proven bytes. A request crossing the frontier is split into
/// two actual reader calls so both bytes and calls are attributed exactly.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DecoderIo {
    pub playback: DecoderReads,
    pub preparation: DecoderReads,
    pub retraversal: DecoderReads,
    pub local_seek: DecoderReads,
}
impl DecoderIo {
    /// Capped local seek work plus subsequent ordinary PCM probing/playback.
    /// Prefix preparation/retraversal remain visible in total(), not here.
    pub fn positioning(self) -> DecoderReads {
        let mut local = self;
        local.preparation = DecoderReads::default();
        local.retraversal = DecoderReads::default();
        local.total()
    }
    pub fn total(self) -> DecoderReads {
        let mut total = DecoderReads::default();
        for part in [
            self.playback,
            self.preparation,
            self.retraversal,
            self.local_seek,
        ] {
            total.issued_bytes += part.issued_bytes;
            total.issued_calls += part.issued_calls;
            total.completed_bytes += part.completed_bytes;
            total.completed_calls += part.completed_calls;
            total.failed_calls += part.failed_calls;
            total.canceled_calls += part.canceled_calls;
        }
        total
    }
    fn since(self, before: Self) -> Self {
        Self {
            playback: self.playback.since(before.playback),
            preparation: self.preparation.since(before.preparation),
            retraversal: self.retraversal.since(before.retraversal),
            local_seek: self.local_seek.since(before.local_seek),
        }
    }
}
impl DecoderWork {
    /// Difference between two ordered snapshots of this same owner's work.
    pub fn since(self, before: Self) -> Self {
        Self {
            file_bytes_read: self.file_bytes_read - before.file_bytes_read,
            read_calls: self.read_calls - before.read_calls,
            packets_read: self.packets_read - before.packets_read,
            frames_decoded: self.frames_decoded - before.frames_decoded,
            reused_frames: self.reused_frames - before.reused_frames,
            validation_frames_decoded: self.validation_frames_decoded
                - before.validation_frames_decoded,
            validation_attempts: self.validation_attempts - before.validation_attempts,
            io: self.io.since(before.io),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadPhase {
    Playback,
    Prefix,
    LocalSeek,
}
impl Source {
    pub(super) fn read_physical(
        &mut self,
        mut position: u64,
        mut bytes: &mut [u8],
    ) -> Result<(), DecoderError> {
        while !bytes.is_empty() {
            check_cancel(&self.cancel)?;
            let count = if self.read_phase == ReadPhase::Prefix && position < self.verified_end {
                bytes.len().min((self.verified_end - position) as usize)
            } else {
                bytes.len()
            };
            let total = self.work.io.total();
            let issued_end = total
                .issued_bytes
                .checked_add(count as u64)
                .ok_or(DecoderError::Limit("decoder issued bytes"))?;
            if total.issued_calls == u64::MAX {
                return Err(DecoderError::Limit("decoder issued calls"));
            }
            if self.read_phase == ReadPhase::Prefix {
                if self
                    .prefix_read_limit
                    .is_some_and(|limit| issued_end > limit)
                {
                    return Err(DecoderError::Limit("FLAC prefix traversal bytes"));
                }
            } else if self.seek_read_limit.is_some_and(|limit| issued_end > limit) {
                return Err(DecoderError::Limit("FLAC seek total bytes"));
            }
            #[cfg(test)]
            {
                if let Some(gate) = self.seek_read_gate.take() {
                    gate.pass();
                    check_cancel(&self.cancel)?;
                }
                if self.read_phase == ReadPhase::Prefix
                    && self
                        .preparation_read_gate
                        .as_ref()
                        .is_some_and(|(at, _)| total.issued_bytes >= *at)
                {
                    self.preparation_read_gate.take().unwrap().1.pass();
                    check_cancel(&self.cancel)?;
                }
            }
            let ledger = match self.read_phase {
                ReadPhase::Playback => &mut self.work.io.playback,
                ReadPhase::LocalSeek => &mut self.work.io.local_seek,
                ReadPhase::Prefix if position < self.verified_end => &mut self.work.io.retraversal,
                ReadPhase::Prefix => &mut self.work.io.preparation,
            };
            ledger.issue(count as u64);
            let physical =
                self.projection.audio_offset + position - self.projection.bytes.len() as u64;
            let result = self.read_operation.read_at(
                &self.file,
                physical,
                &mut bytes[..count],
                &self.cancel,
            );
            ledger.finish(count as u64, &result);
            if result.is_ok() {
                self.work.file_bytes_read += count as u64;
                self.work.read_calls += 1;
            }
            result?;
            position += count as u64;
            bytes = &mut bytes[count..];
        }
        Ok(())
    }
}
