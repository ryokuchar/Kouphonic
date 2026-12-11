//! Bounded local AIFF PCM and strictly framed MP3/Ogg-Vorbis streaming.
use crate::*;
use std::{
    collections::VecDeque,
    io::{self, Seek, SeekFrom},
    sync::{Arc, Mutex},
};
use symphonia::core::{
    audio::{Channels, GenericAudioBufferRef, Position},
    codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions, well_known::*},
    formats::{FormatOptions, FormatReader, probe::Hint},
    io::{MediaSource, MediaSourceStream},
    packet::Packet,
    units::{Duration, Timestamp},
};

type Shared = Arc<Mutex<Box<dyn AdmittedSource>>>;
#[derive(Default)]
struct Facts {
    end_granule: Option<u64>,
}
const HEADER_PACKET: usize = 64 * 1024;
const AIFF_PACKET_FRAMES: u64 = 1152;
// Admitted AIFF is at most stereo Float64. Seek reparses bounded headers and
// validates one PCM packet, independent of the absolute presentation position.
const AIFF_SEEK_READ_BYTES: u64 = MAX_HEADER_BYTES + AIFF_PACKET_FRAMES * 2 * 8;

struct Prefix {
    source: Box<dyn AdmittedSource>,
    first: Option<[u8; 4]>,
}
impl AdmittedSource for Prefix {
    fn identity(&self) -> SourceIdentity {
        self.source.identity()
    }
    fn byte_len(&self) -> u64 {
        self.source.byte_len()
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        if at == 0
            && dst.len() == 4
            && let Some(first) = self.first.take()
        {
            cancel.check()?;
            dst.copy_from_slice(&first);
            return Ok(());
        }
        self.source.read_exact_at(at, dst, cancel)
    }
}
pub(crate) fn sniff(
    mut s: Box<dyn AdmittedSource>,
    c: &Cancellation,
) -> Result<(bool, Box<dyn AdmittedSource>)> {
    identity(s.as_ref())?;
    c.check().map_err(|_| Error::Canceled)?;
    if s.byte_len() < 4 {
        return Ok((false, s));
    }
    let mut b = [0; 4];
    let result = s.read_exact_at(0, &mut b, c);
    source::complete_read(result, c)?;
    let expanded =
        &b == b"FORM" || &b == b"OggS" || &b[..3] == b"ID3" || (b[0] == 255 && b[1] & 224 == 224);
    Ok((
        expanded,
        Box::new(Prefix {
            source: s,
            first: Some(b),
        }),
    ))
}
fn identity(s: &dyn AdmittedSource) -> Result<SourceIdentity> {
    let i = s.identity();
    if i.object_key.is_empty()
        || i.object_key.len() > 128
        || i.size != s.byte_len()
        || i.size > i64::MAX as u64
    {
        return Err(Error::Invalid("admitted source identity/extent"));
    }
    Ok(i)
}

