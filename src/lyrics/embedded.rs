//! Extent-checked, read-only lyric carrier traversal. Binary bodies are skipped.
use super::selection::{EmbeddedKind as K, Issue, Origin, Selector, decode_utf16};
use crate::lyrics_contract::{MAX_DOCUMENT_BYTES, MAX_EMBEDDED_PAYLOAD_BYTES};
const MAX_UNITS: usize = 4096;
const MAX_TRAVERSAL: u64 = 64 * 1024 * 1024;
pub trait Input {
    fn len(&self) -> u64;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The original I/O owner must retain its operation through completion/cancellation.
    fn read(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), Issue>;
}
fn extent(at: u64, n: u64, limit: u64) -> Result<u64, Issue> {
    at.checked_add(n)
        .filter(|end| *end <= limit)
        .ok_or(Issue::Malformed)
}
fn bytes(
    input: &mut impl Input,
    selector: &mut Selector,
    at: u64,
    n: usize,
) -> Result<Vec<u8>, Issue> {
    extent(at, n as u64, input.len())?;
    if n > MAX_EMBEDDED_PAYLOAD_BYTES {
        return Err(Issue::Limit);
    }
    selector.charge_read(n)?;
    let mut bytes = vec![0; n];
    input.read(at, &mut bytes)?;
    Ok(bytes)
}
fn be(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
fn le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn sync(b: &[u8]) -> Result<u64, Issue> {
    if b.len() != 4 || b.iter().any(|b| *b > 127) {
        return Err(Issue::Malformed);
    }
    Ok(b.iter().fold(0, |n, b| (n << 7) | u64::from(*b)))
}
fn take<'a>(b: &'a [u8], at: &mut usize, n: usize) -> Result<&'a [u8], Issue> {
    let end = at
        .checked_add(n)
        .filter(|end| *end <= b.len())
        .ok_or(Issue::Malformed)?;
    let value = &b[*at..end];
    *at = end;
    Ok(value)
}
fn origin(kind: K, ordinal: u32) -> Origin {
    Origin::Embedded {
        kind,
        ordinal,
        language: None,
        description: String::new(),
    }
}
fn utf8(b: &[u8]) -> Result<&str, Issue> {
    if b.len() > MAX_DOCUMENT_BYTES {
        return Err(Issue::Limit);
    }
    std::str::from_utf8(b).map_err(|_| Issue::Malformed)
}
fn candidate(s: &mut Selector, o: Origin, b: &[u8]) -> Result<(), Issue> {
    s.admit_candidate(&o, b.len())?;
    s.consider_admitted(o, utf8(b)?)?;
    Ok(())
}
/// Enumerates every admitted occurrence, preserving diagnostics and the best prior candidate on failure.
pub fn scan(input: &mut impl Input, s: &mut Selector) {
    if let Err(issue) = scan_inner(input, s) {
        s.issue(issue);
    }
}
fn scan_inner(input: &mut impl Input, s: &mut Selector) -> Result<(), Issue> {
    if input.len() < 4 {
        return Err(Issue::Malformed);
    }
    let head = bytes(input, s, 0, input.len().min(12) as usize)?;
    let mut start = 0;
    let mut id3_ordinal = 0;
    if head.starts_with(b"ID3") {
        start = id3(input, s, 0, input.len(), &mut id3_ordinal)?;
    }
    let head = if start > 0 && start + 12 <= input.len() {
        bytes(input, s, start, 12)?
    } else {
        head
    };
    if head.starts_with(b"fLaC") {
        flac(input, s, start)?;
    } else if head.len() >= 12 && matches!(&head[..4], b"RIFF" | b"RF64" | b"FORM") {
        iff(input, s, &head, &mut id3_ordinal)?;
    } else if head.starts_with(b"OggS") {
        ogg(input, s)?;
    } else if head.len() >= 8 && &head[4..8] == b"ftyp" {
        let mut units = 0;
        mp4(input, s, 0, input.len(), 0, false, &mut units)?;
    }
    // APEv2 can coexist with ID3 on MPEG; WavPack uses its native tail.
    if head.starts_with(b"wvpk")
        || start > 0
        || (head[0] == 0xff
            && head
                .get(1)
                .is_some_and(|b| b & 0xe0 == 0xe0 && b & 0xf6 != 0xf0))
    {
        ape(input, s)?;
    } else if !(head.starts_with(b"fLaC")
        || head.starts_with(b"OggS")
        || head.starts_with(b"RIFF")
        || head.starts_with(b"RF64")
        || head.starts_with(b"FORM")
        || (head.len() >= 8 && &head[4..8] == b"ftyp")
        || (head[0] == 0xff && head.get(1).is_some_and(|b| b & 0xf6 == 0xf0)))
    {
        return Err(Issue::Unsupported);
    }
    Ok(())
}
fn vorbis(b: &[u8], s: &mut Selector) -> Result<usize, Issue> {
    let mut at = 0;
    let n = le(take(b, &mut at, 4)?) as usize;
    take(b, &mut at, n)?;
    let count = le(take(b, &mut at, 4)?) as usize;
    if count > MAX_UNITS {
        return Err(Issue::Limit);
    }
    for ordinal in 0..count {
        let n = le(take(b, &mut at, 4)?) as usize;
        let value = take(b, &mut at, n)?;
        let split = value
            .iter()
            .position(|b| *b == b'=')
            .ok_or(Issue::Malformed)?;
        let key = &value[..split];
        let kind = if key.eq_ignore_ascii_case(b"LYRICS") {
            Some(K::VorbisLyrics)
        } else if key.eq_ignore_ascii_case(b"UNSYNCEDLYRICS") {
            Some(K::VorbisUnsyncedLyrics)
        } else {
            None
        };
        if let Some(kind) = kind
            && let Err(issue) = candidate(s, origin(kind, ordinal as u32), &value[split + 1..])
        {
            s.issue(issue);
        }
    }
    Ok(at)
}
fn flac(i: &mut impl Input, s: &mut Selector, base: u64) -> Result<(), Issue> {
    let mut at = base + 4;
    let mut comments = false;
    for unit in 0..MAX_UNITS {
        let h = bytes(i, s, at, 4)?;
        let size = u64::from(be(&[0, h[1], h[2], h[3]]));
        let start = at + 4;
        at = extent(start, size, i.len())?;
        if at - base > MAX_TRAVERSAL {
            return Err(Issue::Limit);
        }
        let kind = h[0] & 127;
        if unit == 0 && (kind != 0 || size != 34) {
            return Err(Issue::Malformed);
        }
        if kind == 4 {
            if comments {
                return Err(Issue::Malformed);
            }
            comments = true;
            let comments = bytes(i, s, start, size as usize)?;
            if vorbis(&comments, s)? != comments.len() {
                return Err(Issue::Malformed);
            }
        }
        if h[0] & 128 != 0 {
            return Ok(());
        }
    }
    Err(Issue::Limit)
}
fn id3(
    i: &mut impl Input,
    s: &mut Selector,
    base: u64,
    limit: u64,
    next_ordinal: &mut u32,
) -> Result<u64, Issue> {
    let h = bytes(i, s, base, 10)?;
    if &h[..3] != b"ID3" || !matches!(h[3], 2..=4) || h[4] != 0 {
        return Err(Issue::Unsupported);
    }
    let end = extent(base + 10, sync(&h[6..10])?, limit)?;
    if h[5] != 0 {
        return Err(Issue::Unsupported);
    }
    let mut at = base + 10;
    for _ in 0..MAX_UNITS {
        let n = if h[3] == 2 { 6 } else { 10 };
        if at == end {
            return Ok(end);
        }
        if end - at < n as u64 {
            let tail = bytes(i, s, at, (end - at) as usize)?;
            return if tail.iter().all(|b| *b == 0) {
                Ok(end)
            } else {
                Err(Issue::Malformed)
            };
        }
        let frame = bytes(i, s, at, n)?;
        if frame[0] == 0 {
            let padding = bytes(i, s, at, (end - at) as usize)?;
            return if padding.iter().all(|b| *b == 0) {
                Ok(end)
            } else {
                Err(Issue::Malformed)
            };
        }
        let (key, size) = if h[3] == 2 {
            (
                &frame[..3],
                u64::from(be(&[0, frame[3], frame[4], frame[5]])),
            )
        } else {
            (
                &frame[..4],
                if h[3] == 4 {
                    sync(&frame[4..8])?
                } else {
                    u64::from(be(&frame[4..8]))
                },
            )
        };
        if !key
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(Issue::Malformed);
        }
        let start = at + n as u64;
        at = extent(start, size, end)?;
        if at - base > MAX_TRAVERSAL {
            return Err(Issue::Limit);
        }
        // Frame order spans every ID3 envelope in this source. Unselected frames
        // retain their provenance positions without resetting later chunk ranks.
        let ordinal = *next_ordinal;
        *next_ordinal = ordinal.checked_add(1).ok_or(Issue::Limit)?;
        if key == b"USLT" || key == b"ULT" {
            if h[3] != 2 && (frame[8] != 0 || frame[9] != 0) {
                s.issue(Issue::Unsupported);
                continue;
            }
            let b = bytes(i, s, start, size as usize)?;
            let o = origin(K::Id3Uslt, ordinal);
            if let Err(issue) = s.admit_candidate(&o, b.len()).and_then(|_| {
                uslt(&b, h[3]).and_then(|(language, description, text)| {
                    s.consider_admitted(
                        Origin::Embedded {
                            kind: K::Id3Uslt,
                            ordinal,
                            language: Some(language),
                            description,
                        },
                        &text,
                    )
                    .map(|_| ())
                })
            }) {
                s.issue(issue);
            }
        }
    }
    Err(Issue::Limit)
}
fn id3_text(b: &[u8], encoding: u8, version: u8) -> Result<String, Issue> {
    match encoding {
        0 => {
            let mut out = String::new();
            for byte in b {
                let c = char::from(*byte);
                if out.len() + c.len_utf8() > MAX_DOCUMENT_BYTES {
                    return Err(Issue::Limit);
                }
                out.push(c);
            }
            Ok(out)
        }
        1 => {
            if b.is_empty() {
                Ok(String::new())
            } else if let Some(b) = b.strip_prefix(&[255, 254]) {
                decode_utf16(b, true)
            } else if let Some(b) = b.strip_prefix(&[254, 255]) {
                decode_utf16(b, false)
            } else {
                Err(Issue::Malformed)
            }
        }
        2 if version == 4 => decode_utf16(b, false),
        3 if version == 4 => utf8(b).map(str::to_owned),
        _ => Err(Issue::Unsupported),
    }
}
fn uslt(b: &[u8], version: u8) -> Result<([u8; 3], String, String), Issue> {
    if b.len() < 5 {
        return Err(Issue::Malformed);
    }
    let encoding = b[0];
    let language = b[1..4].try_into().unwrap();
    let body = &b[4..];
    let wide = matches!(encoding, 1 | 2);
    let end = if wide {
        body.as_chunks::<2>()
            .0
            .iter()
            .position(|v| *v == [0, 0])
            .map(|n| n * 2)
    } else {
        body.iter().position(|b| *b == 0)
    }
    .ok_or(Issue::Malformed)?;
    let desc = id3_text(&body[..end], encoding, version)?;
    if desc.len() > crate::lyrics_contract::MAX_LINE_BYTES {
        return Err(Issue::Limit);
    }
    let mut lyrics = &body[end + if wide { 2 } else { 1 }..];
    // A single optional string terminator is framing, never a second lyric occurrence.
    if wide && lyrics.ends_with(&[0, 0]) {
        lyrics = &lyrics[..lyrics.len() - 2];
    } else if !wide && lyrics.ends_with(&[0]) {
        lyrics = &lyrics[..lyrics.len() - 1];
    }
    // ID3 UTF-16 permits the text to inherit the description BOM byte order.
    let text =
        if encoding == 1 && !lyrics.starts_with(&[255, 254]) && !lyrics.starts_with(&[254, 255]) {
            if body.starts_with(&[255, 254]) {
                decode_utf16(lyrics, true)?
            } else if body.starts_with(&[254, 255]) {
                decode_utf16(lyrics, false)?
            } else {
                return Err(Issue::Malformed);
            }
        } else {
            id3_text(lyrics, encoding, version)?
        };
    Ok((language, desc, text))
}
fn iff(i: &mut impl Input, s: &mut Selector, h: &[u8], id3_ordinal: &mut u32) -> Result<(), Issue> {
    let big = &h[..4] == b"FORM";
    if (!big && &h[8..12] != b"WAVE") || (big && !matches!(&h[8..12], b"AIFF" | b"AIFC")) {
        return Err(Issue::Unsupported);
    }
    let size = if big { be(&h[4..8]) } else { le(&h[4..8]) };
    let mut at = 12;
    let rf64 = &h[..4] == b"RF64";
    let mut data_size = None;
    let end = if rf64 {
        if size != u32::MAX {
            return Err(Issue::Malformed);
        }
        let ds = bytes(i, s, 12, 36)?;
        if &ds[..4] != b"ds64" || le(&ds[4..8]) < 28 || le(&ds[32..36]) != 0 {
            return Err(Issue::Unsupported);
        }
        let riff = u64::from_le_bytes(ds[8..16].try_into().unwrap());
        data_size = Some(u64::from_le_bytes(ds[16..24].try_into().unwrap()));
        at = extent(
            20,
            u64::from(le(&ds[4..8])) + u64::from(le(&ds[4..8]) % 2),
            i.len(),
        )?;
        extent(8, riff, i.len())?
    } else {
        extent(8, u64::from(size), i.len())?
    };
    for _ in 0..MAX_UNITS {
        if at == end {
            return Ok(());
        }
        let h = bytes(i, s, at, 8)?;
        let raw = if big { be(&h[4..8]) } else { le(&h[4..8]) };
        let size = if rf64 && raw == u32::MAX {
            if &h[..4] != b"data" {
                return Err(Issue::Unsupported);
            }
            data_size.take().ok_or(Issue::Malformed)?
        } else {
            u64::from(raw)
        };
        let start = at + 8;
        at = extent(
            start,
            size.checked_add(size % 2).ok_or(Issue::Malformed)?,
            end,
        )?;
        if h[..4].eq_ignore_ascii_case(b"id3 ") {
            id3(i, s, start, start + size, id3_ordinal)?;
        }
    }
    Err(Issue::Limit)
}
fn ape(i: &mut impl Input, s: &mut Selector) -> Result<(), Issue> {
    let mut end = i.len();
    if end < 32 {
        return Ok(());
    }
    if end >= 128 && bytes(i, s, end - 128, 3)? == b"TAG" {
        end -= 128;
    }
    if end < 32 {
        return Ok(());
    }
    let footer = bytes(i, s, end - 32, 32)?;
    if &footer[..8] != b"APETAGEX" {
        return Ok(());
    }
    if le(&footer[8..12]) != 2000 {
        return Err(Issue::Unsupported);
    }
    let size = le(&footer[12..16]) as u64;
    let count = le(&footer[16..20]) as usize;
    if size < 32 || size > end || count > MAX_UNITS {
        return Err(Issue::Malformed);
    }
    let b = bytes(i, s, end - size, (size - 32) as usize)?;
    let mut at = 0;
    for ordinal in 0..count {
        let n = le(take(&b, &mut at, 4)?) as usize;
        let flags = le(take(&b, &mut at, 4)?);
        let tail = &b[at..];
        let key_end = tail
            .iter()
            .take(256)
            .position(|b| *b == 0)
            .ok_or(Issue::Malformed)?;
        let key = take(&b, &mut at, key_end)?;
        take(&b, &mut at, 1)?;
        let value = take(&b, &mut at, n)?;
        let kind = if key.eq_ignore_ascii_case(b"LYRICS") {
            Some(K::ApeLyrics)
        } else if key.eq_ignore_ascii_case(b"UNSYNCEDLYRICS") {
            Some(K::ApeUnsyncedLyrics)
        } else {
            None
        };
        if let Some(kind) = kind {
            if flags & 6 != 0 {
                s.issue(Issue::Unsupported);
                continue;
            }
            for (sub, value) in value.split(|b| *b == 0).enumerate() {
                if sub >= MAX_UNITS {
                    return Err(Issue::Limit);
                }
                let occurrence = (ordinal as u32)
                    .checked_mul(MAX_UNITS as u32)
                    .and_then(|n| n.checked_add(sub as u32))
                    .ok_or(Issue::Limit)?;
                if let Err(issue) = candidate(s, origin(kind, occurrence), value) {
                    s.issue(issue);
                }
            }
        }
    }
    if at != b.len() {
        return Err(Issue::Malformed);
    }
    Ok(())
}
pub fn ogg_crc(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |mut crc, b| {
        crc ^= u32::from(*b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x80000000 != 0 {
                (crc << 1) ^ 0x04c11db7
            } else {
                crc << 1
            };
        }
        crc
    })
}
fn ogg(i: &mut impl Input, s: &mut Selector) -> Result<(), Issue> {
    let mut at = 0;
    let mut packet = Vec::new();
    let mut serial = None;
    let mut seq = 0u32;
    let mut packet_index = 0usize;
    let mut opus = false;
    let mut comments_seen = false;
    let mut continued = false;
    for page_index in 0..MAX_UNITS {
        let mut h = bytes(i, s, at, 27)?;
        if &h[..4] != b"OggS" || h[4] != 0 || h[5] & !7 != 0 {
            return Err(Issue::Malformed);
        }
        if (page_index == 0 && h[5] & 2 == 0) || (page_index != 0 && h[5] & 2 != 0) {
            return Err(Issue::Unsupported);
        }
        let current = le(&h[14..18]);
        if serial.is_some_and(|old| old != current) {
            return Err(Issue::Unsupported);
        }
        serial = Some(current);
        if le(&h[18..22]) != seq || (h[5] & 1 != 0) != continued {
            return Err(Issue::Malformed);
        }
        seq = seq.checked_add(1).ok_or(Issue::Limit)?;
        let lace = bytes(i, s, at + 27, h[26] as usize)?;
        let body_at = at + 27 + lace.len() as u64;
        let body_size: usize = lace.iter().map(|n| *n as usize).sum();
        let end = extent(body_at, body_size as u64, i.len())?;
        // Header/comment pages are CRC-verified before use. Once the comment packet
        // ends, audio bodies are skipped; only bounded stream/lacing/EOS framing is inspected.
        let body = if !comments_seen {
            let body = bytes(i, s, body_at, body_size)?;
            let expected = le(&h[22..26]);
            h[22..26].fill(0);
            let mut page = h.clone();
            page.extend_from_slice(&lace);
            page.extend_from_slice(&body);
            if ogg_crc(&page) != expected {
                return Err(Issue::Malformed);
            }
            Some(body)
        } else {
            None
        };
        let mut p = 0;
        for n in lace {
            if !comments_seen {
                if packet.len() + n as usize > MAX_EMBEDDED_PAYLOAD_BYTES {
                    return Err(Issue::Limit);
                }
                packet.extend_from_slice(&body.as_ref().unwrap()[p..p + n as usize]);
                if n < 255 {
                    if packet_index == 0 {
                        opus = identification(&packet)?;
                    } else if packet_index == 1 {
                        let prefix = if opus {
                            b"OpusTags".as_slice()
                        } else {
                            b"\x03vorbis".as_slice()
                        };
                        let payload = packet.strip_prefix(prefix).ok_or(Issue::Malformed)?;
                        let consumed = vorbis(payload, s)?;
                        if (!opus && payload.get(consumed..) != Some(&[1][..]))
                            || (opus && payload[consumed..].iter().any(|b| *b != 0))
                        {
                            return Err(Issue::Malformed);
                        }
                        comments_seen = true;
                    } else {
                        return Err(Issue::Malformed);
                    }
                    packet_index += 1;
                    packet.clear();
                }
            }
            continued = n == 255;
            p += n as usize;
        }
        at = end;
        if at > MAX_TRAVERSAL {
            return Err(Issue::Limit);
        }
        if h[5] & 4 != 0 {
            if continued || !comments_seen {
                return Err(Issue::Malformed);
            }
            if at != i.len() {
                return Err(Issue::Unsupported);
            }
            return Ok(());
        }
        if at == i.len() {
            return Err(Issue::Malformed);
        }
    }
    Err(Issue::Limit)
}
fn identification(packet: &[u8]) -> Result<bool, Issue> {
    if packet.starts_with(b"\x01vorbis") {
        if packet.len() != 30
            || packet[7..11] != [0; 4]
            || packet[11] == 0
            || le(&packet[12..16]) == 0
            || packet[29] != 1
        {
            return Err(Issue::Malformed);
        }
        let small = packet[28] & 15;
        let large = packet[28] >> 4;
        if !(6..=13).contains(&small) || !(6..=13).contains(&large) || small > large {
            return Err(Issue::Malformed);
        }
        Ok(false)
    } else if packet.starts_with(b"OpusHead") {
        if packet.len() < 19 || packet[8] != 1 || packet[9] == 0 {
            return Err(Issue::Malformed);
        }
        let channels = packet[9] as usize;
        match packet[18] {
            0 if channels <= 2 && packet.len() == 19 => {}
            1 if packet.len() == 21 + channels => {
                let streams = packet[19];
                let coupled = packet[20];
                if streams == 0
                    || coupled > streams
                    || u16::from(streams) + u16::from(coupled) > 255
                    || packet[21..].iter().any(|v| {
                        *v != 255 && u16::from(*v) >= u16::from(streams) + u16::from(coupled)
                    })
                {
                    return Err(Issue::Malformed);
                }
            }
            _ => return Err(Issue::Unsupported),
        }
        Ok(true)
    } else {
        Err(Issue::Unsupported)
    }
}

