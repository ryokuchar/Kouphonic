//! Extent-checked artwork framing. No whole-media or generic tag parser reads.
//! All large buffers live under the caller's single JOB_BYTES reservation.
use super::*;
use crate::metadata::reader::ReadOperation;
use std::cell::Cell;
use std::fs::File;

const ENVELOPE: usize = 12 * 1024 * 1024;
const READ_ALLOWANCE: usize = 32 * 1024 * 1024;
const COUNT: usize = 256;
const MP4_PREFIX_BYTES: u64 = 64 * 1024;
const MP4_PREFIX_BOXES: usize = 64;
#[derive(Default)]
pub(super) struct Work {
    read: Cell<usize>,
    units: Cell<usize>,
}
impl Work {
    #[cfg(test)]
    pub(super) fn bytes_read(&self) -> usize {
        self.read.get()
    }
    fn unit(&self) -> Result<(), LoadError> {
        let n = self.units.get() + 1;
        if n > COUNT {
            return over();
        }
        self.units.set(n);
        Ok(())
    }
}
pub(super) struct Candidate {
    pub bytes: Vec<u8>,
    pub ordinal: usize,
    jpeg: Option<super::decode::JpegAdmission>,
}
impl Candidate {
    pub(super) fn thumbnail(
        &self,
        edge: u32,
        cancel: &AtomicBool,
        work: &mut super::jpeg_progressive::Work,
    ) -> Result<(u32, u32, Vec<u8>), LoadError> {
        super::decode::thumbnail_with_work(&self.bytes, self.jpeg.as_ref(), edge, cancel, work)
    }
}
struct Input<'a> {
    file: File,
    operation: ReadOperation,
    len: u64,
    work: &'a Work,
    cancel: &'a AtomicBool,
}
impl Input<'_> {
    fn charge(&self, at: u64, n: usize) -> Result<(), LoadError> {
        canceled(self.cancel)?;
        extent(at, n as u64, self.len)?;
        let read = self
            .work
            .read
            .get()
            .checked_add(n)
            .ok_or(LoadError::Terminal(Terminal::OverBudget))?;
        if n > ENVELOPE || read > READ_ALLOWANCE {
            return over();
        }
        self.work.read.set(read);
        Ok(())
    }
    fn array<const N: usize>(&mut self, at: u64) -> Result<[u8; N], LoadError> {
        self.charge(at, N)?;
        let mut b = [0; N];
        self.operation
            .read_at(&self.file, at, &mut b, self.cancel)?;
        checkpoint(self.cancel, 1)?;
        Ok(b)
    }
    fn read(&mut self, at: u64, n: usize) -> Result<Vec<u8>, LoadError> {
        self.charge(at, n)?;
        let mut b = vec![0; n];
        self.operation
            .read_at(&self.file, at, &mut b, self.cancel)?;
        checkpoint(self.cancel, 1)?;
        Ok(b)
    }
}
fn extent(at: u64, n: u64, end: u64) -> Result<u64, LoadError> {
    at.checked_add(n)
        .filter(|v| *v <= end)
        .ok_or(LoadError::Terminal(Terminal::Malformed))
}
fn be(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
fn le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn take<'a>(b: &'a [u8], p: &mut usize, n: usize) -> Result<&'a [u8], LoadError> {
    let end = extent(*p as u64, n as u64, b.len() as u64)? as usize;
    let v = &b[*p..end];
    *p = end;
    Ok(v)
}
fn zero<'a>(b: &'a [u8], p: &mut usize, wide: bool) -> Result<&'a [u8], LoadError> {
    let start = *p;
    loop {
        if take(b, p, if wide { 2 } else { 1 })?
            .iter()
            .all(|v| *v == 0)
        {
            return Ok(&b[start..*p - if wide { 2 } else { 1 }]);
        }
    }
}
struct Selection<'a> {
    selected: Option<Candidate>,
    ordinal: usize,
    rejected: &'a [usize],
    work: &'a Work,
    front: bool,
    saw: bool,
    error: Option<Terminal>,
    cancel: &'a AtomicBool,
}
impl Selection<'_> {
    fn admit_picture(&mut self, len: usize) -> Result<Option<usize>, LoadError> {
        self.saw = true;
        let ordinal = self.ordinal;
        self.ordinal += 1;
        canceled(self.cancel)?;
        if self.rejected.contains(&ordinal) {
            return Ok(None);
        }
        if len > MAX_ENCODED_BYTES {
            self.error = Some(Terminal::OverBudget);
            return Ok(None);
        }
        Ok(Some(ordinal))
    }
    fn picture(&mut self, bytes: &[u8], front: bool) -> Result<(), LoadError> {
        let Some(ordinal) = self.admit_picture(bytes.len())? else {
            return Ok(());
        };
        if !super::decode::supported(bytes) {
            return Ok(());
        }
        if self.selected.is_none() || (front && !self.front) {
            let (bytes, jpeg) = match super::decode::admit_candidate(bytes, self.cancel) {
                Ok(prepared) => prepared,
                Err(LoadError::Terminal(t)) => {
                    self.error = Some(t);
                    return Ok(());
                }
                Err(e) => return Err(e),
            };
            self.selected = Some(Candidate {
                bytes: bytes.into_owned(),
                ordinal,
                jpeg,
            });
            self.front = front;
        }
        Ok(())
    }
    fn finish(self) -> Result<Option<Candidate>, LoadError> {
        if self.selected.is_none() && self.saw {
            Err(LoadError::Terminal(
                self.error.unwrap_or(Terminal::Unsupported),
            ))
        } else {
            Ok(self.selected)
        }
    }
}
pub(super) fn extract(
    source: &IdentifiedSource,
    cancel: &AtomicBool,
    work: &Work,
    rejected: &[usize],
) -> Result<Option<Candidate>, LoadError> {
    let mut r = Input {
        file: crate::import_source::open_verified_overlapped(source)
            .map_err(|_| LoadError::SourceUnavailable)?,
        operation: ReadOperation::new()?,
        len: source.size,
        work,
        cancel,
    };
    let h = r.read(0, r.len.min(12) as usize)?;
    let mut out = Selection {
        selected: None,
        ordinal: 0,
        rejected,
        work,
        front: false,
        saw: false,
        error: None,
        cancel,
    };
    if h.starts_with(b"fLaC") {
        flac(&mut r, &mut out)?;
    } else if h.starts_with(b"ID3") {
        let len = r.len;
        id3(&mut r, 0, len, &mut out)?;
        ape(&mut r, &mut out)?;
    } else if h.starts_with(b"RIFF") || h.starts_with(b"RF64") || h.starts_with(b"FORM") {
        chunks(&mut r, &h, &mut out)?;
    } else if h.starts_with(b"OggS") {
        ogg(&mut r, &mut out)?;
    } else if h.starts_with(b"wvpk") || (h.len() >= 2 && h[0] == 0xff && h[1] & 0xe0 == 0xe0) {
        // Decisive audio signatures precede weak BMFF box tags, as in playback.
        ape(&mut r, &mut out)?;
    } else if mp4_prefix(&mut r, &h)? {
        let len = r.len;
        let mut count = 0;
        mp4(&mut r, 0, len, 0, &mut count, &mut out)?;
    } else if h.starts_with(b"\xff") {
        ape(&mut r, &mut out)?;
    } else {
        return unsupported();
    }
    canceled(cancel)?;
    out.finish()
}
/// Match playback's checked BMFF prefix policy without searching payload bytes.
/// Recognition has its own bounds; extraction retains its total work/read caps.
fn mp4_prefix(r: &mut Input<'_>, first: &[u8]) -> Result<bool, LoadError> {
    if first.len() < 8
        || !matches!(
            &first[4..8],
            b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide"
        )
    {
        return Ok(false);
    }
    let mut at = 0u64;
    for index in 0..MP4_PREFIX_BOXES {
        r.work.unit()?;
        if at.checked_add(8).is_none_or(|end| end > MP4_PREFIX_BYTES) {
            return over();
        }
        let h = if index == 0 {
            first[..8].try_into().unwrap()
        } else {
            r.array::<8>(at)?
        };
        let (size, head) = match be(&h) {
            0 => (r.len - at, 8),
            1 => {
                if at.checked_add(16).is_none_or(|end| end > MP4_PREFIX_BYTES) {
                    return over();
                }
                (u64::from_be_bytes(r.array::<8>(at + 8)?), 16)
            }
            size => (u64::from(size), 8),
        };
        if size < head {
            return malformed();
        }
        let end = extent(at, size, r.len)?;
        match &h[4..8] {
            b"ftyp" => {
                if size < head + 8 || !(size - head).is_multiple_of(4) {
                    return malformed();
                }
                return Ok(true);
            }
            b"moov" | b"mdat" => return Ok(true),
            _ => {
                if end == r.len {
                    return unsupported();
                }
                at = end;
            }
        }
    }
    over()
}
fn flac(r: &mut Input<'_>, out: &mut Selection) -> Result<(), LoadError> {
    let mut p = 4;
    for index in 0..COUNT {
        r.work.unit()?;
        let h = r.read(p, 4)?;
        let n = be(&[0, h[1], h[2], h[3]]) as usize;
        let start = p + 4;
        p = extent(start, n as u64, r.len)?;
        if index == 0 && (h[0] & 127 != 0 || n != 34) {
            return malformed();
        }
        match h[0] & 127 {
            6 => flac_picture(r, start, p, out)?,
            4 => comments(&r.read(start, n)?, out, false)?,
            127 => return malformed(),
            _ => (),
        }
        if h[0] & 128 != 0 {
            return Ok(());
        }
    }
    over()
}
/// Inspect large PICTURE framing without acquiring the encoded payload. Keep
/// the existing envelope for admitted blocks; an oversized picture can be
/// skipped by its checked extent so a later bounded alternative stays usable.
fn flac_picture(
    r: &mut Input<'_>,
    start: u64,
    end: u64,
    out: &mut Selection,
) -> Result<(), LoadError> {
    let size = (end - start) as usize;
    if size > MAX_ENCODED_BYTES {
        extent(start, 8, end)?;
        let h = r.array::<8>(start)?;
        let mime_len = be(&h[4..]) as u64;
        let mime_start = start + 8;
        let mut at = extent(mime_start, mime_len, end)?;
        if mime_len == 3 && r.array::<3>(mime_start)? == *b"-->" {
            if size > ENVELOPE {
                return over();
            }
            out.saw = true;
            return Ok(());
        }
        extent(at, 4, end)?;
        let description_len = u64::from(be(&r.array::<4>(at)?));
        at = extent(at + 4, description_len, end)?;
        // Four dimension hints precede the authoritative encoded length.
        extent(at, 20, end)?;
        let encoded = be(&r.array::<4>(at + 16)?) as usize;
        let image_start = at + 20;
        if extent(image_start, encoded as u64, end)? != end {
            return malformed();
        }
        if encoded > MAX_ENCODED_BYTES {
            out.admit_picture(encoded)?;
            return Ok(());
        }
    }
    picture(&r.read(start, size)?, out)
}
fn picture(b: &[u8], out: &mut Selection) -> Result<(), LoadError> {
    let mut p = 0;
    let kind = be(take(b, &mut p, 4)?);
    let n = be(take(b, &mut p, 4)?) as usize;
    let mime = take(b, &mut p, n)?;
    if mime == b"-->" {
        out.saw = true;
        return Ok(());
    }
    let n = be(take(b, &mut p, 4)?) as usize;
    take(b, &mut p, n)?;
    take(b, &mut p, 16)?; // Declared dimensions are hints; decoder header is authoritative.
    let n = be(take(b, &mut p, 4)?) as usize;
    let image = take(b, &mut p, n)?;
    if p != b.len() {
        return malformed();
    }
    out.picture(image, kind == 3)
}
fn syncsafe(b: &[u8]) -> Result<u64, LoadError> {
    if b.iter().any(|v| *v > 127) {
        return malformed();
    }
    Ok(b.iter().fold(0, |n, v| n * 128 + u64::from(*v)))
}
fn prefix<const N: usize>(
    r: &mut Input<'_>,
    at: &mut u64,
    end: u64,
    cap: u64,
) -> Result<[u8; N], LoadError> {
    let next = extent(*at, N as u64, end)?;
    if next > cap {
        return over();
    }
    let b = r.array(*at)?;
    *at = next;
    Ok(b)
}
fn apic_prefix(
    r: &mut Input<'_>,
    body: u64,
    end: u64,
    version: u8,
) -> Result<Option<(u64, u8)>, LoadError> {
    let cap = body + (end - body).min(65536);
    let mut at = body;
    let encoding = prefix::<1>(r, &mut at, end, cap)?[0];
    if encoding > 3 {
        return Ok(None);
    }
    let linked = if version == 2 {
        prefix::<3>(r, &mut at, end, cap)? == *b"-->"
    } else {
        let mut first = [0; 3];
        let mut n = 0;
        loop {
            let b = prefix::<1>(r, &mut at, end, cap)?[0];
            if b == 0 {
                break;
            }
            if n < 3 {
                first[n] = b;
            }
            n += 1;
        }
        n == 3 && first == *b"-->"
    };
    if linked {
        return Ok(None);
    }
    let kind = prefix::<1>(r, &mut at, end, cap)?[0];
    if matches!(encoding, 1 | 2) {
        while prefix::<2>(r, &mut at, end, cap)? != [0; 2] {}
    } else {
        while prefix::<1>(r, &mut at, end, cap)? != [0] {}
    }
    Ok(Some((at, kind)))
}
fn id3(r: &mut Input<'_>, start: u64, limit: u64, out: &mut Selection) -> Result<(), LoadError> {
    let h = r.read(start, 10)?;
    if &h[..3] != b"ID3" {
        return malformed();
    }
    if !matches!(h[3], 2..=4) || h[4] != 0 || h[5] != 0 {
        return unsupported();
    }
    let finish = extent(start + 10, syncsafe(&h[6..])?, limit)?;
    let mut p = start + 10;
    for _ in 0..COUNT {
        if p == finish {
            return Ok(());
        }
        r.work.unit()?;
        let size = if h[3] == 2 { 6 } else { 10 };
        if finish - p < size as u64 {
            if r.read(p, (finish - p) as usize)?.iter().all(|v| *v == 0) {
                return Ok(());
            }
            return malformed();
        }
        let f = r.read(p, size)?;
        if f.iter().all(|v| *v == 0) {
            return Ok(());
        }
        let n = if h[3] == 2 {
            be(&[0, f[3], f[4], f[5]]) as u64
        } else if h[3] == 4 {
            syncsafe(&f[4..8])?
        } else {
            u64::from(be(&f[4..8]))
        };
        let body = p + size as u64;
        p = extent(body, n, finish)?;
        let selected = if h[3] == 2 {
            &f[..3] == b"PIC"
        } else {
            &f[..4] == b"APIC"
        };
        if !selected {
            continue;
        }
        out.saw = true;
        if h[3] != 2 {
            // v2.3 status bits 7..5 and v2.4 bits 6..4 preserve/read-only
            // semantics; they do not transform APIC bytes. Reserved status
            // bits and every unqualified format transformation stay refused.
            let status = if h[3] == 3 { 0xe0 } else { 0x70 };
            if f[8] & !status != 0 || f[9] != 0 {
                continue;
            }
        }
        if n > (MAX_ENCODED_BYTES + 65536) as u64 {
            out.error = Some(Terminal::OverBudget);
            continue;
        }
        let (image_start, kind) = match apic_prefix(r, body, p, h[3]) {
            Ok(Some(v)) => v,
            Ok(None) => continue,
            Err(LoadError::Terminal(Terminal::OverBudget)) => {
                out.error = Some(Terminal::OverBudget);
                continue;
            }
            Err(e) => return Err(e),
        };
        let encoded = p - image_start;
        if encoded > MAX_ENCODED_BYTES as u64 {
            out.error = Some(Terminal::OverBudget);
            continue;
        }
        out.picture(&r.read(image_start, encoded as usize)?, kind == 3)?;
    }
    over()
}
fn chunks(r: &mut Input<'_>, h: &[u8], out: &mut Selection) -> Result<(), LoadError> {
    if h.len() < 12 {
        return malformed();
    }
    let big = &h[..4] == b"FORM";
    if (big && !matches!(&h[8..12], b"AIFF" | b"AIFC")) || (!big && &h[8..12] != b"WAVE") {
        return unsupported();
    }
    let declared = if big { be(&h[4..8]) } else { le(&h[4..8]) };
    let rf64 = &h[..4] == b"RF64";
    let mut limit = if rf64 {
        r.len
    } else {
        extent(8, u64::from(declared), r.len)?
    };
    let mut p = 12;
    let mut data_size = None;
    for index in 0..COUNT {
        if p == limit {
            return Ok(());
        }
        r.work.unit()?;
        extent(p, 8, limit)?;
        let c = r.read(p, 8)?;
        let raw = if big { be(&c[4..]) } else { le(&c[4..]) };
        let n = if rf64 && raw == u32::MAX && &c[..4] == b"data" {
            data_size.ok_or(LoadError::Terminal(Terminal::Malformed))?
        } else {
            u64::from(raw)
        };
        let body = p + 8;
        let end = extent(body, n, limit)?;
        if rf64 && index == 0 {
            if &c[..4] != b"ds64" || n < 28 {
                return malformed();
            }
            let ds = r.read(body, 28)?;
            limit = extent(8, u64::from_le_bytes(ds[..8].try_into().unwrap()), r.len)?;
            data_size = Some(u64::from_le_bytes(ds[8..16].try_into().unwrap()));
            if le(&ds[24..]) != 0 {
                return unsupported();
            }
        }
        if matches!(&c[..4], b"ID3 " | b"id3 ") {
            id3(r, body, end, out)?;
        }
        p = extent(end, n & 1, limit)?;
    }
    over()
}
fn comments(b: &[u8], out: &mut Selection, padding: bool) -> Result<(), LoadError> {
    let mut p = 0;
    let n = le(take(b, &mut p, 4)?) as usize;
    take(b, &mut p, n)?;
    let count = le(take(b, &mut p, 4)?) as usize;
    if count > COUNT {
        return over();
    }
    for _ in 0..count {
        out.work.unit()?;
        let n = le(take(b, &mut p, 4)?) as usize;
        let v = take(b, &mut p, n)?;
        if let Some(i) = v.iter().position(|v| *v == b'=') {
            if v[..i].eq_ignore_ascii_case(b"METADATA_BLOCK_PICTURE") {
                let decoded = base64(&v[i + 1..], out.cancel)?;
                picture(&decoded, out)?;
            } else if v[..i].eq_ignore_ascii_case(b"COVERART") {
                let decoded = base64(&v[i + 1..], out.cancel)?;
                out.picture(&decoded, false)?;
            }
        } else {
            return malformed();
        }
    }
    if !padding && p != b.len() {
        return malformed();
    }
    Ok(())
}
pub(super) fn base64(b: &[u8], cancel: &AtomicBool) -> Result<Vec<u8>, LoadError> {
    canceled(cancel)?;
    if !b.len().is_multiple_of(4) {
        return malformed();
    }
    if b.len() / 4 * 3 > MAX_ENCODED_BYTES + 65536 {
        return over();
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for (index, c) in b.as_chunks::<4>().0.iter().enumerate() {
        // Bound synchronous conversion between cancellation observations to
        // 64 KiB of encoded input, including input already resident in memory.
        if index != 0 && index.is_multiple_of(16384) {
            checkpoint(cancel, 9)?;
        }
        let mut n = 0u32;
        let mut pad = 0;
        for (i, v) in c.iter().enumerate() {
            let x = match v {
                b'A'..=b'Z' => v - b'A',
                b'a'..=b'z' => v - b'a' + 26,
                b'0'..=b'9' => v - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if i >= 2 => {
                    pad += 1;
                    0
                }
                _ => return malformed(),
            };
            if pad > 0 && *v != b'=' {
                return malformed();
            }
            n = n * 64 + u32::from(x);
        }
        if pad > 0 && index + 1 != b.len() / 4 {
            return malformed();
        }
        if (pad == 1 && n & 255 != 0) || (pad == 2 && n & 65535 != 0) {
            return malformed();
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad == 0 {
            out.push(n as u8);
        }
    }
    canceled(cancel)?;
    Ok(out)
}
pub(super) fn crc(b: &[u8]) -> u32 {
    let mut crc = 0u32;
    for v in b {
        crc ^= u32::from(*v) << 24;
        for _ in 0..8 {
            crc = if crc & 0x80000000 != 0 {
                (crc << 1) ^ 0x04c11db7
            } else {
                crc << 1
            };
        }
    }
    crc
}
fn ogg(r: &mut Input<'_>, out: &mut Selection) -> Result<(), LoadError> {
    let mut p = 0;
    let mut serial = None;
    let mut packet = Vec::with_capacity(ENVELOPE);
    let mut packets = 0;
    let mut opus = false;
    for sequence in 0..COUNT {
        r.work.unit()?;
        let mut h = r.read(p, 27)?;
        if &h[..4] != b"OggS" || h[4] != 0 || h[5] & !7 != 0 {
            return malformed();
        }
        let s = le(&h[14..]);
        if sequence == 0 {
            if h[5] & 3 != 2 {
                return malformed();
            }
            serial = Some(s);
        }
        if serial != Some(s) {
            return unsupported();
        }
        if le(&h[18..]) != sequence as u32
            || (h[5] & 1 != 0) != !packet.is_empty()
            || (sequence > 0 && h[5] & 2 != 0)
        {
            return malformed();
        }
        let lacing = r.read(p + 27, h[26] as usize)?;
        let body = r.read(
            p + 27 + lacing.len() as u64,
            lacing.iter().map(|v| *v as usize).sum(),
        )?;
        let expected = le(&h[22..]);
        h[22..26].fill(0);
        h.extend(&lacing);
        h.extend(&body);
        if crc(&h) != expected {
            return malformed();
        }
        p = extent(p, h.len() as u64, r.len)?;
        let mut at = 0;
        for n in lacing {
            if packet.len() + n as usize > ENVELOPE {
                return over();
            }
            packet.extend_from_slice(&body[at..at + n as usize]);
            at += n as usize;
            if n == 255 {
                continue;
            }
            if packets == 0 {
                opus = packet.starts_with(b"OpusHead");
                if opus {
                    if packet.len() < 19 || packet[8] != 1 {
                        return unsupported();
                    }
                } else if packet.len() != 30 || !packet.starts_with(b"\x01vorbis") {
                    return unsupported();
                }
            } else {
                let prefix: &[u8] = if opus { b"OpusTags" } else { b"\x03vorbis" };
                if !packet.starts_with(prefix) {
                    return malformed();
                }
                let mut b = &packet[prefix.len()..];
                if !opus {
                    b = b
                        .strip_suffix(&[1])
                        .ok_or(LoadError::Terminal(Terminal::Malformed))?;
                }
                return comments(b, out, opus);
            }
            packets += 1;
            packet.clear();
        }
        if h[5] & 4 != 0 {
            return malformed();
        }
    }
    over()
}
fn ape(r: &mut Input<'_>, out: &mut Selection) -> Result<(), LoadError> {
    let mut finish = r.len;
    if finish >= 128 && r.read(finish - 128, 3)? == b"TAG" {
        finish -= 128;
    }
    if finish < 32 {
        return Ok(());
    }
    let f = r.read(finish - 32, 32)?;
    if &f[..8] != b"APETAGEX" {
        return Ok(());
    }
    if le(&f[8..]) != 2000 {
        return unsupported();
    }
    let n = le(&f[12..]) as u64;
    let count = le(&f[16..]) as usize;
    let flags = le(&f[20..]);
    if n < 32 || n > finish {
        return malformed();
    }
    if n > ENVELOPE as u64 || count > COUNT {
        return over();
    }
    if flags & 0x7fffffff != 0 || f[24..].iter().any(|v| *v != 0) {
        return malformed();
    }
    let start = finish - n;
    if flags & 0x80000000 != 0 {
        if start < 32 {
            return malformed();
        }
        let h = r.read(start - 32, 32)?;
        if h[..20] != f[..20] || le(&h[20..]) != flags | 0x20000000 || h[24..] != f[24..] {
            return malformed();
        }
    }
    let b = r.read(start, (n - 32) as usize)?;
    let mut p = 0;
    for _ in 0..count {
        r.work.unit()?;
        let n = le(take(&b, &mut p, 4)?) as usize;
        let flags = le(take(&b, &mut p, 4)?);
        let key = zero(&b, &mut p, false)?;
        if !(2..=255).contains(&key.len()) || !key.iter().all(|v| (32..=126).contains(v)) {
            return malformed();
        }
        let value = take(&b, &mut p, n)?;
        if key.len() >= 10 && key[..10].eq_ignore_ascii_case(b"Cover Art ") {
            out.saw = true;
            if flags & !1 != 2 {
                continue;
            }
            let mut q = 0;
            zero(value, &mut q, false)?;
            out.picture(&value[q..], key.eq_ignore_ascii_case(b"Cover Art (Front)"))?;
        }
    }
    if p != b.len() {
        return malformed();
    }
    Ok(())
}
fn mp4(
    r: &mut Input<'_>,
    mut p: u64,
    limit: u64,
    depth: u8,
    count: &mut usize,
    out: &mut Selection,
) -> Result<(), LoadError> {
    while p < limit {
        r.work.unit()?;
        *count += 1;
        if *count > COUNT || depth > 6 {
            return over();
        }
        extent(p, 8, limit)?;
        let h = r.read(p, 8)?;
        let kind = &h[4..8];
        let n = be(&h);
        let (size, head) = if n == 1 {
            extent(p, 16, limit)?;
            (
                u64::from_be_bytes(r.read(p + 8, 8)?.try_into().unwrap()),
                16,
            )
        } else if n == 0 {
            (limit - p, 8)
        } else {
            (u64::from(n), 8)
        };
        if size < head {
            return malformed();
        }
        let body = p + head;
        let end = extent(p, size, limit)?;
        p = end;
        let next = match (depth, kind) {
            (0, b"moov") => Some((body, 1)),
            (1, b"udta") => Some((body, 2)),
            (1 | 2, b"meta") => {
                extent(body, 4, end)?;
                if r.read(body, 4)? != [0; 4] {
                    return unsupported();
                }
                Some((body + 4, 3))
            }
            (3, b"ilst") => Some((body, 4)),
            (4, b"covr") => Some((body, 5)),
            _ => None,
        };
        if let Some((start, level)) = next {
            mp4(r, start, end, level, count, out)?;
        }
        if depth == 5 && kind == b"data" {
            out.saw = true;
            extent(body, 8, end)?;
            let flags = r.read(body, 8)?;
            let kind = be(&flags);
            if !matches!(kind, 13 | 14 | 27) {
                continue;
            }
            if end - body - 8 > MAX_ENCODED_BYTES as u64 {
                out.error = Some(Terminal::OverBudget);
                continue;
            }
            let bytes = r.read(body + 8, (end - body - 8) as usize)?;
            if !match kind {
                13 => bytes.starts_with(b"\xff\xd8"),
                14 => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                27 => bytes.starts_with(b"BM"),
                _ => false,
            } {
                out.error = Some(Terminal::Malformed);
                continue;
            }
            out.picture(&bytes, false)?;
        }
    }
    Ok(())
}