struct Access {
    source: Shared,
    cancel: Cancellation,
    meter: source::SharedMeter,
    facts: Arc<Mutex<Facts>>,
    len: u64,
}
impl Access {
    fn get(&self, at: u64, n: usize) -> Result<Vec<u8>> {
        self.check_range(at, n)?;
        let mut out = vec![0; n];
        self.read_chunks(at, &mut out)?;
        Ok(out)
    }
    fn array<const N: usize>(&self, at: u64) -> Result<[u8; N]> {
        let mut out = [0; N];
        self.read_into(at, &mut out)?;
        Ok(out)
    }
    fn read_into(&self, at: u64, out: &mut [u8]) -> Result<()> {
        self.check_range(at, out.len())?;
        self.read_chunks(at, out)
    }
    fn check_range(&self, at: u64, n: usize) -> Result<()> {
        if self.cancel.is_requested() {
            return Err(Error::Canceled);
        }
        if at.checked_add(n as u64).is_none_or(|end| end > self.len) {
            return Err(Error::Invalid("truncated encoded extent"));
        }
        Ok(())
    }
    fn read_chunks(&self, at: u64, out: &mut [u8]) -> Result<()> {
        for (i, dst) in out.chunks_mut(MAX_READ_BYTES).enumerate() {
            {
                let mut m = self.meter.lock().expect("private meter");
                if m.remaining < dst.len() as u64 {
                    return Err(Error::Limit("source operation read budget"));
                }
                m.remaining -= dst.len() as u64;
                m.bytes += dst.len() as u64;
                m.max_read = m.max_read.max(dst.len());
            }
            let r = self.source.lock().expect("serial source").read_exact_at(
                at + (i * MAX_READ_BYTES) as u64,
                dst,
                &self.cancel,
            );
            source::complete_read(r, &self.cancel)?;
        }
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mp3,
    Ogg,
}
struct Stream {
    access: Access,
    kind: Kind,
    at: u64,
    buf: Vec<u8>,
    offset: usize,
    serial: Option<u32>,
    seq: u32,
    continuation: bool,
    eos: bool,
    // Only the three headers need full packet materialization. Audio framing
    // needs its bounded length and first byte across laces/pages.
    packet: Vec<u8>,
    packet_len: usize,
    packet_first: Option<u8>,
    #[cfg(test)]
    appended_packet_bytes: usize,
    headers: usize,
    granule: Option<u64>,
    mp3_shape: Option<(u32, usize, u8)>,
    units: u64,
    expected_units: Option<u64>,
    mpeg_bytes: u64,
    expected_mpeg_bytes: Option<u64>,
    reliable_trim: bool,
}
impl Stream {
    fn new(access: Access, kind: Kind) -> Self {
        Self {
            access,
            kind,
            at: 0,
            buf: vec![],
            offset: 0,
            serial: None,
            seq: 0,
            continuation: false,
            eos: false,
            packet: vec![],
            packet_len: 0,
            packet_first: None,
            #[cfg(test)]
            appended_packet_bytes: 0,
            headers: 0,
            granule: None,
            mp3_shape: None,
            units: 0,
            expected_units: None,
            mpeg_bytes: 0,
            expected_mpeg_bytes: None,
            reliable_trim: false,
        }
    }
    fn next(&mut self) -> Result<bool> {
        if self.at == self.access.len {
            if self.kind == Kind::Ogg && (!self.eos || self.continuation || self.headers != 3) {
                return Err(Error::Invalid("missing complete Ogg EOS"));
            }
            if self.expected_units.is_some_and(|n| n != self.units) {
                return Err(Error::Invalid("MP3 declared frame count"));
            }
            if self
                .expected_mpeg_bytes
                .is_some_and(|n| n != self.mpeg_bytes)
            {
                return Err(Error::Invalid("MP3 declared byte count"));
            }
            return Ok(false);
        }
        if self.eos {
            return Err(Error::Unsupported("chained or trailing Ogg stream"));
        }
        self.buf = if self.kind == Kind::Mp3 {
            self.mp3()?
        } else {
            self.ogg()?
        };
        self.offset = 0;
        Ok(true)
    }
    // The previous physical unit is fully consumed before next() runs. Reuse
    // that owner's backing without reading ahead or allocating a replacement
    // for every unit. Exact growth retains the existing maximum-unit bound.
    fn unit_buffer(&mut self, len: usize) -> Vec<u8> {
        let mut bytes = std::mem::take(&mut self.buf);
        self.offset = 0;
        bytes.clear();
        bytes.reserve_exact(len);
        bytes.resize(len, 0);
        bytes
    }
    fn mp3(&mut self) -> Result<Vec<u8>> {
        if self.at == 0 && self.access.len >= 10 {
            let h = self.access.array::<10>(0)?;
            if &h[..3] == b"ID3" {
                let classify = |error: crate::source_envelope::Error| {
                    if error.class() == crate::source_envelope::Class::Unsupported {
                        Error::Unsupported("ID3 envelope profile")
                    } else {
                        Error::Invalid("ID3 envelope header/footer")
                    }
                };
                let envelope = match crate::source_envelope::parse_header(&h, self.access.len)
                    .map_err(classify)?
                {
                    crate::source_envelope::Acquisition::Verified(envelope) => envelope,
                    crate::source_envelope::Acquisition::FooterRequired(pending) => {
                        let footer = self.access.array::<10>(pending.footer_offset())?;
                        crate::source_envelope::verify_footer(pending, &footer).map_err(classify)?
                    }
                };
                // Opaque physical extent never consumes actual header-read work.
                self.at = envelope.audio_start();
            }
        }
        if self.access.len - self.at == 128 && self.access.array::<3>(self.at)? == *b"TAG" {
            self.at = self.access.len;
            return Ok(vec![]);
        }
        let h = self.access.array::<4>(self.at)?;
        let (size, rate, channels, version) = mp3_header(&h)?;
        let shape = (rate, channels, version);
        if self.mp3_shape.is_some_and(|s| s != shape) {
            return Err(Error::ConfigurationChanged);
        }
        self.mp3_shape = Some(shape);
        // Acquire the complete declared physical frame before the bounded CRC
        // prefix helper, metadata interpretation, or native demux sees bytes.
        self.access.check_range(self.at, size)?;
        let mut data = self.unit_buffer(size);
        self.access.read_chunks(self.at, &mut data)?;
        // The physical extent was calculated from the first header read. Do
        // not publish a different header acquired with the complete frame,
        // including changes in fields outside the MPEG CRC helper's remit.
        if data[..4] != h {
            return Err(Error::Invalid("changed MP3 frame header"));
        }
        let crc_version = match version {
            3 => crate::mp3_crc::MpegVersion::V1,
            2 => crate::mp3_crc::MpegVersion::V2,
            0 => crate::mp3_crc::MpegVersion::V25,
            _ => unreachable!("validated MPEG version"),
        };
        let protection = crate::mp3_crc::validate_mpeg_crc(&data, crc_version, channels as u8)
            .map_err(|_| Error::Invalid("MP3 MPEG CRC/header"))?;
        let protected = matches!(protection, crate::mp3_crc::Protection::Verified { .. });
        self.at += size as u64;
        let side = if version == 3 {
            if channels == 1 { 17 } else { 32 }
        } else if channels == 1 {
            9
        } else {
            17
        };
        let tag = 4 + side;
        if data.len() >= tag + 8
            && (&data[tag..tag + 4] == b"Xing" || &data[tag..tag + 4] == b"Info")
            && data[if protected { 6 } else { 4 }..tag]
                .iter()
                .all(|b| *b == 0)
        {
            if self.units != 0 {
                return Err(Error::Invalid("MP3 repeated Xing tag"));
            }
            let flags = be32(&data[tag + 4..]);
            if flags & !15 != 0 {
                return Err(Error::Unsupported("Xing flags/frame-count profile"));
            }
            let mut ext = tag + 8;
            let count = if flags & 1 != 0 {
                let count = u64::from(be32(
                    data.get(ext..ext + 4)
                        .ok_or(Error::Invalid("Xing count extent"))?,
                ));
                if count == 0 {
                    return Err(Error::Invalid("empty Xing declaration"));
                }
                ext += 4;
                Some(count)
            } else {
                None
            };
            for (flag, width) in [(2, 4), (4, 100), (8, 4)] {
                if flags & flag != 0 {
                    data.get(ext..ext + width)
                        .ok_or(Error::Invalid("Xing optional field extent"))?;
                    ext += width;
                }
            }
            if let Some(lame) = data.get(ext..ext + 24) {
                let reliable_trim = matches!(&lame[..4], b"LAME" | b"Lavf" | b"Lavc");
                if reliable_trim {
                    // MPEG protection does not cover the trim/count extension.
                    // Authenticate its distinct tag checksum before publishing
                    // any protected metadata facts; preserve unprotected policy.
                    if protected {
                        crate::mp3_crc::validate_lame_tag_crc(&data, ext + 34)
                            .map_err(|_| Error::Invalid("MP3 LAME tag CRC"))?;
                    }
                    let trim = (u32::from(lame[21]) << 16)
                        | (u32::from(lame[22]) << 8)
                        | u32::from(lame[23]);
                    let delay = u64::from((trim >> 12) + 529);
                    let padding = u64::from(trim & 4095);
                    if padding < 529
                        || count.is_some_and(|count| {
                            delay + padding - 529 > count * if version == 3 { 1152 } else { 576 }
                        })
                    {
                        return Err(Error::Invalid("impossible MP3 trim"));
                    }
                    self.reliable_trim = true;
                }
            }
            self.expected_units = count.map(|count| count + 1);
        }
        if protected && data.get(36..40) == Some(b"VBRI") && data[6..36].iter().all(|b| *b == 0) {
            return Err(Error::Unsupported("protected VBRI profile"));
        }
        if data.get(36..40) == Some(b"VBRI") && data[4..36].iter().all(|b| *b == 0) {
            if self.units != 0 {
                return Err(Error::Invalid("MP3 repeated VBRI tag"));
            }
            let header = data
                .get(36..62)
                .ok_or(Error::Invalid("VBRI fixed extent"))?;
            if u16::from_be_bytes(header[4..6].try_into().unwrap()) != 1 {
                return Err(Error::Unsupported("VBRI version"));
            }
            let bytes = u64::from(be32(&header[10..]));
            let count = u64::from(be32(&header[14..]));
            if bytes == 0 || count == 0 || bytes > self.access.len {
                return Err(Error::Invalid("VBRI count/bytes declaration"));
            }
            let entries = usize::from(u16::from_be_bytes(header[18..20].try_into().unwrap()));
            let width = usize::from(u16::from_be_bytes(header[22..24].try_into().unwrap()));
            if entries != 0 && !(1..=4).contains(&width) {
                return Err(Error::Invalid("VBRI table entry width"));
            }
            let end = entries
                .checked_mul(width)
                .and_then(|n| n.checked_add(62))
                .ok_or(Error::Invalid("VBRI table extent"))?;
            data.get(62..end)
                .ok_or(Error::Invalid("VBRI table extent"))?;
            // The native demuxer consumes one metadata frame and publishes count
            // audio frames. Delay and optional seek-table semantics grant no trim.
            self.expected_units = Some(count + 1);
            self.expected_mpeg_bytes = Some(bytes);
        }
        if self.units == 0
            && let Some(units) = self.expected_units
        {
            // A declaration includes this metadata frame. Even the shortest
            // admitted, unpadded frame must physically fit for every remaining
            // unit. Include trailing bytes in this conservative upper bound;
            // never scan a long source to disprove an impossible declaration.
            let minimum_frame_bytes =
                if version == 3 { 144000 * 32 } else { 72000 * 8 } / u64::from(rate);
            if units - 1 > (self.access.len - self.at) / minimum_frame_bytes {
                return Err(Error::Invalid("MP3 declared frame count"));
            }
        }
        self.units += 1;
        self.mpeg_bytes = self
            .mpeg_bytes
            .checked_add(data.len() as u64)
            .ok_or(Error::Limit("MP3 byte count"))?;
        if self.expected_units.is_some_and(|n| self.units > n) {
            return Err(Error::Invalid("MP3 past declared frame count"));
        }
        Ok(data)
    }
    fn ogg(&mut self) -> Result<Vec<u8>> {
        let h = self.access.array::<27>(self.at)?;
        if &h[..4] != b"OggS" || h[4] != 0 || h[5] & !7 != 0 {
            return Err(Error::Invalid("Ogg page header"));
        }
        let serial = le32(&h[14..]);
        let seq = le32(&h[18..]);
        if let Some(s) = self.serial {
            if s != serial {
                return Err(Error::Unsupported("multiplexed Ogg stream"));
            }
            if h[5] & 2 != 0
                || seq != self.seq
                || (h[26] != 0 && (h[5] & 1 != 0) != self.continuation)
            {
                return Err(Error::Invalid("Ogg sequence/continuation"));
            }
        } else {
            if h[5] != 2 || seq != 0 {
                return Err(Error::Invalid("Ogg BOS"));
            }
            self.serial = Some(serial);
        }
        self.seq = seq
            .checked_add(1)
            .ok_or(Error::Limit("Ogg page sequence"))?;
        let mut lace_storage = [0; 255];
        let laces = &mut lace_storage[..h[26] as usize];
        self.access.read_into(self.at + 27, laces)?;
        if laces.is_empty() {
            let mut page = self.unit_buffer(h.len());
            page.copy_from_slice(&h);
            let expected = le32(&page[22..]);
            page[22..26].fill(0);
            if ogg_crc(&page) != expected {
                return Err(Error::Invalid("Ogg page CRC"));
            }
            if h[5] & 2 != 0 {
                return Err(Error::Unsupported("empty Vorbis BOS page"));
            }
            // An empty page completes no packet, including at EOS. It cannot
            // introduce a fresh timestamp or alter the pending packet state.
            if u64::from_le_bytes(h[6..14].try_into().unwrap()) != u64::MAX {
                return Err(Error::Invalid("empty Ogg page granule"));
            }
            if h[5] & 4 != 0 {
                let end = self
                    .at
                    .checked_add(27)
                    .ok_or(Error::Limit("Ogg EOS extent"))?;
                if self.continuation
                    || self.packet_len != 0
                    || self.headers != 3
                    || end != self.access.len
                {
                    return Err(Error::Invalid("empty Ogg EOS extent/packet"));
                }
                let granule = self
                    .granule
                    .ok_or(Error::Invalid("empty Ogg EOS missing prior granule"))?;
                self.eos = true;
                self.access.facts.lock().unwrap().end_granule = Some(granule);
            }
            page[22..26].copy_from_slice(&expected.to_le_bytes());
            // Physical bytes/work advance. No packet, header, granule, frame or
            // progress-slice state changes for a page with no completed packet.
            self.at += 27;
            self.units += 1;
            return Ok(page);
        }
        let n = laces.iter().map(|v| usize::from(*v)).sum::<usize>();
        let payload = h.len() + laces.len();
        let mut page = self.unit_buffer(payload + n);
        page[..h.len()].copy_from_slice(&h);
        page[h.len()..payload].copy_from_slice(laces);
        self.access
            .read_into(self.at + payload as u64, &mut page[payload..])?;
        let expected = le32(&page[22..]);
        page[22..26].fill(0);
        if ogg_crc(&page) != expected {
            return Err(Error::Invalid("Ogg page CRC"));
        }
        page[22..26].copy_from_slice(&expected.to_le_bytes());
        let mut at = 27 + laces.len();
        for len in laces.iter() {
            let len = *len as usize;
            let cap = if self.headers < 3 {
                HEADER_PACKET
            } else {
                MAX_PACKET_BYTES
            };
            if self.packet_len + len > cap {
                return Err(Error::Limit("Ogg packet bytes"));
            }
            if self.headers < 3 {
                let required = self.packet_len + len;
                if required > self.packet.capacity() {
                    // Keep geometric growth for fragmented headers, but never
                    // request backing beyond the admitted header bound. An
                    // uncapped Vec growth doubles 65,280 bytes to 130,560 for
                    // the last 256 bytes of a valid 64-KiB header.
                    let capacity = required.max(self.packet.capacity() * 2).min(HEADER_PACKET);
                    self.packet
                        .try_reserve_exact(capacity - self.packet.len())
                        .map_err(|_| Error::Limit("Ogg header allocation"))?;
                }
                self.packet.extend_from_slice(&page[at..at + len]);
                #[cfg(test)]
                {
                    self.appended_packet_bytes += len;
                }
            } else if self.packet_len == 0 && len != 0 {
                self.packet_first = Some(page[at]);
            }
            self.packet_len += len;
            at += len;
            if len < 255 {
                if self.headers < 3 {
                    validate_vorbis_header(self.headers, &self.packet, &self.access.cancel)?;
                    self.headers += 1;
                    if self.headers == 3 {
                        self.packet = Vec::new();
                    } else {
                        self.packet.clear();
                    }
                } else if self.packet_first.is_none_or(|b| b & 1 != 0) {
                    return Err(Error::Invalid("Vorbis audio packet"));
                }
                self.packet_len = 0;
                self.packet_first = None;
            }
        }
        self.continuation = laces.last() == Some(&255);
        let granule = u64::from_le_bytes(page[6..14].try_into().unwrap());
        if granule != u64::MAX {
            if self.granule.is_some_and(|g| granule < g) {
                return Err(Error::Invalid("Ogg backward granule"));
            }
            self.granule = Some(granule);
        }
        self.eos = page[5] & 4 != 0;
        if self.eos {
            self.access.facts.lock().unwrap().end_granule = Some(granule);
        }
        if self.eos
            && (self.continuation
                || granule == u64::MAX
                || self.at + page.len() as u64 != self.access.len)
        {
            return Err(Error::Invalid("Ogg EOS extent/granule"));
        }
        self.at += page.len() as u64;
        self.units += 1;
        Ok(page)
    }
}
impl io::Read for Stream {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        if dst.is_empty() {
            return Ok(0);
        }
        if self.access.cancel.is_requested() {
            self.access
                .meter
                .lock()
                .unwrap()
                .fault
                .get_or_insert(Error::Canceled);
            return Err(io::Error::other("canceled"));
        }
        if self.offset == self.buf.len() {
            // A rejected refill owns no publishable unit, even if it reused a
            // successful backing. Check once per unit, not per buffered copy.
            if self.access.meter.lock().unwrap().fault.is_some() {
                return Err(io::Error::other("Source owner failed"));
            }
            match self.next() {
                Ok(false) => return Ok(0),
                Ok(true) => {}
                Err(e) => {
                    self.access.meter.lock().unwrap().fault.get_or_insert(e);
                    return Err(io::Error::other("strict encoded framing failed"));
                }
            }
            if self.buf.is_empty() {
                return self.read(dst);
            }
        }
        let n = dst
            .len()
            .min(self.buf.len() - self.offset)
            .min(MAX_READ_BYTES);
        dst[..n].copy_from_slice(&self.buf[self.offset..self.offset + n]);
        self.offset += n;
        Ok(n)
    }
}
impl Seek for Stream {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "origin replay only",
        ))
    }
}
impl MediaSource for Stream {
    fn is_seekable(&self) -> bool {
        false
    }
    fn byte_len(&self) -> Option<u64> {
        None
    }
}
fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
static OGG_CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut crc = (index as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};
fn ogg_crc(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for b in bytes {
        crc = (crc << 8) ^ OGG_CRC_TABLE[((crc >> 24) as u8 ^ *b) as usize];
    }
    crc
}
fn mp3_header(h: &[u8]) -> Result<(usize, u32, usize, u8)> {
    let v = (h[1] >> 3) & 3;
    let layer = (h[1] >> 1) & 3;
    let bi = (h[2] >> 4) as usize;
    let ri = ((h[2] >> 2) & 3) as usize;
    if h[0] != 255 || h[1] & 224 != 224 {
        return Err(Error::Invalid("MPEG sync"));
    }
    if h[1] & 0xf6 == 0xf0 {
        return Err(Error::Unsupported(
            "AAC ADTS requires qualified optional FFmpeg",
        ));
    }
    if v == 1 || layer == 0 || bi == 15 || ri == 3 || h[3] & 3 == 2 {
        return Err(Error::Invalid("reserved MPEG header fields"));
    }
    if layer != 1 || bi == 0 {
        return Err(Error::Unsupported("MPEG Layer III/free-format profile"));
    }
    let rate = [44100, 48000, 32000][ri]
        / if v == 3 {
            1
        } else if v == 2 {
            2
        } else {
            4
        };
    let kbps = if v == 3 {
        [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ][bi]
    } else {
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][bi]
    };
    let size = (if v == 3 { 144000 } else { 72000 }) * kbps / rate + u32::from((h[2] >> 1) & 1);
    Ok((size as usize, rate, if h[3] >> 6 == 3 { 1 } else { 2 }, v))
}