struct Atom {
    kind: [u8; 4],
    body: u64,
    end: u64,
}
fn atom(i: &mut impl Input, s: &mut Selector, at: u64, end: u64) -> Result<Atom, Issue> {
    if end - at < 8 {
        return Err(Issue::Malformed);
    }
    let h = bytes(i, s, at, 8)?;
    let n = be(&h);
    let mut body = at + 8;
    let size = if n == 1 {
        let n = bytes(i, s, body, 8)?;
        body += 8;
        u64::from_be_bytes(n.try_into().unwrap())
    } else if n == 0 {
        end - at
    } else {
        u64::from(n)
    };
    let tail = extent(at, size, end)?;
    if tail < body {
        return Err(Issue::Malformed);
    }
    Ok(Atom {
        kind: h[4..8].try_into().unwrap(),
        body,
        end: tail,
    })
}
fn mp4(
    i: &mut impl Input,
    s: &mut Selector,
    mut at: u64,
    end: u64,
    depth: usize,
    in_ilst: bool,
    units: &mut usize,
) -> Result<(), Issue> {
    if depth > 8 {
        return Err(Issue::Limit);
    }
    while at < end {
        *units += 1;
        if *units > MAX_UNITS {
            return Err(Issue::Limit);
        }
        let a = atom(i, s, at, end)?;
        at = a.end;
        if in_ilst {
            if a.kind == [0xa9, b'l', b'y', b'r'] || a.kind == *b"----" {
                mp4_item(i, s, &a, *units as u32, units)?;
            }
        } else if a.kind == *b"meta" && matches!(depth, 1 | 2) {
            mp4_meta(i, s, &a, depth, units)?;
        } else if (a.kind == *b"moov" && depth == 0) || (a.kind == *b"udta" && depth == 1) {
            mp4(i, s, a.body, a.end, depth + 1, false, units)?;
        }
    }
    Ok(())
}
fn mp4_meta(
    i: &mut impl Input,
    s: &mut Selector,
    a: &Atom,
    depth: usize,
    units: &mut usize,
) -> Result<(), Issue> {
    if a.end - a.body < 4 {
        return Err(Issue::Malformed);
    }
    if bytes(i, s, a.body, 4)? != [0; 4] {
        return Err(Issue::Unsupported);
    }
    let start = a.body + 4;
    let mut at = start;
    let mut handler = false;
    // Validate every sibling before any ilst candidate: hdlr may follow ilst.
    while at < a.end {
        *units += 1;
        if *units > MAX_UNITS {
            return Err(Issue::Limit);
        }
        let child = atom(i, s, at, a.end)?;
        at = child.end;
        if child.kind == *b"hdlr" {
            if handler || child.end - child.body < 12 {
                return Err(Issue::Malformed);
            }
            handler = true;
            let h = bytes(i, s, child.body, 12)?;
            if h[..4] != [0; 4] || &h[8..12] != b"mdir" {
                return Err(Issue::Unsupported);
            }
        }
    }
    // Legacy iTunes meta with an omitted handler is admitted only at these exact
    // moov[/udta]/meta paths and with the zero full-box version/flags above.
    at = start;
    while at < a.end {
        *units += 1;
        if *units > MAX_UNITS {
            return Err(Issue::Limit);
        }
        let child = atom(i, s, at, a.end)?;
        at = child.end;
        if child.kind == *b"ilst" {
            mp4(i, s, child.body, child.end, depth + 1, true, units)?;
        }
    }
    Ok(())
}

