//! Bounded incremental Ogg page integrity for one Opus logical stream.
//! No codec parsing, PCM decoding, whole-file scan or retained encoded history.
use crate::decode::Fault;
use kouphonic_ffmpeg_abi::*;
pub struct Ogg {
    header: [u8; 282],
    used: usize,
    header_len: usize,
    remaining: usize,
    crc: u32,
    expected: u32,
    serial: Option<u32>,
    sequence: u32,
    continued: bool,
    next_continued: bool,
    eos: bool,
    page_eos: bool,
    granule: i64,
    last_granule: i64,
    pages: u32,
    timeline: crate::opus_timeline::Timeline,
    packet_ordinal: u64,
    packet_prefix: [u8; 2],
    packet_bytes: u64,
    segment_index: usize,
    segment_remaining: usize,
    page_audio_samples: u64,
}
impl Ogg {
    pub fn new() -> Self {
        Self {
            header: [0; 282],
            used: 0,
            header_len: 27,
            remaining: 0,
            crc: 0,
            expected: 0,
            serial: None,
            sequence: 0,
            continued: false,
            next_continued: false,
            eos: false,
            page_eos: false,
            granule: -1,
            last_granule: -1,
            pages: 0,
            timeline: Default::default(),
            packet_ordinal: 0,
            packet_prefix: [0; 2],
            packet_bytes: 0,
            segment_index: 0,
            segment_remaining: 0,
            page_audio_samples: 0,
        }
    }
    fn byte(&mut self, b: u8) {
        self.crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            self.crc = if self.crc & 0x80000000 != 0 {
                (self.crc << 1) ^ 0x04c11db7
            } else {
                self.crc << 1
            };
        }
    }
    pub fn update(&mut self, bytes: &[u8]) -> Result<(), Fault> {
        for &b in bytes {
            if self.eos {
                return Err(Fault::new(
                    UNSUPPORTED,
                    "Ogg chaining/trailing bytes unavailable",
                ));
            }
            if self.used < self.header_len {
                let index = self.used;
                self.header[index] = b;
                self.used += 1;
                self.byte(if (22..26).contains(&index) { 0 } else { b });
                if self.used == 27 {
                    if &self.header[..4] != b"OggS"
                        || self.header[4] != 0
                        || self.header[5] & !7 != 0
                    {
                        return Err(Fault::new(INVALID, "Ogg page header"));
                    }
                    self.header_len = 27 + usize::from(self.header[26]);
                }
                if self.used == self.header_len {
                    let flags = self.header[5];
                    let serial = u32::from_le_bytes(self.header[14..18].try_into().unwrap());
                    let sequence = u32::from_le_bytes(self.header[18..22].try_into().unwrap());
                    if self.serial.is_none() {
                        if flags & 2 == 0 || flags & 1 != 0 || sequence != 0 {
                            return Err(Fault::new(INVALID, "Ogg origin page"));
                        }
                        self.serial = Some(serial);
                    } else if self.serial != Some(serial) || flags & 2 != 0 {
                        return Err(Fault::new(
                            UNSUPPORTED,
                            "Ogg multiplexing/chaining unavailable",
                        ));
                    }
                    if sequence != self.sequence || (flags & 1 != 0) != self.continued {
                        return Err(Fault::new(INVALID, "Ogg page sequence/continuation"));
                    }
                    self.sequence = self
                        .sequence
                        .checked_add(1)
                        .ok_or_else(|| Fault::new(LIMIT, "Ogg sequence overflow"))?;
                    self.granule = i64::from_le_bytes(self.header[6..14].try_into().unwrap());
                    if self.granule < -1
                        || (self.granule >= 0
                            && self.last_granule >= 0
                            && self.granule < self.last_granule)
                    {
                        return Err(Fault::new(INVALID, "Ogg granule order"));
                    }
                    self.page_eos = flags & 4 != 0;
                    self.next_continued =
                        self.header_len > 27 && self.header[self.header_len - 1] == 255;
                    if self.page_eos && (self.granule < 0 || self.next_continued) {
                        return Err(Fault::new(INVALID, "Ogg incomplete end page"));
                    }
                    self.expected = u32::from_le_bytes(self.header[22..26].try_into().unwrap());
                    self.remaining = self.header[27..self.header_len]
                        .iter()
                        .map(|b| usize::from(*b))
                        .sum();
                    self.segment_index = 0;
                    self.segment_remaining = self
                        .header
                        .get(27)
                        .filter(|_| self.header_len > 27)
                        .copied()
                        .map_or(0, usize::from);
                    self.advance_segments()?;
                    if self.remaining == 0 {
                        self.complete()?;
                    }
                }
            } else {
                self.byte(b);
                if self.packet_bytes < 2 {
                    self.packet_prefix[self.packet_bytes as usize] = b;
                }
                self.packet_bytes = self
                    .packet_bytes
                    .checked_add(1)
                    .ok_or_else(|| Fault::new(LIMIT, "Opus packet extent"))?;
                self.segment_remaining -= 1;
                self.advance_segments()?;
                self.remaining -= 1;
                if self.remaining == 0 {
                    self.complete()?;
                }
            }
        }
        Ok(())
    }
    fn advance_segments(&mut self) -> Result<(), Fault> {
        while self.segment_index < self.header_len - 27 && self.segment_remaining == 0 {
            if self.header[27 + self.segment_index] < 255 {
                if self.packet_ordinal >= 2 {
                    let duration =
                        crate::opus_timeline::duration(self.packet_prefix, self.packet_bytes)?;
                    self.page_audio_samples = self
                        .page_audio_samples
                        .checked_add(duration)
                        .ok_or_else(|| Fault::new(LIMIT, "Opus page sample extent"))?;
                }
                self.packet_ordinal = self
                    .packet_ordinal
                    .checked_add(1)
                    .ok_or_else(|| Fault::new(LIMIT, "Opus packet count"))?;
                self.packet_bytes = 0;
                self.packet_prefix = [0; 2];
            }
            self.segment_index += 1;
            if self.segment_index < self.header_len - 27 {
                self.segment_remaining = usize::from(self.header[27 + self.segment_index]);
            }
        }
        Ok(())
    }
    pub fn origin(&self) -> Option<u64> {
        self.timeline.origin()
    }
    fn complete(&mut self) -> Result<(), Fault> {
        if self.crc != self.expected {
            return Err(Fault::new(INVALID, "Ogg page CRC mismatch"));
        }
        self.timeline
            .page(self.granule, self.page_audio_samples, self.page_eos)?;
        self.page_audio_samples = 0;
        self.pages = self
            .pages
            .checked_add(1)
            .ok_or_else(|| Fault::new(LIMIT, "Ogg page count"))?;
        if self.granule >= 0 {
            self.last_granule = self.granule;
        }
        self.eos = self.page_eos;
        self.continued = self.next_continued;
        self.used = 0;
        self.header_len = 27;
        self.crc = 0;
        Ok(())
    }
    pub fn finish(&self, pre_skip: u32) -> Result<u64, Fault> {
        if self.used != 0 || !self.eos || self.pages < 3 || self.last_granule < i64::from(pre_skip)
        {
            return Err(Fault::new(INVALID, "Ogg missing/partial end page"));
        }
        self.timeline.finish(self.last_granule, pre_skip)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn page(sequence: u32, flags: u8, granule: i64, laces: &[u8], payload: &[u8]) -> Vec<u8> {
        assert_eq!(
            laces.iter().map(|&b| usize::from(b)).sum::<usize>(),
            payload.len()
        );
        let mut v = b"OggS\0".to_vec();
        v.push(flags);
        v.extend(granule.to_le_bytes());
        v.extend(7u32.to_le_bytes());
        v.extend(sequence.to_le_bytes());
        v.extend(0u32.to_le_bytes());
        v.push(laces.len() as u8);
        v.extend(laces);
        v.extend(payload);
        let mut crc = 0u32;
        for &b in &v {
            crc ^= u32::from(b) << 24;
            for _ in 0..8 {
                crc = if crc & 0x80000000 != 0 {
                    (crc << 1) ^ 0x04c11db7
                } else {
                    crc << 1
                };
            }
        }
        v[22..26].copy_from_slice(&crc.to_le_bytes());
        v
    }
    fn headers(gate: &mut Ogg) {
        gate.update(&page(0, 2, 0, &[8], b"OpusHead")).unwrap();
        gate.update(&page(1, 0, 0, &[8], b"OpusTags")).unwrap();
    }
    #[test]
    fn d27_origin_only_after_complete_audio_page_crc_and_packet_durations() {
        for width in [1, 7, 257] {
            let mut gate = Ogg::new();
            headers(&mut gate);
            assert_eq!(gate.origin(), None);
            let first = page(2, 0, 5880, &[1, 1, 1], &[0xf8, 0xf8, 0xf8]);
            for chunk in first[..first.len() - 1].chunks(width) {
                gate.update(chunk).unwrap();
            }
            assert_eq!(gate.origin(), None);
            gate.update(&first[first.len() - 1..]).unwrap();
            assert_eq!(gate.origin(), Some(3000));
            gate.update(&page(3, 4, 6600, &[1], &[0xf8])).unwrap();
            assert_eq!(gate.finish(312).unwrap(), 3288);
        }
        let mut gate = Ogg::new();
        headers(&mut gate);
        let mut bad = page(2, 0, 1960, &[1], &[0xf8]);
        *bad.last_mut().unwrap() ^= 4;
        assert_eq!(
            gate.update(&bad).unwrap_err().message,
            "Ogg page CRC mismatch"
        );
        assert_eq!(gate.origin(), None);
    }
    #[test]
    fn d27_continued_first_audio_short_first_eos_and_bad_granules() {
        let mut gate = Ogg::new();
        headers(&mut gate);
        let mut fragment = vec![0; 255];
        fragment[0] = 0xf8;
        gate.update(&page(2, 0, -1, &[255], &fragment)).unwrap();
        assert_eq!(gate.origin(), None);
        gate.update(&page(3, 1, 1960, &[1], &[0])).unwrap();
        assert_eq!(gate.origin(), Some(1000));
        gate.update(&page(4, 4, 2700, &[1], &[0xf8])).unwrap();
        assert_eq!(gate.finish(312).unwrap(), 1388);
        let mut short = Ogg::new();
        headers(&mut short);
        short.update(&page(2, 4, 800, &[1], &[0xf8])).unwrap();
        assert_eq!(short.origin(), Some(0));
        assert_eq!(short.finish(312).unwrap(), 488);
        assert!(short.finish(801).is_err());
        for g in [-1, 959] {
            let mut bad = Ogg::new();
            headers(&mut bad);
            assert_eq!(
                bad.update(&page(2, 0, g, &[1], &[0xf8]))
                    .unwrap_err()
                    .status,
                INVALID
            );
            assert_eq!(bad.origin(), None);
        }
        let mut bad = Ogg::new();
        headers(&mut bad);
        bad.update(&page(2, 0, 1960, &[1], &[0xf8])).unwrap();
        assert_eq!(
            bad.update(&page(3, 0, 2800, &[1], &[0xf8]))
                .unwrap_err()
                .status,
            INVALID
        );
    }
    #[test]
    fn independent_fixture_crc_chunk_boundaries_and_truncated_terminal() {
        let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus");
        let bytes = std::fs::read(root).unwrap();
        let skip = u32::from(u16::from_le_bytes(bytes[38..40].try_into().unwrap()));
        for width in [1, 7, 257, 32768] {
            let mut gate = Ogg::new();
            for chunk in bytes.chunks(width) {
                gate.update(chunk).unwrap();
            }
            assert_eq!(gate.finish(skip).unwrap(), 32768);
        }
        let mut bad = bytes.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(Ogg::new().update(&bad).unwrap_err().status, INVALID);
        let mut partial = Ogg::new();
        partial.update(&bytes[..bytes.len() - 1]).unwrap();
        assert_eq!(partial.finish(skip).unwrap_err().status, INVALID);
        let mut chain = Ogg::new();
        chain.update(&bytes).unwrap();
        assert_eq!(chain.update(&bytes).unwrap_err().status, UNSUPPORTED);
    }
}