fn validate_vorbis_header(index: usize, b: &[u8], cancel: &Cancellation) -> Result<()> {
    cancel.check().map_err(|_| Error::Canceled)?;
    if b.len() < 7 || b[1..7] != *b"vorbis" || b[0] != [1, 3, 5][index] {
        return Err(Error::Unsupported("Ogg Vorbis I header order"));
    }
    if index == 0 {
        if b.len() != 30
            || le32(&b[7..]) != 0
            || !(1..=8).contains(&b[11])
            || !source_rate_supported(le32(&b[12..]))
            || b[29] != 1
        {
            return Err(Error::Unsupported("Vorbis identification profile"));
        }
        let lo = b[28] & 15;
        let hi = b[28] >> 4;
        if lo < 6 || hi > 13 || lo > hi {
            return Err(Error::Invalid("Vorbis block sizes"));
        }
    } else if index == 1 {
        let mut at = 7usize;
        let word = |at: usize| -> Result<usize> {
            Ok(le32(
                b.get(at..at + 4)
                    .ok_or(Error::Invalid("Vorbis comment extent"))?,
            ) as usize)
        };
        at = at
            .checked_add(4 + word(at)?)
            .ok_or(Error::Limit("Vorbis comment length"))?;
        let count = word(at)?;
        at += 4;
        if count > 4096 {
            return Err(Error::Limit("Vorbis comment count"));
        }
        for _ in 0..count {
            cancel.check().map_err(|_| Error::Canceled)?;
            at = at
                .checked_add(4 + word(at)?)
                .ok_or(Error::Limit("Vorbis comment length"))?;
        }
        if b.get(at) != Some(&1) || at + 1 != b.len() {
            return Err(Error::Invalid("Vorbis comment framing"));
        }
    } else {
        symphonia_codec_vorbis::resource::SetupBooks::quote(b, || cancel.is_requested())
            .map_err(crate::resources::vorbis_fault)?;
    }
    Ok(())
}