fn mp4_item(
    i: &mut impl Input,
    s: &mut Selector,
    a: &Atom,
    ordinal: u32,
    units: &mut usize,
) -> Result<(), Issue> {
    let mut at = a.body;
    let mut mean = None;
    let mut name = None;
    // First pass classifies exact namespace before reading lyric data, independent of child order.
    while at < a.end {
        *units += 1;
        if *units > MAX_UNITS {
            return Err(Issue::Limit);
        }
        let child = atom(i, s, at, a.end)?;
        at = child.end;
        if matches!(&child.kind, b"mean" | b"name") {
            if child.end - child.body < 4 || child.end - child.body > 1024 {
                return Err(Issue::Limit);
            }
            let value = bytes(i, s, child.body, (child.end - child.body) as usize)?;
            if value[..4] != [0, 0, 0, 0] {
                return Err(Issue::Unsupported);
            }
            let value = utf8(&value[4..])?.to_owned();
            let slot = if child.kind == *b"mean" {
                &mut mean
            } else {
                &mut name
            };
            if slot.is_some() {
                return Err(Issue::Malformed);
            }
            *slot = Some(value);
        }
    }
    let kind = if a.kind == [0xa9, b'l', b'y', b'r'] {
        Some(K::Mp4Lyrics)
    } else if mean.as_deref() == Some("com.apple.iTunes") {
        match name.as_deref() {
            Some("LYRICS") => Some(K::Mp4FreeformLyrics),
            Some("UNSYNCEDLYRICS") => Some(K::Mp4FreeformUnsyncedLyrics),
            _ => None,
        }
    } else {
        None
    };
    let Some(kind) = kind else {
        return Ok(());
    };
    at = a.body;
    let mut occurrence = 0u32;
    while at < a.end {
        *units += 1;
        if *units > MAX_UNITS {
            return Err(Issue::Limit);
        }
        let child = atom(i, s, at, a.end)?;
        at = child.end;
        if child.kind == *b"data" {
            if child.end - child.body < 8 {
                return Err(Issue::Malformed);
            }
            let h = bytes(i, s, child.body, 8)?;
            if be(&h[4..8]) != 0 {
                s.issue(Issue::Unsupported);
                continue;
            }
            let b = bytes(i, s, child.body + 8, (child.end - child.body - 8) as usize)?;
            let o = origin(
                kind,
                ordinal
                    .checked_mul(MAX_UNITS as u32)
                    .and_then(|n| n.checked_add(occurrence))
                    .ok_or(Issue::Limit)?,
            );
            occurrence += 1;
            if let Err(issue) = s.admit_candidate(&o, b.len()).and_then(|_| {
                let text = match be(&h) {
                    1 => utf8(&b)?.to_owned(),
                    2 => decode_utf16(&b, false)?,
                    _ => return Err(Issue::Unsupported),
                };
                s.consider_admitted(o, &text).map(|_| ())
            }) {
                s.issue(issue);
            }
        }
    }
    Ok(())
}
