//! Presentation-only compatibility descriptions. These do not admit a codec,
//! select a backend, or report unobserved typed decoder I/O.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecoderFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub total_frames: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeekPreparation {
    pub target_frame: u64,
    pub scanned_audio_bytes: u64,
    pub verified_prefix_bytes: u64,
    pub newly_verified_bytes: u64,
    pub audio_bytes: u64,
    pub ready: bool,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecoderReads {
    pub issued_bytes: u64,
    pub issued_calls: u64,
    pub completed_bytes: u64,
    pub completed_calls: u64,
    pub failed_calls: u64,
    pub canceled_calls: u64,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecoderIo {
    pub playback: DecoderReads,
    pub preparation: DecoderReads,
    pub retraversal: DecoderReads,
    pub local_seek: DecoderReads,
}
impl DecoderIo {
    pub fn total(self) -> DecoderReads {
        let mut v = DecoderReads::default();
        for p in [
            self.playback,
            self.preparation,
            self.retraversal,
            self.local_seek,
        ] {
            v.issued_bytes += p.issued_bytes;
            v.issued_calls += p.issued_calls;
            v.completed_bytes += p.completed_bytes;
            v.completed_calls += p.completed_calls;
            v.failed_calls += p.failed_calls;
            v.canceled_calls += p.canceled_calls;
        }
        v
    }
}