/// The original physical SSND descriptor and the exact committed PCM range.
/// Block alignment adds only opaque prefix/suffix, never holes between frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AiffView {
    present: bool,
    sound_data_origin: u64,
    physical_bytes: u64,
    offset: u64,
    block_size: u32,
    pcm_bytes: u64,
}
enum Body {
    Compressed(Box<dyn FormatReader>),
    Aiff {
        offset: u64,
        align: usize,
        frame: u64,
        total: u64,
        view: AiffView,
    },
}
impl Body {
    fn aiff_view(&self) -> Option<AiffView> {
        match self {
            Self::Aiff { view, .. } => Some(*view),
            Self::Compressed(_) => None,
        }
    }
}
// Count-less Xing/LAME needs a known terminal interval before native tail trim.
// Retain only original encoded packets; the original decoder still owns PCM.
struct Mp3Tail {
    packets: VecDeque<Packet>,
    capacity: usize,
    packet_frames: u64,
    trailing: u64,
    end: Option<i64>,
    #[cfg(test)]
    peak_bytes: usize,
}
pub(crate) const fn mp3_tail_control_bytes() -> usize {
    std::mem::size_of::<Option<Mp3Tail>>()
}
impl Mp3Tail {
    fn new(spec: &StreamSpec) -> Result<Option<Self>> {
        let trailing = match spec.trim {
            Trim::DecoderOwned { trailing, .. }
                if spec.container == Container::Mp3
                    && spec.declared_frames.is_none()
                    && trailing != 0 =>
            {
                trailing
            }
            _ => return Ok(None),
        };
        if trailing > 4095 - 529 {
            return Err(Error::Invalid("MP3 trailing trim extent"));
        }
        let packet_frames = if spec.sample_rate >= 32000 { 1152 } else { 576 };
        let capacity = trailing.div_ceil(packet_frames) as usize + 1;
        let mut packets = VecDeque::new();
        packets
            .try_reserve_exact(capacity)
            .map_err(|_| Error::Limit("MP3 tail descriptors"))?;
        if capacity > crate::resources::MP3_TAIL_PACKET_SLOTS
            || packets.capacity() > crate::resources::MP3_TAIL_PACKET_SLOTS
        {
            return Err(Error::Limit("MP3 tail descriptor capacity"));
        }
        Ok(Some(Self {
            packets,
            capacity,
            packet_frames,
            trailing,
            end: None,
            #[cfg(test)]
            peak_bytes: 0,
        }))
    }
    fn next(
        &mut self,
        format: &mut dyn FormatReader,
        meter: &source::SharedMeter,
        cancel: &Cancellation,
    ) -> Result<Option<Packet>> {
        while self.end.is_none() && self.packets.len() < self.capacity {
            let result = format.next_packet().map_err(Error::Backend);
            let Some(packet) = source::complete(meter, cancel, result)? else {
                let raw_end = self
                    .packets
                    .back()
                    .and_then(|p| p.pts.get().checked_add(p.dur.get() as i64))
                    .ok_or(Error::Invalid("MP3 missing terminal interval"))?;
                self.end = Some(
                    raw_end
                        .checked_sub(self.trailing as i64)
                        .filter(|n| *n >= 0)
                        .ok_or(Error::Invalid("MP3 trim exceeds coded extent"))?,
                );
                break;
            };
            // Derived from the supported LayerIII rate/bitrate/padding tables.
            // Pinned MpaReader emits one original frame per packet.
            if packet.data.len() > crate::resources::MP3_TAIL_MAX_PACKET_BYTES
                || packet.dur.get() != self.packet_frames
            {
                return Err(Error::Invalid("MP3 tail original packet extent"));
            }
            self.packets.push_back(packet);
            #[cfg(test)]
            {
                self.peak_bytes = self
                    .peak_bytes
                    .max(self.packets.iter().map(|p| p.data.len()).sum());
            }
        }
        let Some(mut packet) = self.packets.pop_front() else {
            return Ok(None);
        };
        if let Some(end) = self.end {
            let packet_end = packet
                .pts
                .get()
                .checked_add(packet.dur.get() as i64)
                .ok_or(Error::Limit("MP3 tail timestamp"))?;
            let trim = packet_end.saturating_sub(end).max(0) as u64;
            packet.trim_end =
                Duration::new(trim.min(packet.dur.get().saturating_sub(packet.trim_start.get())));
        }
        Ok(Some(packet))
    }
}
pub(crate) struct Expanded {
    source: Shared,
    cancel: Cancellation,
    meter: source::SharedMeter,
    facts: Arc<Mutex<Facts>>,
    body: Option<Body>,
    mp3_tail: Option<Mp3Tail>,
    decoder: Option<Box<dyn AudioDecoder>>,
    params: AudioCodecParameters,
    vorbis_resources: Option<crate::resources::OriginalVorbisReceipt>,
    vorbis_budget: crate::resources::VorbisBudget,
    aiff_view: Option<AiffView>,
    pub spec: StreamSpec,
    pub identity: SourceIdentity,
    pub segment: Segment,
    pub cursor: u64,
    next: u64,
    pending: usize,
    used: usize,
    packets: u64,
    failed: bool,
    end: Option<End>,
    whole_stream: bool,
    pub observed: Option<u64>,
}
impl Expanded {
    #[cfg(test)]
    pub fn open(
        source: Box<dyn AdmittedSource>,
        cancel: Cancellation,
        segment: Segment,
    ) -> Result<Self> {
        Self::open_with_budget(
            source,
            cancel,
            segment,
            crate::resources::VorbisBudget::DynamicExistingFences,
        )
    }
    pub(crate) fn open_with_budget(
        source: Box<dyn AdmittedSource>,
        cancel: Cancellation,
        segment: Segment,
        vorbis_budget: crate::resources::VorbisBudget,
    ) -> Result<Self> {
        let identity = identity(source.as_ref())?;
        let source = Arc::new(Mutex::new(source));
        let meter = Arc::new(Mutex::new(source::Meter::default()));
        meter.lock().unwrap().remaining = MAX_HEADER_BYTES;
        let facts = Arc::new(Mutex::new(Facts::default()));
        let access = Access {
            source: source.clone(),
            cancel: cancel.clone(),
            meter: meter.clone(),
            facts: facts.clone(),
            len: identity.size,
        };
        let (body, params, spec) = open_body(access)?;
        fault(&meter, &cancel)?;
        let mp3_tail = Mp3Tail::new(&spec)?;
        let mut vorbis_resources = None;
        let decoder = codec(
            &params,
            &identity,
            crate::resources::VorbisConstruction::Open(segment),
            &cancel,
            vorbis_budget,
            &mut vorbis_resources,
        )?;
        let aiff_view = body.aiff_view();
        Ok(Self {
            source,
            cancel,
            meter,
            facts,
            body: Some(body),
            mp3_tail,
            decoder: Some(decoder),
            params,
            vorbis_resources,
            vorbis_budget,
            aiff_view,
            spec,
            identity,
            segment,
            cursor: 0,
            next: 0,
            pending: 0,
            used: 0,
            packets: 0,
            failed: false,
            end: None,
            whole_stream: true,
            observed: None,
        })
    }
    fn access(&self) -> Access {
        Access {
            source: self.source.clone(),
            cancel: self.cancel.clone(),
            meter: self.meter.clone(),
            facts: self.facts.clone(),
            len: self.identity.size,
        }
    }
    pub(crate) fn vorbis_resources(&self) -> Option<crate::resources::VorbisResourceView<'_>> {
        self.vorbis_resources
            .as_ref()
            .map(|original| crate::resources::VorbisResourceView {
                source: &self.identity,
                original,
                selected_header_bytes: self.params.extra_data.as_ref().map_or(0, |v| v.len()),
            })
    }
    pub fn work(&self) -> Work {
        let m = self.meter.lock().unwrap();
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
        fault(&self.meter, &self.cancel)
    }
    pub fn read(
        &mut self,
        expected: Segment,
        mut output: Output<'_>,
        repr: Representation,
    ) -> Result<Read> {
        self.check(expected)?;
        bridge::validate_output(&output, repr, self.spec.channels)?;
        let r = self.read_inner(&mut output);
        if r.is_err() {
            self.failed = true;
        }
        r
    }
    fn read_inner(&mut self, output: &mut Output<'_>) -> Result<Read> {
        if let Some(e) = &self.end {
            return Ok(Read::End(e.clone()));
        }
        self.meter.lock().unwrap().remaining = MAX_PACKET_BYTES as u64 + 2 * MAX_READ_BYTES as u64;
        if self.used == self.pending && !self.fill()? {
            return Ok(Read::End(self.end.clone().unwrap()));
        }
        let count = (output.shape().1 / self.spec.channels).min(self.pending - self.used);
        let decoded = self.decoder.as_ref().ok_or(Error::Failed)?.last_decoded();
        let slice = decoded.slice(self.used..self.used + count);
        bridge::copy(slice, self.spec.native, output, count * self.spec.channels)?;
        fault(&self.meter, &self.cancel)?;
        let start = self.cursor;
        self.cursor += count as u64;
        self.used += count;
        Ok(Read::Chunk(PresentationChunk {
            segment: self.segment,
            stream_id: self.spec.stream_id,
            spec_revision: self.spec.revision,
            start_frame: start,
            frames: count,
        }))
    }
    pub fn with_native<R>(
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
        self.meter.lock().unwrap().remaining = MAX_PACKET_BYTES as u64 + 2 * MAX_READ_BYTES as u64;
        if self.used == self.pending && !self.fill()? {
            return Ok(NativeRead::End(self.end.clone().unwrap()));
        }
        let count = capacity.min(self.pending - self.used);
        let chunk = PresentationChunk {
            segment: self.segment,
            stream_id: self.spec.stream_id,
            spec_revision: self.spec.revision,
            start_frame: self.cursor,
            frames: count,
        };
        fault(&self.meter, &self.cancel)?;
        let buf = self.decoder.as_ref().ok_or(Error::Failed)?.last_decoded();
        let value = bridge::lend(
            buf.slice(self.used..self.used + count),
            self.spec.native,
            scratch,
            &chunk,
            f,
        )?;
        fault(&self.meter, &self.cancel)?;
        self.used += count;
        self.cursor += count as u64;
        Ok(NativeRead::Chunk { chunk, value })
    }
    fn fill(&mut self) -> Result<bool> {
        // Fully trimmed packets and the first Vorbis overlap packet can be empty.
        for _ in 0..8192 {
            fault(&self.meter, &self.cancel)?;
            let access = self.access();
            let result = match self.body.as_mut().ok_or(Error::Failed)? {
                Body::Compressed(f) => match self.mp3_tail.as_mut() {
                    Some(tail) => tail.next(f.as_mut(), &self.meter, &self.cancel),
                    None => f.next_packet().map_err(Error::Backend),
                },
                Body::Aiff {
                    offset,
                    align,
                    frame,
                    total,
                    ..
                } => {
                    let n = (*total - *frame).min(AIFF_PACKET_FRAMES);
                    if n == 0 {
                        Ok(None)
                    } else {
                        let p = Packet::new(
                            0,
                            Timestamp::new(*frame as i64),
                            Duration::new(n),
                            access
                                .get(*offset + *frame * *align as u64, n as usize * *align)?
                                .into_boxed_slice(),
                        );
                        *frame += n;
                        Ok(Some(p))
                    }
                }
            };
            let Some(packet) = source::complete(&self.meter, &self.cancel, result)? else {
                self.finish()?;
                return Ok(false);
            };
            if packet.track_id != self.spec.stream_id || packet.data.len() > MAX_PACKET_BYTES {
                return Err(Error::Limit("selected packet identity/bytes"));
            }
            // Pinned MP3 PacketBuilder::trimmed_dur leaves dur at the raw
            // block duration. Ogg logical packets already subtract both trims.
            // Account for that metadata difference only: the decoder consumes
            // the original trim fields once. Fully trimmed MP3 blocks saturate
            // to zero. Retained PTS is raw PTS + start trim.
            let pts = packet
                .pts
                .get()
                .checked_add(packet.trim_start.get() as i64)
                .ok_or(Error::Limit("retained timestamp"))?;
            let dur = if self.spec.container == Container::Mp3 {
                packet
                    .dur
                    .get()
                    .saturating_sub(packet.trim_start.get())
                    .saturating_sub(packet.trim_end.get())
            } else {
                packet.dur.get()
            };
            if dur > MAX_FRAME_FRAMES as u64
                || packet.trim_start.get() > MAX_FRAME_FRAMES as u64
                || packet.trim_end.get() > MAX_FRAME_FRAMES as u64
            {
                return Err(Error::Limit("packet frame/trim extent"));
            }
            let decoded = self
                .decoder
                .as_mut()
                .ok_or(Error::Failed)?
                .decode(&packet)
                .map_err(|error| {
                    if let Some(receipt) = self.vorbis_resources.as_ref()
                        && let Some(q) = symphonia_codec_vorbis::full_resource::take_failure(
                            receipt.codec.owner_id,
                        )
                    {
                        return crate::resources::vorbis_fault(q);
                    }
                    Error::Backend(error)
                })?;
            if decoded.spec().rate() != self.spec.sample_rate
                || canonical_mask(decoded.spec().channels()) != Some(self.spec.channel_mask)
            {
                return Err(Error::ConfigurationChanged);
            }
            let correct = match self.spec.native {
                NativeEncoding::F32 => matches!(&decoded, GenericAudioBufferRef::F32(_)),
                NativeEncoding::F64 => matches!(&decoded, GenericAudioBufferRef::F64(_)),
                NativeEncoding::Integer {
                    container_bits,
                    signed,
                    ..
                } => matches!(
                    (container_bits, signed, &decoded),
                    (8, false, GenericAudioBufferRef::U8(_))
                        | (8, true, GenericAudioBufferRef::S8(_))
                        | (16, true, GenericAudioBufferRef::S16(_))
                        | (24, true, GenericAudioBufferRef::S24(_))
                        | (32, true, GenericAudioBufferRef::S32(_))
                ),
            };
            if !correct {
                return Err(Error::ConfigurationChanged);
            }
            let frames = decoded.frames();
            self.packets += 1;
            if frames > MAX_FRAME_FRAMES || frames as u64 != dur {
                return Err(Error::Invalid("decoded retained packet duration"));
            }
            if frames == 0 {
                continue;
            }
            if pts < 0
                || self
                    .spec
                    .time_base
                    .ticks_to_frames(pts as u64, self.spec.sample_rate)?
                    != self.next
            {
                return Err(Error::Invalid("retained packet timeline"));
            }
            self.next = self
                .next
                .checked_add(frames as u64)
                .ok_or(Error::Limit("presentation cursor"))?;
            if self.spec.declared_frames.is_some_and(|n| self.next > n) {
                return Err(Error::Invalid("decoded past declared extent"));
            }
            self.pending = frames;
            self.used = 0;
            return Ok(true);
        }
        Err(Error::Limit("empty packet work"))
    }
    fn finish(&mut self) -> Result<()> {
        if self.spec.declared_frames.is_some_and(|n| n != self.next)
            || self.observed.is_some_and(|n| n != self.next)
        {
            return Err(Error::Invalid("truncated or changed presentation extent"));
        }
        if self.spec.container == Container::OggVorbis
            && self.facts.lock().unwrap().end_granule != Some(self.next)
        {
            return Err(Error::Invalid("Vorbis EOS granule/count mismatch"));
        }
        let verify = self.decoder.as_mut().ok_or(Error::Failed)?.finalize();
        if verify.verify_ok == Some(false) {
            return Err(Error::Invalid("decoder verification"));
        }
        self.observed = Some(self.next);
        self.end = Some(End {
            segment: self.segment,
            observed_frames: self.next,
            verification: if !self.whole_stream {
                Verification::NotWholeStreamAfterSeek
            } else {
                Verification::Unavailable
            },
        });
        Ok(())
    }
    pub fn seek(&mut self, expected: Segment, target: u64, generation: u64) -> Result<SeekReceipt> {
        self.check(expected)?;
        if generation <= self.segment.decode_generation {
            return Err(Error::StaleGeneration);
        }
        if self
            .spec
            .declared_frames
            .or(self.observed)
            .is_some_and(|n| target > n)
        {
            return Err(Error::SeekOutOfRange);
        }
        let r = self.seek_inner(target, generation);
        if r.is_err() {
            self.failed = true;
        }
        r
    }
    fn seek_inner(&mut self, target: u64, generation: u64) -> Result<SeekReceipt> {
        // A replay owns no predecessor codec or demuxer while acquiring the
        // successor. Failure leaves explicit None slots and a terminal owner;
        // published position/generation remain unchanged until complete success.
        owner::retire(&mut self.decoder);
        self.vorbis_resources.take();
        self.mp3_tail.take();
        drop(self.body.take());
        self.pending = 0;
        self.used = 0;
        let aiff = self.spec.container == Container::Aiff;
        self.meter.lock().unwrap().remaining = if aiff {
            AIFF_SEEK_READ_BYTES
        } else {
            MAX_SEEK_READ_BYTES
        };
        self.facts.lock().unwrap().end_granule = None;
        let (body, params, spec) = open_body(self.access())?;
        fault(&self.meter, &self.cancel)?;
        if spec != self.spec
            || params.codec != self.params.codec
            || body.aiff_view() != self.aiff_view
            // An unchanged scalar/layout/count does not authenticate the
            // original Vorbis setup. Even an unused codebook can change while
            // preserving all exposed facts and valid carrier CRCs. The old
            // params already own the original bytes; compare before acquiring
            // a candidate codec or publishing a seek generation.
            || (params.codec == CODEC_ID_VORBIS && params.extra_data != self.params.extra_data)
        {
            return Err(Error::ConfigurationChanged);
        }
        let mp3_tail = Mp3Tail::new(&spec)?;
        let mut receipt = None;
        let mut construction = self.segment;
        construction.decode_generation = generation;
        let decoder = codec(
            &params,
            &self.identity,
            crate::resources::VorbisConstruction::Reconstruction(construction),
            &self.cancel,
            self.vorbis_budget,
            &mut receipt,
        )?;
        self.vorbis_resources = receipt;
        self.body = Some(body);
        self.mp3_tail = mp3_tail;
        self.decoder = Some(decoder);
        self.whole_stream = target == 0;
        self.next = 0;
        self.pending = 0;
        self.used = 0;
        self.end = None;
        let anchor = if aiff {
            self.position_aiff(target)?
        } else {
            let bytes_at_open = self.meter.lock().unwrap().bytes;
            let mut slices = 0u64;
            // One slice admits at most MAX_SEEK_READ_BYTES and fill's 8192
            // packets without retained output. Renew only after strictly positive
            // decoded source-frame progress, never on reads/empty packets. Since
            // each successful slice advances at least one frame, there are at
            // most target slices, plus bounded header admission. Memory remains
            // one packet/decoded block, independent of the requested position.
            while self.next < target {
                let before = self.next;
                slices = slices
                    .checked_add(1)
                    .ok_or(Error::Limit("seek slice count"))?;
                if !self.fill()? {
                    return Err(Error::SeekOutOfRange);
                }
                if self.next <= before {
                    return Err(Error::Limit("seek made no source-frame progress"));
                }
                let bytes = self.meter.lock().unwrap().bytes - bytes_at_open;
                if slices > target
                    || u128::from(bytes) > u128::from(slices) * u128::from(MAX_SEEK_READ_BYTES)
                {
                    return Err(Error::Limit("cumulative seek work"));
                }
                if self.next >= target {
                    self.used = self.pending - (self.next - target) as usize;
                    break;
                }
                self.used = self.pending;
                fault(&self.meter, &self.cancel)?;
                self.meter.lock().unwrap().remaining = MAX_SEEK_READ_BYTES;
            }
            0
        };
        // Cancellation after the final decode/discard must not publish success.
        #[cfg(test)]
        aiff_seek_tests::before_commit(&self.cancel);
        fault(&self.meter, &self.cancel)?;
        if identity(self.source.lock().unwrap().as_ref())? != self.identity {
            return Err(Error::Invalid("changed source identity during seek"));
        }
        self.cursor = target;
        self.segment.decode_generation = generation;
        if aiff && let Some(end) = &mut self.end {
            end.segment = self.segment;
        }
        Ok(SeekReceipt {
            requested_frame: target,
            anchor_frame: anchor,
            discarded_frames: target - anchor,
            segment: self.segment,
        })
    }
    fn position_aiff(&mut self, target: u64) -> Result<u64> {
        let anchor = target.saturating_sub(1);
        let Body::Aiff {
            offset,
            align,
            frame,
            total,
            ..
        } = self.body.as_mut().ok_or(Error::Failed)?
        else {
            return Err(Error::ConfigurationChanged);
        };
        if target > *total || !(1..=16).contains(align) {
            return Err(Error::SeekOutOfRange);
        }
        let audio_end = total
            .checked_mul(*align as u64)
            .and_then(|n| offset.checked_add(n))
            .ok_or(Error::Limit("AIFF seek extent"))?;
        let at = anchor
            .checked_mul(*align as u64)
            .and_then(|n| offset.checked_add(n))
            .ok_or(Error::Limit("AIFF seek offset"))?;
        if audio_end > self.identity.size || at > audio_end {
            return Err(Error::Invalid("AIFF seek source extent"));
        }
        *frame = anchor;
        self.next = anchor;
        // PCM needs no reservoir or overlap. One predecessor frame also handles
        // exact EOF without locating a nonexistent packet or fabricating End.
        if self.fill()? {
            self.used = (target - anchor) as usize;
            if self.used > self.pending {
                return Err(Error::Invalid("AIFF seek retained packet"));
            }
        } else if target != 0 {
            return Err(Error::SeekOutOfRange);
        }
        fault(&self.meter, &self.cancel)?;
        Ok(anchor)
    }
}
fn fault(m: &source::SharedMeter, c: &Cancellation) -> Result<()> {
    source::complete(m, c, Ok(()))
}
fn codec(
    params: &AudioCodecParameters,
    identity: &SourceIdentity,
    construction: crate::resources::VorbisConstruction,
    cancel: &Cancellation,
    budget: crate::resources::VorbisBudget,
    receipt: &mut Option<crate::resources::OriginalVorbisReceipt>,
) -> Result<Box<dyn AudioDecoder>> {
    if !matches!(
        params.codec,
        CODEC_ID_MP3
            | CODEC_ID_VORBIS
            | CODEC_ID_PCM_S8
            | CODEC_ID_PCM_U8
            | CODEC_ID_PCM_S16BE
            | CODEC_ID_PCM_S24BE
            | CODEC_ID_PCM_S32BE
            | CODEC_ID_PCM_S16LE
            | CODEC_ID_PCM_S24LE
            | CODEC_ID_PCM_S32LE
            | CODEC_ID_PCM_F32BE
            | CODEC_ID_PCM_F64BE
    ) {
        return Err(Error::Unsupported("expanded codec factory"));
    }
    owner::acquire(|| {
        let options = AudioDecoderOptions::default().gapless(true).verify(true);
        if params.codec == CODEC_ID_VORBIS {
            // Explicit path construction is required: a downstream workspace
            // need not honor this standalone manifest's registry patches.
            let original = crate::resources::OriginalConstructorReservation::acquire(
                params,
                identity,
                construction,
                cancel,
                budget,
            )?;
            let (decoder, facts) = original.construct(&options)?;
            *receipt = Some(facts);
            return Ok(decoder);
        }
        symphonia::default::get_codecs()
            .make_audio_decoder(
                params,
                &AudioDecoderOptions::default().gapless(true).verify(true),
            )
            .map_err(Error::Backend)
    })
}
fn open_body(access: Access) -> Result<(Body, AudioCodecParameters, StreamSpec)> {
    let meter = access.meter.clone();
    let previous = meter.lock().unwrap().remaining;
    let header_budget = previous.min(MAX_HEADER_BYTES);
    meter.lock().unwrap().remaining = header_budget;
    let result = open_body_inner(access);
    let used = header_budget - meter.lock().unwrap().remaining;
    meter.lock().unwrap().remaining = previous - used;
    result
}
fn open_body_inner(access: Access) -> Result<(Body, AudioCodecParameters, StreamSpec)> {
    let magic = access.get(0, 4)?;
    if magic == b"FORM" {
        return aiff(access);
    }
    let kind = if magic == b"OggS" {
        Kind::Ogg
    } else {
        Kind::Mp3
    };
    let meter = access.meter.clone();
    let cancel = access.cancel.clone();
    let mut stream = Stream::new(access, kind);
    // Validate first unit before probing; no non-Vorbis Ogg or MPEG Layer I/II
    // reaches a demuxer, including under later Cargo feature unification.
    stream.next()?;
    let reliable_trim = stream.reliable_trim;
    let mss = MediaSourceStream::new(Box::new(stream), Default::default());
    let result = symphonia::default::get_probe().probe(
        &Hint::new(),
        mss,
        FormatOptions::default(),
        Default::default(),
    );
    let format = source::complete(&meter, &cancel, result.map_err(Error::Backend))?;
    if format.tracks().len() != 1 {
        return Err(Error::Unsupported("exactly one logical audio stream"));
    }
    let track = &format.tracks()[0];
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or(Error::Unsupported("selected audio parameters"))?
        .clone();
    if params.codec
        != if kind == Kind::Mp3 {
            CODEC_ID_MP3
        } else {
            CODEC_ID_VORBIS
        }
    {
        return Err(Error::Unsupported("content codec pair"));
    }
    let rate = params.sample_rate.ok_or(Error::Invalid("sample rate"))?;
    let raw_mask = super::channel_mask(params.channels.as_ref())
        .ok_or(Error::Unsupported("positioned native layout"))?;
    // Pinned MP3 demux says FL for mono; its decoder uses codec-defined MONO (FC).
    let mask = if raw_mask == 1 { 4 } else { raw_mask };
    let rate_floor = if kind == Kind::Mp3 {
        8000
    } else {
        MIN_SOURCE_SAMPLE_RATE
    };
    if !(rate_floor..=MAX_SOURCE_SAMPLE_RATE).contains(&rate)
        || !(1..=8).contains(&mask.count_ones())
        || params
            .extra_data
            .as_ref()
            .is_some_and(|b| b.len() > HEADER_PACKET + if kind == Kind::Ogg { 30 } else { 0 })
    {
        return Err(Error::Limit("selected descriptors"));
    }
    let tb = track.time_base.ok_or(Error::Invalid("selected timebase"))?;
    if u64::from(tb.numer.get()) * u64::from(rate) != u64::from(tb.denom.get()) {
        return Err(Error::Unsupported("non-sample codec timebase"));
    }
    let trim = if kind == Kind::Ogg {
        Trim::VorbisGranules
    } else if reliable_trim {
        Trim::DecoderOwned {
            leading: u64::from(
                track
                    .delay
                    .ok_or(Error::Invalid("invalid LAME trim metadata"))?,
            ),
            trailing: u64::from(
                track
                    .padding
                    .ok_or(Error::Invalid("invalid LAME padding metadata"))?,
            ),
        }
    } else {
        Trim::Unknown
    };
    let spec = StreamSpec {
        container: if kind == Kind::Mp3 {
            Container::Mp3
        } else {
            Container::OggVorbis
        },
        sample_rate: rate,
        channel_mask: mask,
        channels: mask.count_ones() as usize,
        native: NativeEncoding::F32,
        declared_frames: track.num_frames,
        trim,
        time_base: Rational {
            numerator: tb.numer.get(),
            denominator: tb.denom.get(),
        },
        stream_id: track.id,
        revision: 1,
    };
    Ok((Body::Compressed(format), params, spec))
}
fn aiff(access: Access) -> Result<(Body, AudioCodecParameters, StreamSpec)> {
    let h = access.get(0, 12)?;
    let aifc = &h[8..12] == b"AIFC";
    if !aifc && &h[8..12] != b"AIFF" {
        return Err(Error::Unsupported("FORM container"));
    }
    if u64::from(be32(&h[4..])) + 8 != access.len {
        return Err(Error::Invalid("AIFF FORM extent"));
    }
    let mut at = 12u64;
    let mut comm = None;
    let mut data = None;
    let mut fver = false;
    for _ in 0..4096 {
        if at == access.len {
            break;
        }
        let h = access.get(at, 8)?;
        let len = u64::from(be32(&h[4..]));
        let end = at
            .checked_add(8 + len + (len & 1))
            .ok_or(Error::Limit("AIFF chunk extent"))?;
        if end > access.len {
            return Err(Error::Invalid("AIFF chunk extent"));
        }
        match &h[..4] {
            b"COMM" => {
                if comm.is_some() {
                    return Err(Error::Invalid("AIFF COMM order/count"));
                }
                if !(18..=256).contains(&len) {
                    return Err(Error::Unsupported("AIFF COMM profile"));
                }
                comm = Some(access.get(at + 8, len as usize)?);
            }
            b"FVER" => {
                if !aifc || fver || len != 4 || access.get(at + 8, 4)? != [0xa2, 0x80, 0x51, 0x40] {
                    return Err(Error::Invalid("AIFC version"));
                }
                fver = true;
            }
            b"SSND" => {
                if data.is_some() || len < 8 {
                    return Err(Error::Invalid("AIFF SSND order/count"));
                }
                let b = access.get(at + 8, 8)?;
                let skip = u64::from(be32(&b));
                // Offset padding is opaque and skipped, not read/materialized.
                // Bound its physical SSND extent independently of header work.
                if skip > len - 8 {
                    return Err(Error::Invalid("AIFF SSND offset extent"));
                }
                data = Some(AiffView {
                    present: true,
                    sound_data_origin: at + 16,
                    physical_bytes: len - 8,
                    offset: skip,
                    block_size: be32(&b[4..]),
                    pcm_bytes: 0,
                });
            }
            _ => {}
        }
        at = end;
    }
    if at != access.len {
        return Err(Error::Limit("AIFF chunks"));
    }
    let b = comm.ok_or(Error::Invalid("missing AIFF COMM"))?;
    let channels = u16::from_be_bytes(b[..2].try_into().unwrap()) as usize;
    let total = u64::from(be32(&b[2..]));
    let bits = u16::from_be_bytes(b[6..8].try_into().unwrap());
    if !(1..=2).contains(&channels) {
        return Err(Error::Unsupported("AIFF layout profile"));
    }
    let exp = u16::from_be_bytes(b[8..10].try_into().unwrap());
    let mant = u64::from_be_bytes(b[10..18].try_into().unwrap());
    if !(16383..=16401).contains(&exp) || mant >> 63 != 1 {
        return Err(Error::Unsupported("AIFF integral sample rate"));
    }
    let shift = 63 - (exp - 16383);
    let rate = mant >> shift;
    if mant & ((1u64 << shift) - 1) != 0
        || !(u64::from(MIN_SOURCE_SAMPLE_RATE)..=u64::from(MAX_SOURCE_SAMPLE_RATE)).contains(&rate)
    {
        return Err(Error::Unsupported("AIFF sample rate"));
    }
    let (little, floating, unsigned) = if aifc {
        if !fver || b.len() < 24 || 23 + usize::from(b[22]) > b.len() {
            return Err(Error::Invalid("AIFC COMM/version"));
        }
        match &b[18..22] {
            b"NONE" | b"twos" => (false, false, false),
            b"sowt" => (true, false, false),
            b"raw " if bits == 8 => (false, false, true),
            b"in24" if bits == 24 => (false, false, false),
            b"in32" if bits == 32 => (false, false, false),
            b"fl32" if bits == 32 => (false, true, false),
            b"fl64" if bits == 64 => (false, true, false),
            _ => return Err(Error::Unsupported("AIFC compression")),
        }
    } else {
        if b.len() != 18 {
            return Err(Error::Invalid("AIFF COMM length"));
        }
        (false, false, false)
    };
    if !floating && !(1..=32).contains(&bits) {
        return Err(Error::Unsupported("AIFF integer precision"));
    }
    // sampleSize is valid precision; physical PCM uses full high-aligned bytes.
    // Give the codec the storage width to avoid applying a second valid-bit shift.
    let stored = bits.div_ceil(8) * 8;
    let align = channels * usize::from(stored / 8);
    let pcm_bytes = total
        .checked_mul(align as u64)
        .ok_or(Error::Limit("AIFF PCM extent"))?;
    let mut view = match data {
        Some(view) => view,
        None if total == 0 => AiffView {
            present: false,
            sound_data_origin: access.len,
            physical_bytes: 0,
            offset: 0,
            block_size: 0,
            pcm_bytes: 0,
        },
        None => return Err(Error::Invalid("missing AIFF SSND")),
    };
    let available = view.physical_bytes - view.offset;
    // Declared sample frames are contiguous. For block-aligned data the rest
    // is opaque suffix padding; no bytes after the committed PCM range reach
    // the decoder. Keep the existing exact-count policy for block_size zero.
    if pcm_bytes > available || (view.block_size == 0 && pcm_bytes != available) {
        return Err(Error::Invalid("AIFF PCM count/partial frame"));
    }
    view.pcm_bytes = pcm_bytes;
    let offset = view
        .sound_data_origin
        .checked_add(view.offset)
        .filter(|n| {
            n.checked_add(pcm_bytes)
                .is_some_and(|end| end <= access.len)
        })
        .ok_or(Error::Invalid("AIFF PCM source range"))?;
    let codec = match (stored, little, floating, unsigned) {
        (8, _, false, true) => CODEC_ID_PCM_U8,
        (8, _, false, false) => CODEC_ID_PCM_S8,
        (16, false, false, false) => CODEC_ID_PCM_S16BE,
        (24, false, false, false) => CODEC_ID_PCM_S24BE,
        (32, false, false, false) => CODEC_ID_PCM_S32BE,
        (16, true, false, false) => CODEC_ID_PCM_S16LE,
        (24, true, false, false) => CODEC_ID_PCM_S24LE,
        (32, true, false, false) => CODEC_ID_PCM_S32LE,
        (32, false, true, false) => CODEC_ID_PCM_F32BE,
        (64, false, true, false) => CODEC_ID_PCM_F64BE,
        _ => unreachable!(),
    };
    let mask = if channels == 1 { 4 } else { 3 };
    let mut params = AudioCodecParameters::new();
    params
        .for_codec(codec)
        .with_sample_rate(rate as u32)
        .with_bits_per_sample(u32::from(stored))
        .with_bits_per_coded_sample(u32::from(stored))
        .with_channels(Channels::Positioned(Position::from_bits(mask).unwrap()))
        .with_max_frames_per_packet(1152);
    let spec = StreamSpec {
        container: Container::Aiff,
        sample_rate: rate as u32,
        channel_mask: mask as u32,
        channels,
        native: if floating {
            if bits == 32 {
                NativeEncoding::F32
            } else {
                NativeEncoding::F64
            }
        } else {
            NativeEncoding::Integer {
                signed: !unsigned,
                container_bits: stored as u8,
                valid_bits: bits as u8,
            }
        },
        declared_frames: Some(total),
        trim: Trim::NoDelayOrPadding,
        time_base: Rational {
            numerator: 1,
            denominator: rate as u32,
        },
        stream_id: 0,
        revision: 1,
    };
    Ok((
        Body::Aiff {
            offset,
            align,
            frame: 0,
            total,
            view,
        },
        params,
        spec,
    ))
}
pub(crate) fn probe(source: Box<dyn AdmittedSource>, cancel: Cancellation) -> Result<ProbeResult> {
    let identity = identity(source.as_ref())?;
    let source = Arc::new(Mutex::new(source));
    let meter = Arc::new(Mutex::new(source::Meter::default()));
    meter.lock().unwrap().remaining = MAX_HEADER_BYTES;
    let result = open_body(Access {
        source,
        cancel: cancel.clone(),
        meter: meter.clone(),
        facts: Arc::new(Mutex::new(Facts::default())),
        len: identity.size,
    });
    let (body, params, stream) = source::complete(&meter, &cancel, result)?;
    if params.codec == CODEC_ID_VORBIS {
        let mut receipt = None;
        let decoder = codec(
            &params,
            &identity,
            crate::resources::VorbisConstruction::ProvisionalProbe,
            &cancel,
            crate::resources::VorbisBudget::DynamicExistingFences,
            &mut receipt,
        )?;
        drop(decoder);
    }
    drop(body);
    drop(params);
    fault(&meter, &cancel)?;
    Ok(ProbeResult {
        identity,
        decode_capability: decode_capability(stream.container),
        stream,
        capability_revision: CAPABILITY_REVISION,
        text_metadata: MetadataAvailability::NotProvidedByDecoder,
    })
}

fn canonical_mask(channels: &Channels) -> Option<u32> {
    super::channel_mask(Some(channels)).map(|m| if m == 1 { 4 } else { m })
}

#[cfg(test)]
#[path = "../../../dev/tests/decoder_ogg_framing.rs"]
mod framing_tests;

#[cfg(test)]
#[path = "../../../dev/tests/decoder_read_path_20261023.rs"]
mod read_path_tests;

#[cfg(test)]
#[path = "../../../dev/tests/decoder_aiff_seek_boundary_20261024.rs"]
mod aiff_seek_tests;

#[cfg(test)]
#[path = "../../../dev/tests/decoder_envelope_generalization_20261102.rs"]
mod envelope_generalization_tests;

#[cfg(test)]
#[path = "../../../dev/tests/decoder_mp3_tags_generalization_20261102.rs"]
mod mp3_tag_generalization_tests;

#[cfg(test)]
#[path = "../../../dev/tests/decoder_pcm_width_float_20261102.rs"]
mod pcm_width_float_tests;

#[cfg(test)]
#[path = "../../../dev/tests/decoder_unit_buffer_reuse_20261109.rs"]
mod unit_buffer_reuse_tests;

#[cfg(test)]
#[path = "../../../dev/tests/decoder_mp3_admission_20261109.rs"]
mod mp3_admission_tests;
